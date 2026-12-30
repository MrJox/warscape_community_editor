//! Walls of kit pieces in the document (docs/plans/kit_walls.md): a `WceWallSpline` with *Procedural* off is laid with its culture's own
//! fort pieces (`wce_walls::kit`) along the same centre line a procedural wall follows (its points, handles and sharp marks), and drawn as
//! those pieces, whole, through the procedural walls' preview (`walls.rs`: the technology overlay and Check platforms read them the same
//! way). Phase 2: on flat ground (the level under the line's first point), free ends capped. Phase 3: an end on a fort building's end (as
//! a procedural wall's attaches, `scene::ATTACH`) meets that building's joint, by the kit's pieces or by a procedural stretch made as the
//! procedural walls' pieces are (`spawn_wall_job`).
//!
//! Scene units throughout, as `walls.rs`.
//!
//! In a combined project (docs/plans/tile_variations.md) a kit wall has a height layer in each variation it is in, laid on that
//! variation's ground and belonging to it alone (`wall:<key>@<variation>#<signature>`), as the procedural roads have theirs.

use std::collections::HashMap;
use std::sync::Arc;

use wce_foundation::log;
use wce_foundation::math::Double3;
use wce_scene::render_scene::RenderScene;
use wce_tile::new_instances::WALL_ID;
use wce_tile::terrain_layers::{Stack, TerrainLayers};
use wce_walls::kit::{Catalogue, EndJoint, KitLayout, LayOptions, catalogue, culture_keys, lay_on};
use wce_walls::pieces::Piece;
use wce_walls::solver::Plan;

use super::Tile;

impl Tile {
    /// A culture's pieces (`wce_walls::kit::catalogue`), read once; `None` without the game's files or when they have none of its pieces.
    pub(crate) fn kit_catalogue(&mut self, base: &str) -> Option<Arc<Catalogue>> {
        if let Some(c) = self.wall_preview.kits.get(base) {
            return c.clone();
        }

        let files = self.files.clone()?;
        let all = match &self.wall_preview.building_keys {
            Some(k) => k.clone(),
            None => {
                let k = files
                    .list("rigidmodels/buildings/", "_tech.cs2.parsed")
                    .into_iter()
                    .filter_map(|p| p.rsplit('/').next()?.strip_suffix("_tech.cs2.parsed").map(str::to_owned))
                    .collect::<Vec<_>>();
                let k = Arc::new(k);
                self.wall_preview.building_keys = Some(k.clone());
                k
            }
        };

        let keys = culture_keys(base, all.iter().map(String::as_str));
        let read = |k: &str| files.read(&format!("{}{k}_tech.cs2.parsed", wce_walls::building::folder(k))).ok();
        let mut c = catalogue(base, &keys, &read);

        // An 8 m piece's bank as its mesh shows it: the ground meets the mesh's back edge, not its walking surface's.
        for p in c.pieces.iter_mut().filter(|p| !p.bank.is_empty()) {
            let mesh = format!("{}{}_piece01_destruct01.rigid_model_v2", wce_walls::building::folder(&p.key), p.key);
            if let Ok(bytes) = files.read(&mesh) {
                wce_walls::kit::bank_from_mesh(p, &bytes);
            }
        }

        let c = if c.pieces.is_empty() {
            log::warn(format!("kit wall: the game's files have no pieces of {base}"));
            None
        } else {
            Some(Arc::new(c))
        };

        self.wall_preview.kits.insert(base.to_owned(), c.clone());
        c
    }

    /// The joint of the fort building an end of a wall at `p` (x, z) is attached to (`wall_anchors`, within `scene::ATTACH`): of its ends
    /// (through its instance's transform) the nearest to the anchor.
    fn kit_end_joint(&self, anchors: &[wce_walls::scene::Anchor], p: [f64; 2]) -> Option<(EndJoint, String)> {
        let d = |a: &wce_walls::scene::Anchor| (a.at[0] - p[0]).hypot(a.at[2] - p[1]);
        let a = anchors.iter().filter(|a| d(a) <= wce_walls::scene::ATTACH).min_by(|a, b| d(a).total_cmp(&d(b)))?;
        let w = wce_tile::world_transform::world_transform(self.tscene(), a.elem);
        let flat = |v: [f32; 2]| {
            let r = w.rotation * Double3::new(f64::from(v[0]), 0.0, f64::from(v[1]));
            let l = r.x.hypot(r.z);
            if l > 1e-9 { [r.x / l, r.z / l] } else { [0.0, 0.0] }
        };

        // Its joints as the kit's pieces' are read (`kit::joints`: its end caps, else its walk's ends: the 8 m cultures' gates have no caps),
        // else `piece_ends` (its frame's ends).
        // Its platforms' edges on the joint (`kit::joint_edges`): which pieces join it.
        let logic =
            self.files.as_deref().and_then(|f| f.read(&format!("{}{}_tech.cs2.parsed", wce_walls::building::folder(&a.key), a.key)).ok());
        let ends = logic.as_deref().map(wce_walls::kit::joints).filter(|e| !e.is_empty()).unwrap_or_else(|| self.piece_ends(&a.key));
        let world = |e: &wce_walls::logic::PieceEnd| {
            w.position + w.rotation * Double3::new(f64::from(e.at[0]), f64::from(e.at[1]), f64::from(e.at[2]))
        };
        let e = ends.into_iter().min_by(|x, y| {
            let d = |e: &wce_walls::logic::PieceEnd| {
                let p = world(e);
                (p.x - a.at[0]).hypot(p.z - a.at[2])
            };
            d(x).total_cmp(&d(y))
        })?;
        let at = world(&e);
        let edges = logic.as_deref().map(|b| wce_walls::kit::joint_edges(b, &[e]).remove(0)).unwrap_or_default();
        // A stretch meets it on the building's frame line, where a procedural wall would (the anchor), not on its joint.
        let frame = [a.at[0], a.at[2]];
        let joint = EndJoint { at: [at.x, at.z], out: flat(e.out), side: flat(e.side), frame, walk: at.y, level: w.position.y, edges };
        Some((joint, a.key.clone()))
    }

