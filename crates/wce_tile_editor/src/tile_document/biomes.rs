//! Biome areas in a tile (docs/plans/auto_detail.md, C): an area is a vegetation exclusion polygon with `wce_biome` (the biome's name) and
//! `wce_biome_seed`; the tile keeps the biomes its areas use (`TileProject::biomes`, their own file). Taking a biome in is an undo entry
//! ([`BiomesCommand`]).

use std::any::Any;

use wce_editor_core::command::Command;
use wce_foundation::math::Double3;
use wce_scene::render_scene::{EntityId, MeshInstance, Payload, RenderScene};
use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, Biome, SEED_ATTR};
use wce_tile::ted_scene::TedScene;
use wce_tile::vegetation_sets::VegetationSet;

use super::draft::{turned, with_root_attr};
use super::edits::point_instance;
use super::{TERRAIN, Tile, TileDocument};

/// The layer an export puts the areas' contents in.
pub const EXPORT_LAYER: &str = "WCE biomes";

/// Metres the contents keep from a road's texture and from a real building's footprint.
const KEEP_OFF_ROAD: f64 = 1.5;
const KEEP_OFF_BUILDING: f32 = 1.0;

/// A tree, a plant of the undergrowth or a rock of an area: its element's text (its world position in it, scene units) and that position.
#[derive(Clone, Debug)]
pub(crate) struct BiomeItem {
    pub(super) area: usize,
    pub(super) text: Vec<u8>,
    pub(super) position: [f64; 3],
}

/// The contents of the areas that changed being made off the editor's thread (each with its area's signature), the signature of the
/// whole, and the areas (element, signature) it is for, in the scene's order.
pub(crate) struct BiomeJob {
    job: super::jobs::Job<Vec<(u64, Vec<BiomeItem>)>>,
    signature: u64,
    order: Vec<(usize, u64)>,
}

/// One area's contents: the signature of what they were made from (`area_signatures`, the area's own inputs only: its points, biome
/// and seed, the heights under it, the buildings near it, the roads, the sets), its element, its items and their entities.
pub(crate) struct BiomePart {
    signature: u64,
    elem: usize,
    items: Vec<BiomeItem>,
    entities: Vec<EntityId>,
    shown: bool,
}

/// The areas as last looked at: what was looked at (`Tile::biome_key`), the areas and their signatures.
#[derive(Default)]
pub(crate) struct BiomeAreasSeen {
    key: u64,
    areas: Vec<(BiomeArea, u64)>,
}

/// What the contents keep off (world metres): the real buildings (x, z, radius) and the roads' pixels on the blend map (from its corner;
/// `ppm` pixels a metre, `border` metres from its corner to the tile's origin).
#[derive(Clone, Default)]
pub(super) struct KeepOff {
    buildings: Vec<[f64; 3]>,
    roads: Option<(wce_tile::texture_rules::Distances, (f64, f64), f64)>,
}

impl KeepOff {
    pub(super) fn blocked(&self, x: f32, z: f32) -> bool {
        let near_building =
            self.buildings.iter().any(|&[bx, bz, r]| (f64::from(x) - bx).hypot(f64::from(z) - bz) < r + f64::from(KEEP_OFF_BUILDING));
        let on_road = self.roads.as_ref().is_some_and(|(d, _, border)| d.at(f64::from(x) + border, f64::from(z) + border) < KEEP_OFF_ROAD);
        near_building || on_road
    }
}

/// An area: its element, its biome's name, its seed and its polygon (world metres, x and z).
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeArea {
    pub elem: usize,
    pub biome: String,
    pub seed: u64,
    pub points: Vec<(f32, f32)>,
}

impl Tile {
    /// The tile's biome areas, in the scene's order (hidden ones too: their contents go with their visibility, the caller's to say).
    #[must_use]
    pub fn biome_areas(&self) -> Vec<BiomeArea> {
        let sc = self.tscene();
        sc.find_all(AREA_TYPE)
            .into_iter()
            .filter_map(|e| {
                let biome = sc.get(e, BIOME_ATTR).filter(|b| !b.is_empty())?;
                let seed = sc.get(e, SEED_ATTR).and_then(|s| s.trim().parse().ok()).unwrap_or(e as u64);
                let points = self.polygon_world_points(e).into_iter().map(|p| (p.x, p.z)).collect();
                Some(BiomeArea { elem: e, biome, seed, points })
            })
            .collect()
    }

