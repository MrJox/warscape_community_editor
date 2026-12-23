//! What the renderer draws, laid out for the CPU cache and for the GPU's instancing: every mesh or terrain-patch entity is one *item* in
//! parallel arrays (bounding sphere, world matrix, model, flags), and each distinct mesh at each LOD is a *batch*. A view (the camera, a
//! shadow cascade, an environment cube face) culls the items in parallel (frustum, screen size, LOD by distance) and sorts the survivors
//! by batch; the renderer then writes one instance buffer per view and issues one instanced draw per visible batch.

use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4, cross, dot, length};
use wce_foundation::wce_prof;
use wce_scene::camera::Camera;
use wce_scene::render_scene::{DEFAULT_INSTANCE_PARAMS, EntityId, FactionColours};

use crate::model_cache::{GpuMesh, GpuModel, MeshKind, RigidInstance};

/// A plane; inside is dot(n, p) + d >= 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane {
    pub n: [f32; 3],
    pub d: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frustum {
    pub p: [Plane; 6],
}

impl Frustum {
    /// The planes of a D3D clip volume (x, y in -w..w, z in 0..w) from a view-projection matrix in this code base's convention
    /// (clip = M * p).
    pub fn from_view_projection(vp: &Float4x4) -> Self {
        // s * rows[k] + rows[r], or just rows[r] without k.
        let row = |r: usize, s: f32, k: Option<usize>| {
            let v: [f32; 4] = std::array::from_fn(|c| vp.m[r][c] + k.map_or(0.0, |k| s * vp.m[k][c]));
            Plane { n: [v[0], v[1], v[2]], d: v[3] }
        };

        let mut f = Self {
            p: [
                row(3, 1.0, Some(0)),  // left: w + x >= 0
                row(3, -1.0, Some(0)), // right: w - x >= 0
                row(3, 1.0, Some(1)),  // bottom: w + y >= 0
                row(3, -1.0, Some(1)), // top: w - y >= 0
                row(2, 0.0, None),     // near: z >= 0 (D3D)
                row(3, -1.0, Some(2)), // far: w - z >= 0
            ],
        };

        for pl in &mut f.p {
            let l = (pl.n[0] * pl.n[0] + pl.n[1] * pl.n[1] + pl.n[2] * pl.n[2]).sqrt();
            if l > 0.0 {
                pl.n[0] /= l;
                pl.n[1] /= l;
                pl.n[2] /= l;
                pl.d /= l;
            }
        }

        f
    }

    /// The volume without its near plane (open towards the eye): a shadow cascade's culling, whose casters past the light box's sunward
    /// face are drawn with their depth clamped (`States::rs_shadow`).
    pub fn without_near(mut self) -> Self {
        self.p[4] = Plane { n: [0.0; 3], d: 1.0 };
        self
    }

    /// If a sphere is completely outside.
    pub fn outside(&self, c: &[f32], r: f32) -> bool {
        self.p.iter().any(|pl| pl.n[0] * c[0] + pl.n[1] * c[1] + pl.n[2] * c[2] + pl.d < -r)
    }
}

/// Where a caster stands for its shadow to fall on what one shadow cascade shows: the slice of the view the cascade serves, drawn out
/// towards the sun without end. The cascade's light box holds far more, and what stands there casts on nothing that reads the cascade
/// (the shaders choose a pixel's cascade by its view depth).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShadowReach {
    planes: Vec<Plane>,

    /// The slice's faces a shadow comes in by: one that ends before them casts nothing there.
    entries: Vec<Plane>,
    light: Float3,

    /// The height nothing is seen under (`above`): the shadows end there.
    floor: Option<f32>,
}

impl ShadowReach {
    /// `corners`: the slice's, relative to `eye` (bit 0 right, bit 1 up, bit 2 the far end); `light`: the direction the light travels.
    pub fn new(corners: &[Float3; 8], light: Float3, eye: Float3) -> Self {
        // Each face's corners; the faces either side of an edge.
        const FACES: [[usize; 4]; 6] = [[0, 2, 4, 6], [1, 3, 5, 7], [0, 1, 4, 5], [2, 3, 6, 7], [0, 1, 2, 3], [4, 5, 6, 7]];
        let middle = corners.iter().fold(Float3::default(), |a, &p| a + p) * 0.125;
        let plane = |at: Float3, n: Float3| {
            let long = length(n);
            (long > 1e-12).then(|| {
                let n = n * (if dot(n, middle - at) < 0.0 { -1.0 } else { 1.0 } / long);
                Plane { n: [n.x, n.y, n.z], d: -dot(n, at + eye) }
            })
        };
        // The face's diagonals: the widest its corners give.
        let faces = FACES.map(|f| {
            let [a, b, c, d] = f.map(|k| corners[k]);
            plane((a + b + c + d) * 0.25, cross(d - a, c - b))
        });
        // Going towards the sun from inside never crosses these.
        let kept = faces.map(|p| p.is_some_and(|p| p.n[0] * light.x + p.n[1] * light.y + p.n[2] * light.z <= 0.0));

        let mut planes: Vec<Plane> = faces.iter().zip(kept).filter_map(|(p, k)| p.filter(|_| k)).collect();
        for a in 0..8_usize {
            for bit in [1, 2, 4] {
                let b = a | bit;
                let mut sides = (0..6).filter(|&f| FACES[f].contains(&a) && FACES[f].contains(&b));
                if b != a
                    && let (Some(f), Some(g)) = (sides.next(), sides.next())
                    && kept[f] != kept[g]
                {
                    planes.extend(plane(corners[a], cross(corners[b] - corners[a], light)));
                }
            }
        }

        let entries = faces.iter().zip(kept).filter_map(|(p, k)| p.filter(|_| !k)).collect();
        Self { planes, entries, light, floor: None }
    }

    /// With nothing to see under a height.
    pub fn above(self, floor: Option<f32>) -> Self {
        Self { floor, ..self }
    }

    /// If the shadow of everything in a sphere, none of it higher than `top`, is completely outside.
    pub fn outside(&self, c: &[f32; 3], r: f32, top: f32) -> bool {
        let before = |planes: &[Plane], c: &[f32; 3]| planes.iter().any(|pl| pl.n[0] * c[0] + pl.n[1] * c[1] + pl.n[2] * c[2] + pl.d < -r);
        before(&self.planes, c)
            || self.floor.filter(|_| self.light.y < -0.01).is_some_and(|floor| {
                let l = self.light;
                let way = ((top - floor) / -l.y).max(0.0);
                before(&self.entries, &[c[0] + l.x * way, c[1] + l.y * way, c[2] + l.z * way])
            })
    }
}

/// The first three rows of a world matrix.
pub type Mat34 = [[f32; 4]; 3];

const CASTS_SHADOW: u8 = 1;
const LOD: u8 = 2;
const PARAMS: u8 = 4;

/// An item whose entity went: culling skips it, `add` fills its slot again.
const DEAD: u8 = 8;

/// The item is a map context's (the neighbour tiles around the open one), not the battle's own.
const CONTEXT: u8 = 16;

/// The item is a campaign map's prop (`CAMPAIGN_PROP_LAYER`): drawn by [`CampaignTrees::prop_drawn`].
const CAMPAIGN_PROP: u8 = 32;

/// Cull chunk size.
const GRAIN: usize = 2048;

struct ModelEntry {
    centre: Float3,
    bmin: Float3,
    bmax: Float3,
    radius: f32,

