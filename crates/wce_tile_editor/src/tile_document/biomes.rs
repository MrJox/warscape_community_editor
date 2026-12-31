//! Biome areas in a tile (docs/plans/auto_detail.md, C): an area is a vegetation exclusion polygon with `wce_biome` (the biome's name) and
//! `wce_biome_seed`; the tile keeps the biomes its areas use (`TileProject::biomes`, their own file). Taking a biome in is an undo entry
//! ([`BiomesCommand`]).

use std::any::Any;
use std::hash::{DefaultHasher, Hasher};
use std::sync::Arc;

use wce_editor_core::command::{Command, History};
use wce_foundation::math::{Double3, Float4x4};
use wce_scene::render_scene::{EntityId, MeshInstance, Payload, RenderScene, SourceRef};
use wce_tile::biome_mask::{MASK_ATTR, OBJECTS_ATTR, StrengthMask};
use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, Biome, SEED_ATTR};
use wce_tile::roads::WaterMap;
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

/// Metres a biome keeps off a building's walls: room for a small crown.
const KEEP_OFF_WALLS: f32 = 2.0;

/// How far under the water the ground must be for a biome to keep off it, metres (a bank the water laps stays green).
const UNDER_WATER: f64 = 0.05;

/// A tree, a plant of the undergrowth or a rock of an area: its element's text (its world position in it, scene units) and that position.
#[derive(Clone, Debug)]
pub(crate) struct BiomeItem {
    pub(super) area: usize,
    pub(super) text: Vec<u8>,
    pub(super) position: [f64; 3],
    /// Of its text and position: two items with the same one look the same (but for the ground's tilt).
    pub(super) key: u64,
}

impl BiomeItem {
    pub(super) fn new(area: usize, text: Vec<u8>, position: [f64; 3]) -> Self {
        let mut h = DefaultHasher::new();
        h.write(&text);
        position.iter().for_each(|v| h.write_u64(v.to_bits()));
        Self { area, text, position, key: h.finish() }
    }

    /// A tree or a plant of the undergrowth, not a rock.
    pub(super) fn is_plant(&self) -> bool {
        self.text.starts_with(b"<VEGETATION_INSTANCE")
    }

    /// Where it stands, from above.
    pub(super) fn place(&self) -> [u64; 2] {
        [self.position[0].to_bits(), self.position[2].to_bits()]
    }
}

/// The areas as last looked at: what was looked at (`Tile::biome_key`), the areas and their signatures.
#[derive(Default)]
pub(crate) struct BiomeAreasSeen {
    key: u64,
    patches: Vec<Patch>,
}

/// What an area's contents are made by: all of it, or a block of a painted one; and the signature of what they are made from.
#[derive(Clone)]
struct Patch {
    area: Arc<BiomeArea>,
    block: Option<[i32; 2]>,
    signature: u64,
}

/// What the contents keep off (world metres): the real buildings (x, z, radius), the roads' pixels on the blend map (from its corner;
/// `ppm` pixels a metre, `border` metres from its corner to the tile's origin).
#[derive(Clone, Default)]
pub(super) struct KeepOff {
    buildings: Vec<[f64; 3]>,
    roads: Option<(wce_tile::texture_rules::Distances, (f64, f64), f64)>,
}

/// The heights the contents stand on and what they keep off, as a job takes them: the roads always; the buildings, the water and
/// the clearings (the plain vegetation exclusion polygons, no biome's) if the biome says so ([`Biome::exclude_buildings`],
/// [`Biome::exclude_water`], [`Biome::exclude_zones`]).
pub(crate) struct BiomeGround {
    fields: Option<wce_tile::texture_rules::Fields>,
    keep_off: KeepOff,
    buildings: Vec<Building>,
    water: WaterMap,
    clearings: Vec<Clearing>,
}

/// A building from above (world metres): the corners of its model's box, turned as it stands.
#[derive(Clone, Debug, PartialEq)]
struct Building([(f32, f32); 4]);

