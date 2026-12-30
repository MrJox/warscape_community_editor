//! One tile as a document of the shared editor: tile.ted (`TedScene`, lossless) + height_map_0.png (`HeightField`) of a `TileProject`.
//!
//! What it shows (render scene layer): the terrain from the height map, every BUILDING_INSTANCE as the real model pieces of
//! rigidmodels/buildings/<key>/ (a wire box when the key has no drawable model, reported in the log), every other instance as a small marker
//! batched per type, polygon outlines, and a highlight overlay for the selection and the active tool's cursor. Items of the document are
//! element indices + 1 (item 0 is the terrain). Edits are commands: attribute edits on the TedScene (moves, rotations), text splice records for
//! structural edits (duplicate, delete, layers, polygons), and brush strokes on the height field that merge into one entry per stroke.
//!
//! World space is scene space divided by the unit scale on every axis: x = scene x / unit_scale, y = scene y / unit_scale, z = scene z /
//! unit_scale, models and heights included, so the world has TEd's proportions (docs/formats/tile_ted.md; the legacy Studio divided x and z
//! only, which drew the terrain and every height twice as tall). The height map covers [-128, extent + 128] world units, see `TileProject`.
//!
//! The model the commands edit is [`Tile`] (everything but the undo stack); [`TileDocument`] is the stack around it. Where the C++ document kept
//! a pointer to the render scene it publishes into, the scene is passed in (`set_terrain_look`, `diagnostics`), and the document remembers
//! which scene it published into by its address only.

pub mod ai_hint_checks;
mod areas;
mod baked_river;
mod biome_paint;
pub mod biomes;
pub mod brush;
pub mod building_splines;
mod capture_links;
pub mod capture_types;
mod carried_ground;
pub mod checks;
pub mod coast;
mod collapse;
mod columns;
mod commands;
mod contour_lines;
pub use self::areas::{EdgeColours, edge_strip};
pub mod area_brush;
mod bridges;
pub mod context;
mod draft;
mod edits;
pub mod fire;
mod flip;
mod generated;
mod index;
mod jobs;
mod measure;

/// Whether anything is being made off the editor's thread (`tile_wait_jobs`).
pub use jobs::running as jobs_running;
/// Work off the editor's thread that `tile_wait_jobs` waits for.
pub use jobs::{Job, Poll as JobPoll};
mod grass;
mod ground_cuts;
pub mod kit;
mod kit_walls;
pub mod layers;
pub mod minimap;
mod pick;
mod pop_in;
pub mod prefab_ground;
mod preview;
mod radar;
pub use radar::RadarRequest;
pub mod changes;
pub mod height_patches;
pub mod lakes;
pub mod river_bake;
mod river_beds;
mod river_checks;
pub mod river_cliffs;
pub mod river_falls;
pub mod river_fords;
mod river_joins;
pub mod river_links;
pub mod river_point_shores;
pub mod river_profile;
pub mod river_tile_gen;
pub mod river_widths;
pub mod roads;
mod shift;
pub mod shores;
pub mod siege;
pub mod sight;
pub mod stage;
mod tech;
pub mod texture_rules;
pub mod tile_gen;
mod tile_gen_rivers;
mod vegetation;
mod view;
mod walls;
mod water_mask;

use std::any::Any;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wce_editor_core::command::{CommandStack, Dirty, History};
use wce_editor_core::document::{Document, DocumentCore, SaveTarget};
use wce_editor_core::inspector::Inspector;
use wce_formats::tile_climate::ClimateList;
use wce_foundation::log;
use wce_foundation::math::{Double3, Float3, Float4x4};
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, LfMap, Overlay, RenderScene, SourceRef, TerrainMaterial, TerrainSkin};
use wce_tile::blend_field::{PaintFilter, PaintMode};
use wce_tile::brush_image::BrushImage;
use wce_tile::building_db::BuildingDb;
use wce_tile::falloff::FalloffLut;
use wce_tile::tile_project::TileProject;
use wce_tile::world_transform::WorldTransform;
use wce_vfs::files::Files;

use crate::terrain_bake::{BakedColour, TerrainLook};

pub use self::bridges::{BridgeEdge, BridgeProblem, BridgeReport, WallPair};
pub use self::building_splines::BUILDING_SPLINE;
pub use self::carried_ground::CarriedHeights;

/// Not a type of the scene: what the Create panel draws a lake with (an outline that becomes a water plane, `lakes.rs`).
pub const LAKE: &str = "WceLake";
pub use self::draft::{Draft, tilt_to, tilted, turned, with_root_attr};
pub use self::edits::{BoundaryKind, BoundaryShape, prefab_reference_text, text_kind};
pub use self::flip::{FlipPlane, TileFlipAxis};
pub use self::index::{
    AI_HINT_AREAS, AI_HINT_DEFAULT_TYPE, AI_HINT_LOOKS, FILLED_TYPES, SIEGE_BOUNDARY, SIGHT_LOOKS, ai_hint_closed, ai_hint_colour,
    ai_hint_variant, deployment_colour, deployment_variant, is_siege_boundary, polygon_colour, style_of,
};
pub use self::roads::ROAD_SPLINE;
pub use self::tech::{
    FIRING_ACTIONS, FiringLine, GROUPS, KINDS, TechInfo, TechKind, TechScope, TechSettings, TechStats, WallTechReport, tech_counts,
};
pub use self::vegetation::{DEFAULT_TREE_LIST, convert_whole_tile_exclusion};
pub use self::view::{LIGHT_RADIUS_HANDLE, SHELTER_TARGET_HANDLE, link_rgb};
pub use self::walls::{Anchor, WALL_SPLINE, WallLayout};
pub use wce_tile::new_instances::{ANGLE_FINDER, MEASURE_LINE, REF_HUMAN, REF_SHIP, REF_UNIT, SIGHT_POINT};

/// What a new instance is made from (`TileDocument::create`): a point on the ground (world metres), or drawn points.
#[derive(Clone, Debug, PartialEq)]
pub enum Create {
    Point(Float3),
    Line(Vec<Float3>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushKind {
    Raise,
    Lower,
    Smooth,
    Flatten,
    Level,

    /// Roughens the ground with fractal noise (`BrushSettings::noise_scale_m`), `strength` metres a second at full weight.
    Noise,

    /// Adds `BrushSettings::stamp_height_m` at full weight, once (a click): the brush's shape (its image, else its falloff) as a height.
    Stamp,

    /// Steps the ground into terraces `BrushSettings::terrace_step_m` high, `terrace_sharpness` sharp (`HeightField::terrace`).
    Terrace,

    /// Pinches the ground towards the stroke's line (`BrushSettings::stroke_dir`), creasing it by `pinch_crease` (`HeightField::pinch`).
    Pinch,

    /// Paints a blend map channel (4 * group + variation of the entry's TEXTURE_GROUPs).
    Paint(u8),

    /// Paints a ground type into ground_type_map.png (its `enum_value`, `wce_tile::ground_types`; `GROUND_ERASE` erases).
    Ground(u8),
}

/// The Freeform tint filter's colour: a translucent blue over the game's shading.
pub const FREEFORM_TINT: [f32; 4] = [0.15, 0.55, 1.0, 0.45];

/// `BrushKind::Ground`'s eraser: no ground type (black).
pub const GROUND_ERASE: u8 = u8::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct BrushSettings {
    pub radius_m: f32,
    pub strength: f32,
    pub falloff: f32,
    pub flatten_height: f32,

    /// The paint brushes' strength, 0..1: at 1 a second of painting lays 98 % of the paint under the brush's middle.
    pub opacity: f32,

    /// The Smooth brushes' strength (the heights' and the ground textures'), 0..1: how much of the way to the local average a dab goes,
    /// `smooth_amount` a step.
    pub smooth_strength: f32,

    /// A falloff curve instead of `falloff` (the height and paint brushes).
    pub curve: Option<FalloffLut>,

    /// An image brush instead of the falloff or the curve (the height and paint brushes), and its turn in degrees.
    pub image: Option<Arc<BrushImage>>,
    pub image_angle: f32,

    /// TEd's Blendmap Filters on the paint brush (the height and slope where it lands); `None` lets everything through.
    pub filter: Option<PaintFilter>,

    /// The noise brush's features, metres across.
    pub noise_scale_m: f32,

    /// The stamp's height at its middle (negative: a hollow).
    pub stamp_height_m: f32,

    /// The terrace brush's step (metres between treads) and sharpness (1: flat treads and upright risers; 0: a gentle wave).
    pub terrace_step_m: f32,
    pub terrace_sharpness: f32,

    /// The pinch brush's crease along its line, a share of its strength: positive raises a ridge, negative cuts a gully, 0 only pinches.
    pub pinch_crease: f32,

    /// The pinch brush spreads instead (Ctrl), its crease the other way.
    pub pinch_spread: bool,

    /// The stroke's direction at this dab (world x, z; any length), from the dab before it: the pinch brush's line. `None` at a stroke's
    /// first dab.
    pub stroke_dir: Option<[f32; 2]>,

    /// What the paint brush does (normal, TEd's Auto-Flange or Rock-painting).
    pub paint_mode: PaintMode,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            radius_m: 12.0,
            strength: 6.0,
            falloff: 0.7,
            flatten_height: 0.0,
            opacity: 0.5,
            smooth_strength: 0.6,
            curve: None,
            image: None,
            image_angle: 0.0,
            filter: None,
            paint_mode: PaintMode::Normal,
            noise_scale_m: 16.0,
            stamp_height_m: 5.0,
            terrace_step_m: 2.0,
            terrace_sharpness: 0.8,
            pinch_crease: 0.0,
            pinch_spread: false,
            stroke_dir: None,
        }
    }
}