    /// Per LOD; +inf for the last.
    lod_distance: Vec<f32>,

    /// lod_first[l]..lod_first[l + 1] index lod_batch.
    lod_first: Vec<u32>,

    /// Batch ids.
    lod_batch: Vec<u32>,

    /// The last LOD before a tree's billboard, the coarsest an orthographic view takes: seen straight down a billboard is a line.
    last_solid: usize,

    /// The engine's model type (`GpuModel::material`) for the quality options' LOD switching.
    material: u16,

    /// A campaign map's vegetation (every mesh `MeshKind::CampaignVegetation`): whether a grass model ([`CampaignTrees`]).
    campaign_vegetation: Option<bool>,

    /// The LOD it is drawn at whatever the distance ([`DrawSet::show_lod`]).
    shown_lod: Option<usize>,
}

/// One model drawn at one LOD whatever its distance and size: to look at the LOD.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownLod {
    pub model: String,

    /// Past the model's last LOD: its last.
    pub lod: usize,
}

impl ShownLod {
    /// The LOD to draw a model at, of `lods`; `None`: not this model.
    pub(crate) fn of(&self, path: &str, lods: usize) -> Option<usize> {
        (crate::model_cache::file_key(&self.model) == crate::model_cache::file_key(path)).then(|| self.lod.min(lods.saturating_sub(1)))
    }
}

/// The LODs drawn whatever the distance: one model's, and every other's. A model with fewer LODs shows its last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LodChoice {
    pub one: Option<ShownLod>,
    pub all: Option<usize>,
}

impl LodChoice {
    /// The LOD to draw a model at, of `lods`; `None`: by its distance.
    pub(crate) fn of(&self, path: &str, lods: usize) -> Option<usize> {
        let one = self.one.as_ref().and_then(|s| s.of(path, lods));
        one.or_else(|| self.all.map(|lod| lod.min(lods.saturating_sub(1))))
    }
}

/// A batch: a mesh of a model at one LOD (0 is the model's own meshes).
#[derive(Clone, Debug)]
struct Batch {
    model: Arc<GpuModel>,
    lod: usize,
    mesh: usize,

    /// Its instances are burning: the G-buffer pass draws them with their material's fire shader.
    burning: bool,

    /// Its instances are faded (opacity below 1): drawn by the blended forward pass, not the G-buffer's.
    faded: bool,

    /// Its instances' material masks' colours (`MeshInstance::faction_colours`); none: white.
    colours: Option<FactionColours>,
}

/// A model's batches' key: the model, burning, faded, and its colours' bits and whether on flags only (none: white).
type ModelKey = (usize, bool, bool, Option<([u32; 12], bool)>);

fn colour_bits(c: &FactionColours) -> ([u32; 12], bool) {
    (std::array::from_fn(|i| c.colours[i / 3][i % 3].to_bits()), c.flags_only)
}

/// One view's request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub frustum: Frustum,
    pub eye: Float3,

    /// The one distance LODs and [`Self::min_ratio`] go by in an orthographic view ([`ortho_distance`]), which takes no billboards;
    /// `None`: each item's from the eye.
    pub distance: Option<f32>,

    /// Only items that cast shadows.
    pub shadow: bool,

    /// Multiplies the LOD distances (below 1: coarser sooner).
    pub lod_scale: f32,

    /// LOD items with radius / distance below this are skipped (too small to see).
    pub min_ratio: f32,

    /// LOD items with a smaller radius are skipped (shadow texels).
    pub min_radius: f32,

    /// Items farther than this (their sphere's nearest point) are skipped; 0: no limit.
    pub max_distance: f32,

    /// The quality options' levels that switch LODs off.
    pub quality: LodQuality,

    /// Skip the map context's items (`mark_context`).
    pub no_context: bool,

    /// A campaign map's view: its vegetation's LODs and far cut as the engine's ([`CampaignTrees`]).
    pub campaign_trees: Option<CampaignTrees>,
}

/// How a campaign map's vegetation (`MeshKind::CampaignVegetation` models) is chosen, as the engine's: the distance is the depth along
/// the view, `max(0, (p - eye) . forward)`, times `(1 - tree_lod_scaler) q / 4 + tree_lod_scaler` (`tree_lod_scaler` 1.35, q the trees
/// quality 0 .. 3; `RIGID_SCENE_NODE_V2::add_campaign_vegetation_instance`); a tree's LODs switch at `campaign_tree_lod0..3_distance`
/// (30, 60, 90, 120) times the quality's scalar (0.25 .. 1), its last at 10 000 (`campaign_tree_always_draw_last_lod`); a grass model
/// (its path names grass) has one, to 60 (`RIGID_NODE_ENTRY_V2::adjust_for_quality`); none past either is drawn. Nothing wholly behind
/// the plane `clipping_plane_distance` (120) ahead of the eye is drawn (`CAMPAIGN_VIEW::distance_clipping_plane`, per node of the map's
/// quadtree in the game: here per item).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CampaignTrees {
    /// The camera's forward direction (scene).
    pub forward: Float3,

    /// Campaign world units per scene unit.
    pub units: f32,

    /// `gfx_tree_quality` (0 .. 3).
    pub quality: i32,

    /// `gfx_building_quality` (0 .. 3): the props' reach.
    pub building_quality: i32,
}

/// `campaign_props_max_distance`, and its scale by the building quality (`CAMPAIGN_PROP_DISPLAY::calculate_max_distance_squared`).
const CAMPAIGN_PROPS_MAX_DISTANCE: f32 = 60.0;
const CAMPAIGN_PROPS_QUALITY_SCALE: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

const CAMPAIGN_TREE_LOD: [f32; 4] = [30.0, 60.0, 90.0, 120.0];
const CAMPAIGN_TREE_LAST_LOD: f32 = 10_000.0;
const CAMPAIGN_GRASS_LOD: f32 = 60.0;
const CAMPAIGN_TREE_LOD_SCALER: f32 = 1.35;
const CAMPAIGN_CLIPPING_PLANE: f32 = 120.0;

impl CampaignTrees {
    /// Whether a campaign prop at `origin` (its matrix's translation, scene) with `radius` (its bounds' half-diagonal, scaled; scene) is
    /// drawn from `eye` (`CAMPAIGN_PROP_DISPLAY::update_props_from_list`): a large one (radius over 1 world unit) always, else within
    /// `campaign_props_max_distance` 60 world units of the eye (in 3D) times the building quality's scale (0.25 .. 1). The shroud's
    /// part is the terrain tool's (only explored props are in the scene), the far plane the same as the trees'.
    fn prop_drawn(&self, eye: Float3, origin: Float3, centre: Float3, radius: f32) -> bool {
        let r = radius * self.units;
        if dot(centre - eye, self.forward) * self.units - r > CAMPAIGN_CLIPPING_PLANE {
            return false;
        }

        let reach = CAMPAIGN_PROPS_MAX_DISTANCE * CAMPAIGN_PROPS_QUALITY_SCALE[self.building_quality.clamp(0, 3) as usize];
        r > 1.0 || length(origin - eye) * self.units <= reach
    }

