//! The tile's grass, drawn by the renderer's grass pass near the camera: generated as BOB would (`wce_tile::vegetation::grass`) from the
//! tile as it is: its `<Grass generation_seed>`, the saved blend map and the kit's `max_grass.xml`. The packed tile's
//! `default.grass_list.bin` (BOB's from before) is not drawn: a decompiled tile's came from a seed it does not have, and it goes stale with
//! the first edit of the heights or the painting; it is drawn only when the grass can't be generated (no kit `max_grass.xml`, as Rome 2's; a
//! tile outside a kit's raw_data; no seed). The generator runs on a thread of its own: the patches drawn stay until the new ones are done. The grass is generated again when what it is made from changes (`follow_vegetation_inputs`). Each key (`grass/2`, `forest/0`...) is a model of the climate, `terrain/vegetation/battle/grass/<climate>/<key>.rigid_model_v2`
//! (a key the climate has no model for is not drawn, as in the game).
//!
//! How the game places a patch (empire.retail.dll "Grass Display" FUN_105103e0 and its job FUN_10515960, docs/re/vegetation.md): at the stored
//! x and z (the stored height is not used) on the terrain, tilted to the terrain normal measured half the patch model's size to each side,
//! not scaled. Patches on slopes steeper than `GRASS_ANGLE_CULL_AMOUNT` (0.7 rad) are dropped; the others are turned by a random yaw from the
//! MSVC rand LCG seeded with 0x49710ae3 at the start of every key's patches (of every worker's share of them: this is the one-worker
//! sequence), which steps only for the patches kept.

use std::io::Cursor;
use std::sync::Arc;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::fastbin_lists::{GRASS_LIST_EXTENSION, GrassListFile};
use wce_formats::old_lists::{OldList, OldListKind};
use wce_foundation::log;
use wce_foundation::math::{Float3, rotation_y, scaling, translation};
use wce_scene::render_scene::{EntityId, Grass, LayerId, Payload, RenderScene};
use wce_tile::vegetation::{
    self,
    grass::{GrassParams, generate_grass},
    list_xz_to_metres,
};

use super::vegetation::tilt;

/// The packed list's name.
const LIST: &str = "default";

/// The older grass list's extension.
const OLD_GRASS_LIST_EXTENSION: &str = ".grass_list";
use super::{TERRAIN, Tile};

const SEED: u32 = 0x4971_0ae3;

const YAW_STEP: f32 = f32::from_bits(0x38c9_10a4);

/// The `GRASS_ANGLE_CULL_AMOUNT` tweaker's default: a patch stays where the terrain normal's y is above its cosine.
const ANGLE_CULL: f32 = 0.7;

/// FUN_10515960: the heights are measured max(the model's x / z extent, 0.4) * 0.5 metres to each side.
const MIN_SPAN: f32 = 0.4;

/// The decoded or generated list (per key: its patches' x and z) and the entities drawing it.
#[derive(Clone, Debug, Default)]
pub(crate) struct GrassState {
    /// The generated list.
    pub list: Option<Arc<Vec<(String, Vec<(f32, f32)>)>>>,

    /// The grass being generated (`grass_list`): drawn once it is done; the patches drawn before stay until then.
    pub job: Option<super::vegetation::Job<Vec<(String, Vec<(f32, f32)>)>>>,

    /// What the entities show (whether grass is shown) and their ids.
    pub shown: Option<bool>,
    pub entities: std::ops::Range<EntityId>,
}

impl Tile {
    /// What the grass drawn is, for the ground chip: the reason it is not generated, and whether the packed list is drawn instead.
    pub fn grass_note(&mut self) -> Option<String> {
        let why = self.grass_unavailable()?;
        Some(if self.grass_list().is_empty() {
            format!("not generated: {why}; the tile has no packed list either")
        } else {
            format!("not generated: {why}; the packed default list is drawn (BOB's, as shipped)")
        })
    }