impl BrushSettings {
    /// The Smooth brushes' share of the way to the local average in a step of `dt` seconds: 1 - e^(-30 s dt) (at 60 frames a second,
    /// strength 0.6: a quarter of the way every frame; 1: 40 %).
    pub fn smooth_amount(&self, dt: f32) -> f64 {
        1.0 - (-30.0 * f64::from(self.smooth_strength.clamp(0.0, 1.0)) * f64::from(dt.min(0.05))).exp()
    }

    /// The image and its turn as a `Brush` takes them.
    pub fn brush_image(&self) -> Option<(Arc<BrushImage>, f64)> {
        self.image.clone().map(|i| (i, f64::from(self.image_angle).to_radians()))
    }
}

/// How the polygons are drawn: the opacity of every outline, of every fill, and a factor on the fill per type (one a type does not have).
#[derive(Clone, Debug, PartialEq)]
pub struct PolygonLook {
    pub fill: f32,
    pub outline: f32,
    pub type_fill: BTreeMap<String, f32>,
}

impl Default for PolygonLook {
    fn default() -> Self {
        Self { fill: 0.3, outline: 0.85, type_fill: BTreeMap::new() }
    }
}

impl PolygonLook {
    pub fn type_factor(&self, ty: &str) -> f32 {
        self.type_fill.get(ty).copied().unwrap_or(1.0)
    }

    /// Sets a type's factor; 1 is the default, not kept.
    pub fn set_type_factor(&mut self, ty: &str, v: f32) {
        if (v - 1.0).abs() < 1e-6 {
            self.type_fill.remove(ty);
        } else {
            self.type_fill.insert(ty.to_owned(), v);
        }
    }

    /// A type's fill opacity.
    pub fn fill_of(&self, ty: &str) -> f32 {
        self.fill * self.type_factor(ty)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileDisplay {
    pub hidden_types: BTreeSet<String>,
    pub show_polygons: bool,

    /// How the polygons' outlines and fills are drawn.
    pub polygon_look: PolygonLook,

    /// Distance culling of the markers.
    pub lod: bool,
    pub veg_distance: f32,
    pub decal_distance: f32,
    pub other_distance: f32,

    /// The tile's own rectangle (inside the bordered height map).
    pub show_border: bool,

    /// A view filter: the freeform instances (TEd's MSM_FREEFORM, in effect through their groups) tinted in the viewport.
    pub tint_freeform: bool,

    /// The tile database entry's link rules and targets on the edge cells (read-only view).
    pub show_links: bool,

    /// River ribbons (the water pass); drawn whatever the spline layers' eye says.
    pub show_water: bool,

    /// TEd's sea: a plane at 0 m over every tile, drawn for context (not an entity of the tile). The map context draws its own sea while it
    /// is shown; this hides both.
    pub show_sea: bool,

    /// The procedural trees drawn (generated by the editor, `vegetation.rs`): on or off.
    pub show_trees: bool,

    /// Their category when one is chosen (`tree_list <category>`); empty: the terrain look's climate, as the game picks it.
    pub tree_category: String,

    /// The category drawn now (empty for none): follows the two above.
    pub tree_list: String,

    /// The grass near the camera, generated as BOB would (`grass.rs`).
    pub show_grass: bool,

    /// The automatic no-go areas (`terrain_outlines.xml`: the steep ground of the final heights) outlined on the ground.
    pub show_auto_nogo: bool,

    /// Contour lines on the ground (`contour_lines.rs`), every `contour_interval_m` metres; `contours_minimap`: the minimap draws them
    /// (set by the tool each frame), so they are worked out for it too.
    pub contours: bool,
    pub contour_interval_m: f32,
    pub contours_minimap: bool,

    /// What the sight points see shaded on the ground (sight.rs); on, so that a sight point placed shows its view.
    pub show_sight: bool,

    /// The unit whose firing positions are checked (sight.rs: every firing line of the buildings and walls, coloured by how much of the
    /// ground in front of it the unit reaches); empty: none.
    pub firing_unit: String,

    /// Whether a unit's shots may take the high arc too, over what is in the way of the low one (sight.rs); off: the low arc only.
    pub sight_high_arc: bool,

    /// The ground shaded by what the firing positions cover together (sight.rs): none, what the firing check's unit can shoot from them
    /// (`DefenceView::Reach`: the dead ground in red), or what is seen from them (`DefenceView::Sight`: the blind approaches in red).
    pub defence_view: sight::DefenceView,

    /// The unit the attackers shoot with from their deployment zone (sight.rs: each firing position marked by whether it can hit it);
    /// empty: none.
    pub attack_unit: String,

    /// The deployment zones compared (sight.rs: height, cover, what each sees of the other, the capture points).
    pub fairness: bool,

    /// The buildings' technology (collision, platforms, pipes ...) drawn over them (tech.rs); off until the chip turns it on.
    pub tech: TechSettings,

    /// The game view's layers: the escalation upgrades of the battle (bit n - 1 for `escalation<n>`), and the layers the game would not
    /// load are not drawn ("Don't Export" ones, the other escalation layers: `index::in_game`). None: every layer as its eye says, as TEd.
    /// Set with [`Tile::set_game_layers`].
    pub game_layers: Option<u8>,
}

impl Default for TileDisplay {
    fn default() -> Self {
        Self {
            hidden_types: BTreeSet::new(),
            show_polygons: true,
            polygon_look: PolygonLook::default(),
            lod: true,
            veg_distance: 450.0,
            decal_distance: 300.0,
            other_distance: 3000.0,
            show_border: true,
            tint_freeform: false,
            show_links: false,
            show_water: true,
            show_sea: true,
            show_trees: true,
            tree_category: String::new(),
            tree_list: String::new(),
            show_grass: true,
            show_auto_nogo: false,
            contours: false,
            contour_interval_m: 5.0,
            contours_minimap: false,
            show_sight: true,
            firing_unit: String::new(),
            sight_high_arc: false,
            defence_view: sight::DefenceView::Off,
            attack_unit: String::new(),
            fairness: false,
            tech: TechSettings::default(),
            game_layers: None,
        }
    }
}

/// Writes edited pixels (B G R A, all of them) into a DXT5 DDS: its bytes, the pixels, their width and height. Returns its new bytes, none
/// when no pixel changed (`wce_tile_io::three_kingdoms::dxt5::dds_dxt5_edited`).
pub type BlendEncoder = fn(&[u8], &[u8], usize, usize) -> Option<Vec<u8>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuildingModel {
    /// Paths of the rigid models (intact state of every piece).
    pub pieces: Vec<String>,

    /// Union of the pieces' bounds once they have loaded.
    pub bmin: Float3,
    pub bmax: Float3,

    /// At least one drawable piece (assumed while the pieces load in the background).
    pub ok: bool,

    /// Every piece has loaded or failed.
    pub resolved: bool,

    /// The number of destruction levels of the building (the highest `destructNN` of its piece files): `destruction_level` of an instance goes
    /// from 0 to this - 1 (TEd: `building->num_destruction_levels()`). 0 when it is not known.
    pub levels: u32,

    /// Per piece, its own number of levels (a building's pieces don't all have the same: roman_fort_straight's have 2 or 3).
    pub piece_levels: Vec<u32>,

    /// Per piece, where it sits in the building (Three Kingdoms' composite buildings, `wce_formats::bmd3k`); empty: every piece at the
    /// building's origin.
    pub locals: Vec<Float4x4>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PieceStatus {
    #[default]
    Loading,
    Ready,
    Failed,
}

/// What the renderer's model cache says about one piece (the tool fills it in; the document does not know the renderer).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PieceState {
    pub status: PieceStatus,
    pub bmin: Float3,
    pub bmax: Float3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileTypeStyle {
    pub color: u32,
    pub size: f32,

    /// Many small instances: three lines instead of a box.
    pub cross: bool,
}

/// The surface_mode of an element, see "Placement" on [`TileDocument`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    None,
    Landscape,
    Freeform,
}

/// What the ground is drawn with: the game's terrain shaders (the blend / index / normal maps and the climate's textures) when true.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroundInfo {
    pub game_shaders: bool,
    pub layers: i32,
    pub climate: String,
    pub season: String,
}

/// A cell of the tile database entry's link view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCell {
    /// The entry's cell (x = -1 or width: the neighbour column).
    pub x: i32,
    pub y: i32,
    pub set: String,
    pub text: String,
    pub equals: bool,
    pub target: bool,
}

/// A landscape instance further from the terrain than a tolerance: dy = y - the terrain height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffTerrain {
    pub elem: usize,
    pub dy: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacementCounts {
    pub landscape: usize,
    pub freeform: usize,
    pub other: usize,
}

/// A landscape instance, or a group on the ground, that follows a height stroke: its local position before and after.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Follow {
    pub elem: usize,
    pub before: Double3,
    pub after: Double3,

    /// What is published again: it, and what is below a group.
    pub items: Vec<u64>,

    /// The position attribute as it was: undo puts these bytes back.
    pub before_text: Option<String>,
}

pub(crate) const LAYER_BIT: u8 = 1;
pub(crate) const INSTANCE_BIT: u8 = 2;
pub(crate) const POLYGON_BIT: u8 = 4;