    /// The LOD of a campaign vegetation model with `lods` levels (`grass`: a grass model) for an item at `centre` with `radius` (scene),
    /// seen from `eye`; none: not drawn.
    fn lod(&self, eye: Float3, centre: Float3, radius: f32, lods: usize, grass: bool) -> Option<usize> {
        let ahead = dot(centre - eye, self.forward) * self.units;
        if ahead - radius * self.units > CAMPAIGN_CLIPPING_PLANE {
            return None;
        }

        let q = self.quality.clamp(0, 3);
        let d = ahead.max(0.0) * ((1.0 - CAMPAIGN_TREE_LOD_SCALER) * q as f32 * 0.25 + CAMPAIGN_TREE_LOD_SCALER);
        if grass {
            return (d < CAMPAIGN_GRASS_LOD).then_some(0);
        }

        let scalar = (q + 1) as f32 * 0.25;
        let last = lods.max(1) - 1;
        (0..=last).find(|&l| {
            let reach = if l == last {
                CAMPAIGN_TREE_LAST_LOD
            } else {
                CAMPAIGN_TREE_LOD.get(l).copied().unwrap_or(CAMPAIGN_TREE_LAST_LOD) * scalar
            };
            d < reach
        })
    }
}

/// The quality options' LOD rules in battle (docs/re/graphics_options.md).
///
/// Attila and Thrones of Britannia switch a model's first LODs off (Attila's fn 0x1180c370 and fn 0x11841280, Thrones of Britannia's the
/// same): `off` holds gfx_building_quality, gfx_unit_quality and gfx_tree_quality, `None` when no LOD is off (the highest levels).
///
/// Rome 2 instead sets a building's LOD distances from its own table (fn 0x114dfc60, `battle_building_lod0_distance` ..
/// `battle_building_lod4_distance`) with the first three scaled by the building level's `lod_multiplier_for_*`: `rome2_building` holds
/// that multiplier. The file's distances are not used then.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LodQuality {
    pub off: Option<[i32; 3]>,
    pub rome2_building: Option<f32>,
}

/// Rome 2's `battle_building_lod0_distance` .. `battle_building_lod4_distance` defaults (registered at 0x100c7e50 ..).
pub const ROME2_BUILDING_LOD_DISTANCE: [f32; 5] = [100.0, 200.0, 300.0, 600.0, 10000.0];

/// Rome 2's `lod_multiplier_for_low` .. `lod_multiplier_for_extreme` defaults, by gfx_building_quality level.
pub const ROME2_LOD_MULTIPLIER: [f32; 6] = [0.25, 0.25, 0.35, 0.5, 2.0, 3.0];

impl LodQuality {
    /// The LODs switched off for a model of this type with `n` LODs: a range of LOD indices (the last LOD always stays).
    pub fn off(&self, material: u16, n: usize) -> std::ops::Range<usize> {
        let Some([building, unit, tree]) = self.off else { return 0..0 };
        let last = n.saturating_sub(1);

        // The level a model's type takes (fn 0x11841280, battle) and the pass's numbers for it: (first kept when spared, end of the run,
        // start of the run) as uVar6, uVar5, uVar3 of fn 0x1180c370.
        let (spare, end, start) = match material {
            0x47 | 0x48 => (
                0,
                match building {
                    0 => 2,
                    1 => 1,
                    _ => 0,
                },
                0,
            ),
            0x49 | 0x4a | 0x4b | 0x6c => (0, usize::from(unit == 0), 0),
            0x5b | 0x5c | 0x6e | 0x6f => (0, usize::from(tree == 0), 0),
            0x6b if building == 0 => (0, 1, 0),
            0x6b => (1, 2, 1),
            _ => return 0..0,
        };

        let first = if spare < last { start } else { last };
        first..end.min(last).max(first)
    }

    /// A LOD's switch distance: Rome 2's building table when set (the last LOD stays to any distance), else the file's.
    ///
    /// ASSUMPTION: Rome 2 gives every placed model the building type (0x49: its scene's building nodes; the type is the node's, not the
    /// file's material). At levels 4 and 5 (`battle_building_fix_lod_range`) the engine takes a LOD's table entry by its meshes' +0xa8,
    /// read here as the LOD's own index. Not modelled: `battle_building_no_draw_*` (the last LOD hidden past 200 x the model's size when
    /// the building has no name).
    pub fn distance(&self, lod: usize, file: &[f32]) -> f32 {
        match self.rome2_building {
            Some(_) if lod + 1 >= file.len() => f32::INFINITY,
            Some(m) => ROME2_BUILDING_LOD_DISTANCE[lod.min(4)] * if lod < 3 { m } else { 1.0 },
            None => file[lod],
        }
    }
}

/// The distance everything in an orthographic view is taken to be at when what is too small to draw is skipped and levels of detail are
/// picked (`None`: a perspective projection): where the game's battle camera shows as much ground. How large a thing is on the screen
/// depends there on the view's height alone, not on how far the eye is from it.
pub fn ortho_distance(proj: &Float4x4) -> Option<f32> {
    // The last row of an orthographic projection is (0, 0, 0, 1), of a perspective one (0, 0, 1, 0).
    (proj.m[3][3] > 0.5).then(|| 1.0 / (proj.m[1][1] * (Camera::default().fov_y * 0.5).tan()))
}

impl Default for View {
    /// As the C++ default: LOD distances unscaled.
    fn default() -> Self {
        Self {
            frustum: Frustum::default(),
            eye: Float3::default(),
            distance: None,
            shadow: false,
            lod_scale: 1.0,
            min_ratio: 0.0,
            min_radius: 0.0,
            max_distance: 0.0,
            quality: LodQuality::default(),
            no_context: false,
            campaign_trees: None,
        }
    }
}

/// What a view sees, grouped by batch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visible {
    /// Per batch: the first instance and the number of instances.
    pub start: Vec<u32>,
    pub count: Vec<u32>,

    /// The batches with instances, ascending.
    pub active: Vec<u32>,

    /// The item of every instance, grouped by batch.
    pub order: Vec<u32>,

    /// The batch of every instance.
    pub batch_of: Vec<u32>,
}

impl Visible {
    pub fn instances(&self) -> usize {
        self.order.len()
    }
}

/// The items and batches of a scene.
#[derive(Default)]
pub struct DrawSet {
    // Items, as a structure of arrays.
    sphere: Vec<f32>,
    model: Vec<u32>,
    flags: Vec<u8>,
    world: Vec<Mat34>,
    params_index: Vec<u32>,
    params: Vec<f32>,
    entity: Vec<EntityId>,

    /// The dead items' slots, and their parameters'.
    free: Vec<u32>,
    free_params: Vec<u32>,

    // Models and batches.
    models: Vec<ModelEntry>,
    /// (Model address, burning, faded, colours) -> model index; the batches keep the models alive, so an address stays unique. The burning and the
    /// faded instances of a model, and each set of colours, have batches of their own.
    model_of: HashMap<ModelKey, u32>,
    batch: Vec<Batch>,
    lod_choice: LodChoice,

    /// The culled instances of a batch in an order of their own (where they stand), not the items' (fixed-step renders: a streamed map's
    /// chunks reach the scene in another order every run, and the trees' instances were drawn in it: movies differed between runs).
    pub stable: bool,

    /// The tree billboards' burn (POSITION7.x) is 0 (Three Kingdoms), not what a list tree's branches and leaves have there.
    pub unburnt_billboards: bool,

    /// Every instance is drawn solid (Three Kingdoms: its blended shader knows no opacity but the texture's, and its tiles have none for
    /// an object).
    pub never_faded: bool,
}

/// Whether instance parameters (POSITION4..7) fade the instance: POSITION4.w is round(opacity * 1000) plus a fraction, as the engine
/// packs it; below 1000 the engine files the piece for the blended forward shaders (render flag 0x2000, docs/re/buildings.md).
pub fn faded(params: &[f32; 16]) -> bool {
    params[3].floor() < 1000.0
}