impl Building {
    /// Whether it is within `margin` of a square (x0, z0, x1, z1), by its bounds.
    fn reaches(&self, [x0, z0, x1, z1]: [f64; 4], margin: f32) -> bool {
        let of = |f: fn(f32, f32) -> f32, from: f32| self.0.iter().fold((from, from), |a, p| (f(a.0, p.0), f(a.1, p.1)));
        let (lo, hi) = (of(f32::min, f32::INFINITY), of(f32::max, f32::NEG_INFINITY));
        let m = f64::from(margin);
        f64::from(lo.0) - m <= x1 && f64::from(hi.0) + m >= x0 && f64::from(lo.1) - m <= z1 && f64::from(hi.1) + m >= z0
    }

    /// Whether a place is in it or nearer than `margin` to its walls.
    fn holds(&self, x: f32, z: f32, margin: f32) -> bool {
        let side = |i: usize| {
            let (a, b) = (self.0[i], self.0[(i + 1) % 4]);
            let (dx, dz) = (b.0 - a.0, b.1 - a.1);
            let t = (((x - a.0) * dx + (z - a.1) * dz) / (dx * dx + dz * dz).max(1e-9)).clamp(0.0, 1.0);
            (x - a.0 - dx * t).hypot(z - a.1 - dz * t)
        };
        (0..4).any(|i| side(i) < margin) || wce_tile::scatter::inside(&self.0, x, z)
    }
}

/// A clearing's outline (world metres, x and z) and its bounds.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Clearing {
    pub(super) points: Vec<(f32, f32)>,
    pub(super) bounds: [f32; 4],
}

impl Clearing {
    fn new(points: Vec<(f32, f32)>) -> Self {
        let bounds =
            points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, &(x, z)| [b[0].min(x), b[1].min(z), b[2].max(x), b[3].max(z)]);
        Self { points, bounds }
    }

    /// Whether it reaches into a square (x0, z0, x1, z1).
    fn reaches(&self, [x0, z0, x1, z1]: [f64; 4]) -> bool {
        let b = self.bounds.map(f64::from);
        b[0] <= x1 && b[2] >= x0 && b[1] <= z1 && b[3] >= z0
    }

    fn holds(&self, x: f32, z: f32) -> bool {
        let b = self.bounds;
        x >= b[0] && z >= b[1] && x <= b[2] && z <= b[3] && wce_tile::scatter::inside(&self.points, x, z)
    }
}

impl KeepOff {
    pub(super) fn blocked(&self, x: f32, z: f32) -> bool {
        let near_building =
            self.buildings.iter().any(|&[bx, bz, r]| (f64::from(x) - bx).hypot(f64::from(z) - bz) < r + f64::from(KEEP_OFF_BUILDING));
        let on_road = self.roads.as_ref().is_some_and(|(d, _, border)| d.at(f64::from(x) + border, f64::from(z) + border) < KEEP_OFF_ROAD);
        near_building || on_road
    }
}

/// A painted area's strength and its hash.
#[derive(Clone, Debug, PartialEq)]
pub struct Strength {
    pub mask: Arc<StrengthMask>,
    pub(crate) hash: u64,
}

impl Strength {
    #[must_use]
    pub fn new(mask: StrengthMask) -> Self {
        let mut h = DefaultHasher::new();
        if let Some(b) = mask.bounds() {
            b.iter().for_each(|v| h.write_u32(v.to_bits()));
            mask.eat(b, &mut |bytes| h.write(bytes));
        }

        Self { mask: Arc::new(mask), hash: h.finish() }
    }
}

/// An area: its element, its biome's name, its seed, its polygon (world metres, x and z), its strength when it was painted
/// (`wce_tile::biome_mask`), and whether its contents were made objects of the tile (nothing is generated in it).
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeArea {
    pub elem: usize,
    pub biome: String,
    pub seed: u64,
    pub points: Vec<(f32, f32)>,
    pub strength: Option<Strength>,
    pub objects: bool,
}

impl Tile {
    /// Whether every one of these places is inside a vegetation exclusion polygon of the tile (no biome's).
    #[must_use]
    pub fn in_exclusion_zones(&self, places: &[(f32, f32)]) -> bool {
        let clearings = self.clearings();
        places.iter().all(|&(x, z)| clearings.iter().any(|c| c.holds(x, z)))
    }