/// Structure of arrays over the elements of the scene (element index = array index): what the document asks about every instance (is it one,
/// where is it, which building). Built in one parallel pass over the XML elements plus one sequential pass for the parent chains, instead of
/// walking and re-parsing the ancestors of every instance; rebuilt after structural edits, patched for one element after an attribute edit.
#[derive(Clone, Debug, Default)]
pub(crate) struct Index {
    /// Into type_names.
    pub type_: Vec<u16>,

    /// LAYER_BIT | INSTANCE_BIT | POLYGON_BIT.
    pub kind: Vec<u8>,

    /// Into world: the nearest ancestor-or-self that has a position or an orientation.
    pub slot: Vec<u32>,

    /// Dense; world[0] is the identity.
    pub world: Vec<WorldTransform>,
    pub scale: Vec<[f32; 3]>,

    /// Building key id (into keys) of BUILDING_INSTANCE elements.
    pub key: Vec<Option<u32>>,

    /// surface_mode of instances: 0 none, 1 landscape, 2 freeform.
    pub mode: Vec<u8>,

    /// Per element: bit 0 shown (OIF_VISIBLE here and in every ancestor), bit 1 selectable (OIF_ACTIVE likewise).
    pub state: Vec<u8>,
    pub type_names: Vec<String>,
    pub keys: Vec<String>,

    /// Per type id.
    pub style: Vec<TileTypeStyle>,
    pub valid: bool,
}

/// The markers (instances without a model), grouped by type: group t is [group_begin[t], group_begin[t + 1]) of the parallel arrays.
#[derive(Clone, Debug, Default)]
pub(crate) struct Markers {
    pub elem: Vec<usize>,
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
    pub group_begin: Vec<u32>,

    /// Per element: index into the arrays, `None` when it has no marker.
    pub slot: Vec<Option<u32>>,
}

/// The instances in cells of the ground plane, for the ray test of a click or a hover.
#[derive(Clone, Debug, Default)]
pub(crate) struct PickGrid {
    pub valid: bool,
    pub cell: f32,
    pub x0: f32,
    pub z0: f32,
    pub nx: i32,
    pub nz: i32,

    /// nx * nz + 1.
    pub start: Vec<u32>,

    /// Indices into the arrays below.
    pub items: Vec<u32>,
    pub elem: Vec<usize>,
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
    pub r: Vec<f32>,
    pub type_: Vec<u16>,
    pub stamp: Vec<u32>,
    pub stamp_counter: u32,
}

/// Everything of a tile document but its undo stack: what its commands edit.
pub struct Tile {
    /// The soldiers of the references, spheres for the picking (`set_ref_spots`): the tool knows where they stand.
    pub(crate) ref_spots: std::cell::RefCell<Vec<(usize, Float3, f32)>>,

    /// The prefabs' contents the references' overrides are compared with (`TileDocument::overrides_of`), each with the text it was read
    /// from: read again when the prefab's contents change.
    pub(crate) prefab_cache: HashMap<String, (Vec<u8>, Arc<wce_tile::prefab_refs::BaseContents>)>,

    /// The game applies a building's own scale (twdll's building scale hook, docs/plans/building_scale.md): buildings are drawn at their
    /// scale and it can be edited; off, as without the hook, only a building exported as a prop has one. The game's "Enable non-vanilla
    /// features" setting (`TileDocument::set_non_vanilla_features`); off until it is given.
    pub(crate) building_scale: bool,

    /// `building_scale` changed (the index is built again then): the next view update publishes everything again.
    pub(crate) building_scale_changed: bool,

    /// The Scale gizmo's drag: its gesture and the scale each item had when it began.
    pub(crate) scale_drag: Option<(u64, std::collections::BTreeMap<usize, [f32; 3]>)>,

    pub(crate) id: DocumentId,
    pub(crate) project: TileProject,
    pub(crate) files: Option<Arc<dyn Files>>,
    pub(crate) display: TileDisplay,

    // Display state: the scene published into (its address) and its entities.
    pub(crate) scene_key: usize,
    pub(crate) layer: LayerId,
    pub(crate) terrain_entity: EntityId,

    /// The project was changed as it opened (`vegetation::convert_whole_tile_exclusion`): modified until saved.
    pub(crate) converted_on_open: bool,

    /// Opened from an autosave copy: the folder its Save writes (the tile's own, or the project a kit tile's first save makes), where
    /// the first Save puts every file before the document is that folder's. Modified until then.
    pub(crate) restored_to: Option<std::path::PathBuf>,
    pub(crate) overlay_entity: EntityId,
    pub(crate) terrain_version: u64,
    pub(crate) terrain_stride: i32,
    pub(crate) instances: Vec<usize>,

    /// Per element: its index among the instances of its type in document order, hidden ones included (BOB's export order).
    pub(crate) type_ordinal: Vec<u32>,
    pub(crate) markers: Markers,
    pub(crate) type_counts: BTreeMap<String, i32>,

    /// Per type id: the overlay entity of that type's markers.
    pub(crate) batch_entity: Vec<EntityId>,

    /// Per type id: rebuild the overlay at the next update.
    pub(crate) dirty_type: Vec<u8>,

    /// Per element: its first model piece entity (the pieces have consecutive ids), 0 for none.
    pub(crate) first_entity: Vec<EntityId>,
    pub(crate) entity_count: Vec<u8>,

    /// Polygon outlines by element.
    pub(crate) outline_entity: HashMap<usize, EntityId>,

    /// The polygons and lines to rebuild at the next update (a wall laid again).
    pub(crate) polygons_touched: BTreeSet<usize>,

    /// Whether the last publish built every polygon (so the rebuild it asked for is not done twice).
    pub(crate) polygons_published: bool,

    /// The building models' tops the sight views stop at (`None`: the model has none), and the ones still asked for.
    pub(crate) tops: HashMap<String, Option<Arc<wce_scene::model_top::ModelTop>>>,
    pub(crate) tops_wanted: BTreeSet<String>,
    pub(crate) models: BTreeMap<String, BuildingModel>,

    /// Key ids whose pieces are still loading.
    pub(crate) unresolved: Vec<usize>,
    pub(crate) fallbacks: Vec<String>,
    pub(crate) markers_dirty: bool,
    pub(crate) polygons_dirty: bool,

    /// Only Show polygons changed: the polygons are drawn again (or hidden), nothing else is rebuilt.
    pub(crate) polygons_toggled: bool,

    /// The procedural walls' preview pieces (`walls.rs`).
    pub(crate) wall_preview: walls::WallPreview,
    pub(crate) hidden_signature: u64,
    pub(crate) lod_eye: Float3,

    /// The marker types to make again as the camera moved, a few a frame, and the one to go on from.
    pub(crate) lod_wanted: Vec<bool>,
    pub(crate) lod_next: usize,
    pub(crate) grid: RefCell<PickGrid>,
    pub(crate) grid_dirty: std::cell::Cell<bool>,
    pub(crate) last_highlight: Option<Overlay>,

    /// The selection outline's mask overlay: solid shapes for the selected instances without meshes of their own (markers), which the
    /// renderer's outline goes around (`Overlay::selection_mask`).
    pub(crate) mask_entity: EntityId,
    pub(crate) last_mask: Option<Overlay>,

    /// The selected elements that have meshes of their own (their outline is the meshes'), for this selection at this scene structure
    /// revision: found again only when one of them changes.
    pub(crate) meshed_for: (Vec<usize>, u64),
    pub(crate) meshed: HashSet<u64>,

    /// The siege overlay of the selection (`siege_highlight`) with what it was worked out for, and a count of element edits it follows.
    pub(crate) siege_lines: Option<((Vec<usize>, u64, u32), Vec<wce_scene::render_scene::OverlayVertex>)>,
    pub(crate) edits_seen: u64,

    /// The lines from the selection's capture locations to their buildings (`capture_lines`).
    pub(crate) capture_link_lines: Option<capture_links::CaptureLines>,

    // Edit state.
    pub(crate) gesture: u64,
    pub(crate) structure_version: u64,

    /// Each patch of the element index checked against a full build (`set_index_checks`: the tests).
    pub(crate) check_index: bool,

    /// Counts the changes of a combined project's variations shown: what is drawn of the tile from above (the minimap) follows them.
    pub(crate) view_version: u64,
    pub(crate) hint: Option<Vec<u64>>,
    pub(crate) stroke_open: bool,

    /// The layers wrote the height, blend or ground map: the terrain on the scene follows.
    pub(crate) layers_shown: bool,

    /// A wall's height layer wrote the height map over these samples (x0, y0, x1, y1; their union): the terrain follows, and the
    /// polygons' covers and the walls over them (not every one, as `layers_shown` asks).
    pub(crate) layers_rect: Option<(u32, u32, u32, u32)>,

    /// The layers wrote the blend or ground map only: the terrain follows, nothing laid on it.
    pub(crate) layers_painted: bool,

    /// The instances along the roads, their entities, and what is out of date of them (`roads.rs`).
    pub(crate) road_items: Vec<roads::RoadItem>,
    /// The entities of the instances along the roads by what they are (`roads::item_key`): an item made again the same keeps them.
    pub(crate) road_entities: HashMap<u64, Vec<wce_scene::render_scene::EntityId>>,
    pub(crate) road_items_stale: bool,
    pub(crate) road_items_shown: bool,

    /// The roads' bridges over water as their pieces were made: each deck's centre line, rim to rim, and half its width (world metres).
    /// The shores keep off them (`shores.rs`).
    pub(crate) road_bridges: Vec<(Vec<[f64; 2]>, f64)>,