/// The largest squared length of the rotation-scale columns of a world matrix.
fn max_scale2(world: &Float4x4) -> f32 {
    (0..3).fold(0.0f32, |s2, col| {
        s2.max(world.m[0][col] * world.m[0][col] + world.m[1][col] * world.m[1][col] + world.m[2][col] * world.m[2][col])
    })
}

impl DrawSet {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn reserve(&mut self, n: usize) {
        self.sphere.reserve(n * 4);
        self.model.reserve(n);
        self.flags.reserve(n);
        self.world.reserve(n);
        self.params_index.reserve(n);
        self.entity.reserve(n);
    }

    /// Draws models at LODs of choice (the default: every model by its distance).
    pub fn show_lod(&mut self, choice: &LodChoice) {
        if self.lod_choice == *choice {
            return;
        }

        self.lod_choice.clone_from(choice);
        for me in &mut self.models {
            let model = me.lod_batch.first().map(|&b| &self.batch[b as usize].model);
            me.shown_lod = model.and_then(|m| choice.of(&m.path, m.lods.len() + 1));
        }
    }

    /// The live items.
    pub fn items(&self) -> usize {
        self.model.len() - self.free.len()
    }

    /// The items' slots, the dead ones too.
    fn slots(&self) -> usize {
        self.model.len()
    }

    /// The dead items (their slots wait for new ones; `compact` drops them).
    pub fn dead(&self) -> usize {
        self.free.len()
    }

    /// Kills an item (its entity went): a removal costs its own items, not a pass over the set (a map context streams chunks of 10 000 in
    /// and out of a set of 150 000).
    pub fn kill(&mut self, item: u32) {
        let i = item as usize;
        if i < self.flags.len() && self.flags[i] & DEAD == 0 {
            if self.flags[i] & PARAMS != 0 {
                self.free_params.push(self.params_index[i]);
            }

            self.flags[i] = DEAD;
            self.entity[i] = 0;
            self.free.push(item);
        }
    }

    /// Drops the dead items; returns each old item's new index (`u32::MAX` for the dropped ones).
    pub fn compact(&mut self) -> Vec<u32> {
        self.remove_items(|_| false)
    }

    pub fn batches(&self) -> usize {
        self.batch.len()
    }

    pub fn models(&self) -> usize {
        self.models.len()
    }

    pub fn entity(&self, item: u32) -> EntityId {
        self.entity[item as usize]
    }

    pub fn batch_mesh(&self, batch: u32) -> &GpuMesh {
        let b = &self.batch[batch as usize];
        if b.lod == 0 { &b.model.meshes[b.mesh] } else { &b.model.lods[b.lod - 1].meshes[b.mesh] }
    }

    /// Whether a batch's instances are burning.
    pub fn batch_burning(&self, batch: u32) -> bool {
        self.batch[batch as usize].burning
    }

    /// A batch's instances' material masks' colours (none: white).
    pub fn batch_colours(&self, batch: u32) -> Option<&FactionColours> {
        self.batch[batch as usize].colours.as_ref()
    }

    /// Whether a batch's instances are faded (opacity below 1, [`faded`]).
    pub fn batch_faded(&self, batch: u32) -> bool {
        self.batch[batch as usize].faded
    }

    fn model_index(&mut self, m: &Arc<GpuModel>, burning: bool, faded: bool, colours: Option<&FactionColours>) -> u32 {
        let key = (Arc::as_ptr(m) as usize, burning, faded, colours.map(colour_bits));
        if let Some(&index) = self.model_of.get(&key) {
            return index;
        }

        let mut me = ModelEntry {
            centre: (m.bmin + m.bmax) * 0.5,
            bmin: m.bmin,
            bmax: m.bmax,
            radius: length(m.bmax - m.bmin) * 0.5,
            lod_distance: vec![],
            lod_first: vec![],
            lod_batch: vec![],
            last_solid: m.lods.iter().take_while(|l| l.meshes.iter().all(|g| g.kind != MeshKind::TreeBillboard)).count(),
            material: m.material,
            campaign_vegetation: None,
            shown_lod: self.lod_choice.of(&m.path, m.lods.len() + 1),
        };
        let vegetation =
            std::iter::once(&m.meshes).chain(m.lods.iter().map(|l| &l.meshes)).flatten().all(|g| g.kind == MeshKind::CampaignVegetation);
        if vegetation && !m.meshes.is_empty() {
            me.campaign_vegetation = Some(m.path.to_lowercase().contains("grass"));
        }

        let lods = std::iter::once((&m.meshes, m.distance)).chain(m.lods.iter().map(|l| (&l.meshes, l.distance)));
        for (lod, (meshes, distance)) in lods.enumerate() {
            me.lod_first.push(me.lod_batch.len() as u32);
            for mesh in 0..meshes.len() {
                me.lod_batch.push(self.batch.len() as u32);
                self.batch.push(Batch { model: m.clone(), lod, mesh, burning, faded, colours: colours.copied() });
            }

            me.lod_distance.push(if distance > 0.0 { distance } else { f32::INFINITY });
        }

        me.lod_first.push(me.lod_batch.len() as u32);

        // The last LOD is used from there on.
        if let Some(last) = me.lod_distance.last_mut() {
            *last = f32::INFINITY;
        }

        let index = self.models.len() as u32;
        self.models.push(me);
        self.model_of.insert(key, index);
        index
    }

    /// Adds an item; `params` are POSITION4..7, `None` for the engine's defaults. Returns the item's index.
    pub fn add(
        &mut self,
        model: &Arc<GpuModel>,
        world: &Float4x4,
        params: Option<&[f32; 16]>,
        casts_shadow: bool,
        lod: bool,
        entity: EntityId,
    ) -> u32 {
        self.add_burning(model, world, params, casts_shadow, lod, false, None, entity)
    }

    /// `add`, burning or not (the fire shaders), with its material masks' colours (none: white).
    #[allow(clippy::too_many_arguments)]
    pub fn add_burning(
        &mut self,
        model: &Arc<GpuModel>,
        world: &Float4x4,
        params: Option<&[f32; 16]>,
        casts_shadow: bool,
        lod: bool,
        burning: bool,
        colours: Option<&FactionColours>,
        entity: EntityId,
    ) -> u32 {
        // A rope reads its POSITION4.w as its burn (`MODEL_ROPES_SUFFIX`), not as an opacity: never faded.
        let ropes = model.meshes.iter().all(|m| m.kind == MeshKind::Rope);
        let fades = !ropes && params.is_some_and(faded);
        // The G-buffer's alpha test reads the opacity too.
        let solid = params.filter(|_| fades && self.never_faded).map(|p| {
            let mut p = *p;
            p[3] = DEFAULT_INSTANCE_PARAMS[3];
            p
        });
        let params = solid.as_ref().or(params);
        let mi = self.model_index(model, burning, fades && solid.is_none(), colours);
        let me = &self.models[mi as usize];
        let c = world.transform_point(me.centre);
        let sphere = [c.x, c.y, c.z, me.radius * max_scale2(world).sqrt()];
        let mut f = if casts_shadow { CASTS_SHADOW } else { 0 } | if lod { LOD } else { 0 };
        let params_index = match params.filter(|p| **p != DEFAULT_INSTANCE_PARAMS) {
            Some(p) => {
                f |= PARAMS;
                if let Some(k) = self.free_params.pop() {
                    self.params[k as usize * 16..][..16].copy_from_slice(p);
                    k
                } else {
                    self.params.extend_from_slice(p);
                    (self.params.len() / 16 - 1) as u32
                }
            }

            None => 0,
        };

        // A dead item's slot, else a new one.
        let w = [world.m[0], world.m[1], world.m[2]];
        if let Some(item) = self.free.pop() {
            let i = item as usize;
            self.sphere[i * 4..i * 4 + 4].copy_from_slice(&sphere);
            (self.model[i], self.flags[i], self.world[i], self.params_index[i], self.entity[i]) = (mi, f, w, params_index, entity);
            return item;
        }

        let item = self.slots() as u32;
        self.sphere.extend(sphere);
        self.model.push(mi);
        self.world.push(w);
        self.params_index.push(params_index);
        self.flags.push(f);
        self.entity.push(entity);
        item
    }