    /// The clearings biome areas keep off: the plain vegetation exclusion polygons (no `wce_biome`) of three points or more.
    pub(super) fn clearings(&self) -> Vec<Clearing> {
        let sc = self.tscene();
        sc.find_all(AREA_TYPE)
            .into_iter()
            .filter(|&e| sc.get(e, BIOME_ATTR).is_none_or(|b| b.is_empty()))
            .map(|e| self.polygon_world_points(e).into_iter().map(|p| (p.x, p.z)).collect::<Vec<_>>())
            .filter(|p| p.len() >= 3)
            .map(Clearing::new)
            .collect()
    }

    /// The tile's biome areas, in the scene's order (hidden ones too: their contents go with their visibility, the caller's to say).
    #[must_use]
    pub fn biome_areas(&self) -> Vec<BiomeArea> {
        let sc = self.tscene();
        sc.find_all(AREA_TYPE)
            .into_iter()
            .filter_map(|e| {
                let biome = sc.get(e, BIOME_ATTR).filter(|b| !b.is_empty())?;
                let seed = sc.get(e, SEED_ATTR).and_then(|s| s.trim().parse().ok()).unwrap_or(e as u64);
                let points = self.polygon_world_points(e).into_iter().map(|p| (p.x, p.z)).collect::<Vec<_>>();
                let strength = sc.get(e, MASK_ATTR).and_then(|text| self.strength_read(&text, &points));
                let objects = sc.get(e, OBJECTS_ATTR).is_some_and(|v| v == "1");
                Some(BiomeArea { elem: e, biome, seed, points, strength, objects })
            })
            .collect()
    }

    /// A strength's text for an area whose outline is `points` (none: no strength, or the outline was edited), kept once read.
    fn strength_read(&self, text: &str, points: &[(f32, f32)]) -> Option<Strength> {
        let mut h = DefaultHasher::new();
        h.write(text.as_bytes());
        for &(x, z) in points {
            h.write_u32(x.to_bits());
            h.write_u32(z.to_bits());
        }

        let mut kept = self.biome_masks.borrow_mut();
        // Those of outlines since moved go at once: a drag makes one a frame.
        if kept.len() > 256 {
            kept.clear();
        }

        kept.entry(h.finish()).or_insert_with(|| StrengthMask::decode(text, points).map(Strength::new)).clone()
    }

    /// The cover the textures of a biome with an `edge` band go by in an area of `strength`, with its hash; kept once made.
    pub(super) fn strength_cover(&self, strength: &Strength, edge: f32) -> Strength {
        if !strength.mask.is_density() {
            return strength.clone();
        }

        let mut kept = self.biome_covers.borrow_mut();
        // A stroke makes one a dab.
        if kept.len() > 32 {
            kept.clear();
        }

        kept.entry((strength.hash, edge.to_bits())).or_insert_with(|| Strength::new(strength.mask.to_cover(edge))).clone()
    }

    /// The biome areas as they show: the one a stroke is painting as it has it so far.
    pub(super) fn biome_areas_now(&self) -> Vec<BiomeArea> {
        let mut areas = self.biome_areas();
        if let Some(live) = &self.biome_live {
            match areas.iter_mut().find(|a| a.elem == live.elem) {
                Some(a) => *a = live.clone(),
                None => areas.push(live.clone()),
            }
        }

        areas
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
            u64::from(self.building_scale),
            self.biome_live_changes,
        ] {
            eat(&v.to_le_bytes());
        }