    /// A wall of kit pieces laid (`wce_walls::kit::lay_on`): its centre line (the procedural walls' `solver::centre_line_marked`, reversed
    /// when flipped, so that its outer face is on the same side), its culture (`wall_base`), the defence and access spacings, the joints of
    /// the buildings its ends are attached to; over the ground without its own height layer (`ground_below`), from the level under its first
    /// point, stepping where it rises or drops; free ends capped. `None` for an element that is not a
    /// kit wall, a wall of fewer than 2 points, or a culture without pieces.
    pub fn kit_layout(&mut self, elem: usize) -> Option<KitLayout> {
        let sc = self.tscene();
        if !self.is_wall(elem) || wce_walls::scene::is_procedural(sc, elem) {
            return None;
        }

        let profile = wce_walls::scene::wall_profile(sc, elem)?;
        let (points, sharp) = wce_walls::scene::wall_points(sc, elem);
        if points.len() < 2 {
            return None;
        }

        let handles = wce_walls::scene::wall_handles(sc, elem);
        let flip = sc.get(elem, "wall_flip").is_some_and(|v| wce_tile::properties::parse_bool(&v));
        let every = |attr: &str, default: f64| sc.get(elem, attr).and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(default).max(0.0);
        let (defence_every, access_every) = (every("wall_defence_every", 0.0), every("wall_access_every", wce_walls::pieces::DOOR_EVERY));
        let anchors = self.wall_anchors();
        let mut ends = [self.kit_end_joint(&anchors, points[0]), self.kit_end_joint(&anchors, points[points.len() - 1])];
        let (line, _) = wce_walls::solver::centre_line_marked(&points, &sharp, &handles, profile.fold_radius());
        let mut line = line.into_iter().map(|(p, _)| p).collect::<Vec<_>>();
        if flip {
            line.reverse();
            ends.swap(0, 1);
        }

        // On its building's joint, wherever its point was left within reach.
        let last = line.len() - 1;
        for (k, i) in [(0, 0), (1, last)] {
            if let Some((j, _)) = &ends[k] {
                line[i] = j.at;
            }
        }

        // Over the ground without its own height layer (rule 1): the level under its first point, steps where it rises or drops.
        let cat = self.kit_catalogue(profile.key)?;
        let key = self.wall_layer_key(elem);
        let ground = self.ground_below(key.as_deref());
        let level = ground(line[0][0], line[0][1]);
        let options = LayOptions {
            level,
            defence_every,
            access_every,
            caps: [true, true],
            ends: [ends[0].as_ref().map(|e| e.0.clone()), ends[1].as_ref().map(|e| e.0.clone())],
        };
        let mut laid = lay_on(&line, &cat, options, Some(&ground));
        for (k, e) in ends.iter().enumerate() {
            if let Some((_, key)) = e {
                for n in laid.notes.iter_mut().filter(|n| n.starts_with(if k == 0 { "the first end" } else { "the last end" })) {
                    *n = format!("{n} ({key})");
                }
            }
        }

        Some(laid)
    }