    /// Drops the items of the entities `gone` names (the others keep their order); returns each old item's new index, `u32::MAX` for the
    /// dropped ones. The models and batches stay.
    pub fn remove_items(&mut self, gone: impl Fn(EntityId) -> bool) -> Vec<u32> {
        let n = self.slots();
        let mut remap = vec![u32::MAX; n];
        let mut to = 0usize;
        for (from, slot) in remap.iter_mut().enumerate() {
            if self.flags[from] & DEAD != 0 || gone(self.entity[from]) {
                continue;
            }

            if to != from {
                self.sphere.copy_within(from * 4..from * 4 + 4, to * 4);
                self.model[to] = self.model[from];
                self.flags[to] = self.flags[from];
                self.world[to] = self.world[from];
                self.params_index[to] = self.params_index[from];
                self.entity[to] = self.entity[from];
            }

            *slot = to as u32;
            to += 1;
        }

        self.sphere.truncate(to * 4);
        self.model.truncate(to);
        self.flags.truncate(to);
        self.world.truncate(to);
        self.params_index.truncate(to);
        self.entity.truncate(to);

        // The parameters of the items that stay, packed again.
        let mut params = Vec::with_capacity(self.params.len());
        for i in 0..to {
            if self.flags[i] & PARAMS != 0 {
                let at = self.params_index[i] as usize * 16;
                self.params_index[i] = (params.len() / 16) as u32;
                params.extend_from_slice(&self.params[at..at + 16]);
            }
        }

        self.params = params;
        self.free.clear();
        self.free_params.clear();
        remap
    }

    pub fn set_world(&mut self, item: u32, world: &Float4x4) {
        let me = &self.models[self.model[item as usize] as usize];
        let c = world.transform_point(me.centre);
        let at = item as usize * 4;
        self.sphere[at..at + 4].copy_from_slice(&[c.x, c.y, c.z, me.radius * max_scale2(world).sqrt()]);
        self.world[item as usize] = [world.m[0], world.m[1], world.m[2]];
    }

    /// An item's POSITION6 (its burn) and, for a tree (its POSITION7 is a matrix's row, 0 for another instance), the rest of its untilted
    /// rows; its batch stays, and another instance's POSITION5, which has its snow (`add_draws`).
    pub fn set_rows(&mut self, item: u32, p5: [f32; 4], p6: [f32; 4], p7: [f32; 4]) {
        let i = item as usize;
        if self.flags[i] & PARAMS == 0 {
            self.flags[i] |= PARAMS;
            self.params_index[i] = (self.params.len() / 16) as u32;
            self.params.extend_from_slice(&DEFAULT_INSTANCE_PARAMS);
        }

        let at = self.params_index[i] as usize * 16;
        self.params[at + 8..at + 12].copy_from_slice(&p6);
        if p7 != [0.0; 4] {
            self.params[at + 4..at + 8].copy_from_slice(&p5);
            self.params[at + 12..at + 16].copy_from_slice(&p7);
        }
    }

    /// The world matrix and model-space bounds of an item (the selection outline).
    pub fn item_box(&self, item: u32) -> Option<(Float4x4, Float3, Float3)> {
        let w = self.world.get(item as usize)?;
        let me = &self.models[self.model[item as usize] as usize];
        let mut world = Float4x4::IDENTITY;
        world.m[..3].copy_from_slice(w);
        Some((world, me.bmin, me.bmax))
    }

    /// The LOD an item uses seen from an eye (tests, statistics).
    pub fn lod_of(&self, item: u32, eye: Float3, lod_scale: f32) -> usize {
        let me = &self.models[self.model[item as usize] as usize];
        let s = &self.sphere[item as usize * 4..item as usize * 4 + 4];
        let (dx, dy, dz) = (s[0] - eye.x, s[1] - eye.y, s[2] - eye.z);
        let item_scale = if me.radius > 0.0 { s[3] / me.radius } else { 1.0 };
        let dist = (dx * dx + dy * dy + dz * dz).sqrt() / lod_scale / item_scale.max(1e-3);
        let last = me.lod_distance.len() - 1;
        let mut lod = 0;
        while lod < last && dist > me.lod_distance[lod] {
            lod += 1;
        }

        lod
    }

    /// Culls the items for a view and groups the survivors by batch. The same culled set always gives the same draw order.
    /// Marks an item as the map context's.
    pub fn mark_context(&mut self, item: u32) {
        if let Some(f) = self.flags.get_mut(item as usize) {
            *f |= CONTEXT;
        }
    }

    /// Marks an item as a campaign map's prop ([`CampaignTrees::prop_drawn`]).
    pub fn mark_campaign_prop(&mut self, item: u32) {
        if let Some(f) = self.flags.get_mut(item as usize) {
            *f |= CAMPAIGN_PROP;
        }
    }

    pub fn cull(&self, v: &View, out: &mut Visible) {
        self.cull_split(v, out, None);
    }

    /// As [`DrawSet::cull`], with the leaves (TreeLeaf batches) of the items whose centre is within a range of the eye (squared distances
    /// in the view's units, from `.1.0` to `.1.1`) grouped into `near.0` instead: the order-independent transparency's (gfx_alpha_blend).
    pub fn cull_split(&self, v: &View, out: &mut Visible, mut near: Option<(&mut Visible, (f32, f32))>) {
        wce_prof!("drawset.cull");
        let range = near.as_ref().map(|n| n.1);
        let (n, nb) = (self.slots(), self.batches());
        let chunk_pairs = (0..n.div_ceil(GRAIN))
            .into_par_iter()
            .map(|chunk| {
                let mut pairs = vec![];
                for i in chunk * GRAIN..((chunk + 1) * GRAIN).min(n) {
                    self.item_pairs(i, v, range, &mut pairs);
                }

                pairs
            })
            .collect::<Vec<_>>();

        Self::group(&chunk_pairs, nb, out, false);
        self.order_stably(out);
        if let Some((near, _)) = near.as_mut() {
            Self::group(&chunk_pairs, nb, near, true);
            self.order_stably(near);
        }
    }

    /// Each batch's instances by where they stand (then their world matrix and parameters), when the set is `stable`.
    fn order_stably(&self, vis: &mut Visible) {
        if !self.stable {
            return;
        }

        wce_prof!("drawset.order_stably");
        let key = |item: u32| {
            let i = item as usize;
            let s = &self.sphere[i * 4..i * 4 + 4];
            let at = self.params_index[i] as usize * 16;
            let params = if self.flags[i] & PARAMS != 0 { &self.params[at..at + 16] } else { &[][..] };
            (
                s.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                self.world[i].as_flattened().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                params.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            )
        };
        let ranges: Vec<(usize, usize)> =
            vis.active.iter().map(|&b| (vis.start[b as usize] as usize, vis.count[b as usize] as usize)).collect();
        for (first, n) in ranges {
            vis.order[first..first + n].par_sort_by_cached_key(|&item| key(item));
        }
    }