    /// `bridge_covers` and their hash, and what they were found for (`bridge_covers_cached`).
    pub(crate) bridge_covers_cache: Option<(u64, std::sync::Arc<Vec<wce_tile::shores::Cover>>, u64)>,

    /// The buildings laid along the building splines (`building_splines.rs`).
    pub(crate) building_splines: building_splines::BuildingSplines,

    /// The kit's prefabs, which the tool hands over.
    pub(crate) road_prefabs: Option<std::sync::Arc<wce_tile::prefabs::PrefabLibrary>>,

    /// The roads' bridges: the keys made for the ones shown (their files in `wce_vfs::generated`), how many makings there were (each one's
    /// keys are new, so no model of an older one is drawn), and the bases read (`roads::bridge_base`).
    pub(crate) road_generated: Vec<String>,

    /// The roads' terrain and instances being made off the editor's thread (`roads.rs`, `jobs`).
    pub(crate) road_terrain_job: Option<roads::RoadTerrainJob>,

    /// The roads' terrain is to be made (`refresh_roads` found it stale): their instances wait for it.
    pub(crate) roads_due: bool,
    pub(crate) road_items_job: Option<jobs::Job<roads::ItemsMade>>,
    pub(crate) road_making: u64,
    pub(crate) bridge_bases: HashMap<String, Option<std::sync::Arc<wce_walls::bridge::Prepared>>>,

    /// The ground under the roads changed: they are made again (`refresh_roads`).
    pub(crate) roads_stale: bool,

    /// Whether the sea was there (`has_sea`) when the roads were last made (none: not made since the tile opened): made again when it
    /// changes, an undo of *Has sea* too.
    pub(crate) roads_sea: Option<bool>,

    /// The rivers' terrain being made off the editor's thread, whether the ground under them changed, and their signature when last
    /// looked at (`river_beds.rs`).
    pub(crate) river_terrain_job: Option<river_beds::RiverTerrainJob>,
    pub(crate) rivers_stale: bool,
    pub(crate) rivers_seen: u64,

    /// What the rivers were last looked at for (the edits, the structure, the variation): the same, a frame has nothing to do for them.
    pub(crate) rivers_key: u64,

    /// The water as drawn (its rivers' ribbons, its lakes' planes) when grass and trees were last left out under it, and as it was the
    /// frame before (they follow once it stays as it is).
    pub(crate) water_drawn: u64,
    pub(crate) water_last: u64,

    /// A drag is under way (a point, a grab, a profile's point): the rivers' layers and what follows the water wait for its end.
    pub(crate) drag_open: bool,