    /// A kit wall's procedural stretches laid out (`solver::solve` on each `Stretch::input`, the wall's base and tolerance).
    pub(super) fn kit_stretch_plans(&self, elem: usize, layout: &KitLayout) -> Vec<Plan> {
        let sc = self.tscene();
        let Some(profile) = wce_walls::scene::wall_profile(sc, elem) else { return vec![] };
        let tolerance = sc.get(elem, "wall_tolerance").and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.5).max(0.0);
        let key = self.wall_layer_key(elem);
        let ground = self.ground_below(key.as_deref());
        layout.stretches.iter().map(|st| wce_walls::solver::solve(&st.input(tolerance), profile, &ground)).collect()
    }

    /// A kit wall's pieces on the scene in place of its old ones: the game's own pieces, whole, where its layout puts them. A hidden wall
    /// (or one that can't be laid) has none.
    pub(super) fn make_kit_wall_pieces(&mut self, scene: &mut RenderScene, elem: usize) {
        let before = self.wall_preview.shown_as.remove(&elem);
        let ids = self.wall_preview.entities.remove(&elem).unwrap_or_default();
        let Some(layout) = self.kit_layout(elem).filter(|_| self.shown(elem)) else {
            self.forget_generated(scene, elem);
            for id in ids {
                scene.remove(id);
            }

            self.sweep_wall_ground();
            self.polygons_touched.insert(elem);
            self.drop_unused_wall_pieces();
            return;
        };

        for n in &layout.notes {
            log::warn(format!("kit wall {}: {n}", self.tscene().name(elem)));
        }

        // Its height layer: the ground to its pieces' levels (made again only when it or the ground below it changed); the walls near what
        // it changed are laid again (`layers_written`), not every wall of the tile.
        // Its ground layer is the tile's variation's (the first shown): another variation's wall shows, laid, without making one.
        if self.of_tile_variation(elem) {
            self.kit_wall_ground(elem, &layout);
        }

        let placed = layout
            .placed
            .iter()
            .map(|p| (p.key.clone(), Piece { s: (0.0, 0.0), origin: p.origin, yaw: p.yaw, scale: 1.0, base: None, rigid: true }))
            .collect::<Vec<_>>();
        let plans = self.kit_stretch_plans(elem, &layout);
        let profile = wce_walls::scene::wall_profile(self.tscene(), elem);

        // Kept by what was laid (a kit wall's own signature, never a procedural one's): its pieces, and its stretches as a procedural
        // wall's are (their layout and the ground under them).
        let signature = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            "kit wall".hash(&mut h);
            for (key, p) in &placed {
                key.hash(&mut h);
                p.origin.map(f64::to_bits).hash(&mut h);
                p.yaw.to_bits().hash(&mut h);
            }

            if let Some(profile) = profile {
                for plan in &plans {
                    let l = wce_walls::scene::WallLayout { plan: plan.clone(), profile, ends: [None, None] };
                    self.wall_signature(&l, &[]).hash(&mut h);
                }
            }

            h.finish()
        };
        // A draft's while dragged, if it changed and has stretches to make (its game pieces alone are shown at once, as they are).
        let signature = self.levels_mark(elem, signature);
        let signature = if plans.is_empty() { signature } else { self.draft_mark(signature, before) };

        // Its lines (`wall_overlay`) drawn through the pieces as laid now.
        self.wall_preview.kit_layouts.insert(elem, layout);
        self.polygons_touched.insert(elem);

        // As it was: its pieces stay where they are.
        if Some(signature) == before && !ids.is_empty() {
            self.wall_preview.entities.insert(elem, ids);
            self.wall_preview.shown_as.insert(elem, signature);
            self.sync_generated(scene, elem);
            return;
        }

        // Made before, or without stretches: on the scene at once.
        let shown = self.show_made_wall_pieces(scene, elem, signature, &ids);
        if shown || plans.is_empty() {
            if !shown {
                for id in ids {
                    scene.remove(id);
                }

                let mut own = HashMap::new();
                for (key, _) in &placed {
                    if !own.contains_key(key)
                        && let Some(b) = self.wall_base(key)
                    {
                        own.insert(key.clone(), b);
                    }
                }

                self.show_wall_pieces(scene, elem, signature, vec![], &placed, &own, false);
            }

            if Some(signature) != before {
                self.tech_wall_changed(elem);
            }

            return;
        }

        // The stretches' pieces off the editor's thread (the old pieces stay until they are made).
        self.wall_preview.entities.insert(elem, ids);
        if let Some(b) = before {
            self.wall_preview.shown_as.insert(elem, b);
        }

        let Some(profile) = profile else { return };
        self.spawn_wall_job(elem, signature, profile, plans.into_iter().map(|p| (p, vec![])).collect(), placed);
    }

    /// Every kit wall without a layout kept (its preview not made yet: a republish clears them) laid now and kept, for what reads them
    /// from `&self` (Generate SiegeAI, the `siege_check` example).
    pub fn ensure_kit_layouts(&mut self) {
        let sc = self.tscene();
        let walls = wce_walls::scene::all_walls(sc)
            .into_iter()
            .filter(|&e| !wce_walls::scene::is_procedural(sc, e) && !self.wall_preview.kit_layouts.contains_key(&e))
            .collect::<Vec<_>>();
        for e in walls {
            if let Some(l) = self.kit_layout(e) {
                self.wall_preview.kit_layouts.insert(e, l);
            }
        }
    }

    /// A kit wall's last layout (as drawn), for `wall_info`.
    pub fn kit_wall_report(&self, elem: usize) -> Option<&KitLayout> {
        self.wall_preview.kit_layouts.get(&elem)
    }

    /// Per piece of a kit wall's last layout: its key, its levels at its joints, the ground below the wall's layer and as it shows (with
    /// the layer) halfway between its joints (scene y), its joints (x, z metres) and how high over its level the ground meets its earth
    /// bank (`KitPiece::bank_rise`, scene y; 0: no bank), for `wall_levels`.
    pub fn kit_wall_levels(&self, elem: usize) -> Vec<PieceLevels> {
        let Some(l) = self.wall_preview.kit_layouts.get(&elem) else { return vec![] };
        let key = self.wall_layer_key(elem);
        let below = self.ground_below(key.as_deref());
        let u = self.unit();
        let cat = wce_walls::scene::wall_profile(self.tscene(), elem).and_then(|p| self.wall_preview.kits.get(p.key).cloned().flatten());
        l.placed
            .iter()
            .map(|p| {
                let m = [(p.joints[0][0] + p.joints[1][0]) / 2.0, (p.joints[0][1] + p.joints[1][1]) / 2.0];
                let bank = cat.as_ref().and_then(|c| c.pieces.iter().find(|k| k.key == p.key)).map_or(0.0, |k| f64::from(k.bank_rise));
                (
                    p.key.clone(),
                    p.levels,
                    below(m[0], m[1]),
                    self.project.height_at(m[0] / u, m[1] / u),
                    p.joints.map(|j| [j[0] / u, j[1] / u]),
                    bank,
                )
            })
            .collect()
    }

    /// Per piece of a kit wall's last layout with an earth bank: its key, and how far the edge of its bank's mesh
    /// (`wce_walls::kit::bank_boundary`) is over the ground as it shows, the most and the least (scene y: over 0, a gap under the bank's
    /// edge; under 0, buried), and where the most is (x, z metres; and in the piece's frame), for `wall_bank_gaps`.
    pub fn kit_wall_bank_gaps(&self, elem: usize) -> Vec<(String, f64, f64, [f64; 2], [f32; 3])> {
        let Some(l) = self.wall_preview.kit_layouts.get(&elem) else { return vec![] };
        let Some(cat) =
            wce_walls::scene::wall_profile(self.tscene(), elem).and_then(|p| self.wall_preview.kits.get(p.key).cloned().flatten())
        else {
            return vec![];
        };
        let Some(files) = self.files.as_deref() else { return vec![] };
        let u = self.unit();
        let mut out = vec![];
        for pl in &l.placed {
            let Some(piece) = cat.pieces.iter().find(|k| k.key == pl.key).filter(|k| !k.bank.is_empty()) else { continue };
            let mesh = format!("{}{}_piece01_destruct01.rigid_model_v2", wce_walls::building::folder(&pl.key), pl.key);
            let Ok(bytes) = files.read(&mesh) else { continue };
            let (sn, cs) = pl.yaw.sin_cos();
            let (mut most, mut least, mut at, mut local) = (f64::MIN, f64::MAX, [0.0; 2], [0.0f32; 3]);
            for v in wce_walls::kit::bank_boundary(piece, &bytes) {
                let (x, z) = (f64::from(v[0]), f64::from(v[2]));
                let w = [pl.origin[0] + x * cs - z * sn, pl.origin[2] + x * sn + z * cs];
                let gap = pl.origin[1] + f64::from(v[1]) - self.project.height_at(w[0] / u, w[1] / u);
                if gap > most {
                    (most, at, local) = (gap, [w[0] / u, w[1] / u], v);
                }

                least = least.min(gap);
            }

            if most > f64::MIN {
                out.push((pl.key.clone(), most, least, at, local));
            }
        }

        out
    }

    /// An id for a new wall (`WALL_ID`): after the highest.
    pub(super) fn next_wall_id(&self) -> u32 {
        let sc = self.tscene();
        wce_walls::scene::all_walls(sc).into_iter().filter_map(|e| sc.get(e, WALL_ID)?.trim().parse::<u32>().ok()).max().unwrap_or(0) + 1
    }

    /// What a kit wall's height layer is known by (`wce_walls::scene::wall_key`).
    pub(super) fn wall_layer_key(&self, elem: usize) -> Option<String> {
        wce_walls::scene::wall_key(self.tscene(), elem)
    }

    /// The kit walls as an export lowers them (`wce_walls::export::KitWall`, phase 5 of docs/plans/kit_walls.md): each laid as the editor
    /// lays it (on the ground below its own height layer), its game pieces and its stretches' plans. A wall that can't be laid is not in it
    /// (the export leaves it out, noted).
    pub fn kit_walls_for_export(&mut self) -> Vec<wce_walls::export::KitWall> {
        let sc = self.tscene();
        let walls = wce_walls::scene::all_walls(sc)
            .into_iter()
            .filter(|&e| !wce_walls::scene::is_procedural(sc, e) && wce_walls::scene::exported(sc, e))
            .collect::<Vec<_>>();
        let mut out = vec![];
        for e in walls {
            let (Some(key), Some(layout)) = (self.wall_layer_key(e), self.kit_layout(e)) else { continue };
            let placed = layout
                .placed
                .iter()
                .map(|p| (p.key.clone(), Piece { s: (0.0, 0.0), origin: p.origin, yaw: p.yaw, scale: 1.0, base: None, rigid: true }))
                .collect();
            let stretches = self.kit_stretch_plans(e, &layout);
            out.push(wce_walls::export::KitWall { key, placed, stretches });
        }

        out
    }

    /// The height stack's layer of a wall's key, if it has one (the viewed variation's, in a combined project).
    pub(super) fn wall_layer_id(&self, key: &str) -> Option<u64> {
        let s = self.project.layers.as_ref()?.height.as_ref()?;
        let own = self.wall_owner_key(key);
        s.layers.iter().find(|l| parse_owner(&l.owner).is_some_and(|(k, _)| k == own)).map(|l| l.id)
    }

    /// What a wall's height layer's owner names it by: its key, and in a combined project the variation viewed (`<key>@<variation>`).
    fn wall_owner_key(&self, key: &str) -> String {
        match self.road_variation() {
            Some(v) => format!("{key}@{v}"),
            None => key.to_owned(),
        }
    }

    /// The kit walls of the variation viewed as an export of it lowers them (`kit_walls_for_export`), their height layers made first on
    /// its ground (`kit_wall_ground`) and those of walls it no longer has taken out: a combined project's export views each variation it
    /// writes in turn (`TileDocument::materialize_variations`), whose layers the preview has not made.
    pub fn kit_walls_laid_for_export(&mut self) -> Vec<wce_walls::export::KitWall> {
        self.sweep_wall_ground();
        let sc = self.tscene();
        let visible = |e: usize| sc.get(e, "flags").is_none_or(|f| f.contains("OIF_VISIBLE"));
        let walls = wce_walls::scene::all_walls(sc)
            .into_iter()
            .filter(|&e| !wce_walls::scene::is_procedural(sc, e) && visible(e))
            .collect::<Vec<_>>();
        for e in walls {
            if let Some(layout) = self.kit_layout(e) {
                self.kit_wall_ground(e, &layout);
            }
        }

        self.kit_walls_for_export()
    }

    /// The ground (scene y at x, z, scene units) as it is below a wall's height layer (`key`; none, or no layer: the ground as it shows):
    /// what a kit wall is laid on, so that its layer never moves it (rule 1 of docs/plans/kit_walls.md).
    pub(super) fn ground_below(&self, key: Option<&str>) -> impl Fn(f64, f64) -> f64 + '_ {
        let u = self.unit();
        let p = &self.project;
        let stack = p.layers.as_ref().and_then(|l| l.height.as_ref());
        let id = key.and_then(|k| self.wall_layer_id(k));
        let dims = p.height.as_ref().map(|h| (h.width(), h.height()));
        move |x: f64, z: f64| match (stack, id, dims) {
            (Some(s), Some(id), Some((w, h))) => {
                let (fx, fz) = (p.pixel_x(x / u).clamp(0.0, f64::from(w - 1)), p.pixel_z(z / u).clamp(0.0, f64::from(h - 1)));
                let (x0, y0) = (fx.floor() as u32, fz.floor() as u32);
                let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                let at = |x: u32, y: u32| {
                    let mut px = [0.0f32];
                    s.below(id, x, y, &mut px);
                    f64::from(px[0])
                };
                let (tx, tz) = (fx - f64::from(x0), fz - f64::from(y0));
                let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
                let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
                top + (bottom - top) * tz
            }
            _ => p.height_at(x / u, z / u),
        }
    }

    /// A kit wall's height layer (phase 4 of docs/plans/kit_walls.md), made again when what it is made from changed (its pieces and their
    /// levels, the ground below it: in its owner, `wall:<key>#<signature>`): under each piece's area (`KitPiece::area`) the ground at its level
    /// (a step's going from the one to the other between its joints), feathered into the ground over [`FEATHER_M`] outside. It goes over the
    /// roads' layers, the walls' in the document's order. Returns whether it changed.
    pub(super) fn kit_wall_ground(&mut self, elem: usize, layout: &KitLayout) -> bool {
        let Some(key) = self.wall_layer_key(elem) else { return false };
        let Some(profile) = wce_walls::scene::wall_profile(self.tscene(), elem) else { return false };
        let Some(cat) = self.kit_catalogue(profile.key) else { return false };
        let u = self.unit();

        // The pads: each piece's footprint in the world, its joints and the levels at them.
        let mut pads: Vec<Pad> = vec![];
        for pl in &layout.placed {
            let Some(piece) = cat.pieces.iter().find(|k| k.key == pl.key) else { continue };
            let (sn, cs) = pl.yaw.sin_cos();
            let world = |ring: &[[f32; 2]]| {
                ring.iter()
                    .map(|q| {
                        let (x, z) = (f64::from(q[0]), f64::from(q[1]));
                        [pl.origin[0] + x * cs - z * sn, pl.origin[2] + x * sn + z * cs]
                    })
                    .collect::<Vec<_>>()
            };
            pads.extend(Pad::of(piece, &world, pl.joints, pl.levels));
        }

        // The procedural stretches' pieces too (their base's or step's area and bank bent along the stretch as their meshes are,
        // `wce_walls::pieces::PieceWarp`: x along the line from the base's start, z across it): the ground under them at their level.
        for plan in self.kit_stretch_plans(elem, layout) {
            let end = plan.samples.last().map_or(0.0, |sm| sm.s);
            for pc in wce_walls::pieces::pieces(&plan, profile).iter().filter(|pc| !pc.rigid) {
                let Some(piece) = cat.pieces.iter().find(|k| k.key == pc.base.unwrap_or(profile.key)) else { continue };
                let at = |s: f64, z: f64| {
                    // Past the stretch's ends (an overhang of the base), on along its way there.
                    let sm = wce_walls::pieces::sample_at(&plan, s.clamp(0.0, end));
                    let along = s - s.clamp(0.0, end);
                    let (c, d) = (sm.centre, sm.dir);
                    [c[0] + d[0] * along - d[1] * z, c[1] + d[1] * along + d[0] * z]
                };
                let world = |ring: &[[f32; 2]]| {
                    ring.iter().map(|q| at(pc.s.0 + (f64::from(q[0]) - profile.x.0) * pc.scale, f64::from(q[1]))).collect::<Vec<_>>()
                };
                let levels = [wce_walls::solver::wall_level(&plan, pc.s.0), wce_walls::solver::wall_level(&plan, pc.s.1)];
                pads.extend(Pad::of(piece, &world, [at(pc.s.0, 0.0), at(pc.s.1, 0.0)], levels));
            }
        }

        let Some(hf) = self.project.height.as_ref() else { return false };
        let (w, h) = (hf.width(), hf.height());
        let p = &self.project;
        let feather = FEATHER_M * u;
        let lo = pads.iter().flat_map(|r| r.area.iter()).fold([f64::MAX; 2], |a, q| [a[0].min(q[0]), a[1].min(q[1])]);
        let hi = pads.iter().flat_map(|r| r.area.iter()).fold([f64::MIN; 2], |a, q| [a[0].max(q[0]), a[1].max(q[1])]);
        let px = |x: f64, z: f64| (p.pixel_x(x / u), p.pixel_z(z / u));
        let rect = if pads.is_empty() {
            [0, 0, 0, 0]
        } else {
            let (a, b) = (px(lo[0] - feather, lo[1] - feather), px(hi[0] + feather, hi[1] + feather));
            let c = |v: f64, n: u32| (v.max(0.0) as u32).min(n);
            [c(a.0.floor(), w), c(a.1.floor(), h), c(b.0.ceil() + 1.0, w), c(b.1.ceil() + 1.0, h)]
        };

        // Each pixel's level and weight: the pad it is in, else the nearest within the feather; of pads alike (overlapping areas), the one
        // whose joints it is nearest the line between. Under an earth bank and behind it the level is the bank's back edge's: the ground
        // meets the bank there (the 8 m sets', `Pad::rise_at`).
        let world_of = |x: u32, y: u32| [(f64::from(x) * p.mpp_x() - p.border_m()) * u, (f64::from(y) * p.mpp_z() - p.border_m()) * u];
        let slack = p.mpp_x().max(p.mpp_z()) * u;
        let mut wants = vec![];
        for y in rect[1]..rect[3] {
            for x in rect[0]..rect[2] {
                let q = world_of(x, y);
                // Per pad near it: its weight, how far from its joints' line, its level there and its bank's height there.
                let near = pads
                    .iter()
                    .filter_map(|pad| {
                        let (joints, levels) = (&pad.joints, &pad.levels);
                        let d = pad.distance(q);
                        (d < feather).then(|| {
                            let rise = pad.rise_at(q, d, slack);
                            let (a, b) = (joints[0], joints[1]);
                            let ab = [b[0] - a[0], b[1] - a[1]];
                            let len2 = ab[0] * ab[0] + ab[1] * ab[1];
                            let t =
                                if len2 > 1e-9 { (((q[0] - a[0]) * ab[0] + (q[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
                            let s = 1.0 - d / feather;
                            let off = (q[0] - a[0] - ab[0] * t).hypot(q[1] - a[1] - ab[1] * t);
                            (s * s * (3.0 - 2.0 * s), -off, levels[0] + (levels[1] - levels[0]) * t, rise, d)
                        })
                    })
                    .collect::<Vec<_>>();
                let best = near.iter().max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
                if let Some(&(weight, _, level, _, d)) = best {
                    // The bank's height from any pad about as near (where two pieces meet, the one whose level it takes may have its bank
                    // start a little further on than its neighbour's ends, or end lower than its neighbour's starts: a hole between them).
                    let rise = near.iter().filter(|n| n.4 <= d + BANK_GAP).map(|n| n.3).fold(0.0, f64::max);
                    wants.push((x, y, weight, level + rise));
                }
            }
        }

        // What it is made from: the pads and the ground below (to the millimetre).
        let stack = p.layers.as_ref().and_then(|l| l.height.as_ref());
        let old = self.wall_layer_id(&key);
        let below = |x: u32, y: u32| {
            let mut v = [0.0f32];
            match stack {
                Some(s) => s.below(old.unwrap_or(u64::MAX), x, y, &mut v),
                None => v[0] = hf.metres(x, y) as f32,
            }
            f64::from(v[0])
        };
        let wants = smoothed(&wants, rect, (SMOOTH_M / p.mpp_x().max(1e-6)).ceil() as i64);
        let writes = wants.iter().map(|&(x, y, weight, level)| (x, y, ((level - below(x, y)) * weight) as f32)).collect::<Vec<_>>();

        // How far the ground under the pieces is moved (metres): cut where it was higher, filled where lower.
        let (cut, fill) = wants.iter().zip(&writes).filter(|(w, _)| w.2 >= 1.0).fold((0.0f64, 0.0f64), |(c, f), (_, wr)| {
            let d = f64::from(wr.2) / u;
            (c.max(-d), f.max(d))
        });
        let signature = {
            use std::hash::{Hash, Hasher};
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            rect.hash(&mut hs);
            for (x, y, v) in &writes {
                (x, y, (f64::from(*v) * 1000.0).round() as i64).hash(&mut hs);
            }

            hs.finish()
        };
        let own_key = self.wall_owner_key(&key);
        let owner = format!("{OWNER}{own_key}#{signature:x}");
        let current = stack.and_then(|s| old.and_then(|id| s.layers.iter().find(|l| l.id == id)).map(|l| l.owner.clone()));
        if writes.is_empty() && old.is_none() || current.as_deref() == Some(owner.as_str()) {
            return false;
        }

        // Where it goes: its own place, else before the first layer of a wall after it in the document (all over the roads').
        let order = self.wall_order().into_iter().map(|k| self.wall_owner_key(&k)).collect::<Vec<_>>();
        let variation = self.road_variation();
        let name = match &variation {
            Some(v) => format!("Kit wall {} ({v})", self.tscene().name(elem)),
            None => format!("Kit wall {}", self.tscene().name(elem)),
        };
        let p = &mut self.project;
        let Some(hf) = p.height.as_mut() else { return false };
        let layers = p.layers.get_or_insert_with(TerrainLayers::default);
        let new_id = layers.new_id();
        layers.dirty = true;
        let height = layers.height.get_or_insert_with(|| Stack::new(hf));
        let mut changed = height.layers.iter().find(|l| Some(l.id) == old).and_then(|l| l.extent());
        if writes.is_empty() {
            height.layers.retain(|l| Some(l.id) != old);
        } else {
            let id = match old {
                Some(id) => {
                    height.clear_layer(id);
                    id
                }
                None => {
                    height.add(new_id, &name, "pending");
                    let layer = height.layers.pop().expect("the layer just added");
                    let rank = |o: &str| parse_owner(o).and_then(|(k, _)| order.iter().position(|q| q == k));
                    let mine = order.iter().position(|q| *q == own_key);
                    let at = height
                        .layers
                        .iter()
                        .position(|l| rank(&l.owner).zip(mine).is_some_and(|(r, m)| r > m))
                        .unwrap_or(height.layers.len());
                    height.layers.insert(at, layer);
                    new_id
                }
            };

            for (x, y, v) in &writes {
                height.put(id, *x, *y, &[*v]);
            }

            if let Some(l) = height.layers.iter_mut().find(|l| l.id == id) {
                l.owner = owner;
                l.name = name;
                l.variations = variation.into_iter().collect();
            }

            let r = [rect[0], rect[1], rect[2], rect[3]];
            changed = Some(changed.map_or(r, |c| [c[0].min(r[0]), c[1].min(r[1]), c[2].max(r[2]), c[3].max(r[3])]));
        }

        // Only where the heights moved is the ground changed (the layer's blocks reach far past what one dragged point moves).
        let moved = changed.and_then(|r| height.apply_changed(hf, r));
        height.remember();
        p.height_dirty = true;
        match (changed, moved) {
            (Some(_), Some(r)) => self.layers_written((r[0], r[1], r[2], r[3])),
            (Some(_), None) => {}
            (None, _) => self.layers_shown = true,
        }
        if cut.max(fill) > MOVED_WARN_M {
            let u = self.unit();
            log::warn(format!(
                "kit wall {}: the ground under its pieces is cut by up to {:.1} m and filled by up to {:.1} m (its steps can't follow it closer)",
                self.tscene().name(elem),
                cut * u,
                fill * u
            ));
        }

        true
    }

    /// The kit walls' height layers, in the stack's order: each one's name and owner (`wall_layers`).
    pub fn kit_wall_layers(&self) -> Vec<(String, String)> {
        let Some(s) = self.project.layers.as_ref().and_then(|l| l.height.as_ref()) else { return vec![] };
        s.layers.iter().filter(|l| l.owner.starts_with(OWNER)).map(|l| (l.name.clone(), l.owner.clone())).collect()
    }

    /// The keys of the kit walls' layers, in the document's order.
    fn wall_order(&self) -> Vec<String> {
        wce_walls::scene::all_walls(self.tscene()).into_iter().filter_map(|e| self.wall_layer_key(e)).collect()
    }

    /// The walls' height layers that no shown kit wall owns (a wall gone, hidden, made procedural) taken out: of the variation viewed in a
    /// combined project (another's stay; one made for no variation, before it was one, goes).
    pub(super) fn sweep_wall_ground(&mut self) {
        let sc = self.tscene();
        let live = wce_walls::scene::all_walls(sc)
            .into_iter()
            .filter(|&e| !wce_walls::scene::is_procedural(sc, e) && self.shown(e) && self.of_tile_variation(e))
            .filter_map(|e| self.wall_layer_key(e))
            .map(|k| self.wall_owner_key(&k))
            .collect::<Vec<_>>();
        let variation = self.road_variation();
        let others = |k: &str| match (k.split_once('@'), &variation) {
            (Some((_, v)), Some(cur)) => v != cur,
            _ => false,
        };
        let p = &mut self.project;
        let (Some(hf), Some(layers)) = (p.height.as_mut(), p.layers.as_mut()) else { return };
        let Some(height) = layers.height.as_mut() else { return };
        let gone = height
            .layers
            .iter()
            .filter(|l| parse_owner(&l.owner).is_some_and(|(k, _)| !others(k) && !live.iter().any(|q| q == k)))
            .map(|l| (l.id, l.extent()))
            .collect::<Vec<_>>();
        if gone.is_empty() {
            return;
        }

        height.layers.retain(|l| !gone.iter().any(|g| g.0 == l.id));
        for r in gone.iter().filter_map(|g| g.1) {
            height.apply(hf, r);
        }

        height.remember();
        layers.dirty = true;
        p.height_dirty = true;
        self.layers_shown = true;
        self.walls_changed();
    }
}

/// A kit wall's piece as `wall_levels` reports it: its key, its levels, the ground below the wall's layer and as it shows, its joints, its bank.
pub type PieceLevels = (String, [f64; 2], f64, f64, [[f64; 2]; 2], f64);

/// A piece's ground in a wall's height layer (x, z, the world): its area, its joints and its levels at them, and its earth bank
/// (`wce_walls::kit::KitPiece::bank`; none: no bank): its rings, how high over its level the ground meets it (the lowest, and along
/// the piece, `bank_axis`: `wce_walls::kit::bank_axis` from its own first joint, whichever way the layout runs it).
struct Pad {
    area: Vec<[f64; 2]>,

    /// A curve's area as its parts (`KitPiece::area_parts`): its hull takes in its chord; empty: `area`.
    parts: Vec<Vec<[f64; 2]>>,
    joints: [[f64; 2]; 2],
    levels: [f64; 2],
    bank: Vec<Vec<[f64; 2]>>,
    bank_rise: f32,
    bank_profile: Vec<[f32; 2]>,
    bank_axis: [[f64; 2]; 2],
}

impl Pad {
    /// A piece's pad, its rings put in the world by `world` (from the piece's frame); `None` for a piece with no area.
    fn of(
        piece: &wce_walls::kit::KitPiece,
        world: &dyn Fn(&[[f32; 2]]) -> Vec<[f64; 2]>,
        joints: [[f64; 2]; 2],
        levels: [f64; 2],
    ) -> Option<Self> {
        if piece.area.len() < 3 {
            return None;
        }

        let axis = world(&wce_walls::kit::bank_axis(piece));
        Some(Self {
            area: world(&piece.area),
            parts: piece.area_parts.iter().map(|r| world(r)).collect(),
            joints,
            levels,
            bank: piece.bank.iter().map(|r| world(r)).collect(),
            // A metre over the bank's edge: its back is a platform, no precise fit needed (user 2026-12-06).
            bank_rise: piece.bank_rise + if piece.bank.is_empty() { 0.0 } else { BANK_LIFT },
            bank_profile: piece.bank_profile.iter().map(|q| [q[0], q[1] + BANK_LIFT]).collect(),
            bank_axis: [axis.first().copied().unwrap_or_default(), axis.last().copied().unwrap_or_default()],
        })
    }

    /// How far `q` is from the ground the piece stands over (0 on it): its area, or a curve's parts.
    fn distance(&self, q: [f64; 2]) -> f64 {
        if self.parts.is_empty() {
            return if inside(q, &self.area) { 0.0 } else { ring_distance(q, &self.area) };
        }

        if self.parts.iter().any(|r| inside(q, r)) { 0.0 } else { self.parts.iter().map(|r| ring_distance(q, r)).fold(f64::MAX, f64::min) }
    }

    /// How high over its level the ground is wanted at `q`, `d` from its area (0 inside): the bank's back edge's height there under
    /// the bank and where the bank is the nearest of the area (behind it, the feather starts there), else 0. `slack`: how much nearer
    /// the area's edge may be than the bank's and still count as the bank's (a pixel).
    fn rise_at(&self, q: [f64; 2], d: f64, slack: f64) -> f64 {
        if self.bank.is_empty() {
            return 0.0;
        }

        // Under it: by the bank's outlines within a gap (the seams between pieces, a step's triangles' slivers, the wedges a turn
        // leaves between its neighbours' banks are inside none of them, and would be holes).
        let to_bank = if self.bank.iter().any(|r| inside(q, r)) {
            0.0
        } else {
            self.bank.iter().map(|r| ring_distance(q, r)).fold(f64::MAX, f64::min)
        };
        // Under the piece: the bank's height up to BANK_GAP from it (the walkway's inner posts stand on it), easing to the piece's level
        // by BANK_RAMP (the palisade's inner face): the ground under the walkway smooth. Outside it, behind the bank: its height.
        let share = if d <= 0.0 {
            let x = ((BANK_RAMP - to_bank) / (BANK_RAMP - BANK_GAP - slack)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        } else if to_bank <= d + slack {
            1.0
        } else {
            0.0
        };
        if share <= 0.0 {
            return 0.0;
        }

        let [a, b] = self.bank_axis;
        let ab = [b[0] - a[0], b[1] - a[1]];
        let len2 = ab[0] * ab[0] + ab[1] * ab[1];
        let t = if len2 > 1e-12 { (((q[0] - a[0]) * ab[0] + (q[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
        share * f64::from(wce_walls::kit::bank_rise_at(&self.bank_profile, self.bank_rise, t as f32))
    }
}

/// The owner prefix of the walls' height layers.
pub(super) const OWNER: &str = "wall:";

/// How far the ground under a kit wall's pieces is moved before it says so (metres).
const MOVED_WARN_M: f64 = 5.0;

/// How much higher than an earth bank's edge the ground behind it is (model units, metres): its back is a platform.
const BANK_LIFT: f32 = 1.0;

/// Over how far the levels a wall's height layer wants are averaged (metres): the steps between its pieces' and platforms' pixels smooth.
const SMOOTH_M: f64 = 1.5;

/// The levels wanted (x, y, weight, level; `rect`: their pixels' bounds) averaged over a square of `r` pixels each way among those wanted
/// (a box blur, rows then columns), none lower than it was; the weights kept.
fn smoothed(wants: &[(u32, u32, f64, f64)], rect: [u32; 4], r: i64) -> Vec<(u32, u32, f64, f64)> {
    if r <= 0 || wants.is_empty() {
        return wants.to_vec();
    }

    let (w, h) = ((rect[2] - rect[0]) as usize, (rect[3] - rect[1]) as usize);
    let at = |x: u32, y: u32| (y - rect[1]) as usize * w + (x - rect[0]) as usize;
    let mut level = vec![0.0f64; w * h];
    let mut has = vec![0.0f64; w * h];
    for &(x, y, _, l) in wants {
        level[at(x, y)] = l;
        has[at(x, y)] = 1.0;
    }

    // Sums along rows, then columns, of the levels and of the pixels that have one.
    let pass = |v: &[f64], along_x: bool| -> Vec<f64> {
        let mut out = vec![0.0; v.len()];
        let (n, m) = if along_x { (h, w) } else { (w, h) };
        for i in 0..n {
            let idx = |j: usize| if along_x { i * w + j } else { j * w + i };
            let mut acc = 0.0;
            let lo = |j: i64| j - r;
            for j in 0..(r as usize).min(m) {
                acc += v[idx(j)];
            }
            for j in 0..m {
                let add = j as i64 + r;
                if (add as usize) < m {
                    acc += v[idx(add as usize)];
                }
                let drop = lo(j as i64) - 1;
                if drop >= 0 {
                    acc -= v[idx(drop as usize)];
                }
                out[idx(j)] = acc;
            }
        }
        out
    };
    let (sum, count) = (pass(&pass(&level, true), false), pass(&pass(&has, true), false));
    wants
        .iter()
        .map(|&(x, y, weight, l)| {
            let i = at(x, y);
            // Never under its own level: the dips between pieces and platforms fill, a bank's edge is not pulled under (a free end's).
            (x, y, weight, if count[i] > 0.0 { (sum[i] / count[i]).max(l) } else { l })
        })
        .collect()
}

/// How far a wall's height layer feathers into the ground outside its pieces' footprints (metres).
const FEATHER_M: f64 = 4.0;

/// How far from an earth bank's outlines the ground under a piece is still the bank's, and how much farther than the nearest a
/// piece's area may be from a pixel and still give it its bank's height (scene units, as the pieces': the walk and the palisade's
/// outer face are 1.7 or more from the bank).
const BANK_GAP: f64 = 1.5;

/// How far from an earth bank's outlines the ground under a piece has eased down to the piece's level (scene units: the palisade's inner
/// face is 5.8 from the barbarian bank).
const BANK_RAMP: f64 = 5.0;

/// The wall's key and signature in a layer's owner.
pub(super) fn parse_owner(owner: &str) -> Option<(&str, u64)> {
    let (k, signature) = owner.strip_prefix(OWNER)?.split_once('#')?;
    Some((k, u64::from_str_radix(signature, 16).ok()?))
}

fn inside(p: [f64; 2], ring: &[[f64; 2]]) -> bool {
    let mut c = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            c = !c;
        }
    }

    c
}

fn ring_distance(p: [f64; 2], ring: &[[f64; 2]]) -> f64 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let ab = [b[0] - a[0], b[1] - a[1]];
            let len2 = ab[0] * ab[0] + ab[1] * ab[1];
            let t = if len2 > 1e-12 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
            (p[0] - a[0] - ab[0] * t).hypot(p[1] - a[1] - ab[1] * t)
        })
        .fold(f64::MAX, f64::min)
}

/// What a wall converted to buildings is kept in: a child layer of its own, hidden and not exported (docs/plans/kit_walls.md, follow-up 7).
pub const CONVERTED_LAYER: &str = "(converted)";

impl super::TileDocument {
    /// Whether a kit wall can be converted to buildings now (its last layout: laid, all its pieces the game's), or why not.
    pub fn can_convert_wall(&self, elem: usize) -> Result<usize, String> {
        let t = self.tile();
        if !t.is_wall(elem) || wce_walls::scene::is_procedural(t.tscene(), elem) {
            return Err("Only a wall with Procedural off can be baked: a procedural wall is not made of the game's pieces.".to_owned());
        }

        let Some(l) = t.kit_wall_report(elem) else {
            return Err("The wall cannot be baked while it is hidden or still being laid.".to_owned());
        };
        if !l.stretches.is_empty() {
            return Err("The wall cannot be baked because no game piece fits the connection at its end, so a procedural piece was \
                        used there instead.\n\nTo bake it, disconnect that end from the building or wall it joins; that removes \
                        the procedural piece."
                .to_owned());
        }

        if l.placed.is_empty() {
            return Err("The wall cannot be baked because it has no pieces.".to_owned());
        }

        Ok(l.placed.len())
    }

    /// Converts a kit wall to buildings (docs/plans/kit_walls.md, follow-up 7), one undo entry: a `BUILDING_INSTANCE` per laid piece, in
    /// the layer or group the wall is in, placed as laid; the wall moved into a new child of its layer, `(converted) <name>`, hidden and
    /// not exported; its ground kept as a height layer of the user's, `Kit wall <name> (converted)`. Only a wall whose pieces are all the
    /// game's (no generated stretch). Returns what was done.
    ///
    /// # Errors
    ///
    /// Not a kit wall, not laid, with a generated stretch, or the scene can't be edited.
    pub fn convert_wall_to_buildings(&mut self, elem: usize) -> Result<String, String> {
        use wce_editor_core::command::History;

        self.can_convert_wall(elem)?;
        self.check_structure(&[elem], None)?;

        // Laid again now (what the preview showed, from what the wall is now).
        let layout = self.tile_mut().kit_layout(elem).ok_or("the wall can't be laid")?;
        if !layout.stretches.is_empty() || layout.placed.is_empty() {
            return Err("the wall has generated stretches or no pieces".to_owned());
        }

        let placed = layout
            .placed
            .iter()
            .map(|p| (p.key.clone(), Piece { s: (0.0, 0.0), origin: p.origin, yaw: p.yaw, scale: 1.0, base: None, rigid: true }))
            .collect::<Vec<_>>();
        let t = self.tile();
        let sc = t.tscene();
        let name = sc.name(elem);
        let holder = wce_walls::scene::holder(sc, elem).or(sc.scene_graph()).ok_or("the wall is in no layer")?;
        let layer = {
            let els = sc.doc().elements();
            let mut p = Some(holder);
            while let Some(q) = p.filter(|&q| !matches!(sc.type_of(q), "LayerInstance" | "SCENE_GRAPH")) {
                p = els[q].parent;
            }

            p.ok_or("the wall is in no layer")?
        };
        let ground_key = t.wall_layer_key(elem);

        // Its towers' capture locations, as an export makes them (each tower naming its own).
        let captures = {
            let key = ground_key.clone().unwrap_or_else(|| format!("e{elem}"));
            let read =
                |k: &str| t.files.as_deref().and_then(|f| f.read(&format!("{}{k}_tech.cs2.parsed", wce_walls::building::folder(k))).ok());
            wce_walls::towers::tower_captures(&key, &placed, &read)
        };
        let w = wce_tile::world_transform::world_transform(sc, elem);
        let rome2 = t.is_rome2();

        // The scene: the hidden layer, the wall into it (its place kept), the buildings where it was.
        let before = self.history.size();
        let mark = self.begin()?;
        let made = (|| -> Result<Vec<usize>, String> {
            let sc = self.tscene_mut();
            let kept = sc.add_layer(Some(layer), &format!("{CONVERTED_LAYER} {name}")).map_err(|e| e.to_string())?;
            sc.set_attr(kept, "export_type", wce_walls::scene::EXPORT_OFF);
            sc.set_attr(kept, "flags", " OIF_ACTIVE");
            let moved = sc.move_to_layer(elem, kept).map_err(|e| e.to_string())?;
            wce_tile::world_transform::set_world_position(sc, moved, w.position);
            if sc.euler(moved).is_some() {
                wce_tile::world_transform::set_world_rotation(sc, moved, &w.rotation);
            }

            wce_walls::scene::place_pieces(sc, holder, &name, &placed, &captures, rome2)
        })();
        let made = match made {
            Ok(m) => m,
            Err(e) => {
                // What was spliced so far is recorded and taken back.
                self.push_splice("Bake walls".to_owned(), mark, vec![], vec![]);
                self.history.undo();
                self.history.drop_redo();
                return Err(e);
            }
        };

        self.push_splice("Bake walls".to_owned(), mark, vec![super::item_of(elem)], made.iter().map(|&e| super::item_of(e)).collect());

        // Its ground: no longer the wall's (which would take it out with the wall hidden), the user's.
        let ground = ground_key.as_deref().and_then(|k| self.tile().wall_layer_id(k));
        if let Some(id) = ground {
            let label = format!("Kit wall {name} (converted)");
            self.change_stack("Bake walls", super::layers::LayerType::Height, |p| {
                if let Some(l) = p.layers.as_mut().and_then(|l| l.height.as_mut()).and_then(|s| s.layers.iter_mut().find(|l| l.id == id)) {
                    l.owner.clear();
                    l.name.clone_from(&label);
                }
            });
        }

        let pushed = self.history.size() - before;
        self.history.join_last(pushed, "Bake walls");
        let ground =
            if ground.is_some() { format!(", its ground kept as the height layer \"Kit wall {name} (converted)\"") } else { String::new() };
        let towers =
            if captures.is_empty() { String::new() } else { format!(" ({} tower capture location(s) among them)", captures.len()) };
        Ok(format!(
            "{name}: {} element(s) made{towers}; the wall is in the hidden, not exported layer \"{CONVERTED_LAYER} {name}\"{ground}",
            made.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::Pad;

    /// A 20 x 14 piece along x, outer face at z 0, its bank from z 4 to 14 meeting the ground 3 over its level.
    fn pad() -> Pad {
        Pad {
            area: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 14.0], [0.0, 14.0]],
            parts: vec![],
            joints: [[0.0, 2.0], [20.0, 2.0]],
            levels: [0.0, 0.0],
            bank: vec![vec![[0.0, 4.0], [20.0, 4.0], [20.0, 14.0], [0.0, 14.0]]],
            bank_rise: 3.0,
            bank_profile: vec![],
            bank_axis: [[0.0, 2.0], [20.0, 2.0]],
        }
    }

    #[test]
    fn the_ground_meets_an_earth_bank_at_its_back_edge() {
        let p = pad();
        assert_eq!(p.rise_at([10.0, -1.0], 0.0, 0.5), 0.0, "by the palisade: the level");
        assert_eq!(p.rise_at([10.0, 10.0], 0.0, 0.5), 3.0, "under the bank");
        assert_eq!(p.rise_at([10.0, 16.0], 2.0, 0.5), 3.0, "behind it, the feather starts at the bank's edge");
        assert_eq!(p.rise_at([10.0, -2.0], 2.0, 0.5), 0.0, "in front of the wall");
        assert_eq!(Pad { bank: vec![], ..pad() }.rise_at([10.0, 10.0], 0.0, 0.5), 0.0, "no bank");
    }

    #[test]
    fn a_banks_back_edge_is_followed_along_the_piece_whichever_way_it_is_laid() {
        // From 4 at the piece's first joint down to 2 at its second; laid the other way round (its first joint at x 20).
        let p = Pad { bank_profile: vec![[0.0, 4.0], [1.0, 2.0]], bank_axis: [[20.0, 2.0], [0.0, 2.0]], ..pad() };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(near(p.rise_at([19.0, 10.0], 0.0, 0.5), 3.9), "near its first joint");
        assert!(near(p.rise_at([10.0, 10.0], 0.0, 0.5), 3.0));
        assert!(near(p.rise_at([1.0, 16.0], 2.0, 0.5), 2.1), "behind it, near its second joint");
    }
}