    /// As [`DrawSet::cull`], over these items only (in this order; items past the set or dead are skipped): a view of a few items (the
    /// selection outline's) costs them, not the whole set's cull.
    pub fn cull_items(&self, v: &View, items: &[u32], out: &mut Visible) {
        wce_prof!("drawset.cull_items");
        let n = self.slots();
        let mut pairs = vec![];
        for &i in items.iter().filter(|&&i| (i as usize) < n) {
            self.item_pairs(i as usize, v, None, &mut pairs);
        }

        Self::group(&[pairs], self.batches(), out, false);
        self.order_stably(out);
    }

    /// The (batch, item) pairs an item adds to a view: none when it is dead, not for the view, outside it or too small; else one per mesh of
    /// its LOD. Bit 63 files a leaf within `range` of the eye (squared) under `near` ([`DrawSet::cull_split`]).
    fn item_pairs(&self, i: usize, v: &View, range: Option<(f32, f32)>, pairs: &mut Vec<u64>) {
        let f = self.flags[i];
        if f & DEAD != 0 || (v.shadow && f & CASTS_SHADOW == 0) || (v.no_context && f & CONTEXT != 0) {
            return;
        }

        let s = &self.sphere[i * 4..i * 4 + 4];
        if v.frustum.outside(s, s[3]) {
            return;
        }

        if v.max_distance > 0.0 {
            let (dx, dy, dz) = (s[0] - v.eye.x, s[1] - v.eye.y, s[2] - v.eye.z);
            let reach = v.max_distance + s[3];
            if dx * dx + dy * dy + dz * dz > reach * reach {
                return;
            }
        }

        let me = &self.models[self.model[i] as usize];
        if f & CAMPAIGN_PROP != 0
            && let Some(ct) = v.campaign_trees
        {
            let w = &self.world[i];
            let origin = Float3::new(w[0][3], w[1][3], w[2][3]);
            if !ct.prop_drawn(v.eye, origin, Float3::new(s[0], s[1], s[2]), s[3]) {
                return;
            }
        }

        let mut lod = 0usize;
        if let (Some(grass), Some(ct)) = (me.campaign_vegetation, v.campaign_trees) {
            let lods = me.lod_first.len() - 1;
            let Some(l) = ct.lod(v.eye, Float3::new(s[0], s[1], s[2]), s[3], lods, grass) else { return };
            lod = l;
        } else if let Some(l) = me.shown_lod {
            lod = l;
        } else if f & LOD != 0 {
            let (dx, dy, dz) = (s[0] - v.eye.x, s[1] - v.eye.y, s[2] - v.eye.z);
            let dist = v.distance.unwrap_or_else(|| (dx * dx + dy * dy + dz * dz).sqrt());
            if s[3] < dist * v.min_ratio || s[3] < v.min_radius {
                return;
            }

            // LOD distances are the model's own units: a model drawn at another scale (tiles: 1 / unit) switches at the scaled
            // distances.
            let inv_scale = 1.0 / v.lod_scale.max(1e-3);
            let item_scale = if me.radius > 0.0 { s[3] / me.radius } else { 1.0 };
            let d = dist * inv_scale / item_scale.max(1e-3);
            let last = if v.distance.is_some() { me.last_solid } else { me.lod_distance.len() - 1 };

            // A LOD the quality options switched off is passed over (its distance 0, not enabled: the engine's selection).
            let off = v.quality.off(me.material, last + 1);
            while lod < last && (off.contains(&lod) || d > v.quality.distance(lod, &me.lod_distance)) {
                lod += 1;
            }
        }

        // Bit 63 files the pair under `near`.
        let close = range.is_some_and(|(lo, hi)| {
            let (dx, dy, dz) = (s[0] - v.eye.x, s[1] - v.eye.y, s[2] - v.eye.z);
            let d = dx * dx + dy * dy + dz * dz;
            lo <= d && d <= hi
        });

        for k in me.lod_first[lod]..me.lod_first[lod + 1] {
            let b = me.lod_batch[k as usize];
            let to_near = close && self.batch_mesh(b).kind == MeshKind::TreeLeaf;
            pairs.push((u64::from(to_near) << 63) | (u64::from(b) << 32) | i as u64);
        }
    }

    /// Groups the culled (batch, item) pairs filed under `near` (bit 63) or not by batch: a counting sort, chunks in order.
    fn group(chunk_pairs: &[Vec<u64>], nb: usize, out: &mut Visible, near: bool) {
        let mine = |p: &&u64| (**p >> 63 == 1) == near;
        let batch = |p: u64| ((p >> 32) & 0x7fff_ffff) as usize;
        out.count.clear();
        out.count.resize(nb, 0);
        for p in chunk_pairs.iter().flatten().filter(mine) {
            out.count[batch(*p)] += 1;
        }

        out.start.clear();
        out.start.resize(nb, 0);
        out.active.clear();
        let mut at = 0;
        for b in 0..nb {
            out.start[b] = at;
            at += out.count[b];
            if out.count[b] != 0 {
                out.active.push(b as u32);
            }
        }

        let mut cursor = out.start.clone();
        // Every place is written below: the buffers' old values can stay in them.
        out.order.resize(at as usize, 0);
        out.batch_of.resize(at as usize, 0);
        for p in chunk_pairs.iter().flatten().filter(mine) {
            let b = batch(*p);
            let pos = cursor[b] as usize;
            cursor[b] += 1;
            out.order[pos] = *p as u32;
            out.batch_of[pos] = b as u32;
        }
    }