    /// The rivers' AI hints as last made and what they were made from (`river_fords.rs`): the viewport draws them every frame.
    pub(crate) river_hint_cache: std::cell::RefCell<Option<((u64, u64), Vec<(&'static str, bool, Vec<wce_foundation::math::Float3>)>)>>,

    /// The signature of the roads when last looked at: a line that moved since waits.
    pub(crate) roads_seen: u64,

    /// The signature of the roads that could not be made when last tried.
    pub(crate) roads_failed: Option<u64>,

    /// The texture rules' layer being made off the editor's thread, the signature of what it is made from when last looked at (a change
    /// since waits), and the heights' hash by their version (`texture_rules.rs`).
    pub(crate) texture_rules_job: Option<texture_rules::TextureRulesJob>,

    pub(crate) texture_rules_seen: u64,

    /// What the rules' layer in the stack was made from, for a remake of only where that changed.
    pub(crate) texture_rules_basis: Option<texture_rules::RulesBasis>,
    pub(crate) texture_rules_heights: ((usize, u64), u64),
    pub(crate) texture_rules_inputs: Option<(u64, texture_rules::Inputs)>,

    /// The biome areas' contents (`biomes.rs`): each area's, being made, the entities of contents gone (to take out of the scene), the
    /// areas as last looked at, the signature of what was made and of what was last looked at, and the sets their named props are looked
    /// for in.
    pub(crate) biome_parts: generated::Parts,
    pub(crate) biome_areas_seen: biomes::BiomeAreasSeen,

    /// The biome area a stroke under way paints, as the stroke has it so far (`biome_paint.rs`), counted up as it changes; the painted
    /// strengths as last read, by their text and their areas' outlines; that the grass waits for the stroke's end; and the ground the
    /// stroke's plants are made on.
    pub(crate) biome_live: Option<biomes::BiomeArea>,
    pub(crate) biome_live_changes: u64,
    pub(crate) biome_masks: RefCell<HashMap<u64, Option<biomes::Strength>>>,

    /// The painted areas' covers for their textures, by strength and edge (`Tile::strength_cover`).
    pub(crate) biome_covers: RefCell<HashMap<(u64, u32), biomes::Strength>>,
    pub(crate) grass_waits: bool,
    pub(crate) biome_ground: RefCell<Option<Arc<biomes::BiomeGround>>>,

    /// The shores along the rivers and lakes (`shores.rs`): as the biome areas' contents, a part a water.
    pub(crate) shore_parts: generated::Parts,

    /// The plants just placed, growing to their size.
    pub(crate) pop_in: pop_in::PopIn,

    /// The sea's coastline as last traced (`coast.rs`), and what it was traced from (the heights' version and the tile's extent).
    pub(crate) coastline_cache: RefCell<Option<(u64, Arc<wce_tile::coast::Coastline>)>>,

    /// `capture_reference_errors` as last found, and the history's and structure's versions it was found for (the Inspector asks every
    /// frame; the whole tile is looked through).
    pub(crate) capture_errors_cache: RefCell<Option<((u64, u64), Vec<(usize, String)>)>>,

    /// What the shores were last found settled for (`refresh_shores`'s gate): nothing it depends on changed, nothing to look at.
    pub(crate) shore_gate: u64,
    pub(crate) biome_sets: std::sync::Arc<Vec<wce_tile::vegetation_sets::VegetationSet>>,

    /// The prefabs' ground (`prefab_ground.rs`): the history's version the document last gave (any edit, undo or redo changes it), what
    /// the references were last looked at for, and whether their prefabs' layers changed (made again whatever).
    pub(crate) history_version: u64,
    pub(crate) prefab_ground_seen: u64,
    pub(crate) prefab_ground_stale: bool,

    /// The height patches (`height_patches.rs`): what they were last looked at for, and whether to look again whatever.
    pub(crate) patches_seen: u64,
    pub(crate) patches_stale: bool,

    /// Whether a Prefab tool is there to open a reference's prefab in, and the key the Inspector asked it to open.
    pub(crate) prefab_tool_ready: bool,
    pub(crate) prefab_open_request: Option<String>,

    /// A stage (`stage.rs`): its prefab's layer applies over the nested prefabs' ground, as it does in a tile; what it put onto the ground
    /// (each element, its position in the file and where the stage put it).
    pub(crate) stage_layer_last: bool,
    pub(crate) stage_snapped: Vec<(usize, String, String)>,

    /// The stage's outlines of its prefab's ground (`stage.rs`) and what they were drawn for.
    pub(crate) stage_outline: (wce_scene::render_scene::EntityId, Option<u64>),

    /// The stage's cross through its prefab's origin (`stage.rs`) and what it was drawn for.
    pub(crate) stage_cross: (wce_scene::render_scene::EntityId, Option<u64>),
    pub(crate) stroke_id: u64,

    /// The history's version after the stroke's last step.
    pub(crate) stroke_version: u64,
    pub(crate) saved_height_top: u64,
    pub(crate) ted_on_disk_edited: bool,
    pub(crate) png_on_disk_edited: bool,

    /// As `saved_height_top` / `png_on_disk_edited`, for blend_map.tif and ground_type_map.png.
    pub(crate) saved_blend_top: u64,
    pub(crate) blend_on_disk_edited: bool,
    pub(crate) saved_ground_top: u64,

    /// The water depth view's raster (`TerrainView::WaterDepth`), given by the tool (stage B's water map, `set_water_depth`).
    pub(crate) water_depth: Option<std::sync::Arc<crate::terrain_bake::WaterDepth>>,

    /// The automatic no-go areas (metres, tile frame), given by the tool from stage B's final heights (`set_auto_nogos`); drawn on the ground
    /// by `nogo_entity` while `TileDisplay::show_auto_nogo`.
    pub(crate) auto_nogos: Option<Arc<Vec<Vec<[f32; 2]>>>>,
    pub(crate) nogo_entity: EntityId,
    pub(crate) nogo_dirty: bool,

    /// The contour lines (`contour_lines.rs`).
    pub(crate) contours: contour_lines::ContourState,
    pub(crate) ground_on_disk_edited: bool,

    // Water entities of the scene (rivers, sea plane), rebuilt when the terrain or the display changed.
    pub(crate) water_entities: Vec<EntityId>,

    /// The walls' bridging columns (columns.rs).
    pub(crate) columns: columns::ColumnState,

    /// The buildings' technology overlay (tech.rs).
    pub(crate) tech: tech::TechState,

    /// What the scene has not followed yet (shift.rs).
    pub(crate) changes: Vec<shift::ViewChange>,

    /// Goes on when something the siege overlays are read from changed; each building's part of it, kept (siege.rs).
    pub(crate) siege_version: u64,
    pub(crate) siege_buildings: RefCell<HashMap<usize, Arc<siege::BuildingSiege>>>,

    /// The buildings' pieces collapsing between two levels (collapse.rs).
    pub(crate) collapses: collapse::CollapseState,

    /// The burning sequence's preview (fire.rs).
    pub(crate) fire: fire::FirePreview,
    pub(crate) links_entity: EntityId,
    pub(crate) links_dirty: bool,

    pub(crate) water_dirty: bool,

    /// Whether the tile had the sea (`has_sea`) when its water was last made: made again when that changes.
    pub(crate) water_sea: bool,
    pub(crate) water_version: u64,
    pub(crate) water_note: String,

    // Ground look.
    pub(crate) look: TerrainLook,
    pub(crate) skin_look: TerrainLook,
    pub(crate) skin_baked: Option<Arc<BakedColour>>,
    pub(crate) skin: Option<Arc<TerrainSkin>>,
    pub(crate) skin_id: u64,
    pub(crate) terrain_note: String,
    pub(crate) climates: OnceCell<ClimateList>,

    /// The kits' `battlefield_buildings` (categories), read on first use (`Tile::building_db`).
    pub(crate) building_db: OnceCell<BuildingDb>,

    /// The buildings' categories in the game's packs, for what the kits lack (`TileDocument::set_pack_categories`).
    pub(crate) pack_categories: Option<Arc<HashMap<String, String>>>,

    /// The buildings' model folders in the game's packs where they are not the key (`TileDocument::set_pack_models`).
    pub(crate) pack_models: Option<Arc<HashMap<String, String>>>,

    /// How a Three Kingdoms tile's painted blend maps are written (`TileDocument::set_blend_encoder`).
    pub(crate) blend_encoder: Option<BlendEncoder>,

    /// Those blend maps' files as the tile was opened with them, by name, from their first save on (`Tile::painted_blend_maps`).
    pub(crate) opened_blend_maps: BTreeMap<&'static str, Vec<u8>>,

    /// How the heights a Three Kingdoms tile came with are read (`TileDocument::set_carried_heights`), and what its ground is lit by where
    /// it has others.
    pub(crate) carried_heights: Option<CarriedHeights>,
    pub(crate) edited_ground: carried_ground::EditedGround,

    /// Where its ground is cut open, and the water that stands there.
    pub(crate) ground_cuts: ground_cuts::GroundCuts,

    /// The raw_data folders whose tables count after the tile's own kit's: the projects' kit layout, then the Assembly Kits
    /// (`TileDocument::set_building_tables`).
    pub(crate) building_tables: Vec<std::path::PathBuf>,

    /// The kit's tile set names (the link sets), read once.
    pub(crate) tile_sets: OnceCell<Vec<String>>,

    /// The buildings' logic files summed up (siege.rs), by key, read on first use; `None` for one that does not read.
    pub(crate) logic_summaries: RefCell<HashMap<String, Option<Arc<siege::LogicSummary>>>>,

    /// The projects folder in the kit's layout tiles are saved into (kit.rs); none: saved where they are.
    pub(crate) projects_root: Option<std::path::PathBuf>,

    /// The Assembly Kit (or the packs' database in its layout) whose battle tiles' colours a tile made by Save as must differ from
    /// (`save_tile_as`); none: only the projects' are looked at.
    pub(crate) colour_kits: Vec<std::path::PathBuf>,

    /// What the tool is about to place, following the mouse (preview.rs).
    pub(crate) preview: preview::Preview,

    /// Text typed into a line edit of the Property Editor and not applied yet, by (element, attribute): it is applied when the typing ends.
    pub(crate) drafts: HashMap<(usize, String), String>,

    /// The edited pieces of buildings by (building element, piece), and the pieces whose entities still have to follow their properties.
    pub(crate) piece_props: HashMap<(usize, usize), PieceProps>,
    pub(crate) piece_pending: Vec<(usize, usize)>,
    pub(crate) material_base: Option<Arc<TerrainMaterial>>,
    pub(crate) material_look: TerrainLook,
    pub(crate) material_id: u64,
    pub(crate) normal_id: u64,

    /// The last normal map (its size, the image) and the terrain grid made from the heights (the heights' version and whether it was clipped
    /// to the tile, its matrix, the terrain without material): kept while the heights do not change (`update_terrain`).
    pub(crate) normal_image: Option<(u32, u32, wce_scene::render_scene::TerrainImage)>,

    /// The grid cells the heights changed in since the last terrain update (i0, j0, i1, j1; end exclusive), for the normal map's patch.
    pub(crate) heights_changed: Option<[i32; 4]>,
    pub(crate) terrain_grid: Option<((Option<(usize, u64)>, bool, bool), wce_foundation::math::Float4x4, wce_scene::render_scene::Terrain)>,
    pub(crate) ground_info: GroundInfo,
    pub(crate) ground_info_base: GroundInfo,

    pub last_message: String,

    /// How long opening took, by phase.
    pub load_info: String,
    pub(crate) idx: Index,

    /// The decoded tree list of the display's `tree_list`.
    pub(crate) trees: vegetation::TreeList,

    /// The sight points' views (sight.rs).
    pub(crate) sight: sight::SightState,

    /// What changed since the last save (changes.rs).
    pub(crate) saved_diff: changes::ChangesState,
    pub(crate) grass: grass::GrassState,

    /// Draw the terrain (and its material) over the tile's own cells only, without the height map's border: the map context's neighbours
    /// are drawn there.
    pub(crate) clip_to_tile: bool,

    /// The material id of the clipped maps (0: none yet).
    pub(crate) material_clip_id: u64,

    /// The game's alpha of the tile in a map context (`context::template::game_alpha`), read with the material: none yet, or what it
    /// gave.
    pub(crate) clip_alpha: Option<Option<wce_scene::render_scene::TerrainImage>>,

    /// The map context's LF map: the terrain is drawn on it.
    pub(crate) context_lf: Option<Arc<LfMap>>,

    /// The tile's objects are drawn on [`Tile::context_lf`] too (`MapFacts::context_lifts_objects`).
    pub(crate) context_lifts: bool,
}

pub(crate) fn scene_key(scene: &RenderScene) -> usize {
    scene.uid()
}

/// Ids of ground skins, materials, normal maps and Three Kingdoms' texture arrays. The renderer keeps GPU copies by these ids, so they
/// must differ between tiles: a counter per tile would give every tile's first material the id 1, and the second tile opened would draw
/// with the first one's maps and textures.
pub(crate) static SKIN_IDS: AtomicU64 = AtomicU64::new(0);
pub(crate) static MATERIAL_IDS: AtomicU64 = AtomicU64::new(0);
pub(crate) static NORMAL_IDS: AtomicU64 = AtomicU64::new(0);
pub(crate) static ARRAY_IDS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_id(counter: &AtomicU64) -> u64 {
    counter.fetch_add(1, Ordering::Relaxed) + 1
}

pub struct TileDocument {
    core: DocumentCore,
    pub(crate) history: CommandStack<Tile>,

    /// While several items move together (`transform_selected`): their moves, gathered into one undo entry instead of one each.
    pub(crate) move_batch: Option<Vec<commands::TedMoveCommand>>,

    /// A tile that stands in for something else (the Prefab tool's stage): what it is called and what saving it does.
    stage: Option<Stage>,

    /// The last river profile asked for and what it was made from (`river_profile.rs`): asked for every frame (the Inspector's graph,
    /// the arrows on the water), made again only after an edit or a change of the ground.
    pub(crate) profile_cache: std::cell::RefCell<Option<(u64, river_profile::RiverProfile)>>,

    /// A river's shore variation being dragged in the Inspector (`river_point_shores.rs`): applied when the drag ends.
    pub(crate) shore_var_draft: Option<(usize, river_point_shores::ShoreVariation)>,

    /// The last check pass (`checks.rs`), and the map context's neighbour river ends it checks the seams against.
    pub(crate) check_report: Option<checks::CheckReport>,
    pub(crate) neighbour_ends: Option<Vec<river_links::NeighbourEnd>>,

    /// The tile generator run off the editor's thread (the Generate tile panel), and the history's version after the last result it
    /// laid (a newer one joins its undo entry while nothing else was edited between).
    pub(crate) tile_gen_job: Option<tile_gen::TileGenJob>,
    pub(crate) tile_gen_live: Option<u64>,
}

/// What saving a stage does: it writes what the stage holds (a prefab), not the tile under it. Returns what it saved.
pub type StageSave = Box<dyn FnMut(&mut TileDocument) -> Result<String, String>>;

struct Stage {
    title: String,
    save: Option<StageSave>,
}

/// The item of an element; item 0 is the terrain.
/// Whether two paths name the same folder (resolved when they exist; else compared by name, case and separators aside).
fn same_folder(a: &std::path::Path, b: &std::path::Path) -> bool {
    let key = |p: &std::path::Path| {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
    };

    key(a) == key(b)
}

pub fn item_of(elem: usize) -> u64 {
    elem as u64 + 1
}

/// The element of an item; `None` for the terrain and for the pieces of a building.
pub fn elem_of(item: u64) -> Option<usize> {
    if item & PIECE_ITEM != 0 {
        return None;
    }

    item.checked_sub(1).map(|e| e as usize)
}

/// The pieces of a building are children of it in TEd's Scene tab ("building piece", one node per mesh). Their items have this bit, the
/// building's element in bits 16..50 and the number of the piece in the low 16 bits.
pub const PIECE_ITEM: u64 = 1 << 50;

pub fn piece_item(elem: usize, piece: usize) -> u64 {
    PIECE_ITEM | ((elem as u64) << 16) | (piece as u64 & 0xffff)
}

/// (building element, piece number) of a piece item.
pub fn piece_of(item: u64) -> Option<(usize, usize)> {
    (item & PIECE_ITEM != 0).then_some((((item & (PIECE_ITEM - 1)) >> 16) as usize, (item & 0xffff) as usize))
}

/// An element copied by `TileDocument::copy_items`: its text, where it was (world metres) and its world rotation, and whether it stood on
/// the terrain (a landscape instance).
#[derive(Clone, Debug)]
pub struct CopiedItem {
    pub text: Vec<u8>,
    pub at: wce_foundation::math::Float3,
    pub rotation: wce_foundation::math::Double3x3,
    pub landscape: bool,
}

/// Where `TileDocument::align` lines instances up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignTo {
    Min,
    Centre,
    Max,

    /// The first of the instances (the primary selection).
    First,
}

/// The properties of one building piece (`BUILDING_PIECE_INSTANCE`). TEd makes the pieces when it loads a building and does not write them to
/// the tile (a BUILDING_INSTANCE has no children in any tile.ted): what is edited here lasts for the session. The values a new piece has are
/// what TEd shows for one.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceProps {
    pub visible: bool,
    pub active: bool,
    pub draggable: bool,
    pub freeform: bool,
    pub position: [f32; 3],

