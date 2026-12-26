//! The tile generator on the open tile (docs/plans/tile_generator.md; `wce_tile::tile_gen`): a profile's stages run over the tile's own
//! heights, each stage's height layer laid as a terrain layer it owns (`tile_gen#<stage>`), over the user's; the record (seed, profile,
//! rerolls) kept with the tile and saved as `tile_gen.wce`. Generating again or rerolling a stage makes every stage's layers again from
//! the record (the stages not rerolled come out the same). One undo entry each.

use std::any::Any;
use std::collections::{BTreeMap, HashSet};

use wce_editor_core::command::Command;
use wce_editor_core::document::Document;
use wce_tile::terrain_layers::{Stack, TerrainLayers};
use wce_tile::tile_gen::claims::Claims;
use wce_tile::tile_gen::record::Record;
use wce_tile::tile_gen::{self, Grid, OWNER, StageOutput};

use wce_foundation::math::Float3;

use super::layers::LayerType;
use super::{Create, TERRAIN, Tile, TileDocument};

impl TileDocument {
    /// The open tile's generator record, None when it was not generated.
    #[must_use]
    pub fn tile_gen_record(&self) -> Option<&Record> {
        self.project().tile_gen.as_ref()
    }

    /// The tile set the open tile is of: its entry's `tile_set`, else the folder its entry's folders are in (`.../battle/<tile
    /// set>/<size>/<variation>`).
    #[must_use]
    pub fn tile_set_name(&self) -> String {
        let p = self.project();
        match p.entry.as_ref().map(wce_formats::tile_entry::TileEntry::tile_set).filter(|s| !s.is_empty()) {
            Some(set) => set,
            None => p.dir.ancestors().nth(2).and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    /// Generates the open tile by `seed` with a profile (by name; None: the first whose tile sets match the tile's), its rerolls
    /// forgotten. One undo entry; what it made.
    ///
    /// # Errors
    ///
    /// No such profile (or none for the tile set), the tile has no height map, or a stage fails.
    pub fn generate_tile(&mut self, seed: u64, profile: Option<&str>) -> Result<String, String> {
        let profiles = tile_gen::profile::profiles();
        let p = match profile {
            Some(name) => profiles.named(name).ok_or_else(|| format!("no tile generator profile {name}"))?,
            None => {
                let set = self.tile_set_name();
                profiles.for_tile_set(&set).ok_or_else(|| format!("no tile generator profile for the tile set {set}: name one"))?
            }
        };

        let record = Record::new(seed, &p.name);
        self.tile_gen_job = None;
        self.apply_tile_gen(record, "Generate tile")
    }

    /// Generates the open tile from a record (its seed, profile, rerolls and settings). One undo entry; what it made.
    ///
    /// # Errors
    ///
    /// As [`Self::generate_tile`].
    pub fn generate_tile_with(&mut self, record: Record) -> Result<String, String> {
        self.tile_gen_job = None;
        self.apply_tile_gen(record, "Generate tile")
    }

    /// Starts generating the open tile from a record off the editor's thread (the Generate tile panel's live changes): its result is
    /// laid by [`Self::poll_tile_gen`] when the tile was not edited meanwhile, in place of one started earlier.
    ///
    /// # Errors
    ///
    /// No such profile, or the tile has no height map.
    pub fn start_tile_gen(&mut self, record: Record) -> Result<(), String> {
        let profile =
            tile_gen::profile::profiles().named(&record.profile).cloned().ok_or_else(|| format!("no profile {}", record.profile))?;
        let prepared = self.prepare_tile_gen(replaces_rivers(&profile))?;
        let Prepared { grid, base, claims, held, known } = prepared;
        let version = self.history().version();
        let run_record = record.clone();
        let job = super::jobs::Job::spawn("tile_gen", move || {
            let known = |key: &str| known.contains(key);
            tile_gen::run(&profile, &grid, &base, claims, &run_record, &known)
        });
        self.tile_gen_job = Some(TileGenJob { job, record, version, held });
        Ok(())
    }

    /// Whether the generator runs off the editor's thread.
    #[must_use]
    pub fn tile_gen_running(&self) -> bool {
        self.tile_gen_job.is_some()
    }

    /// Lays the result of [`Self::start_tile_gen`] once it is done (`wait`: waits for it): one undo entry, joined with the last one it
    /// laid when nothing else was edited between. None while it runs or when there is none; a result made from a tile edited meanwhile
    /// is let go (Err).
    pub fn poll_tile_gen(&mut self, wait: bool) -> Option<Result<String, String>> {
        let j = self.tile_gen_job.as_ref()?;
        let outputs = match if wait { j.job.wait() } else { j.job.poll() } {
            super::jobs::Poll::Running => return None,
            super::jobs::Poll::Done(o) => o,
            super::jobs::Poll::Failed => Err("the tile generator stopped (the log has why)".to_owned()),
        };
        let j = self.tile_gen_job.take().expect("a job");
        if self.history().version() != j.version {
            return Some(Err("the tile was edited while it was generated: generate it again".to_owned()));
        }

        let join = self.tile_gen_live == Some(self.history().version());
        let result = outputs.and_then(|o| self.lay_tile_gen(&j.record, "Generate tile", &j.held, o));
        if result.is_ok() {
            if join {
                self.join_last(2, "Generate tile");
            }

            self.tile_gen_live = Some(self.history().version());
        }

        Some(result)
    }

    /// Rerolls one stage of the open generated tile (a new seed for it), the others' kept. One undo entry; what it made.
    ///
    /// # Errors
    ///
    /// The tile was not generated, its profile has no such stage or is gone, or a stage fails.
    pub fn reroll_tile_stage(&mut self, stage: &str) -> Result<String, String> {
        let mut record = self.tile_gen_record().cloned().ok_or("the tile was not generated")?;
        let profile = tile_gen::profile::profiles().named(&record.profile).ok_or_else(|| format!("no profile {}", record.profile))?;
        if !profile.stages.iter().any(|s| s.id() == stage) {
            let ids = profile.stages.iter().map(|s| s.id()).collect::<Vec<_>>().join(", ");
            return Err(format!("profile {} has no stage {stage} (it has {ids})", record.profile));
        }

        record.reroll(stage);
        self.tile_gen_job = None;
        self.apply_tile_gen(record, &format!("Reroll {stage}"))
    }

    /// Takes the generator's layers and record off the tile (the tile as it was before it was generated, the user's edits since kept).
    /// One undo entry; false when the tile was not generated.
    pub fn remove_tile_gen(&mut self) -> bool {
        if self.tile_gen_record().is_none() && !self.has_tile_gen_layers() && generated_elements(self.tile()).is_empty() {
            return false;
        }

        self.end_stroke();
        let before = self.history().position();
        let generated = generated_elements(self.tile());
        if !generated.is_empty() {
            self.remove_items(&generated);
        }

        self.change_stack("Remove generated tile", LayerType::Height, |p| {
            if let Some(s) = p.layers.as_mut().and_then(|l| l.height.as_mut()) {
                s.layers.retain(|l| !l.owner.starts_with(OWNER));
            }
        });
        self.lay_unpaint("Remove generated tile", &[]);
        if let Some(stash) = self.tile_gen_record().map(|r| r.stash.clone()) {
            self.restore_stashed(&stash);
        }

        self.replace_generated_rules(vec![]);
        self.set_tile_gen_record(None);
        let n = self.history().position() - before;
        if n > 1 {
            self.join_last(n, "Remove generated tile");
        }

        true
    }

    /// The tile's texture rules with the generator's (named `tile_gen::textures::PREFIX` first) replaced by `rules`, after the tile's own;
    /// none left: none (an undo entry when they change).
    fn replace_generated_rules(&mut self, rules: Vec<wce_tile::texture_rules::Rule>) {
        let prefix = tile_gen::textures::PREFIX;
        let mut set = self.texture_rules().cloned().unwrap_or_default();
        set.rules.retain(|r| !r.name.starts_with(prefix));
        set.rules.extend(rules);
        let after = (!set.rules.is_empty()).then_some(set);
        self.set_texture_rules(after);
    }

    /// The scene layer the generator's elements go in ([`GENERATED_LAYER`]): the first of that name, else a new one under the root
    /// (its own undo entry, joined into the generator's).
    fn generated_layer(&mut self) -> Result<usize, String> {
        let sc = self.tile().tscene();
        if let Some(l) = sc.find_all("LayerInstance").into_iter().find(|&l| sc.name(l) == GENERATED_LAYER) {
            return Ok(l);
        }

        let graph = sc.scene_graph();
        self.add_layer(graph, GENERATED_LAYER)
    }

    fn has_tile_gen_layers(&self) -> bool {
        let ours = |owners: Option<Vec<&str>>| owners.is_some_and(|o| o.iter().any(|o| o.starts_with(OWNER)));
        let l = self.project().layers.as_ref();
        ours(l.and_then(|l| l.height.as_ref()).map(|s| s.layers.iter().map(|l| l.owner.as_str()).collect()))
            || ours(l.and_then(|l| l.blend.as_ref()).map(|s| s.layers.iter().map(|l| l.owner.as_str()).collect()))
            || ours(l.and_then(|l| l.ground.as_ref()).map(|s| s.layers.iter().map(|l| l.owner.as_str()).collect()))
    }

    /// Takes the kit's paint off the tile's ground as the stages ask (`unpaints`: each stage's id and what to take off: a painted road,
    /// a river's bed), in place of what the generator took off before: a blend layer and a ground type layer owned by the stages, under
    /// everything else (an undo entry each when they change). A tile whose blend map does not load is left as it is.
    fn lay_unpaint(&mut self, name: &str, unpaints: &[(&str, &tile_gen::roads::Unpaint)]) {
        use wce_tile::ground_types::NO_GROUND_TYPE;
        let had = |t: &Tile| {
            let l = t.project.layers.as_ref();
            (
                l.and_then(|l| l.blend.as_ref()).is_some_and(|s| s.layers.iter().any(|l| l.owner.starts_with(OWNER))),
                l.and_then(|l| l.ground.as_ref()).is_some_and(|s| s.layers.iter().any(|l| l.owner.starts_with(OWNER))),
            )
        };
        let (had_blend, had_ground) = had(self.tile());
        if unpaints.is_empty() && !had_blend && !had_ground {
            return;
        }

        let t = self.tile_mut();
        t.sync_terrain_layers();
        let p = &mut t.project;
        let (ex, ez, border) = (p.extent_x(), p.extent_z(), p.border_m());
        let painted = !unpaints.is_empty() && p.load_blend().is_ok();
        let typed = !unpaints.is_empty() && p.load_ground().is_ok();
        let layers = p.layers.get_or_insert_with(TerrainLayers::default);
        let (blend_id, ground_id) = (layers.new_id(), layers.new_id());

        // The derived layers of roads and rivers are not the kit's paint.
        let kit = |owner: &str| !owner.starts_with(OWNER) && !owner.starts_with("road:") && !owner.starts_with("river:");

        // The blend: the paint's pixels, from the tile's blend without the generator's layers, each stage's taken off in turn.
        let mut changed = vec![];
        if let (true, Some(f)) = (painted, p.blend.as_mut()) {
            let s = layers.blend.get_or_insert_with(|| Stack::new(f));
            let (w, h) = s.size();
            let mut base = s.composite(&|l| kit(&l.owner));
            let mpp = ((ex + 2.0 * border) / f64::from(w)).max((ez + 2.0 * border) / f64::from(h));
            let mut by_pixel = BTreeMap::new();
            for (_, u) in unpaints {
                for (x, y, px) in tile_gen::roads::unpaint(&base, w, h, mpp, border, u) {
                    let i = (y * w + x) as usize * 16;
                    base[i..i + 16].copy_from_slice(&px);
                    by_pixel.insert((y, x), px);
                }
            }

            changed = by_pixel.into_iter().map(|((y, x), px)| (x, y, px)).collect();
        }

        // The ground types the paint set, cleared where it is taken off.
        let mut cleared = vec![];
        if let (true, Some(f)) = (typed, p.ground.as_mut()) {
            let s = layers.ground.get_or_insert_with(|| Stack::new(f));
            let (w, h) = s.size();
            let base = s.composite(&|l| kit(&l.owner));
            let mpp = ((ex + 2.0 * border) / f64::from(w)).max((ez + 2.0 * border) / f64::from(h));
            cleared = (0..w * h)
                .filter(|&i| {
                    let px = &base[i as usize * 4..i as usize * 4 + 3];
                    let at = [f64::from(i % w) * mpp - border, f64::from(i / w) * mpp - border];
                    unpaints.iter().any(|(_, u)| u.ground.iter().any(|g| g[..] == *px) && u.takes(at))
                })
                .map(|i| (i % w, i / w))
                .collect();
        }

        let owner = format!("{OWNER}{}", unpaints.iter().map(|(id, _)| *id).collect::<Vec<_>>().join("+"));
        if had_blend || !changed.is_empty() {
            self.change_stack(name, LayerType::Blend, |p| {
                let Some(s) = p.layers.as_mut().and_then(|l| l.blend.as_mut()) else { return };
                s.layers.retain(|l| !l.owner.starts_with(OWNER));
                if !changed.is_empty() {
                    let id = s.add(blend_id, "Generated: kit paint taken off", &owner);
                    // Right over the base: under the texture rules and everything else.
                    if let Some(i) = s.index_of(id) {
                        let l = s.layers.remove(i);
                        s.layers.insert(0, l);
                    }

                    for (x, y, px) in &changed {
                        s.put(id, *x, *y, px);
                    }
                }
            });
        }

        if had_ground || !cleared.is_empty() {
            self.change_stack(name, LayerType::Ground, |p| {
                let Some(s) = p.layers.as_mut().and_then(|l| l.ground.as_mut()) else { return };
                s.layers.retain(|l| !l.owner.starts_with(OWNER));
                if !cleared.is_empty() {
                    let id = s.add(ground_id, "Generated: kit paint taken off", &owner);
                    if let Some(i) = s.index_of(id) {
                        let l = s.layers.remove(i);
                        s.layers.insert(0, l);
                    }

                    let none = [NO_GROUND_TYPE[0], NO_GROUND_TYPE[1], NO_GROUND_TYPE[2], 255];
                    for (x, y) in &cleared {
                        s.put(id, *x, *y, &none);
                    }
                }
            });
        }
    }

    fn set_tile_gen_record(&mut self, record: Option<Record>) {
        let before = self.tile_gen_record().cloned();
        if before != record {
            self.history.push(Box::new(TileGenRecordCommand { before, after: record }));
        }
    }

    /// Runs a record's stages over the tile's heights without the generator's layers, and lays their layers in place of those.
    fn apply_tile_gen(&mut self, record: Record, name: &str) -> Result<String, String> {
        let profile = tile_gen::profile::profiles().named(&record.profile).ok_or_else(|| format!("no profile {}", record.profile))?;
        let Prepared { grid, base, claims, held, known } = self.prepare_tile_gen(replaces_rivers(profile))?;
        let outputs = tile_gen::run(profile, &grid, &base, claims, &record, &|key: &str| known.contains(key))?;
        self.lay_tile_gen(&record, name, &held, outputs)
    }

    /// What a run of the generator reads from the tile: its height map's grid, its heights without the generator's layers, what it
    /// claims, and the building keys the game's files have of the cliff sets'. `replacing_rivers`: a rivers stage takes the kit's
    /// rivers off, their own layers (a bed they cut) with them, so the stages read the heights without those (the claims read them with
    /// them: the kit river's water is over its cut bed).
    fn prepare_tile_gen(&mut self, replacing_rivers: bool) -> Result<Prepared, String> {
        self.end_stroke();
        let t = self.tile_mut();
        t.sync_terrain_layers();
        let p = &t.project;
        let (w, h) = p.height.as_ref().map(|f| (f.width(), f.height())).ok_or("the tile has no height map")?;
        let grid = Grid {
            w,
            h,
            mpp: (p.mpp_x(), p.mpp_z()),
            border: p.border_m(),
            extent: (p.extent_x(), p.extent_z()),
            unit_scale: p.unit_scale,
        };

        // The tile's heights as they would be without the generator: its layers and those of the patches and roads it made left out.
        let generated = generated_elements(t);
        let doc = t.tscene().doc();
        let patch_ids = generated
            .iter()
            .filter_map(|&e| doc.get(e, wce_tile::new_instances::HEIGHT_PATCH_ID))
            .map(|id| format!("{}{id}#", wce_tile::height_patch::OWNER))
            .chain(
                generated
                    .iter()
                    .filter(|&&e| t.tscene().type_of(e) == wce_tile::new_instances::ROAD_SPLINE)
                    .filter_map(|&e| doc.get(e, "road_id"))
                    .flat_map(|id| [format!("road:{id}#"), format!("road:{id}@")]),
            )
            .chain(
                generated
                    .iter()
                    .filter(|&&e| t.tscene().type_of(e) == "SplineRiverInstance")
                    .filter_map(|&e| doc.get(e, super::river_links::RIVER_ID_ATTR))
                    .flat_map(|id| [format!("river:{id}#"), format!("river:{id}@")]),
            )
            .collect::<Vec<_>>();
        let ours = |owner: &str| owner.starts_with(OWNER) || patch_ids.iter().any(|o| owner.starts_with(o.as_str()));
        let p = &t.project;
        let base = match p.layers.as_ref().and_then(|l| l.height.as_ref()) {
            Some(s) => s.composite(&|l| !ours(&l.owner)),
            None => {
                let f = p.height.as_ref().expect("checked above");
                (0..h).flat_map(|y| (0..w).map(move |x| f.metres(x, y) as f32)).collect()
            }
        };
        let claims = tile_claims(t, &grid, &base);
        let base = if replacing_rivers {
            let sc = t.tscene();
            let kit = t
                .kit_rivers()
                .into_iter()
                .filter_map(|(e, _)| sc.get(e, super::river_links::RIVER_ID_ATTR))
                .flat_map(|id| [format!("river:{id}#"), format!("river:{id}@")])
                .collect::<Vec<_>>();
            match p.layers.as_ref().and_then(|l| l.height.as_ref()) {
                Some(s) if !kit.is_empty() => s.composite(&|l| !ours(&l.owner) && !kit.iter().any(|o| l.owner.starts_with(o.as_str()))),
                _ => base,
            }
        } else {
            base
        };
        let held = {
            use tile_gen::claims::Claim;
            format!(
                "the tile's water {:.1} %, roads {:.1} %, buildings {:.1} %",
                100.0 * claims.share(Claim::Water),
                100.0 * claims.share(Claim::Road),
                100.0 * claims.share(Claim::Building)
            )
        };
        // The building keys the game's files have (the kits' and the packs' building lists, or the model in the packs or loose
        // folders) of the cliff sets' pieces: which cliff set there is.
        let db = t.building_db();
        let files = t.files.clone();
        let known = tile_gen::cliff_sets::sets()
            .sets
            .iter()
            .flat_map(|s| {
                s.faces.iter().chain(&s.bases).map(|f| f.key.clone()).chain(s.pillars.iter().chain(&s.piles).chain(&s.rocks).cloned())
            })
            .filter(|key| {
                db.category(key).is_some()
                    || files
                        .as_ref()
                        .is_some_and(|f| f.exists(&format!("{}{key}_piece01_destruct01.rigid_model_v2", wce_walls::building::folder(key))))
            })
            .collect();
        Ok(Prepared { grid, base, claims, held, known })
    }

    /// Lays a run's outputs on the tile in place of the generator's earlier ones, with the record. One undo entry; what it made.
    fn lay_tile_gen(&mut self, record: &Record, name: &str, held: &str, outputs: Vec<StageOutput>) -> Result<String, String> {
        let generated = generated_elements(self.tile());
        let (w, h) = self.project().height.as_ref().map(|f| (f.width(), f.height())).ok_or("the tile has no height map")?;

        // The height stack first, so that the undo entry's state before has it.
        let p = &mut self.tile_mut().project;
        let layers = p.layers.get_or_insert_with(TerrainLayers::default);
        let f = p.height.as_mut().expect("checked above");
        layers.height.get_or_insert_with(|| Stack::new(f));
        let ids = outputs.iter().map(|_| layers.new_id()).collect::<Vec<_>>();

        let before = self.history().position();

        // The elements the generator made before go (their layers with them, at once: the base was read without them).
        if !generated.is_empty() {
            self.remove_items(&generated);
            let t = self.tile_mut();
            t.patches_stale = true;
            t.refresh_height_patches();
        }

        self.change_stack(name, LayerType::Height, |p| {
            let Some(s) = p.layers.as_mut().and_then(|l| l.height.as_mut()) else { return };
            s.layers.retain(|l| !l.owner.starts_with(OWNER));
            for (o, &id) in outputs.iter().zip(&ids) {
                let Some(samples) = &o.output.height else { continue };
                let id = s.add(id, &format!("Generated {}", o.id), &format!("{OWNER}{}", o.id));
                for y in 0..h {
                    for x in 0..w {
                        let v = samples[(y * w + x) as usize];
                        if v != 0.0 {
                            s.put(id, x, y, &[v]);
                        }
                    }
                }
            }
        });
        // The ground moved under the elements: the index's snapped places are rebuilt rather than patched as elements come.
        self.tile_mut().idx.valid = false;
        let mut made_elements = 0;

        // The kit's paint, taken off where a stage lays a road or a river in its place.
        let unpaints = outputs.iter().filter_map(|o| o.output.unpaint.as_ref().map(|u| (o.id.as_str(), u))).collect::<Vec<_>>();
        self.lay_unpaint(name, &unpaints);

        // The kit's rivers: taken off (kept in the record) where a stage lays rivers in their place, else put back.
        let mut record = record.clone();
        record.stash = self.tile_gen_record().map(|r| r.stash.clone()).unwrap_or_default();
        if outputs.iter().any(|o| !o.output.rivers.is_empty()) {
            let taken = self.stash_kit_rivers();
            record.stash.extend(taken);
            let layer = self.generated_layer()?;
            made_elements += self.lay_gen_rivers(&outputs, layer)?;
        } else if !record.stash.is_empty() {
            let stash = std::mem::take(&mut record.stash);
            self.restore_stashed(&stash);
        }

        // The stages' elements, in the scene's Generated layer, each marked with its stage.
        if outputs.iter().any(|o| !o.output.patches.is_empty()) {
            let layer = self.generated_layer()?;
            for o in &outputs {
                for (k, patch) in o.output.patches.iter().enumerate() {
                    let t = self.tile();
                    let points = patch
                        .outline
                        .iter()
                        .map(|q| Float3::new(q[0] as f32, t.terrain_height(q[0] as f32, q[1] as f32), q[1] as f32))
                        .collect::<Vec<_>>();
                    let mut attrs = patch.settings.attributes().into_iter().map(|(a, v)| (a.to_owned(), v)).collect::<BTreeMap<_, _>>();
                    attrs.insert(wce_tile::new_instances::GEN_STAGE.to_owned(), o.id.clone());
                    attrs.insert("name".to_owned(), format!("{} {}", patch.settings.shape.name(), k + 1));
                    self.create_with(wce_tile::new_instances::HEIGHT_PATCH, layer, &Create::Line(points), "", &attrs)?;
                    made_elements += 1;
                }
            }
        }

        // The woods: biome areas (they lie on the ground whatever their points' heights), their biomes taken into the tile (its own
        // copy first).
        if outputs.iter().any(|o| !o.output.areas.is_empty()) {
            use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, SEED_ATTR};
            let layer = self.generated_layer()?;
            for o in &outputs {
                for (k, area) in o.output.areas.iter().enumerate() {
                    if !self.tile_biomes().iter().any(|b| b.name == area.biome) {
                        let Some(mut biome) = wce_tile::biomes::builtin().into_iter().find(|b| b.name == area.biome) else {
                            return Err(format!("{}: no biome {}", o.id, area.biome));
                        };
                        if let Some((width, density)) = area.edge {
                            biome.edge = width;
                            biome.edge_tree_density = density;
                        }

                        self.adopt_biome(&biome);
                    }

                    let t = self.tile();
                    let points = area
                        .outline
                        .iter()
                        .map(|q| Float3::new(q[0] as f32, t.terrain_height(q[0] as f32, q[1] as f32), q[1] as f32))
                        .collect::<Vec<_>>();
                    let attrs = [
                        (BIOME_ATTR, area.biome.clone()),
                        (SEED_ATTR, area.seed.to_string()),
                        (wce_tile::new_instances::GEN_STAGE, o.id.clone()),
                        ("name", format!("{} {}", area.biome, k + 1)),
                    ]
                    .into_iter()
                    .map(|(a, v)| (a.to_owned(), v))
                    .collect::<BTreeMap<_, _>>();
                    self.create_with(AREA_TYPE, layer, &Create::Line(points), "", &attrs)?;
                    made_elements += 1;

                    // Its clearings: plain exclusion polygons, which its contents keep off.
                    for (c, clearing) in area.clearings.iter().enumerate() {
                        let t = self.tile();
                        let points = clearing
                            .iter()
                            .map(|q| Float3::new(q[0] as f32, t.terrain_height(q[0] as f32, q[1] as f32), q[1] as f32))
                            .collect::<Vec<_>>();
                        let attrs = [(wce_tile::new_instances::GEN_STAGE, o.id.clone()), ("name", format!("Clearing {}.{}", k + 1, c + 1))]
                            .into_iter()
                            .map(|(a, v)| (a.to_owned(), v))
                            .collect::<BTreeMap<_, _>>();
                        self.create_with(AREA_TYPE, layer, &Create::Line(points), "", &attrs)?;
                        made_elements += 1;
                    }
                }
            }
        }

        // The buildings (cliff pieces, rocks): standing free where the stage put them, turned as it turned them.
        if outputs.iter().any(|o| !o.output.buildings.is_empty()) {
            let layer = self.generated_layer()?;
            for o in &outputs {
                for b in &o.output.buildings {
                    let mut d = super::draft::Draft::new("BUILDING_INSTANCE", &b.key);
                    d.attrs.insert("surface_mode".to_owned(), "MSM_FREEFORM".to_owned());
                    d.attrs.insert(wce_tile::new_instances::GEN_STAGE.to_owned(), o.id.clone());
                    let text = self.draft_text(&d).ok_or_else(|| format!("{}: no building text for {}", o.id, b.key))?;
                    let text = super::draft::rotated(&text, &b.rotation);
                    let at = Float3::new(b.position[0] as f32, b.position[1] as f32, b.position[2] as f32);
                    self.place_text(&format!("Add {}", b.key), &text, layer, at, None, false)?;
                    made_elements += 1;
                }
            }
        }

        // The roads: procedural roads on the ground, their road made as any road's is.
        if outputs.iter().any(|o| !o.output.roads.is_empty()) {
            let layer = self.generated_layer()?;
            for o in &outputs {
                for (k, r) in o.output.roads.iter().enumerate() {
                    let t = self.tile();
                    let points = r
                        .points
                        .iter()
                        .map(|q| Float3::new(q[0] as f32, t.terrain_height(q[0] as f32, q[1] as f32), q[1] as f32))
                        .collect::<Vec<_>>();
                    let attrs = [
                        (wce_tile::new_instances::GEN_STAGE, o.id.clone()),
                        ("name", format!("Road {}", k + 1)),
                        ("road_type", r.road_type.clone()),
                        ("road_width", format!("{:.2}", r.width)),
                        ("road_fences", r.fences.clone()),
                        ("road_fence_damage", format!("{:.2}", r.fence_damage)),
                        ("road_seed", r.seed.to_string()),
                    ]
                    .into_iter()
                    .map(|(a, v)| (a.to_owned(), v))
                    .collect::<BTreeMap<_, _>>();
                    self.create_with(wce_tile::new_instances::ROAD_SPLINE, layer, &Create::Line(points), "", &attrs)?;
                    made_elements += 1;
                }
            }
        }

        // The texture rules: the tile's own kept, the generator's earlier ones replaced.
        let generated_rules = outputs.iter().flat_map(|o| o.output.rules.iter().cloned()).collect::<Vec<_>>();
        self.replace_generated_rules(generated_rules);

        self.set_tile_gen_record(Some(record.clone()));
        let n = self.history().position() - before;
        if n > 1 {
            self.join_last(n, name);
        }

        if made_elements > 0 {
            self.tile_mut().patches_stale = true;
        }

        // Nothing selected after it (not the last element it made: the Generate tile panel stays in the Inspector).
        self.tile_mut().hint = Some(vec![]);

        let mut made = vec![format!("profile {}, seed {}", record.profile, record.seed), held.to_owned()];
        made.extend(outputs.iter().map(|o| o.output.summary.clone()).filter(|s| !s.is_empty()));
        Ok(made.join("; "))
    }
}

/// Whether a profile replaces the tile's kit rivers (it has a rivers stage).
fn replaces_rivers(profile: &tile_gen::profile::Profile) -> bool {
    profile.stages.iter().any(|s| s.kind == "rivers")
}

/// What a run of the generator reads from the tile ([`TileDocument::prepare_tile_gen`]).
struct Prepared {
    grid: Grid,
    base: Vec<f32>,
    claims: Claims,
    held: String,
    known: HashSet<String>,
}

/// The generator run off the editor's thread: its outputs, the record it runs, the history's version it was started at and what the
/// tile held.
pub(crate) struct TileGenJob {
    job: super::jobs::Job<Result<Vec<StageOutput>, String>>,
    record: Record,
    version: u64,
    held: String,
}

/// The scene layer the generator's elements go in.
pub const GENERATED_LAYER: &str = "Generated";

/// How far past a road's middle its claim reaches, without a width of its own (metres: a kit road spline's).
const ROAD_HALF_M: f64 = 5.0;

/// What the tile has already, claimed for the generator: its edge band, its water (where a river's, a lake's or the sea's surface is over
/// its ground without the generator's layers, `base`), its roads (procedural and the kit's road splines) and its buildings. The
/// generator's own elements are left out.
fn tile_claims(t: &Tile, grid: &Grid, base: &[f32]) -> tile_gen::claims::Claims {
    use tile_gen::claims::{Claim, Claims};
    let mut claims = Claims::new(grid.extent, tile_gen::EDGE_BAND_M);
    claims.road_links = t.road_link_points().iter().map(|p| [f64::from(p.x), f64::from(p.z)]).collect();
    claims.river_links = t.gen_river_links();
    // The kit's rivers, those on the tile and those a rivers stage took off already (kept in the record).
    claims.old_rivers = t.kit_rivers().into_iter().map(|(_, r)| r).collect();
    if let Some(record) = &t.project.tile_gen {
        claims
            .old_rivers
            .extend(record.stash.iter().filter(|s| s.river.len() >= 2).map(|s| tile_gen::claims::OldRiver { points: s.river.clone() }));
    }

    // A masked tile's cells outside its mask are its neighbours' ground.
    if let Some(entry) = &t.project.entry {
        let (cw, ch) = (entry.width() as usize, entry.height() as usize);
        let cells = entry.mask().bytes().map(|c| c == b'1').collect::<Vec<_>>();
        if cw > 0 && ch > 0 && cells.len() == cw * ch && cells.contains(&false) {
            // A cell's row counts from the far edge in z (`Tile::cell_rect`).
            claims.mask_out(
                |p| {
                    let (x, row) = ((p[0] / 128.0).floor() as isize, ch as isize - 1 - (p[1] / 128.0).floor() as isize);
                    x < 0 || row < 0 || x >= cw as isize || row >= ch as isize || !cells[row as usize * cw + x as usize]
                },
                tile_gen::EDGE_BAND_M,
            );
        }
    }

    // The water without the generator's rivers, over the ground without its layers.
    let mut water = t.water_map();
    let sc = t.tscene();
    let mut kit =
        t.river_ribbons_by_elem().into_iter().filter(|(e, _)| sc.get(*e, wce_tile::new_instances::GEN_STAGE).is_none()).collect::<Vec<_>>();
    kit.sort_by_key(|(e, _)| *e);
    water.rivers = kit.into_iter().map(|(_, (_, samples))| samples.iter().map(|s| [s.x, s.z, s.y, s.width * 0.5]).collect()).collect();
    claims
        .mark_where(Claim::Water, |p| water.level(p[0], p[1]).is_some_and(|l| l > grid.sample(base, p[0], p[1]) / grid.unit_scale + 0.05));

    let doc = t.tscene().doc();
    let mut roads = vec![];
    for kind in [wce_tile::new_instances::ROAD_SPLINE, "SEGMENTED_SPLINE_INSTANCE"] {
        for e in t.tscene().find_all(kind).into_iter().filter(|&e| doc.get(e, wce_tile::new_instances::GEN_STAGE).is_none()) {
            let line = t.polygon_world_points(e).iter().map(|q| [f64::from(q.x), f64::from(q.z)]).collect::<Vec<_>>();
            let half = doc.get(e, "road_width").and_then(|v| v.trim().parse::<f64>().ok()).map_or(ROAD_HALF_M, |w| w * 0.5 + 2.0);
            roads.push((line, half));
        }
    }

    if !roads.is_empty() {
        claims.mark_where(Claim::Road, |p| roads.iter().any(|(l, half)| wce_tile::river_tile_gen::distance_to_line(p, l) < *half));
    }

    let buildings = t.real_buildings_where(true, &|e| doc.get(e, wce_tile::new_instances::GEN_STAGE).is_none());
    if !buildings.is_empty() {
        claims.mark_where(Claim::Building, |p| buildings.iter().any(|b| (p[0] - b[0]).hypot(p[1] - b[1]) < b[2]));
    }

    claims
}

/// The elements the generator made (marked with their stage), outermost first.
fn generated_elements(t: &Tile) -> Vec<usize> {
    let doc = t.tscene().doc();
    (0..doc.elements().len()).filter(|&e| doc.get(e, wce_tile::new_instances::GEN_STAGE).is_some()).collect()
}

/// A change of the tile's generator record.
struct TileGenRecordCommand {
    before: Option<Record>,
    after: Option<Record>,
}

impl Command<Tile> for TileGenRecordCommand {
    fn name(&self) -> String {
        "Tile generator record".to_owned()
    }

    fn apply(&mut self, t: &mut Tile) {
        t.project.tile_gen.clone_from(&self.after);
        t.project.tile_gen_dirty = true;
    }

    fn revert(&mut self, t: &mut Tile) {
        t.project.tile_gen.clone_from(&self.before);
        t.project.tile_gen_dirty = true;
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