    /// Why the grass can't be generated; None when it can.
    pub fn grass_unavailable(&self) -> Option<&'static str> {
        if vegetation::grass_params_path(&self.project).is_none() {
            Some("no Assembly Kit max_grass.xml (Rome 2's and Three Kingdoms' kits have none)")
        } else if self.project.raw_root.is_none() {
            Some("the tile is not under an Assembly Kit's raw_data")
        } else if vegetation::grass_seed(self.tscene()).is_none() {
            Some("tile.ted has no <Grass> seed")
        } else {
            None
        }
    }

    /// The packed `default.grass_list.bin` (or the older list): in the tile's folder, the game files, then carried by a decompiled project;
    /// mirrored as the tile was flipped since. None without one.
    fn read_grass_list(&self) -> Option<Vec<(String, Vec<(f32, f32)>)>> {
        let carried = Some(self.project.own_dir().join(super::vegetation::CARRIED_DIR));
        let read = |file: &str| {
            self.read_own(file)
                .or_else(|| self.packed_folder().and_then(|folder| self.files.as_deref()?.read(&format!("{folder}{file}")).ok()))
                .or_else(|| Self::read_local(carried.as_ref()?, file))
        };

        let file = format!("{LIST}{GRASS_LIST_EXTENSION}");
        let Some(bytes) = read(&file) else {
            // Rome 2's tiles have the older list only.
            let file = format!("{LIST}{OLD_GRASS_LIST_EXTENSION}");
            return match OldList::parse(OldListKind::Grass, &read(&file)?) {
                Ok(list) => Some(old_grass(&list)),
                Err(error) => {
                    log::warn(format!("{file}: {error}"));
                    Some(vec![])
                }
            };
        };
        match GrassListFile::decode(&mut Cursor::new(bytes), &None) {
            Ok(f) => {
                // Version 2 is Three Kingdoms': its z is the scene's, Attila's runs from the far edge (as `add_grass` takes them).
                let tk = *f.grass_list().serialise_version() == 2;
                let to_m = list_xz_to_metres(tk, self.unit()) as f32;
                let extent = self.project.extent_z() as f32;
                let at = |x: f32, z: f32| (x * to_m, if tk { extent - z * to_m } else { z * to_m });
                let list = f.grass_list().grass_list().iter();
                Some(
                    list.map(|v| (v.key().replace('\\', "/").to_lowercase(), v.value().iter().map(|i| at(*i.x(), *i.z())).collect()))
                        .collect(),
                )
            }
            Err(error) => {
                log::warn(format!("{file}: {error}"));
                Some(vec![])
            }
        }
    }

    /// BOB's grass from the tile as it is, grouped by key in the generator's order, on a thread of its own (what it reads of the tile is
    /// taken here).
    fn start_grass_job(&self) -> Result<super::vegetation::Job<Vec<(String, Vec<(f32, f32)>)>>, String> {
        let path = vegetation::grass_params_path(&self.project).ok_or("no Assembly Kit max_grass.xml")?;
        let params = GrassParams::load(&path)?;
        let seed = vegetation::grass_seed(&*self.project.variation_scene()?).ok_or("tile.ted has no <Grass> seed")?;
        // The tile's parts copied here; made into the generator's inputs on the job's thread.
        let source = {
            wce_foundation::wce_prof!("grass.start.inputs");
            vegetation::tile_input_source(&self.project)?
        };
        Ok(super::vegetation::Job::start("grass".to_owned(), move || {
            let inputs = source.build()?;
            let start = std::time::Instant::now();
            let items = generate_grass(&inputs, &params, seed);
            log::info(format!("grass: {} patches generated in {:.2} s", items.len(), start.elapsed().as_secs_f32()));
            let mut keys: Vec<(String, Vec<(f32, f32)>)> = vec![];
            for g in items {
                match keys.iter_mut().find(|(k, _)| *k == g.key) {
                    Some((_, v)) => v.push((g.x, g.z)),
                    None => keys.push((g.key, vec![(g.x, g.z)])),
                }
            }

            Ok(keys)
        }))
    }

    /// A finished grass generation: its patches are the list, drawn again at the next update.
    fn poll_grass_job(&mut self) {
        let Some(result) = self.grass.job.as_ref().and_then(super::vegetation::Job::take) else { return };
        self.grass.job = None;
        let list = result.unwrap_or_else(|error| {
            log::warn(format!("generating the grass: {error}"));
            vec![]
        });
        self.grass.list = Some(Arc::new(list));
        self.grass.shown = None;
    }

    /// The grass generated for the tile, once (until `reload_grass`); when it can't be, the packed list as shipped (empty without one).
    fn grass_list(&mut self) -> Arc<Vec<(String, Vec<(f32, f32)>)>> {
        if let Some(list) = &self.grass.list {
            return list.clone();
        }

        let list = match self.grass_unavailable() {
            // The packed list, as shipped, mirrored as the tile was flipped since.
            Some(_) => {
                let (fx, fz) = self.list_flip();
                let (ex, ez) = (self.project.extent_x() as f32, self.project.extent_z() as f32);
                let mut list = self.read_grass_list().unwrap_or_default();
                for (_, patches) in &mut list {
                    for (x, z) in patches.iter_mut() {
                        if fx {
                            *x = ex - *x;
                        }

                        if fz {
                            *z = ez - *z;
                        }
                    }
                }

                list
            }
            // Generated on a thread: nothing new until it is done (`poll_grass_job`).
            None => {
                if self.grass.job.is_none() {
                    match self.start_grass_job() {
                        Ok(job) => self.grass.job = Some(job),
                        Err(error) => {
                            log::warn(format!("generating the grass: {error}"));
                            self.grass.list = Some(Arc::default());
                        }
                    }
                }

                return Arc::default();
            }
        };
        let list = Arc::new(list);
        self.grass.list = Some(list.clone());
        list
    }

    /// Drops the list, so the next update reads or generates it again (after editing the seed or the painting).
    pub fn reload_grass(&mut self) {
        // A generation of the tile as it was is not wanted any more.
        self.grass.job = None;
        self.grass.list = None;
        self.grass.shown = None;
    }

    /// The model of a grass key in the tile's climate (`default` when the climate is not known). There is no fallback to the `default`
    /// folder: the game builds `terrain/vegetation/battle/grass/<climate>/<key>` (fn 0x1111f8a0, fn 0x1111e430) and skips a key without a
    /// model. No real climate has `rock/*`, `mud/*` or `sand/*` models (only `default` has), so BOB's patches on rock and mud are not drawn.
    fn grass_model(&self, key: &str) -> Option<String> {
        let files = self.files.as_deref()?;
        // Three Kingdoms' lists key a model by its path (`terrain/vegetation/battle/grass/tem_grass0_9.rigid_model_v2`).
        let own = key.replace('\\', "/").to_lowercase();
        if own.ends_with(".rigid_model_v2") {
            return files.exists(&own).then_some(own);
        }

        let climate = self.climates().find(&self.look.climate).map_or_else(|| "default".to_owned(), |c| c.name.to_lowercase());
        let path = format!("terrain/vegetation/battle/grass/{climate}/{key}.rigid_model_v2");
        files.exists(&path).then_some(path)
    }

    /// The larger of a grass model's x and z extents (LOD 0), in metres.
    fn grass_model_size(&self, path: &str) -> Option<f32> {
        let bytes = self.files.as_deref()?.read(path).ok()?;
        let model = wce_formats::rigid_model::decode(&bytes).ok()?;
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for block in model.lods().first()?.mesh_blocks() {
            for v in block.mesh().vertices() {
                let p = v.position();
                lo = [lo[0].min(p.x), lo[1].min(p.z)];
                hi = [hi[0].max(p.x), hi[1].max(p.z)];
            }
        }

        (lo[0] <= hi[0]).then(|| (hi[0] - lo[0]).max(hi[1] - lo[1]))
    }

    /// The grass generated (waiting for it, a minute at most) and put on the scene: a context's template, read on a worker.
    pub(crate) fn grass_now(&mut self, scene: &mut RenderScene, layer: LayerId) -> usize {
        let t0 = std::time::Instant::now();
        loop {
            self.poll_grass_job();
            let _ = self.grass_list();
            if self.grass.list.is_some() || t0.elapsed().as_secs() > 60 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let first = scene.next_id();
        let added = self.add_grass(scene, layer);
        self.grass.entities = first..first + added as EntityId;
        self.grass.shown = Some(true);
        added
    }

    /// The grass entities follow the display (after a publish, which dropped them, or when grass is shown or hidden).
    pub(crate) fn update_grass(&mut self, scene: &mut RenderScene, layer: LayerId, published: bool) {
        // The season of the trees' and grass' textures follows the ground's.
        if scene.vegetation_season != self.look.season {
            scene.vegetation_season.clone_from(&self.look.season);
        }

        if scene.climate != self.look.climate {
            scene.climate.clone_from(&self.look.climate);
        }

        // The game draws the tile in its units: the scene's times unit_scale.
        scene.game_units = self.unit() as f32;
        scene.terrain_units = 0.0;
        scene.battle_centre = [(self.project.extent_x() / 2.0) as f32, (self.project.extent_z() / 2.0) as f32];

        self.poll_grass_job();
        let want = self.display.show_grass;
        if !published && self.grass.shown.as_ref() == Some(&want) {
            return;
        }

        // Grass being generated: the patches drawn stay until it is done.
        if !published && want && self.grass.list.is_none() {
            wce_foundation::wce_prof!("grass.list");
            let _ = self.grass_list();
            if self.grass.job.is_some() {
                return;
            }
        }

        if !published {
            wce_foundation::wce_prof!("grass.remove");
            scene.remove_range(self.grass.entities.clone());
        }

        let first = scene.next_id();
        let added = if want {
            wce_foundation::wce_prof!("grass.add");
            self.add_grass(scene, layer)
        } else {
            0
        };
        self.grass.entities = first..first + added as EntityId;
        self.grass.shown = Some(want);
    }

    fn add_grass(&mut self, scene: &mut RenderScene, layer: LayerId) -> usize {
        let list = self.grass_list();
        if list.is_empty() || !self.project.has_height() {
            return 0;
        }

        // As the trees: the list's z runs the other way (z = extent - world z); the models in the tile's proportions.
        let unit = self.unit() as f32;
        let extent = self.project.extent_z() as f32;
        let mut added = 0;
        let water = {
            wce_foundation::wce_prof!("grass.water_mask");
            self.water_mask()
        };
        let mut wet = 0usize;
        for (key, patches) in list.iter() {
            // The game skips a key whose model it can't find too (settlement_2 has none in any climate).
            let Some(model) = self.grass_model(key) else {
                log::info(format!("grass {key}: no model, not drawn"));
                continue;
            };

            let half = self.grass_model_size(&model).unwrap_or(0.0).max(MIN_SPAN) * 0.5;
            let p = &self.project;
            let height = |x: f32, z: f32| p.height_at(f64::from(x), f64::from(z)) as f32;
            let min_ny = ANGLE_CULL.cos();

            // Each patch's ground on the pool (its heights and slope, the road and water under it: a whole tile's took 200 ms of a frame
            // after every stroke); in order after, as the yaws follow one another over the patches kept.
            use rayon::prelude::*;
            let ground_scope =
                wce_foundation::profile::Scope::new(GRASS_GROUND.get_or_init(|| wce_foundation::profile::slot("grass.ground")));
            let ground = patches
                .par_iter()
                .map(|&(x, lz)| {
                    // The slope over the patch (height drop per metre along x and z).
                    let z = extent - lz;

                    // Not through a road: a tile's packed list was made before it, and the blend map alone need not rule a texture out.
                    if super::roads::road_at_in(p, f64::from(x), f64::from(z)) {
                        return PatchGround::Off;
                    }

                    if water.under(x, z) {
                        return PatchGround::Wet;
                    }

                    let sx = (height(x - half, z) - height(x + half, z)) / (2.0 * half);
                    let sz = (height(x, z - half) - height(x, z + half)) / (2.0 * half);
                    if 1.0 / (sx * sx + 1.0 + sz * sz).sqrt() <= min_ny {
                        return PatchGround::Off;
                    }

                    PatchGround::On(x, z, sx, sz, height(x, z))
                })
                .collect::<Vec<_>>();
            drop(ground_scope);
            // The yaws in order over the patches kept (each the next of the sequence), the matrices on the pool.
            let stable = self.stable_vegetation();
            let mut rand = SEED;
            let mut kept = Vec::with_capacity(ground.len());
            for g in ground {
                match g {
                    PatchGround::On(x, z, sx, sz, h) => {
                        rand = rand.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
                        // Stable: by its place, as one patch more turns all after it.
                        let yaw = if stable { vegetation::generate::stable_yaw(x, z) } else { (rand >> 16) as f32 * YAW_STEP };
                        kept.push((x, z, sx, sz, h, yaw));
                    }
                    PatchGround::Wet => wet += 1,
                    PatchGround::Off => {}
                }
            }

            let lf = self.lifting_lf();
            let instances = kept
                .par_iter()
                .map(|&(x, z, sx, sz, h, yaw)| {
                    let lift = lf.map_or(0.0, |lf| lf.height_at(x, z));
                    let w = translation(Float3::new(x, h / unit + lift, z))
                        * tilt(sx / unit, sz / unit)
                        * rotation_y(-yaw)
                        * scaling(1.0 / unit);
                    let r = |i: usize| [w.m[i][0], w.m[i][1], w.m[i][2], w.m[i][3]];
                    let (a, b, c) = (r(0), r(1), r(2));
                    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3]]
                })
                .collect::<Vec<_>>();

            let e = scene.add(
                layer,
                wce_foundation::math::Float4x4::IDENTITY,
                Payload::Grass(Grass { model, instances: Arc::new(instances) }),
                self.source(TERRAIN),
            );
            if let Some(en) = scene.find_mut(e) {
                en.locked = true;
            }

            added += 1;
        }

        if wet > 0 {
            log::info(format!("grass: {wet} patches under water left out"));
        }

        added
    }
}

static GRASS_GROUND: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();

/// A grass patch's ground ([`Tile::add_grass`]): kept (x, z, its slope along x and z, its height), under water, or left out.
enum PatchGround {
    On(f32, f32, f32, f32, f32),
    Wet,
    Off,
}

/// An older grass list's patches per key (their x and z).
fn old_grass(list: &OldList) -> Vec<(String, Vec<(f32, f32)>)> {
    list.types
        .iter()
        .enumerate()
        .map(|(t, (name, first))| {
            let end = list.types.get(t + 1).map_or(list.len(), |(_, next)| *next as usize).min(list.len());
            let key = String::from_utf8_lossy(name).replace('\\', "/").to_lowercase();
            (key, (*first as usize..end).map(|i| list.position(i)).map(|[x, _, z]| (x, z)).collect())
        })
        .collect()
}