    /// Radians.
    pub euler: [f32; 3],
    pub scale: [f32; 3],
    pub opacity: f32,
    pub burn: bool,
    pub burn_amount: f32,
    pub glow_amount: f32,
    pub dirt_level: f32,
    pub bounds_colour: [f32; 4],
    pub show_collision: bool,
    pub seasons: [bool; 4],

    /// The destruction level; -1 is the building's highest one (the intact piece, `destruct01`: every new building has `levels - 1`, and so do
    /// most instances of the kit's tiles).
    pub destruction_level: i64,
}

impl Default for PieceProps {
    fn default() -> Self {
        Self {
            visible: true,
            active: true,
            draggable: false,
            freeform: true,
            position: [0.0; 3],
            euler: [0.0; 3],
            scale: [1.0; 3],
            opacity: 1.0,
            burn: false,
            burn_amount: 0.0,
            glow_amount: 0.0,
            dirt_level: 0.0,
            bounds_colour: [1.0; 4],
            show_collision: false,
            seasons: [true; 4],
            destruction_level: -1,
        }
    }
}

pub const TERRAIN: u64 = 0;

impl TileDocument {
    /// A tile opened for editing; `files` are the game's files (the building models, the climate's textures), `None` without them.
    pub fn new(project: TileProject, files: Option<Arc<dyn Files>>) -> Self {
        let core = DocumentCore::new();
        let t0 = std::time::Instant::now();
        let mut tile = Tile {
            ref_spots: Default::default(),
            id: core.id(),
            project,
            files,
            display: TileDisplay::default(),
            scene_key: 0,
            layer: 0,
            terrain_entity: 0,
            converted_on_open: false,
            restored_to: None,
            overlay_entity: 0,
            terrain_version: 1,
            terrain_stride: 1,
            instances: vec![],
            type_ordinal: vec![],
            markers: Markers::default(),
            type_counts: BTreeMap::new(),
            batch_entity: vec![],
            dirty_type: vec![],
            first_entity: vec![],
            entity_count: vec![],
            outline_entity: HashMap::new(),
            polygons_touched: BTreeSet::new(),
            polygons_published: false,
            tops: HashMap::new(),
            tops_wanted: BTreeSet::new(),
            models: BTreeMap::new(),
            unresolved: vec![],
            fallbacks: vec![],
            markers_dirty: true,
            polygons_dirty: false,
            polygons_toggled: false,
            wall_preview: walls::WallPreview::default(),
            hidden_signature: 0,
            lod_eye: Float3::new(1e30, 1e30, 1e30),
            lod_wanted: vec![],
            lod_next: 0,
            grid: RefCell::default(),
            grid_dirty: std::cell::Cell::new(true),
            last_highlight: None,
            mask_entity: 0,
            last_mask: None,
            meshed_for: (vec![], u64::MAX),
            meshed: HashSet::new(),
            siege_lines: None,
            edits_seen: 0,
            capture_link_lines: None,
            gesture: 0x100,
            structure_version: 1,
            check_index: false,
            view_version: 0,
            hint: None,
            stroke_open: false,
            road_items: vec![],
            road_entities: HashMap::new(),
            road_items_stale: true,
            road_items_shown: false,
            road_bridges: vec![],
            bridge_covers_cache: None,
            building_splines: Default::default(),
            road_prefabs: None,
            road_generated: vec![],
            road_terrain_job: None,
            roads_due: false,
            road_items_job: None,
            road_making: 0,
            bridge_bases: HashMap::new(),
            layers_shown: false,
            layers_rect: None,
            layers_painted: false,
            roads_stale: false,
            roads_sea: None,
            river_terrain_job: None,
            rivers_stale: false,
            rivers_seen: 0,
            rivers_key: 0,
            water_drawn: 0,
            water_last: 0,
            drag_open: false,
            river_hint_cache: std::cell::RefCell::new(None),
            roads_seen: 0,
            roads_failed: None,
            texture_rules_job: None,
            texture_rules_basis: None,
            texture_rules_seen: 0,
            texture_rules_heights: ((0, u64::MAX), 0),
            texture_rules_inputs: None,
            biome_parts: generated::Parts::new("biomes"),
            biome_areas_seen: biomes::BiomeAreasSeen::default(),
            biome_live: None,
            biome_live_changes: 0,
            biome_masks: RefCell::default(),
            biome_covers: RefCell::default(),
            grass_waits: false,
            biome_ground: RefCell::default(),
            shore_parts: generated::Parts::new("shores"),
            pop_in: pop_in::PopIn::default(),
            coastline_cache: RefCell::new(None),
            capture_errors_cache: RefCell::new(None),
            shore_gate: 0,
            biome_sets: Default::default(),
            history_version: 0,
            prefab_ground_seen: 0,
            prefab_ground_stale: false,
            patches_seen: 0,
            patches_stale: false,
            prefab_tool_ready: false,
            prefab_open_request: None,
            stage_outline: (0, None),
            stage_cross: (0, None),
            stage_layer_last: false,
            stage_snapped: vec![],
            stroke_id: 0x5000,
            stroke_version: 0,
            saved_height_top: 0,
            ted_on_disk_edited: false,
            png_on_disk_edited: false,
            saved_blend_top: 0,
            blend_on_disk_edited: false,
            saved_ground_top: 0,
            ground_on_disk_edited: false,
            water_depth: None,
            auto_nogos: None,
            nogo_entity: 0,
            nogo_dirty: true,
            contours: Default::default(),
            water_entities: vec![],
            columns: columns::ColumnState::default(),
            tech: tech::TechState::default(),
            collapses: collapse::CollapseState::default(),
            fire: fire::FirePreview::default(),
            links_entity: 0,
            links_dirty: true,
            water_dirty: true,
            water_sea: false,
            water_version: 0,
            water_note: String::new(),
            look: TerrainLook::default(),
            skin_look: TerrainLook::default(),
            skin_baked: None,
            skin: None,
            skin_id: 0,
            terrain_note: String::new(),
            climates: OnceCell::new(),
            pack_categories: None,
            pack_models: None,
            blend_encoder: None,
            opened_blend_maps: BTreeMap::new(),
            carried_heights: None,
            edited_ground: Default::default(),
            ground_cuts: Default::default(),
            building_db: OnceCell::new(),
            building_tables: vec![],
            tile_sets: OnceCell::new(),
            logic_summaries: RefCell::default(),
            preview: preview::Preview::default(),
            projects_root: None,
            colour_kits: vec![],
            drafts: HashMap::new(),
            piece_props: HashMap::new(),
            piece_pending: vec![],
            material_base: None,
            normal_image: None,
            heights_changed: None,
            terrain_grid: None,
            material_look: TerrainLook::default(),
            material_id: 0,
            normal_id: 0,
            ground_info: GroundInfo::default(),
            ground_info_base: GroundInfo::default(),
            last_message: String::new(),
            load_info: String::new(),
            idx: Index::default(),
            trees: Default::default(),
            sight: Default::default(),
            saved_diff: Default::default(),
            grass: Default::default(),
            changes: vec![],
            siege_version: 0,
            siege_buildings: RefCell::new(HashMap::new()),
            clip_to_tile: false,
            material_clip_id: 0,
            clip_alpha: None,
            context_lf: None,
            context_lifts: false,
            prefab_cache: HashMap::new(),
            scale_drag: None,
            building_scale: false,
            building_scale_changed: false,
        };

        tile.build_index();
        let t_index = t0.elapsed().as_secs_f64();
        tile.resolve_buildings();
        let t_models = t0.elapsed().as_secs_f64() - t_index;

        // The markers: everything that is not a building with a model, and the buildings that have none.
        tile.rebuild_items(false);
        if let Some(h) = &tile.project.height {
            tile.saved_height_top = h.top_id();
        }

        let total = t0.elapsed().as_secs_f64();
        tile.load_info = format!(
            "tile loaded: {} instances in {total:.2} s (element index {t_index:.2}, building models {t_models:.2}, markers {:.2})",
            tile.instances.len(),
            total - t_index - t_models
        );
        log::info(tile.load_info.clone());
        Self {
            core,
            history: CommandStack::new(tile),
            stage: None,
            move_batch: None,
            profile_cache: std::cell::RefCell::new(None),
            shore_var_draft: None,
            check_report: None,
            neighbour_ends: None,
            tile_gen_job: None,
            tile_gen_live: None,
        }
    }

    pub fn tile(&self) -> &Tile {
        self.history.model()
    }