    /// Fills one record per instance: the item's world matrix (with the mesh offset applied) and its pixel-shader parameters.
    ///
    /// `dst` is usually a mapped GPU buffer (write-combined memory): each record is built locally and stored once, never read back. `units`
    /// scales the world matrices (the game's units per scene unit; 1 for the scene's own).
    /// `origin` is subtracted from the translations (the render origin in the shaders' units, after the scale).
    pub fn gather(&self, vis: &Visible, dst: &mut [RigidInstance], units: f32, origin: [f32; 3]) {
        wce_prof!("drawset.gather");
        dst[..vis.order.len()].par_iter_mut().enumerate().for_each(|(k, r)| {
            let item = vis.order[k] as usize;
            let w = &self.world[item];
            let mut world = *w;
            let mesh = self.batch_mesh(vis.batch_of[k]);

            // translation += rotation * offset
            if mesh.has_offset {
                for (out, w) in world.iter_mut().zip(w) {
                    out[3] += w[0] * mesh.offset.x + w[1] * mesh.offset.y + w[2] * mesh.offset.z;
                }
            }

            if units != 1.0 {
                world = world.map(|row| row.map(|v| v * units));
            }

            for (row, o) in world.iter_mut().zip(origin) {
                row[3] -= o;
            }

            let params = if self.flags[item] & PARAMS != 0 {
                let at = self.params_index[item] as usize * 16;
                std::array::from_fn(|i| self.params[at + i])
            } else {
                DEFAULT_INSTANCE_PARAMS
            };

            let p = |i: usize| std::array::from_fn(|k| params[i * 4 + k]);
            let (mut p5, mut p6, mut p7) = (p(1), p(2), p(3));

            // A tree (rigidbranch / rigidleaf v3) blends two matrices per vertex: the world one (tilted to the terrain) and an untilted one
            // (TEXCOORD3..5, read from POSITION5..7's place), so that only the roots follow the slope (docs/re/vegetation.md). The entity
            // gives the untilted rows in p5..p7 (scene units, like the world); all zero: the world's.
            if matches!(mesh.kind, crate::model_cache::MeshKind::TreeBranch | crate::model_cache::MeshKind::TreeLeaf) {
                let given = [p5, p6, p7];
                let mut second = if given.iter().flatten().all(|&v| v == 0.0) { *w } else { given };
                if mesh.has_offset {
                    let rows = second;
                    for (out, r) in second.iter_mut().zip(&rows) {
                        out[3] += r[0] * mesh.offset.x + r[1] * mesh.offset.y + r[2] * mesh.offset.z;
                    }
                }

                if units != 1.0 {
                    second = second.map(|row| row.map(|v| v * units));
                }

                for (row, o) in second.iter_mut().zip(origin) {
                    row[3] -= o;
                }

                [p5, p6, p7] = second;
            }

            // A tree billboard (rigidtreebillboard vs30_main) reads POSITION5 as (position, 1 - dissolve) and POSITION6 as (facing x, tint
            // seed, facing z, size): from the world matrix (its z axis faces, its y axis is the size) and the seed of POSITION4. Its
            // burn is POSITION7.x, where a list tree has the last of its untilted rows: Three Kingdoms' pixel shader takes the burn map
            // (unbound: discarded) wherever that beats the dissolve noise.
            if mesh.kind == crate::model_cache::MeshKind::TreeBillboard {
                let size = (world[0][1] * world[0][1] + world[1][1] * world[1][1] + world[2][1] * world[2][1]).sqrt();
                p5 = [world[0][3], world[1][3], world[2][3], 1.0];
                p6 = [world[0][2], params[0], world[2][2], size];
                if self.unburnt_billboards {
                    p7 = [0.0; 4];
                }
            }

            // A campaign tree clump (rigidcampaignvegetation vs30_main) reads one float4 (x, y, z, angle), its layout POSITION4's place:
            // the entity's position in the shaders' units plus 0.4 x its mesh's pivot, unturned (the shader scales the vertices by 0.4;
            // RenderDoc, capture A: the game's instance is the tree list's position plus that), and the angle of its turn about y.
            let mut p4 = p(0);
            if mesh.kind == crate::model_cache::MeshKind::CampaignVegetation {
                let o = if mesh.has_offset { [mesh.offset.x, mesh.offset.y, mesh.offset.z] } else { [0.0; 3] };
                let at = |r: usize| w[r][3] * units - origin[r] + 0.4 * o[r];
                p4 = [at(0), at(1), at(2), w[0][2].atan2(w[0][0])];
                // Three Kingdoms' layout's POSITION2 (variation, angle, scale) and COLOR0 (.w the sway: none); Attila's reads p4 alone.
                p5 = [0.0, p4[3], 0.4, 0.0];
                p6 = [0.0; 4];
            }

            *r = RigidInstance { world, p4, p5, p6, p7 };
        });
    }

    /// The entity of every instance (the id pass).
    pub fn gather_ids(&self, vis: &Visible) -> Vec<u32> {
        vis.order.iter().map(|&item| self.entity[item as usize]).collect()
    }