        eat(&self.biome_roads_hash().to_le_bytes());
        h
    }

    /// The roads' layers (their contents keep off the roads' texture): a road's layer is named by what it was made from (`roads.rs`).
    pub(super) fn biome_roads_hash(&self) -> u64 {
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

    /// What the areas' contents are made by, each with its signature: what its contents are made from, its own only (an edit elsewhere
    /// leaves it): its points (painted: its strength there), biome and seed,
    /// the biome, the heights under it, the buildings and the water by it (if it keeps off them), the clearings over it, the roads' layers, the sets
    /// given (`biome_sets`).
    fn biome_patches(&self, areas: Vec<BiomeArea>) -> Vec<Patch> {
        let fnv = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h = (*h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        let mut shared = 0xcbf2_9ce4_8422_2325u64;
        fnv(&mut shared, &self.biome_roads_hash().to_le_bytes());
        fnv(&mut shared, &[u8::from(self.building_scale)]);
        for s in self.biome_sets.iter() {
            fnv(&mut shared, s.name.as_bytes());
            for e in &s.entries {
                fnv(&mut shared, e.key.as_bytes());
            }
        }

        // Looked for only when a biome of the areas asks for them.
        let biomes = areas.iter().filter(|a| !a.objects).filter_map(|a| self.biome_named(&a.biome)).collect::<Vec<_>>();
        let buildings = if biomes.iter().any(|b| b.exclude_buildings) { self.building_footprints() } else { vec![] };
        let water = if biomes.iter().any(|b| b.exclude_water) { self.water_map() } else { WaterMap::default() };
        let clearings = if biomes.iter().any(|b| b.exclude_zones) { self.clearings() } else { vec![] };
        let p = &self.project;
        let (mx, mz, border) = (p.mpp_x(), p.mpp_z(), p.border_m());
        // An area's own, then where each of its patches reaches (metres; x0, z0, x1, z1).
        let mut out = vec![];
        for a in areas.into_iter().filter(|a| !a.objects) {
            let mut h = shared;
            fnv(&mut h, a.biome.as_bytes());
            fnv(&mut h, &a.seed.to_le_bytes());
            let biome = self.biome_named(&a.biome);
            if let Some(b) = &biome {
                fnv(&mut h, b.element_text("").as_bytes());
            }

            // As it is generated: the rocks' bases (they may be read only once the game's files are there) and their reach.
            let biome = biome.map(|b| self.as_generated(b));
            let sets = biome.as_ref().map(|b| self.biome_resolved(b, &self.biome_sets));
            for e in sets.iter().flat_map(|s| &s.rocks.entries) {
                let base = sets.as_ref().and_then(|s| s.bases.get(&e.key));
                fnv(&mut h, &(u64::from(base.is_some())).to_le_bytes());
            }

            let keeps = biome.as_ref().map_or((false, false, false), |b| (b.exclude_buildings, b.exclude_water, b.exclude_zones));
            let a = Arc::new(a);
            if let Some(s) = &a.strength {
                let m = biome.as_ref().zip(sets.as_ref()).map_or(0.0, |(b, s)| b.block_margin(s));
                for block in s.mask.blocks() {
                    let r = StrengthMask::block_rect(block);
                    let r = [r[0] - m, r[1] - m, r[2] + m, r[3] + m];
                    let mut h = h;
                    fnv(&mut h, &block[0].to_le_bytes());
                    fnv(&mut h, &block[1].to_le_bytes());
                    s.mask.eat(r, &mut |bytes| fnv(&mut h, bytes));
                    out.push((a.clone(), Some(block), h, r.map(f64::from), keeps));
                }

                continue;
            }

            for &(x, z) in &a.points {
                fnv(&mut h, &x.to_le_bytes());
                fnv(&mut h, &z.to_le_bytes());
            }

            let r = a.points.iter().map(|&(x, z)| (f64::from(x), f64::from(z)));
            let r = r.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, (x, z)| [r[0].min(x), r[1].min(z), r[2].max(x), r[3].max(z)]);
            out.push((a.clone(), None, h, r, keeps));
        }

        out.into_iter()
            .map(|(area, block, mut h, [x0, z0, x1, z1], (off_buildings, off_water, off_zones))| {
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

                if off_zones {
                    for &(x, z) in clearings.iter().filter(|c| c.reaches([x0, z0, x1, z1])).flat_map(|c| &c.points) {
                        fnv(&mut h, &x.to_le_bytes());
                        fnv(&mut h, &z.to_le_bytes());
                    }
                }

                if off_buildings {
                    for (x, z) in buildings.iter().filter(|b| b.reaches([x0, z0, x1, z1], KEEP_OFF_WALLS)).flat_map(|b| b.0) {
                        fnv(&mut h, &x.to_le_bytes());
                        fnv(&mut h, &z.to_le_bytes());
                    }
                }

                if off_water {
                    let near = water.near([x0, z0, x1, z1]);
                    let planes = near.planes.iter().flat_map(|(c, y)| c.iter().flatten().chain([y]));
                    for v in near.rivers.iter().flatten().flatten().chain(planes) {
                        fnv(&mut h, &v.to_le_bytes());
                    }

                    fnv(&mut h, &[u8::from(near.sea)]);
                }

                Patch { area, block, signature: h }
            })
            .collect()
    }

    /// The areas' patches, looked at again when what they depend on changed (`biome_key`).
    fn seen_biome_patches(&mut self) -> &[Patch] {
        let key = self.biome_key();
        if self.biome_areas_seen.key != key {
            let patches = self.biome_patches(self.biome_areas_now());
            self.biome_areas_seen = BiomeAreasSeen { key, patches };
        }

        &self.biome_areas_seen.patches
    }

    /// Makes the contents of the areas whose own inputs changed again when the change stayed so for a look (the other areas keep theirs,
    /// and their entities); `wait`: now, waiting (an export).
    pub(super) fn refresh_biomes(&mut self, wait: bool) {
        if self.stroke_open {
            return;
        }

        // One being painted: the blocks being made are let finish, then those the stroke reached by then.
        self.biome_parts.live = self.biome_live.is_some();
        if self.biome_parts.live && !wait {
            self.biome_parts.take(false);
            if self.biome_parts.busy() {
                return;
            }
        }

        let order = self.seen_biome_patches().iter().map(|p| (p.area.elem, p.signature)).collect::<Vec<_>>();
        let mut parts = std::mem::take(&mut self.biome_parts);
        parts.refresh(order, wait, |missing| self.start_biomes(&missing));
        self.biome_parts = parts;
    }

    /// `biome` as it is generated here: its rocks at their model's size without the non-vanilla features (their sizes need twdll's
    /// building scale), its `rock_scale` kept in the file.
    pub(crate) fn as_generated(&self, biome: Biome) -> Biome {
        if self.building_scale { biome } else { Biome { rock_scale: (1.0, 1.0), ..biome } }
    }

    /// A biome's sets, with its rocks' shapes when plants gather round them or they are sunk.
    fn biome_resolved(&self, biome: &Biome, sets: &[VegetationSet]) -> wce_tile::biomes::Resolved {
        let mut out = biome.resolve(sets);
        if biome.rock_plants > 0.0 || biome.rock_sink.1 > 0.0 {
            out.bases = self.rock_bases(&out.rocks);
        }

        out
    }

    /// The job making the areas `missing` (element, signature).
    fn start_biomes(&self, missing: &[(usize, u64)]) -> super::jobs::Job<Vec<(u64, Vec<BiomeItem>)>> {
        let missing = missing.iter().collect::<std::collections::HashSet<_>>();
        let patches = &self.biome_areas_seen.patches;
        let patches = patches.iter().filter(|p| missing.contains(&(p.area.elem, p.signature))).cloned().collect::<Vec<_>>();
        let unit = self.unit();
        let sets = self.biome_sets.clone();
        let mut biomes = std::collections::HashMap::new();
        for p in &patches {
            biomes.entry(p.area.biome.clone()).or_insert_with(|| {
                let b = self.as_generated(self.biome_named(&p.area.biome)?);
                let sets = self.biome_resolved(&b, &sets);
                Some((b, sets))
            });
        }

        let border = self.project.border_m();
        // A stroke starts many jobs, and nothing but it changes meanwhile.
        let ground = match &self.biome_live {
            Some(_) => self.biome_ground.borrow_mut().get_or_insert_with(|| self.biome_ground_now()).clone(),
            None => self.biome_ground_now(),
        };
        super::jobs::spawn("biomes", move || {
            wce_foundation::wce_prof!("tile.biomes");
            let BiomeGround { fields, keep_off, buildings, water, clearings } = &*ground;
            let height = |x: f32, z: f32| fields.as_ref().map_or(0.0, |f| f.height(f64::from(x) + border, f64::from(z) + border) as f32);
            let mut out = vec![];
            for Patch { area: a, block, signature } in &patches {
                let mut items = vec![];
                if let Some(Some((biome, sets))) = biomes.get(&a.biome) {
                    // Those by it only.
                    let rect = match block {
                        Some(b) => {
                            let (r, m) = (StrengthMask::block_rect(*b), biome.block_margin(sets));
                            [r[0] - m, r[1] - m, r[2] + m, r[3] + m].map(f64::from)
                        }
                        None => Clearing::new(a.points.clone()).bounds.map(f64::from),
                    };
                    let walls = |b: &&Building| biome.exclude_buildings && b.reaches(rect, KEEP_OFF_WALLS);
                    let walls = buildings.iter().filter(walls).collect::<Vec<_>>();
                    let zones = clearings.iter().filter(|c| biome.exclude_zones && c.reaches(rect)).collect::<Vec<_>>();
                    let water = if biome.exclude_water { water.near(rect) } else { WaterMap::default() };
                    let under =
                        |x: f32, z: f32| water.level(f64::from(x), f64::from(z)).is_some_and(|y| f64::from(height(x, z)) < y - UNDER_WATER);
                    let off = |x: f32, z: f32| {
                        keep_off.blocked(x, z)
                            || zones.iter().any(|c| c.holds(x, z))
                            || walls.iter().any(|b| b.holds(x, z, KEEP_OFF_WALLS))
                            || under(x, z)
                    };
                    let made = match &a.strength {
                        Some(s) => wce_tile::biomes::generate_painted(biome, sets, &s.mask, *block, &height, &off, a.seed),
                        None => wce_tile::biomes::generate(biome, sets, &a.points, &height, &off, a.seed),
                    };
                    for (kind, list) in [
                        ("VEGETATION_INSTANCE", &made.trees),
                        ("VEGETATION_INSTANCE", &made.bushes),
                        ("VEGETATION_INSTANCE", &made.undergrowth),
                        ("BUILDING_INSTANCE", &made.rocks),
                    ] {
                        for p in list {
                            let at = Double3::new(f64::from(p.x) * unit, f64::from(p.y) * unit, f64::from(p.z) * unit);
                            let Some(text) = item_text(kind, &p.key, at, p.scale, p.yaw, unit) else { continue };
                            items.push(BiomeItem::new(a.elem, text, [at.x, at.y, at.z]));
                        }
                    }
                }

                out.push((*signature, items));
            }

            out
        })
    }

    fn biome_ground_now(&self) -> Arc<BiomeGround> {
        let p = &self.project;
        let mpp = (p.mpp_x(), p.mpp_z());
        let fields = p.height.as_ref().map(|hf| wce_tile::texture_rules::Fields::from_height_field(hf, mpp, self.unit()));
        let (keep_off, buildings) = (self.keep_off_with(vec![]), self.building_footprints());
        Arc::new(BiomeGround { fields, keep_off, buildings, water: self.water_map(), clearings: self.clearings() })
    }

    /// The real buildings from above: the tile's and those its building splines lay. One whose model is not known yet is a point.
    fn building_footprints(&self) -> Vec<Building> {
        let mut out = self
            .real_building_elems(true)
            .into_iter()
            .map(|e| {
                let world = self.world_matrix(e);
                let (lo, hi) = self.model_of(e).filter(|m| m.ok && m.resolved).map_or_else(Default::default, |m| (m.bmin, m.bmax));
                Building([(lo.x, lo.z), (hi.x, lo.z), (hi.x, hi.z), (lo.x, hi.z)].map(|(x, z)| {
                    let p = world.transform_point(wce_foundation::math::Float3::new(x, 0.0, z));
                    (p.x, p.z)
                }))
            })
            .collect::<Vec<_>>();
        out.extend(self.building_spline_corners().into_iter().map(Building));
        out
    }

    /// What is kept off by all that is laid: `buildings` (circles), the roads' texture.
    pub(super) fn keep_off_with(&self, buildings: Vec<[f64; 3]>) -> KeepOff {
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
        KeepOff { buildings, roads }
    }

    /// The areas' contents in the viewport: those of the areas made again (or renumbered) only, the others' entities stay.
    pub(super) fn show_biome_items(&mut self, scene: &mut RenderScene) {
        let mut parts = std::mem::take(&mut self.biome_parts);
        self.show_parts(&mut parts, scene);
        self.biome_parts = parts;
    }

    /// The scene was cleared: every area's and water's contents shown again.
    pub(super) fn biome_view_cleared(&mut self) {
        self.pop_in.placed = None;
        self.biome_parts.cleared();
        self.shore_parts.cleared();
    }

    /// The areas' contents, in the scene's order of the areas.
    pub(super) fn biome_items(&self) -> impl Iterator<Item = &BiomeItem> {
        self.biome_parts.items()
    }

    /// The tilt an area's item stands at: a tree's to the ground, a rock's none (it is in its text).
    pub(super) fn item_tilt(&self, item: &BiomeItem) -> Float4x4 {
        if !item.is_plant() {
            return Float4x4::IDENTITY;
        }

        let unit = self.unit();
        self.terrain_tilt((item.position[0] / unit) as f32, (item.position[2] / unit) as f32)
    }

    /// An area's item in the viewport at its `tilt`, locked (it is the area's, not tile.ted's): its entities, added in a row.
    pub(super) fn show_item(
        &self,
        scene: &mut RenderScene,
        item: &BiomeItem,
        tilt: &Float4x4,
        source: SourceRef,
    ) -> std::ops::Range<EntityId> {
        let unit = self.unit();
        let [x, y, z] = item.position;
        let first = scene.next_id();
        for (local, payload) in self.preview_payloads(&item.text) {
            let mut world = local;
            world.m[0][3] += (x / unit) as f32;
            world.m[1][3] += (y / unit) as f32;
            world.m[2][3] += (z / unit) as f32;
            world = self.on_context_lf(world);
            // A tree as the game draws it (as the tree list's): tilted about its foot to the ground, its untilted matrix in POSITION5..7 so
            // that the shaders keep the trunk upright and only the roots follow the slope.
            let (world, payload) = match payload {
                Payload::MeshInstance(mi) if item.is_plant() => {
                    let foot = wce_foundation::math::Float3::new(world.m[0][3], world.m[1][3], world.m[2][3]);
                    let [p5, p6, p7] = super::vegetation::untilted_rows(&world);
                    let tilted = wce_foundation::math::translation(foot) * *tilt * wce_foundation::math::translation(foot * -1.0) * world;
                    (tilted, Payload::MeshInstance(MeshInstance { p5, p6, p7, ..mi }))
                }
                payload => (world, payload),
            };
            let id = scene.add(self.layer, world, payload, source);
            if let Some(en) = scene.find_mut(id) {
                en.locked = true;
            }
        }

        first..scene.next_id()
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

        if self.is_rome2() {
            wce_tile::new_instances::rome2_burn_amounts(&mut scene, layer);
        }

        Ok(scene.save())
    }

    /// Each area's contents as made: its element and the signature of what they were made from (which were made again).
    #[must_use]
    pub fn biome_parts_made(&self) -> Vec<(usize, u64)> {
        self.biome_parts.made()
    }

    /// How many trees, plants and rocks the areas hold now.
    #[must_use]
    pub fn biome_item_counts(&self) -> (usize, usize) {
        let trees = self.biome_items().filter(|i| i.is_plant()).count();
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
        let inside = Biome { edge: 0.0, ..self.as_generated(biome.clone()) };
        let made = wce_tile::biomes::generate(&inside, &self.biome_resolved(&inside, sets), &poly, &|_, _| 0.0, &|_, _| false, 7);
        let unit = self.unit();
        let mut out = vec![];
        for (kind, list) in [
            ("VEGETATION_INSTANCE", &made.trees),
            ("VEGETATION_INSTANCE", &made.bushes),
            ("VEGETATION_INSTANCE", &made.undergrowth),
            ("BUILDING_INSTANCE", &made.rocks),
        ] {
            for p in list {
                let at = Double3::new(f64::from(p.x) * unit, 0.0, f64::from(p.z) * unit);
                let Some(text) = item_text(kind, &p.key, at, p.scale, p.yaw, unit) else { continue };
                for (local, payload) in self.item_parts(&text) {
                    let mut world = local;
                    world.m[0][3] += p.x;
                    world.m[1][3] += p.y;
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
        // A building's scale (a biome's rock sizes) only when it is not 1: the game applies it with twdll's building scale.
        if scale != 1.0 {
            text = with_root_attr(&text, "scale", &scale.to_string());
        }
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

    /// The areas' contents made now, waiting for those being made (an export; scripts).
    pub fn finish_biomes(&mut self) {
        let version = self.history.version();
        let t = self.tile_mut();
        t.history_version = version;
        t.refresh_biomes(true);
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
        let mut used = self.tile().biome_areas().into_iter().map(|a| a.biome).collect::<std::collections::HashSet<_>>();
        used.extend(self.tile().used_shore_biomes());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rock_carries_its_size_only_when_it_has_one() {
        let scale = |s: f32| {
            let text = item_text("BUILDING_INSTANCE", "gaul_rock_01", Double3::new(1.0, 2.0, 3.0), s, 0.0, 1.0).unwrap();
            let sc = TedScene::parse_any(text).unwrap();
            sc.scale(0)
        };
        assert_eq!(scale(1.0), None, "a rock at its model's size has no scale");
        assert_eq!(scale(1.25), Some(Double3::new(1.25, 1.25, 1.25)));
    }

    /// The rocks' base outlines (`wce_tile::rock_plants`) turn as the rocks drawn do.
    #[test]
    fn a_rocks_base_turns_with_the_rock() {
        let text = item_text("BUILDING_INSTANCE", "k", Double3::ZERO, 1.0, 30.0, 1.0).unwrap();
        let scene = TedScene::parse_any(text).unwrap();
        let root = (0..scene.doc().elements().len()).find(|&e| scene.doc().elements()[e].parent.is_none()).unwrap();
        let at = wce_tile::world_transform::world_transform(&scene, root).rotation * Double3::new(3.0, 0.0, 1.0);
        let (x, z) = wce_tile::rock_plants::turned((3.0, 1.0), 30.0);
        assert!((f64::from(x) - at.x).abs() < 1e-4 && (f64::from(z) - at.z).abs() < 1e-4, "{x} {z} for {at:?}");
    }

    #[test]
    fn a_building_is_kept_off_by_its_walls_not_by_a_circle_round_it() {
        // A wall 40 m long and 2 m deep, turned 30 degrees.
        let (s, c) = 30f32.to_radians().sin_cos();
        let at = |x: f32, z: f32| (100.0 + x * c + z * s, 100.0 + z * c - x * s);
        let wall = super::Building([at(-20.0, -1.0), at(20.0, -1.0), at(20.0, 1.0), at(-20.0, 1.0)]);
        let holds = |x: f32, z: f32| {
            let p = at(x, z);
            wall.holds(p.0, p.1, 2.0)
        };
        assert!(holds(0.0, 0.0) && holds(19.0, 2.5) && holds(-21.5, 0.0), "in it, by its side, by its end");
        assert!(!holds(0.0, 3.5) && !holds(10.0, -8.0) && !holds(23.0, 0.0), "the ground beside it is free");
        assert!(!wall.reaches([0.0, 0.0, 70.0, 200.0], 2.0) && wall.reaches([90.0, 90.0, 110.0, 110.0], 2.0));
        assert!(super::Building([(5.0, 5.0); 4]).holds(6.0, 5.0, 2.0), "one whose model is not known: round its place");
    }
}