    /// The tile for its view state (the display, the look, the preview, the caches it keeps): outside this crate it changes nothing
    /// that is saved. The tile's data (`project`, `tscene_mut`) is this crate's, and every public method of `Tile` that takes `&mut self`
    /// writes view state or caches only; an edit goes through this document's methods, on the undo stack. Keep it so: a public `Tile`
    /// method that wrote the data would bypass undo and the save tracking.
    pub fn tile_mut(&mut self) -> &mut Tile {
        self.history.model_mut()
    }

    pub fn project(&self) -> &TileProject {
        &self.tile().project
    }

    /// Tests: every patch of the element index (a structural edit, done or undone) is checked against a full build, and panics where they
    /// differ. Off in the editor: on a large tile the full build took 85 ms of each edit in a debug build.
    #[doc(hidden)]
    pub fn set_index_checks(&mut self, on: bool) {
        self.tile_mut().check_index = on;
    }

    /// Sets the entry's `raw_data_tri_density` to the one the height map fits (`TileProject::fix_map_density`): a file fix of the entry,
    /// not an edit of the tile (no undo); the checks run again.
    ///
    /// # Errors
    ///
    /// As `fix_map_density`.
    pub fn fix_map_density(&mut self) -> Result<String, String> {
        let msg = self.history.model_mut().project.fix_map_density()?;
        self.run_checks();
        Ok(msg)
    }

    /// After a structural command the element indices moved: the selection the command wants (undo gives the selection before it).
    pub fn take_selection_hint(&mut self) -> Option<Vec<u64>> {
        self.tile_mut().hint.take()
    }

    pub fn next_gesture(&mut self) -> u64 {
        let t = self.tile_mut();
        t.gesture += 1;
        t.gesture
    }

    pub fn ref_of(&self, elem: usize) -> SourceRef {
        SourceRef { doc: self.id(), item: item_of(elem) }
    }
}

impl TileDocument {
    /// Hands over the kit's prefabs, for what stands along the roads.
    pub fn set_road_prefabs(&mut self, lib: std::sync::Arc<wce_tile::prefabs::PrefabLibrary>) {
        let t = self.tile_mut();
        t.road_prefabs = Some(lib);
        t.road_items_stale = true;
    }

    /// The prefabs' height layers changed (one was saved, the library scanned again): the references' ground is made again, and so are
    /// the roads' pieces (a road piece may be what was saved).
    pub fn prefab_ground_changed(&mut self) {
        self.tile_mut().prefab_ground_stale = true;
        self.tile_mut().road_items_stale = true;
    }

    /// Makes the tile a stage for something else: its title, and what saving it writes instead of the tile (the stage's own files are not
    /// saved).
    pub fn set_stage(&mut self, title: &str, save: StageSave) {
        self.stage = Some(Stage { title: title.to_owned(), save: Some(save) });
    }

    pub fn set_stage_title(&mut self, title: &str) {
        if let Some(s) = &mut self.stage {
            title.clone_into(&mut s.title);
        }
    }

    #[must_use]
    pub fn is_stage(&self) -> bool {
        self.stage.is_some()
    }

    fn save_stage(&mut self) -> Result<(), String> {
        // What the last edits did goes into the layers first (a frame does it otherwise).
        self.end_stroke();
        self.refresh_terrain();
        let mut save = self.stage.as_mut().and_then(|s| s.save.take()).ok_or("the stage is saving already")?;
        let result = save(self);
        if let Some(s) = &mut self.stage {
            s.save = Some(save);
        }

        let message = result?;
        if let Some(l) = self.tile_mut().project.layers.as_mut() {
            l.dirty = false;
        }

        // What Changes since saved compares against from now on: the stage as it saved it (its own files are not written).
        let t = self.tile_mut();
        let p = &t.project;
        let height = p.height.as_ref().map(|hf| (0..hf.height()).flat_map(|y| (0..hf.width()).map(move |x| hf.metres(x, y))).collect());
        let maps = changes::StageMaps { height, blend: p.blend.clone(), ground: p.ground.clone() };
        t.saved_diff.saved_text = Some(Arc::new(p.scene.save()));
        t.saved_diff.stage_maps = Some(Arc::new(maps));
        t.last_message = message;
        Ok(())
    }

    /// Whether the Inspector offers to open a reference's prefab in the Prefab tool.
    pub fn set_prefab_tool_ready(&mut self, ready: bool) {
        self.tile_mut().prefab_tool_ready = ready;
    }

    /// The prefab the Inspector asked to open in the Prefab tool.
    pub fn take_prefab_open_request(&mut self) -> Option<String> {
        self.tile_mut().prefab_open_request.take()
    }

    /// Where the references find their prefabs' height layers (none: references bring no ground).
    pub fn set_prefab_ground(&mut self, source: Option<wce_tile::tile_project::PrefabGroundSource>) {
        let t = self.tile_mut();
        t.project.prefab_ground = source;
        t.prefab_ground_stale = true;
    }

    /// What a frame does to the terrain, without a scene: the edits into the layers, then the prefabs' ground and the roads.
    pub fn refresh_terrain(&mut self) {
        let version = self.history.version();
        let t = self.tile_mut();
        t.history_version = version;
        t.sync_terrain_layers();
        t.refresh_height_patches();
        t.refresh_prefab_ground();
        t.refresh_rivers();
        t.refresh_roads();
        t.refresh_texture_rules();
        t.refresh_biomes(false);
        t.refresh_shores(false);
    }

    /// The game's "Enable non-vanilla features" setting: buildings' own scale is drawn, edited, generated (biome rocks) and exported only
    /// with it (docs/plans/building_scale.md). A change draws everything again.
    pub fn set_non_vanilla_features(&mut self, on: bool) {
        if self.tile().building_scale != on {
            let t = self.tile_mut();
            t.building_scale = on;
            t.siege_follows(&wce_editor_core::command::Dirty::default());
            t.rebuild_items(true);
            t.building_scale_changed = true;
        }
    }

    /// The non-vanilla features are on (`set_non_vanilla_features`).
    pub fn non_vanilla_features(&self) -> bool {
        self.tile().building_scale
    }

    /// Whether a drag is under way in the viewport or a panel: the rivers' terrain and what follows the water wait for its end.
    pub fn set_drag_open(&mut self, open: bool) {
        self.tile_mut().drag_open = open;
    }

    /// Per frame: the tile's view (`Tile::update_view`), knowing of the edits.
    pub fn update_view(&mut self, scene: &mut wce_scene::render_scene::RenderScene, eye: wce_foundation::math::Float3) {
        let version = self.history.version();
        let t = self.tile_mut();
        t.history_version = version;
        t.update_view(scene, eye);
    }

    /// Per frame: the sight points' views (`Tile::update_sight`), knowing of the edits.
    pub fn update_sight(&mut self, scene: &mut wce_scene::render_scene::RenderScene) {
        let version = self.history.version();
        let t = self.tile_mut();
        t.history_version = version;
        t.update_sight(scene);
    }

    /// Whether it was handed the prefabs for its roads.
    #[must_use]
    pub fn has_road_prefabs(&self) -> bool {
        self.tile().road_prefabs.is_some()
    }

    /// Whether it has roads and no prefabs yet.
    #[must_use]
    pub fn wants_road_prefabs(&self) -> bool {
        let t = self.tile();
        t.road_prefabs.is_none() && t.idx.valid && t.idx.type_names.iter().any(|n| n == ROAD_SPLINE)
    }
}

impl TileDocument {
    /// The last `n` edits as one undo entry named `name` (a grab that moved several items).
    pub fn join_last(&mut self, n: usize, name: &str) {
        self.history.join_last(n, name);
    }
}

impl Document for TileDocument {
    fn core(&self) -> &DocumentCore {
        &self.core
    }

    fn core_mut(&mut self) -> &mut DocumentCore {
        &mut self.core
    }

    fn history(&self) -> &dyn History {
        &self.history
    }

    fn history_mut(&mut self) -> &mut dyn History {
        &mut self.history
    }

    fn title(&self) -> String {
        self.stage.as_ref().map_or_else(|| self.tile().title(), |s| s.title.clone())
    }

    fn kind(&self) -> String {
        "tile".to_owned()
    }

    fn shows_scene(&self) -> bool {
        true
    }

    fn modified(&self) -> bool {
        self.history().modified() || self.terrain_layers_dirty() || self.tile().converted_on_open || self.tile().restored_to.is_some()
    }

    fn can_save(&self) -> bool {
        true
    }

    /// Back through the history to the saved point; not when the tile has changes the history does not hold (painted terrain layers,
    /// a conversion when it was opened): those only go by opening it again.
    fn revert(&mut self) -> Result<String, String> {
        if self.tile().restored_to.is_some() {
            return Err(format!("{} was restored from an autosave: close it without saving and open it again", self.title()));
        }

        if self.terrain_layers_dirty() || self.tile().converted_on_open {
            return Err(format!(
                "{} has changes outside its undo history (painted terrain layers, or its conversion when opened): close it without \
                 saving and open it again",
                self.title()
            ));
        }

        let to = self
            .history()
            .saved_position()
            .ok_or("the saved state is no longer in the history: close it without saving and open it again")?;
        self.history_mut().jump_to(to);
        Ok(format!("{} as saved (Redo brings the edits back)", self.title()))
    }

    fn save_as_blocked(&self) -> Option<String> {
        Some(if self.stage.is_some() {
            "A prefab stage saves into its prefab: Save, or File > Save prefab as... for a new prefab.".to_owned()
        } else {
            "A tile is its folder and its tile database entry: a copy in any folder opens again without its height range, size and colour. \
             Use File > Save tile as... for another tile, or File > Export."
                .to_owned()
        })
    }