    /// A biome by name: the tile's copy, else the built-in one of that name.
    #[must_use]
    pub fn biome_named(&self, name: &str) -> Option<Biome> {
        self.project
            .biomes
            .iter()
            .find(|b| b.name == name)
            .cloned()
            .or_else(|| wce_tile::biomes::builtin().into_iter().find(|b| b.name == name))
    }
}

impl Tile {
    /// What the areas depend on beyond themselves, cheaply: the edits, the scene's structure, the models loaded, the heights, the sets
    /// and the roads' layers. The areas and their signatures are looked at again only when it changes.
    fn biome_key(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |bytes: &[u8]| {
            for &b in bytes {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        let (heights, changes) = self.project.height.as_ref().map_or((0, 0), |hf| hf.version());
        for v in [
            self.history_version,
            self.structure_version,
            self.models.len() as u64,
            self.unresolved.len() as u64,
            heights as u64,
            changes,
            std::sync::Arc::as_ptr(&self.biome_sets) as usize as u64,
        ] {
            eat(&v.to_le_bytes());
        }

        eat(&self.biome_roads_hash().to_le_bytes());
        h
    }

    /// The roads' layers (their contents keep off the roads' texture): a road's layer is named by what it was made from (`roads.rs`).
    fn biome_roads_hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        if let Some(s) = self.project.layers.as_ref().and_then(|l| l.blend.as_ref()) {
            for l in s.layers.iter().filter(|l| l.owner.starts_with("road:")) {
                for &b in l.owner.as_bytes().iter().chain(&[u8::from(l.visible)]) {
                    h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }

        h
    }

    /// Each area's signature: what its contents are made from, its own only (an edit elsewhere leaves it): its points, biome and seed,
    /// the biome, the heights under it, the real buildings whose keep-off reaches it, the roads' layers, the sets given (`biome_sets`).
    fn area_signatures(&self, areas: &[BiomeArea]) -> Vec<u64> {
        let fnv = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h = (*h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        let mut shared = 0xcbf2_9ce4_8422_2325u64;
        fnv(&mut shared, &self.biome_roads_hash().to_le_bytes());
        for s in self.biome_sets.iter() {
            fnv(&mut shared, s.name.as_bytes());
            for e in &s.entries {
                fnv(&mut shared, e.key.as_bytes());
            }
        }

        let buildings = if areas.is_empty() { vec![] } else { self.real_buildings(true) };
        let p = &self.project;
        let (mx, mz, border) = (p.mpp_x(), p.mpp_z(), p.border_m());
        areas
            .iter()
            .map(|a| {
                let mut h = shared;
                fnv(&mut h, a.biome.as_bytes());
                fnv(&mut h, &a.seed.to_le_bytes());
                for &(x, z) in &a.points {
                    fnv(&mut h, &x.to_le_bytes());
                    fnv(&mut h, &z.to_le_bytes());
                }

                if let Some(b) = self.biome_named(&a.biome) {
                    fnv(&mut h, b.element_text("").as_bytes());
                }

                let (x0, z0, x1, z1) = a.points.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(x0, z0, x1, z1), &(x, z)| {
                    (x0.min(f64::from(x)), z0.min(f64::from(z)), x1.max(f64::from(x)), z1.max(f64::from(z)))
                });
                if let Some(hf) = p.height.as_ref()
                    && x0 <= x1
                {
                    // Two samples round it: the heights between samples and the trees' tilt read the neighbours.
                    let region = hf.region_hash(
                        (x0 + border) / mx - 2.0,
                        (z0 + border) / mz - 2.0,
                        (x1 + border) / mx + 2.0,
                        (z1 + border) / mz + 2.0,
                    );
                    fnv(&mut h, &region.to_le_bytes());
                }

                let keep = f64::from(KEEP_OFF_BUILDING);
                for b in &buildings {
                    let [bx, bz, r] = *b;
                    let (dx, dz) = ((x0 - bx).max(bx - x1).max(0.0), (z0 - bz).max(bz - z1).max(0.0));
                    if dx.hypot(dz) <= r + keep + 0.01 {
                        for v in b {
                            fnv(&mut h, &v.to_le_bytes());
                        }
                    }
                }

                h
            })
            .collect()
    }

    /// The areas and their signatures, looked at again when what they depend on changed (`biome_key`).
    fn seen_biome_areas(&mut self) -> &[(BiomeArea, u64)] {
        let key = self.biome_key();
        if self.biome_areas_seen.key != key {
            let areas = self.biome_areas();
            let signatures = self.area_signatures(&areas);
            self.biome_areas_seen = BiomeAreasSeen { key, areas: areas.into_iter().zip(signatures).collect() };
        }

        &self.biome_areas_seen.areas
    }

    /// Makes the contents of the areas whose own inputs changed again when the change stayed so for a look (the other areas keep theirs,
    /// and their entities); `wait`: now, waiting (an export).
    pub(super) fn refresh_biomes(&mut self, wait: bool) {
        if self.stroke_open {
            return;
        }

        self.take_biomes(wait);
        let order = self.seen_biome_areas().iter().map(|(a, s)| (a.elem, *s)).collect::<Vec<_>>();
        if order.is_empty() {
            if !self.biome_parts.is_empty() {
                for mut p in std::mem::take(&mut self.biome_parts) {
                    self.biome_gone.append(&mut p.entities);
                }
            }

            self.biome_job = None;
            self.biome_made = 0;
            return;
        }

        let mut signature = 0xcbf2_9ce4_8422_2325u64;
        for &(e, s) in &order {
            for v in [e as u64, s] {
                signature = (signature ^ v).wrapping_mul(0x0100_0000_01b3);
            }
        }

        if signature == self.biome_made {
            return;
        }

        if signature != self.biome_seen && !wait {
            self.biome_seen = signature;
            return;
        }

        if self.biome_job.as_ref().is_some_and(|j| j.signature == signature) {
            if wait {
                self.take_biomes(true);
            }

            return;
        }

        self.biome_seen = signature;
        let missing = self
            .biome_areas_seen
            .areas
            .iter()
            .filter(|(_, s)| !self.biome_parts.iter().any(|p| p.signature == *s))
            .cloned()
            .collect::<Vec<_>>();
        if missing.is_empty() {
            // Only areas gone, or moved in the scene's order: nothing to make.
            self.biome_job = None;
            self.settle_biomes(&order, vec![], signature);
            return;
        }

        self.start_biomes(missing, order, signature);
        if wait {
            self.take_biomes(true);
        }
    }

    fn start_biomes(&mut self, areas: Vec<(BiomeArea, u64)>, order: Vec<(usize, u64)>, signature: u64) {
        let unit = self.unit();
        let sets = self.biome_sets.clone();
        let biomes = areas.iter().map(|(a, _)| self.biome_named(&a.biome)).collect::<Vec<_>>();
        let p = &mut self.project;
        let (mx, mz) = (p.mpp_x(), p.mpp_z());
        let fields = p.height.as_ref().map(|hf| wce_tile::texture_rules::Fields::from_height_field(hf, (mx, mz), unit));
        let border = p.border_m();
        let keep_off = self.keep_off();
        let job = super::jobs::Job::spawn("biomes", move || {
            wce_foundation::wce_prof!("tile.biomes");
            let height = |x: f32, z: f32| fields.as_ref().map_or(0.0, |f| f.height(f64::from(x) + border, f64::from(z) + border) as f32);
            let mut out = vec![];
            for ((a, signature), biome) in areas.iter().zip(&biomes) {
                let mut items = vec![];
                if let Some(biome) = biome {
                    let made = wce_tile::biomes::generate(
                        biome,
                        &biome.resolve(&sets),
                        &a.points,
                        &height,
                        &|x, z| keep_off.blocked(x, z),
                        a.seed,
                    );
                    for (kind, list) in [
                        ("VEGETATION_INSTANCE", &made.trees),
                        ("VEGETATION_INSTANCE", &made.undergrowth),
                        ("BUILDING_INSTANCE", &made.rocks),
                    ] {
                        for p in list {
                            let at = Double3::new(f64::from(p.x) * unit, f64::from(p.y) * unit, f64::from(p.z) * unit);
                            let Some(text) = item_text(kind, &p.key, at, p.scale, p.yaw, unit) else { continue };
                            items.push(BiomeItem { area: a.elem, text, position: [at.x, at.y, at.z] });
                        }
                    }
                }

                out.push((*signature, items));
            }

            out
        });
        self.biome_job = Some(BiomeJob { job, signature, order });
    }

    /// The parts as `order` has them: each area's kept part when its signature is unchanged (its element renumbered if it moved in the
    /// scene), else the one just `made`; the parts of areas gone leave, their entities with them.
    fn settle_biomes(&mut self, order: &[(usize, u64)], mut made: Vec<(u64, Vec<BiomeItem>)>, signature: u64) {
        let mut old = std::mem::take(&mut self.biome_parts);
        let mut parts = Vec::with_capacity(order.len());
        let mut complete = true;
        for &(elem, sig) in order {
            if let Some(i) = old.iter().position(|p| p.signature == sig) {
                let mut p = old.swap_remove(i);
                if p.elem != elem {
                    // Its items name the area (a click on one selects it): shown again with the new number.
                    p.elem = elem;
                    for item in &mut p.items {
                        item.area = elem;
                    }

                    self.biome_gone.append(&mut p.entities);
                    p.shown = false;
                }

                parts.push(p);
            } else if let Some(i) = made.iter().position(|(s, _)| *s == sig) {
                let (_, items) = made.swap_remove(i);
                parts.push(BiomePart { signature: sig, elem, items, entities: vec![], shown: false });
            } else {
                complete = false;
            }
        }

        for mut p in old {
            self.biome_gone.append(&mut p.entities);
        }

        self.biome_parts = parts;
        // An area neither kept nor made (it should not happen) is made at the next look.
        self.biome_made = if complete { signature } else { 0 };
    }

    /// What generated contents keep off: the real buildings and the roads' texture.
    pub(super) fn keep_off(&self) -> KeepOff {
        self.keep_off_with(true)
    }

    /// [`Self::keep_off`], the bridges' circles left out if not `bridges` (the shores keep off their footprints instead, `shores.rs`).
    pub(super) fn keep_off_with(&self, bridges: bool) -> KeepOff {
        let p = &self.project;
        let border = p.border_m();
        let roads = p.blend.as_ref().zip(p.layers.as_ref().and_then(|l| l.blend.as_ref())).and_then(|(bf, stack)| {
            let (bw, bh) = (bf.width(), bf.height());
            let ppm = (f64::from(bw) / (p.extent_x() + 2.0 * border), f64::from(bh) / (p.extent_z() + 2.0 * border));
            let empty = |px: &[u16]| px.iter().all(|&v| v == 0);
            let mask =
                (0..bh).flat_map(|y| (0..bw).map(move |x| (x, y))).map(|(x, y)| stack.owned_at("road:", x, y, empty)).collect::<Vec<_>>();
            mask.iter().any(|&m| m).then(|| (wce_tile::texture_rules::Distances::from_mask(bw, bh, ppm, &mask), ppm, border))
        });
        KeepOff { buildings: self.real_buildings(bridges), roads }
    }

    fn take_biomes(&mut self, wait: bool) {
        let Some(j) = &self.biome_job else { return };
        let made = match if wait { j.job.wait() } else { j.job.poll() } {
            super::jobs::Poll::Running => return,
            super::jobs::Poll::Done(m) => Some(m),
            super::jobs::Poll::Failed => None,
        };

        let j = self.biome_job.take().expect("a job");
        let Some(made) = made else {
            wce_foundation::log::warn("biomes: the areas' contents could not be made");
            return;
        };

        self.settle_biomes(&j.order, made, j.signature);
    }

    /// The areas' contents in the viewport: those of the areas made again (or renumbered) only, the others' entities stay (locked: they
    /// are the areas', not tile.ted's).
    pub(super) fn show_biome_items(&mut self, scene: &mut RenderScene) {
        for id in std::mem::take(&mut self.biome_gone) {
            scene.remove(id);
        }

        if self.biome_parts.iter().all(|p| p.shown) {
            return;
        }

        let mut parts = std::mem::take(&mut self.biome_parts);
        for p in parts.iter_mut().filter(|p| !p.shown) {
            p.shown = true;
            p.entities = self.show_items(scene, &p.items);
        }

        self.biome_parts = parts;
    }

    /// The scene was cleared: every area's contents shown again.
    pub(super) fn biome_view_cleared(&mut self) {
        self.biome_gone.clear();
        for p in &mut self.biome_parts {
            p.entities.clear();
            p.shown = false;
        }
    }

    /// The areas' contents, in the scene's order of the areas.
    fn biome_items(&self) -> impl Iterator<Item = &BiomeItem> {
        self.biome_parts.iter().flat_map(|p| &p.items)
    }

    /// Items of areas in the viewport, locked (they are the areas', not tile.ted's): their entities.
    pub(super) fn show_items(&self, scene: &mut RenderScene, items: &[BiomeItem]) -> Vec<EntityId> {
        let unit = self.unit();
        let mut ids: Vec<EntityId> = vec![];
        for item in items {
            let source = self.source(super::item_of(item.area));
            let [x, y, z] = item.position;
            for (local, payload) in self.preview_payloads(&item.text) {
                let mut world = local;
                world.m[0][3] += (x / unit) as f32;
                world.m[1][3] += (y / unit) as f32;
                world.m[2][3] += (z / unit) as f32;
                let tree = matches!(payload, Payload::MeshInstance(_)) && item.text.starts_with(b"<VEGETATION_INSTANCE");
                // A tree as the game draws it (as the tree list's): tilted about its foot to the ground, its untilted matrix in
                // POSITION5..7 so that the shaders keep the trunk upright and only the roots follow the slope.
                let (world, payload) = match payload {
                    Payload::MeshInstance(mi) if tree => {
                        let foot = wce_foundation::math::Float3::new(world.m[0][3], world.m[1][3], world.m[2][3]);
                        let tilt = self.terrain_tilt((x / unit) as f32, (z / unit) as f32);
                        let [p5, p6, p7] = super::vegetation::untilted_rows(&world);
                        let tilted =
                            wce_foundation::math::translation(foot) * tilt * wce_foundation::math::translation(foot * -1.0) * world;
                        (tilted, Payload::MeshInstance(MeshInstance { p5, p6, p7, ..mi }))
                    }
                    payload => (world, payload),
                };
                let id = scene.add(self.layer, world, payload, source);
                if let Some(en) = scene.find_mut(id) {
                    en.locked = true;
                }

                ids.push(id);
            }
        }

        ids
    }

    /// The layer of the areas' contents an export adds, as TEd and the game read it.
    pub(super) fn with_biome_items(&self, text: Vec<u8>) -> Result<Vec<u8>, String> {
        if self.biome_items().next().is_none() {
            return Ok(text);
        }

        let mut scene = TedScene::parse_any(text)?;
        let layer = scene.add_layer(scene.scene_graph(), EXPORT_LAYER)?;
        let texts = self.biome_items().map(|i| i.text.clone()).collect::<Vec<_>>();
        scene.insert_elements_text(layer, &texts)?;

        Ok(scene.save())
    }

    /// Each area's contents as made: its element and the signature of what they were made from (which were made again).
    #[must_use]
    pub fn biome_parts_made(&self) -> Vec<(usize, u64)> {
        self.biome_parts.iter().map(|p| (p.elem, p.signature)).collect()
    }

    /// How many trees, plants and rocks the areas hold now.
    #[must_use]
    pub fn biome_item_counts(&self) -> (usize, usize) {
        let trees = self.biome_items().filter(|i| i.text.starts_with(b"<VEGETATION_INSTANCE")).count();
        (trees, self.biome_items().count() - trees)
    }
}

/// An item's element text at a point (scene units), scaled (a tree; a building stays at 1: the game ignores its scale) and turned.
impl Tile {
    /// What a biome's thumbnail shows: a patch of its inside (`side` metres square on flat ground, no edge band, a seed of its own) as
    /// models around the patch's centre, as a single item's thumbnail has them.
    #[must_use]
    pub fn biome_preview_parts(&self, biome: &Biome, sets: &[VegetationSet], side: f32) -> Vec<(wce_foundation::math::Float4x4, Payload)> {
        let h = side * 0.5;
        let poly = [(-h, -h), (h, -h), (h, h), (-h, h)];
        // Its inside: no edge band (a patch this small would be all edge).
        let inside = Biome { edge: 0.0, ..biome.clone() };
        let made = wce_tile::biomes::generate(&inside, &inside.resolve(sets), &poly, &|_, _| 0.0, &|_, _| false, 7);
        let unit = self.unit();
        let mut out = vec![];
        for (kind, list) in
            [("VEGETATION_INSTANCE", &made.trees), ("VEGETATION_INSTANCE", &made.undergrowth), ("BUILDING_INSTANCE", &made.rocks)]
        {
            for p in list {
                let at = Double3::new(f64::from(p.x) * unit, 0.0, f64::from(p.z) * unit);
                let Some(text) = item_text(kind, &p.key, at, p.scale, p.yaw, unit) else { continue };
                for (local, payload) in self.item_parts(&text) {
                    let mut world = local;
                    world.m[0][3] += p.x;
                    world.m[2][3] += p.z;
                    out.push((world, payload));
                }
            }
        }

        out
    }
}

pub(super) fn item_text(kind: &str, key: &str, at: Double3, scale: f32, yaw: f32, unit: f64) -> Option<Vec<u8>> {
    let n = if kind == "BUILDING_INSTANCE" {
        wce_tile::new_instances::NewInstance::new(kind).position(at).attr("key", key).attr("name", key)
    } else {
        point_instance(kind, at, key, unit).ok()?
    };
    let mut text = wce_tile::new_instances::element_text(&n).ok()?;
    if kind == "BUILDING_INSTANCE" {
        text = with_root_attr(&text, "surface_mode", "MSM_FREEFORM");
    } else {
        text = with_root_attr(&text, "scale", &scale.to_string());
    }

    Some(turned(&text, yaw))
}

impl TileDocument {
    /// The vegetation and building sets the biomes' named props are looked for in (the tool's: the projects' sets).
    pub fn set_biome_sets(&mut self, sets: std::sync::Arc<Vec<VegetationSet>>) {
        let t = self.tile_mut();
        if !std::sync::Arc::ptr_eq(&t.biome_sets, &sets) {
            t.biome_sets = sets;
        }
    }

    /// A brush stroke on the biome areas (`area_stroke`): `area` grown by circles of `radius` at `dabs` (or cut, `erase`), or (no area) a
    /// new area of `biome` in the layer `into`. One undo entry; the areas after it.
    ///
    /// # Errors
    ///
    /// No such area, nothing to make (a stroke that makes no area), or the scene's edit failed.
    pub fn biome_stroke(
        &mut self,
        area: Option<usize>,
        into: usize,
        biome: &str,
        dabs: &[(f32, f32)],
        radius: f32,
        erase: bool,
    ) -> Result<Vec<usize>, String> {
        if let Some(e) = area
            && !self.tile().biome_areas().iter().any(|a| a.elem == e)
        {
            return Err("not a biome area".to_owned());
        }

        let attrs = [(BIOME_ATTR, biome), (SEED_ATTR, &dabs.len().to_string()), ("name", biome)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let new = super::area_brush::NewArea { kind: AREA_TYPE, into, key: "", attrs: &attrs };
        self.area_stroke(area, Some(new), dabs, radius, erase)
    }

    /// The areas' contents made now, waiting for those being made (an export; scripts).
    pub fn finish_biomes(&mut self) {
        self.tile_mut().refresh_biomes(true);
    }

    /// The biomes the tile keeps.
    #[must_use]
    pub fn tile_biomes(&self) -> &[Biome] {
        &self.project().biomes
    }

    /// Takes a biome into the tile (in place of its copy of that name; a preset's file and folder are not the tile's): one undo entry, none
    /// when the tile has it so already.
    pub fn adopt_biome(&mut self, biome: &Biome) {
        let b = Biome { folder: String::new(), path: None, ..biome.clone() };
        let before = self.project().biomes.clone();
        let mut after = before.clone();
        match after.iter_mut().find(|o| o.name == b.name) {
            Some(o) if *o == b => return,
            Some(o) => *o = b,
            None => after.push(b),
        }

        self.end_stroke();
        self.history.push(Box::new(BiomesCommand { name: format!("Biome {}", biome.name), before, after }));
    }

    /// Takes the tile's biomes no area uses out (one undo entry, none when every one is used).
    pub fn drop_unused_biomes(&mut self) {
        let used = self.tile().biome_areas().into_iter().map(|a| a.biome).collect::<std::collections::HashSet<_>>();
        let before = self.project().biomes.clone();
        let after = before.iter().filter(|b| used.contains(&b.name)).cloned().collect::<Vec<_>>();
        if after.len() != before.len() {
            self.end_stroke();
            self.history.push(Box::new(BiomesCommand { name: "Unused biomes".to_owned(), before, after }));
        }
    }
}

/// A change of the tile's biomes.
pub(crate) struct BiomesCommand {
    name: String,
    before: Vec<Biome>,
    after: Vec<Biome>,
}

impl Command<Tile> for BiomesCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        t.project.biomes.clone_from(&self.after);
        t.project.biomes_dirty = true;
    }

    fn revert(&mut self, t: &mut Tile) {
        t.project.biomes.clone_from(&self.before);
        t.project.biomes_dirty = true;
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