    /// Drops the instances whose entity `keep` rejects (the id pass skips locked layers), keeping the grouping by batch.
    pub fn retain(&self, vis: &mut Visible, keep: impl Fn(EntityId) -> bool) {
        let mut out = 0;
        for &b in &vis.active {
            let (first, n) = (vis.start[b as usize] as usize, vis.count[b as usize] as usize);
            let mut kept = 0;
            vis.start[b as usize] = out as u32;
            for i in first..first + n {
                if keep(self.entity[vis.order[i] as usize]) {
                    vis.order[out] = vis.order[i];
                    vis.batch_of[out] = vis.batch_of[i];
                    out += 1;
                    kept += 1;
                }
            }

            vis.count[b as usize] = kept;
        }

        vis.order.truncate(out);
        vis.batch_of.truncate(out);
        let count = &vis.count;
        vis.active.retain(|&b| count[b as usize] != 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lod_of_choice_is_one_models_before_every_models() {
        let helmet = ShownLod { model: "variantmeshes/helmet.rigid_model_v2".to_owned(), lod: 1 };
        let mut choice = LodChoice::default();
        assert_eq!(choice.of(&helmet.model, 4), None, "by the distance");
        choice.all = Some(3);
        assert_eq!((choice.of(&helmet.model, 4), choice.of("a", 2), choice.of("a", 1)), (Some(3), Some(1), Some(0)), "the last it has");
        choice.one = Some(helmet.clone());
        assert_eq!((choice.of(&helmet.model, 4), choice.of("a", 4)), (Some(1), Some(3)));
    }

    #[test]
    fn a_caster_reaches_a_slice_from_the_suns_side_only() {
        // A view along z from (100, 0, 0), a slice of it from 10 to 20; the light goes down and along x.
        let corners: [Float3; 8] = std::array::from_fn(|k| {
            let d = if k & 4 != 0 { 20.0 } else { 10.0 };
            Float3::new(if k & 1 != 0 { d } else { -d }, if k & 2 != 0 { d } else { -d }, d)
        });
        let light = wce_foundation::math::normalize(Float3::new(1.0, -1.0, 0.0));
        let reach = ShadowReach::new(&corners, light, Float3::new(100.0, 0.0, 0.0));
        let out = |reach: &ShadowReach, at: [f32; 3], r: f32| reach.outside(&at, r, at[1] + r);

        // Every sphere whose way along the light meets the slice is in, whatever else is.
        let inside = |p: Float3| p.z >= 10.0 && p.z <= 20.0 && (p.x - 100.0).abs() <= p.z && p.y.abs() <= p.z;
        for i in 0..4000 {
            let at = Float3::new((i % 20) as f32 * 10.0, (i / 20 % 20) as f32 * 6.0 - 57.0, (i / 400) as f32 * 3.0);
            let meets = (0..2000).any(|t| inside(at + light * (t as f32 * 0.1)));
            assert!(!(meets && out(&reach, [at.x, at.y, at.z], 0.0)), "{at:?}");
        }

        assert!(!out(&reach, [60.0, 40.0, 15.0], 0.0), "up the light");
        assert!(out(&reach, [140.0, -40.0, 15.0], 0.0), "down the light");
        assert!(out(&reach, [60.0, 40.0, 5.0], 0.0) && !out(&reach, [60.0, 40.0, 5.0], 6.0), "before the slice");
        assert!(out(&reach, [60.0, 40.0, 30.0], 0.0), "past it");

        // Nothing to see under -5: a shadow that comes into the slice lower than that casts on nothing.
        let above = reach.clone().above(Some(-5.0));
        for i in 0..4000 {
            let at = Float3::new((i % 20) as f32 * 10.0, (i / 20 % 20) as f32 * 6.0 - 57.0, (i / 400) as f32 * 3.0);
            let meets = (0..2000).map(|t| at + light * (t as f32 * 0.1)).any(|p| inside(p) && p.y >= -5.0);
            assert!(!(meets && out(&above, [at.x, at.y, at.z], 0.0)), "{at:?}");
        }
        assert!(!out(&reach, [75.0, 0.0, 15.0], 0.0) && out(&above, [75.0, 0.0, 15.0], 0.0), "under the ground");
    }

    #[test]
    fn rome2_building_lod_distances_come_from_its_table() {
        let file = [100.0, 200.0, 400.0, 500.0, 1000.0];
        let q = |m| LodQuality { off: None, rome2_building: Some(m) };

        // The first three scaled by the level's multiplier, the fourth not, the last to any distance.
        let at = |q: LodQuality| (0..5).map(|l| q.distance(l, &file)).collect::<Vec<_>>();
        assert_eq!(at(q(ROME2_LOD_MULTIPLIER[0])), [25.0, 50.0, 75.0, 600.0, f32::INFINITY]);
        assert_eq!(at(q(ROME2_LOD_MULTIPLIER[5])), [300.0, 600.0, 900.0, 600.0, f32::INFINITY]);
        assert_eq!(q(2.0).distance(1, &file[..2]), f32::INFINITY);

        // Attila's: the file's.
        assert_eq!(at(LodQuality::default()), file);
    }

    #[test]
    fn removing_items_keeps_the_others_and_their_parameters() {
        let mut set = DrawSet::default();
        let model = Arc::new(GpuModel::default());
        let at = |x: f32| {
            let mut w = Float4x4::IDENTITY;
            w.m[0][3] = x;
            w
        };

        let params = |v: f32| std::array::from_fn::<f32, 16, _>(|i| if i == 0 { v } else { DEFAULT_INSTANCE_PARAMS[i] });
        for (k, entity) in [10u32, 11, 12, 13].into_iter().enumerate() {
            set.add(&model, &at(k as f32), (k % 2 == 1).then(|| params(k as f32)).as_ref(), true, false, entity);
        }

        let remap = set.remove_items(|e| e == 10 || e == 12);
        assert_eq!(remap, [u32::MAX, 0, u32::MAX, 1]);
        assert_eq!((set.items(), set.entity(0), set.entity(1)), (2, 11, 13));
        assert_eq!((set.world[0][0][3], set.world[1][0][3]), (1.0, 3.0));

        // Both kept items had parameters: packed again in order.
        assert_eq!(set.params.len(), 32);
        assert_eq!((set.params[set.params_index[0] as usize * 16], set.params[set.params_index[1] as usize * 16]), (1.0, 3.0));
    }

    #[test]
    fn a_game_without_opacity_draws_every_object_solid() {
        let model = Arc::new(GpuModel { meshes: vec![GpuMesh::default()], ..Default::default() });
        let mut half = DEFAULT_INSTANCE_PARAMS;
        (half[3], half[8]) = (500.0, 0.25);
        for never_faded in [false, true] {
            let mut set = DrawSet { never_faded, ..Default::default() };
            set.add(&model, &Float4x4::IDENTITY, Some(&half), true, false, 1);
            assert_eq!((set.batch_faded(0), set.params[3], set.params[8]), (!never_faded, if never_faded { 1000.0 } else { 500.0 }, 0.25));
        }
    }

    #[test]
    fn killed_items_are_skipped_reused_and_compacted() {
        let mut set = DrawSet::default();
        let model = Arc::new(GpuModel::default());
        for entity in [1u32, 2, 3] {
            set.add(&model, &Float4x4::IDENTITY, None, true, false, entity);
        }

        set.kill(1);
        set.kill(1);
        assert_eq!((set.items(), set.dead(), set.slots()), (2, 1, 3));

        // The view culls nothing but the dead item (everything sits at the origin, inside a frustum of everything).
        let mut vis = Visible::default();
        set.cull(&View { frustum: Frustum::default(), ..Default::default() }, &mut vis);
        assert!(!vis.order.contains(&1));

        // A new item takes the dead slot; compacting drops what is dead and keeps the order.
        assert_eq!(set.add(&model, &Float4x4::IDENTITY, None, true, false, 4), 1);
        set.kill(0);
        let remap = set.compact();
        assert_eq!(remap, [u32::MAX, 0, 1]);
        assert_eq!((set.items(), set.dead(), set.entity(0), set.entity(1)), (2, 0, 4, 3));
    }

    /// A model of radius 1 (LODs to 100, 200 and any distance, the last of `last`'s kind) at `x`, seen from the origin: the LOD each item
    /// is drawn at (`None`: skipped).
    fn lods_drawn(view: &View, last: MeshKind, at: &[f32]) -> Vec<Option<usize>> {
        let half = 1.0 / 3.0f32.sqrt();
        let lod = |distance, kind| crate::model_cache::GpuLod { meshes: vec![GpuMesh { kind, ..Default::default() }], distance };
        let model = Arc::new(GpuModel {
            meshes: vec![GpuMesh::default()],
            distance: 100.0,
            lods: vec![lod(200.0, MeshKind::Standard), lod(400.0, last)],
            bmin: Float3::new(-half, -half, -half),
            bmax: Float3::new(half, half, half),
            ..Default::default()
        });
        let mut set = DrawSet::default();
        for &x in at {
            let mut w = Float4x4::IDENTITY;
            w.m[0][3] = x;
            set.add(&model, &w, None, true, true, 1);
        }

        let mut vis = Visible::default();
        set.cull(view, &mut vis);
        let mut lods = vec![None; at.len()];
        for (&item, &b) in vis.order.iter().zip(&vis.batch_of) {
            lods[item as usize] = Some(set.batch[b as usize].lod);
        }
        lods
    }

    #[test]
    fn an_orthographic_view_has_one_distance_for_every_item() {
        let drawn = |view: View| lods_drawn(&view, MeshKind::Standard, &[0.0, 150.0, 3000.0]);
        let by_eye = View { min_ratio: 0.01, ..Default::default() };
        assert_eq!(drawn(by_eye), [Some(0), None, None]);
        assert_eq!(drawn(View { min_ratio: 0.001, ..by_eye }), [Some(0), Some(1), None]);

        // A radius of 1 at distance 50 is over the 0.01, at 150 under it, wherever the item is.
        assert_eq!(drawn(View { distance: Some(50.0), ..by_eye }), [Some(0); 3]);
        assert_eq!(drawn(View { distance: Some(150.0), ..by_eye }), [None; 3]);
        assert_eq!(drawn(View { distance: Some(150.0), min_ratio: 0.001, ..by_eye }), [Some(1); 3]);
    }

    #[test]
    fn an_orthographic_view_takes_no_billboards() {
        let view = View { distance: Some(3000.0), ..Default::default() };
        assert_eq!(lods_drawn(&View { distance: None, ..view }, MeshKind::TreeBillboard, &[3000.0]), [Some(2)]);
        assert_eq!(lods_drawn(&view, MeshKind::TreeBillboard, &[0.0, 3000.0]), [Some(1); 2]);
        assert_eq!(lods_drawn(&view, MeshKind::Standard, &[0.0, 3000.0]), [Some(2); 2]);
    }

    #[test]
    fn an_orthographic_view_is_at_the_distance_of_the_perspective_view_of_the_same_ground() {
        let lens = Camera::default();
        assert_eq!(ortho_distance(&lens.projection(1.5)), None);
        for height in [5.0, 400.0, 20000.0] {
            let d = ortho_distance(&Camera { ortho_height: Some(height), ..lens }.projection(1.5)).unwrap();
            assert!((lens.half_extents(d, 1.5).1 * 2.0 / height - 1.0).abs() < 1e-5, "{height}: {d}");
        }
    }
}