    fn save(&mut self, target: &SaveTarget) -> Result<(), String> {
        if self.stage.is_some() {
            return self.save_stage();
        }

        // Save as into a battle tile's folder in the projects: a new tile there with its own entry (File > Save tile as), not a folder
        // no entry points to (its heights, size and colour lost on the next open).
        if let Some((set, name, variation)) = self.save_as_new_tile(&target.path) {
            let kits = self.tile().colour_kits.clone();
            let message = self.save_tile_as(&set, &name, &variation, &kits)?;
            let t = self.tile_mut();
            t.last_message = message;
            t.converted_on_open = false;
            return Ok(());
        }

        let target = SaveTarget { path: kit::save_folder(&target.path).to_path_buf() };
        self.save_tile(&target).map(|message| {
            let t = self.tile_mut();
            t.last_message = message;
            t.converted_on_open = false;
        })
    }

    fn publish(&mut self, scene: &mut RenderScene, layer: LayerId) {
        self.tile_mut().publish_items(scene, layer, false);
    }

    fn republish(&mut self, scene: &mut RenderScene, layer: LayerId, dirty: &Dirty) {
        let t = self.tile_mut();
        t.siege_follows(dirty);
        // An undo entry of several commands (a river drawn and snapped to its links) leaves several changes: one that renumbers the
        // elements at most, with elements made again (a key, a look) around it.
        let shifted = dirty.items.contains(&shift::SHIFTED_ITEM);
        let numbering = t.changes.iter().filter(|c| matches!(c, shift::ViewChange::Shift(_) | shift::ViewChange::Renumber(_))).count();
        let followed = t.changes.len() == 1 || (numbering == 1 && t.changes.iter().all(|c| !matches!(c, shift::ViewChange::Shown)));
        if dirty.all || t.scene_key != scene_key(scene) || (shifted && !followed) {
            t.rebuild_items(true);
            t.publish_items(scene, layer, true);
            return;
        }

        if shifted {
            // What else the edit touched is numbered as the list was before the renumbering or after it, as the commands came: by
            // both (a refresh, or entities made again, of an element that did not change costs only its time).
            let others = dirty.items.iter().copied().filter(|&i| i != shift::SHIFTED_ITEM).collect::<Vec<_>>();
            let remade =
                t.changes.iter().filter_map(|c| if let shift::ViewChange::Remade(l) = c { Some(l.as_slice()) } else { None }).flatten();
            let remade = remade.map(|&e| item_of(e)).collect::<Vec<_>>();
            let (mapped, remade) = (t.items_through_change(&others), t.items_through_change(&remade));
            if numbering == 1 {
                t.changes.retain(|c| matches!(c, shift::ViewChange::Shift(_) | shift::ViewChange::Renumber(_)));
            }

            t.publish_change(scene, layer);
            let n = t.tscene().doc().elements().len();
            if numbering == 1 && !remade.is_empty() && t.changes.is_empty() {
                t.changes.push(shift::ViewChange::Remade(remade.into_iter().filter(|&e| e < n).collect()));
                t.publish_change(scene, layer);
            }

            if others.contains(&TERRAIN) {
                t.update_terrain(scene, false);
            }

            for e in mapped.into_iter().filter(|&e| e < n) {
                t.refresh_item(scene, e);
            }

            return;
        }

        for &item in &dirty.items {
            match elem_of(item) {
                None => t.update_terrain(scene, false),
                Some(e) => t.refresh_item(scene, e),
            }
        }
    }

    /// The freeform instances while the Freeform tint filter is on; the key follows every edit (a placement change is an edit).
    fn tint_key(&self) -> u64 {
        if !self.tile().display.tint_freeform {
            return 0;
        }

        self.history.version().wrapping_mul(1_000_003).wrapping_add(self.tile().structure_version) | 1
    }

    fn tint(&self) -> (Vec<u64>, [f32; 4]) {
        let t = self.tile();
        let items = t.instances.iter().copied().filter(|&e| t.placement(e) == Placement::Freeform).map(item_of).collect();
        (items, FREEFORM_TINT)
    }

    /// A capture location's buildings, a building's capture location and the others of it (`capture_links.rs`).
    fn linked_items(&self, selected: &[SourceRef]) -> (Vec<SourceRef>, [f32; 4]) {
        (self.capture_linked(selected), capture_links::LINKED_COLOUR)
    }

    fn save_message(&self) -> Option<String> {
        Some(self.tile().last_message.clone())
    }

    /// A tile, not a prefab stage (what a stage holds is its prefab's).
    fn autosave_meta(&self) -> Option<wce_editor_core::autosave::AutosaveMeta> {
        if self.stage.is_some() {
            return None;
        }

        let target = self.save_target();
        Some(wce_editor_core::autosave::AutosaveMeta {
            kind: self.kind(),
            title: self.title(),
            open: target.to_string_lossy().into_owned(),
            target,
            inner: self.autosave_inner(),
            ..wce_editor_core::autosave::AutosaveMeta::default()
        })
    }

    /// Painted terrain layers are not all in the history.
    fn autosave_stamp(&self) -> u64 {
        self.history.version().wrapping_mul(2) | u64::from(self.terrain_layers_dirty())
    }

    fn autosave(&mut self, dir: &std::path::Path) -> Result<(), String> {
        self.autosave_to(dir)
    }

    fn save_wanted(&self) -> bool {
        !self.is_project()
    }

    fn inspect(&mut self, item: SourceRef, inspector: &mut dyn Inspector) {
        self.inspect_item(item, inspector);
    }

    fn inspect_many(&mut self, items: &[SourceRef], inspector: &mut dyn Inspector) -> bool {
        self.inspect_elements(items, inspector)
    }

    fn describe(&self, item: SourceRef) -> String {
        self.tile().describe(item)
    }

    /// A layer or a group (a prefab copy too): the instances below it.
    fn outline_items(&self, item: SourceRef) -> Vec<SourceRef> {
        let sc = self.tile().tscene();
        match elem_of(item.item).filter(|&e| e < sc.doc().elements().len() && sc.is_layer(e) && sc.type_of(e) != "SCENE_GRAPH") {
            Some(e) => self.tile().instances_below(&[e]).into_iter().map(|i| SourceRef { doc: item.doc, item: item_of(i) }).collect(),
            None => vec![item],
        }
    }

    fn source_key(&self) -> String {
        self.tile().project.dir.to_string_lossy().replace('\\', "/").to_lowercase()
    }

    /// Its folder (any of the files in it, `tile.ted` or `tile.wce`), or the kit's folder whose project it is (opening that kit tile opens
    /// the project).
    fn opened_from(&self, path: &str) -> bool {
        let p = std::path::Path::new(path);
        let dir = if p.is_dir() { p } else { p.parent().unwrap_or(p) };
        let own = &self.tile().project.dir;
        let project_of = || self.projects_root().zip(kit::tile_folder(dir)).map(|(root, folder)| root.join("raw_data").join(folder));
        same_folder(dir, own)
            || project_of().is_some_and(|mirror| same_folder(&mirror, own))
            || self.tile().restored_to.as_deref().is_some_and(|to| same_folder(dir, to))
    }

    fn item_transform(&self, item: SourceRef) -> Option<Float4x4> {
        self.tile().item_transform(item)
    }

    fn item_lift(&self, item: SourceRef) -> f32 {
        self.tile().item_transform(item).map_or(0.0, |m| self.tile().context_lift(m.m[0][3], m.m[2][3]))
    }

    fn item_parent_transform(&self, item: SourceRef) -> Option<Float4x4> {
        self.tile().item_parent_transform(item)
    }

    fn item_locked(&self, item: SourceRef) -> bool {
        // A prefab stage's group is the prefab's origin: it stays where it is (its contents move).
        elem_of(item.item).is_some_and(|el| !self.tile().draggable(el) || (self.stage.is_some() && self.stage_group() == Some(el)))
    }

    fn drag_item(&self, item: SourceRef) -> Option<SourceRef> {
        // A building's piece (what a press on its mesh finds) is its building.
        let r = match piece_of(item.item) {
            Some((e, _)) if item.doc == self.id() => self.ref_of(e),
            _ => item,
        };
        (self.item_transform(r).is_some() && !self.item_locked(r)).then_some(r)
    }

    fn duplicate_items(&mut self, items: &[SourceRef]) -> Vec<SourceRef> {
        // Elements of this tile, not a building's pieces, not a prefab stage's group (the prefab itself: there is one).
        let stage = self.stage.is_some().then(|| self.stage_group()).flatten();
        let elems = items
            .iter()
            .filter(|r| r.doc == self.id() && piece_of(r.item).is_none())
            .filter_map(|r| elem_of(r.item))
            .filter(|&e| Some(e) != stage)
            .collect::<Vec<_>>();
        match self.duplicate_all(&elems, None) {
            Ok(copies) => copies.into_iter().map(|c| self.ref_of(c)).collect(),
            Err(why) => {
                wce_foundation::log::warn(format!("Shift + drag: no copy: {why}"));
                vec![]
            }
        }
    }

    fn transform_items(&mut self, items: &[SourceRef], delta: &Float4x4, gesture: u64) {
        self.transform_selected(items, delta, gesture);
    }

    fn scale_items(&mut self, items: &[SourceRef], factor: [f32; 3], _delta: &Float4x4, gesture: u64) {
        self.scale_selected(items, factor, gesture);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
