//! A campaign map's props drawn as their models near the camera (the `.terry`'s `ECPropMesh` entities: `ECMesh model_path`; without a
//! `.terry`, the packs' `prop_marker.markers`), each with
//! the transform the export writes for it (`wce_terrain_io::attila::campaign::matrix`, the kit's `ECTransform`: its rotation and scale in
//! `.terry` units, so a model is scaled by 1 / the frame's unit into the view) and standing on the drawn ground. Drawn again when the
//! scene changes or the camera moves on; pickable (a click selects the prop). The overlays stay (their crosses mark the props too far
//! for a model).
//!
//! With them the campaign's forests, as the game draws them: `campaign_maps/<map>/display/trees/trees.campaign_tree_list` in the packs
//! (BOB's; the kit has no source for it): u32 version (3), f32 bounds x0 z0 x1 z1 (the map: x east, z north, 678.5 x 556.1 on Attila's
//! main map, not square to its cells), u32 models, per model a u16-length path and a u32 count of 15-byte trees (f32 x, y, z; u8 0 / 1,
//! u8 0 .. 5, u8 seasons). Mapped by the bounds, all but 6 of 17 576 sampled trees stand on land (`campaign_tree_fit`; by the 0.32 a cell
//! the `.terry` frame once took, a third in the sea or off the map). A tree stands at its y (the list's units, as a prop at its marker's
//! y; 2026-11-16: on the ground instead, the rocks and cliff pieces sunk into the hills by their markers floated over them). The last
//! byte is the seasons it shows in (spring 1, summer 2, autumn 4, winter 8): Attila's all 15; Rome 2's one list holds every season's
//! clumps (its `autum_*` sets 4, the summer ones 3, `winter_*` and `snow_*` 8, palms and acacias 15; drawn all at once, the summer
//! map showed autumn's and winter's trees among its own). ASSUMPTIONS: the second byte is the turn in sixths (its six values equally
//! common); the first byte (1 on 5582) is not read.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{
    DEFAULT_INSTANCE_PARAMS, DocumentId, EntityId, FactionColours, LayerId, MeshInstance, Payload, SourceRef, VfxEmitter,
};
use wce_terrain::LfRole;
use wce_terrain::forest::{Forest, Tree, TreeId};
use wce_terrain::paged::PagedU16;
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::tree_item;
use wce_terrain_io::attila::campaign_heights::TreeLift;
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile_editor::tile_document::context::Frame;

/// A campaign's forest as the view looks for its trees: by square of the map.
pub struct CampaignTrees {
    pub forest: Arc<Forest>,

    /// The models' paths, as the forest's list has them.
    models: Vec<String>,

    /// The map's size in cells.
    size: (f32, f32),

    /// Cells a unit of the list (its models' too: the game's vertex shader puts a model's vertices at the list's position plus 0.4 times
    /// theirs, `rigidcampaignvegetation.hlsl`; the 0.4 is the model cache's), across.
    pub cells_per_unit: f32,

    /// The standing trees by square of BUCKET cells (x, y).
    buckets: HashMap<(i32, i32), Vec<TreeId>>,
}

/// A scene's props as they were read at a revision of it.
struct PropList {
    doc: DocumentId,
    revision: u64,
    list: Vec<Prop>,

    /// Where a prop is in the list, by its entity; none are kept when a prop hangs from another entity, which moves it.
    at: Option<HashMap<u64, usize>>,
}

impl PropList {
    fn read(doc: DocumentId, revision: u64, p: &TerryProject) -> Self {
        let list: Vec<Prop> = p.entities.iter().filter_map(|x| prop_of(p, x)).collect();
        let alone = p.entities.iter().all(|x| p.transform_parent_of(x.id).is_none());
        let at = alone.then(|| list.iter().enumerate().map(|(i, x)| (x.key, i)).collect());
        Self { doc, revision, list, at }
    }

    /// Follows the scene to a revision when things only moved since: those, the props among them taken in.
    fn follow(&mut self, doc: DocumentId, d: &MapDocument, p: &TerryProject) -> Option<HashSet<u64>> {
        let at = self.at.as_ref().filter(|_| self.doc == doc)?;
        let moved = d.terry_revision.moved_since(self.revision)?;
        for (id, &i) in moved.iter().filter_map(|id| Some((id, at.get(id)?))) {
            self.list[i] = prop_of(p, p.entity(*id)?)?;
        }
        self.revision = d.terry_revision.now();
        Some(moved)
    }
}

fn prop_of(p: &TerryProject, x: &TerryEntity) -> Option<Prop> {
    match p.kind(x) {
        EntityKind::Prop(model) if !model.is_empty() => Some(Prop {
            key: x.id,
            at: p.world_position(x.id),
            model: model.to_lowercase().replace('\\', "/"),
            matrix: wce_terrain_io::attila::campaign::matrix(p, x),
            item: x.id,
            seasons: wce_terrain_io::attila::campaign::seasons(p, x),
        }),
        _ => None,
    }
}

/// How far the land has moved under the trees: being found, or in the document.
enum Lifting {
    Asked(Arc<std::sync::OnceLock<Option<Arc<TreeLift>>>>),
    Known,
}

/// The side of a tree bucket (cells).
const BUCKET: f32 = 16.0;

/// The key bit of a settlement's building among the drawn models.
const CITY_KEY: u64 = 1 << 62;

/// With [`CITY_KEY`], an aqueduct's.
const AQUEDUCT_KEY: u64 = 1 << 61;

/// With [`CITY_KEY`], a sprawl piece's.
const SPRAWL_KEY: u64 = 1 << 60;

impl CampaignTrees {
    /// The trees of a forest on a map `w` x `h` cells.
    pub fn new(forest: Arc<Forest>, w: u32, h: u32) -> Self {
        let none = Forest { bounds: forest.bounds, kinds: vec![] };
        let cells_per_unit = w as f32 / (forest.bounds[2] - forest.bounds[0]);
        let mut trees =
            Self { forest: Arc::new(none), models: vec![], size: (w as f32, h as f32), cells_per_unit, buckets: HashMap::new() };
        trees.follow(forest);
        trees
    }

    /// Takes in the forest after an edit: the trees that are not as they were.
    pub fn follow(&mut self, forest: Arc<Forest>) -> Vec<TreeId> {
        let was = std::mem::replace(&mut self.forest, forest);
        let now = self.forest.clone();
        let mut changed = vec![];
        for kind in 0..was.kinds.len().max(now.kinds.len()) {
            let of = |f: &Forest| f.kinds.get(kind).map(|k| k.trees.clone()).unwrap_or_default();
            let (a, b) = (of(&was), of(&now));
            if Arc::ptr_eq(&a, &b) {
                continue;
            }
            for tree in 0..a.len().max(b.len()) {
                let standing = |l: &[Tree]| l.get(tree).copied().filter(|t| !t.gone);
                let (old, new) = (standing(&a), standing(&b));
                if old == new {
                    continue;
                }
                let id = TreeId { kind: kind as u32, tree: tree as u32 };
                changed.push(id);
                if let Some(t) = old
                    && let Some(b) = self.buckets.get_mut(&bucket(self.cell(t.at)))
                {
                    b.retain(|x| *x != id);
                }
                if let Some(t) = new {
                    self.buckets.entry(bucket(self.cell(t.at))).or_default().push(id);
                }
            }
        }
        if self.models.len() != now.kinds.len() {
            self.models = now.kinds.iter().map(|k| k.model()).collect();
        }
        changed
    }

    /// A place of the list as the map's cell (x right, y down).
    pub fn cell(&self, at: [f32; 3]) -> (f32, f32) {
        let (u, v) = self.forest.across_down(at);
        ((u * f64::from(self.size.0)) as f32, (v * f64::from(self.size.1)) as f32)
    }

    fn cell_of(&self, id: TreeId) -> (f32, f32) {
        self.forest.tree(id).map_or((f32::NAN, f32::NAN), |t| self.cell(t.at))
    }

    /// The trees within `r` cells of a cell.
    pub fn near(&self, cx: f32, cy: f32, r: f32) -> impl Iterator<Item = TreeId> + '_ {
        let ((b0, c0), (b1, c1)) = (bucket((cx - r, cy - r)), bucket((cx + r, cy + r)));
        let ids = (c0..=c1).flat_map(move |by| (b0..=b1).map(move |bx| (bx, by))).filter_map(|b| self.buckets.get(&b)).flatten().copied();
        ids.filter(move |&id| {
            let t = self.cell_of(id);
            (t.0 - cx).hypot(t.1 - cy) <= r
        })
    }

    /// The trees within `r` cells of `at` and further than `r` from `not` (a disc's that its neighbour leaves out: what a move of the disc
    /// brings in, or with the two swapped what it leaves). The buckets wholly inside the other disc are not looked into.
    fn near_not(&self, at: (f32, f32), not: (f32, f32), r: f32) -> impl Iterator<Item = TreeId> + '_ {
        let ((b0, c0), (b1, c1)) = (bucket((at.0 - r, at.1 - r)), bucket((at.0 + r, at.1 + r)));
        let inside = move |x: f32, y: f32| (x - not.0).hypot(y - not.1) <= r;
        (c0..=c1)
            .flat_map(move |by| (b0..=b1).map(move |bx| (bx, by)))
            .filter(move |&(bx, by)| {
                let (x0, y0, x1, y1) = (bx as f32 * BUCKET, by as f32 * BUCKET, (bx + 1) as f32 * BUCKET, (by + 1) as f32 * BUCKET);
                !(inside(x0, y0) && inside(x1, y0) && inside(x0, y1) && inside(x1, y1))
            })
            .filter_map(|b| self.buckets.get(&b))
            .flatten()
            .copied()
            .filter(move |&id| {
                let t = self.cell_of(id);
                (t.0 - at.0).hypot(t.1 - at.1) <= r && !inside(t.0, t.1)
            })
    }

    /// Whether farmland hides a tree: a removable one on a farmed hex cell (`CAMPAIGN_TREE_DISPLAY::update_all_trees_hidden_state`:
    /// each farmland area's explored cells, `toggle_tree`: the removable trees whose position is in the cell).
    fn hidden_by(&self, id: TreeId, farms: &Farms) -> bool {
        self.forest
            .tree(id)
            .filter(|t| t.removable != 0)
            .is_some_and(|t| farms.roads.hex.grid.cell_at(f64::from(t.at[0]), f64::from(t.at[2])).is_some_and(|c| farms.cells.contains(&c)))
    }
}

fn bucket(cell: (f32, f32)) -> (i32, i32) {
    ((cell.0 / BUCKET).floor() as i32, (cell.1 / BUCKET).floor() as i32)
}

/// The farmland drawn at a campaign's start (`MapDocument::view_roads` with `roads_at_start`): its hex cells.
struct Farms {
    roads: Arc<wce_terrain_io::attila::roads::CampaignRoads>,
    cells: HashSet<(u32, u32)>,
}

/// What the drawn models are of: document, `.terry` revision, the cell the camera's target was in.
type Built = (DocumentId, u64, (i64, i64));

/// How many tiles coming into memory build the models again (`PropModels::update`).
const LOADED_STEP: usize = 16;

/// How far from the camera's target the forests are drawn (world units): the game draws its campaign trees over the whole view, as
/// far as its land goes in it (RenderDoc, the G-buffer's `rigidcampaignvegetation` instances: 236 units from the eye in capture A, 236
/// in C, 186 in F; about 21 000 trees in each; no count or distance cap found), where the props' radius (96 cells, 64 units on
/// `main_attila_map`) left the distant land without its forests (capture F's far ground plain and darker). All around the target, not
/// only ahead: the trees ahead taken by the view's sector (eight of them) came and went by the tens of thousands each time a turning
/// camera crossed into the next, a 40 - 90 ms frame every 45 degrees; the whole circle costs nothing a steady frame shows.
const TREE_REACH: f32 = 240.0;

/// How far from the camera's target the large props are gathered (world units): the game draws a large one at any distance
/// (`CAMPAIGN_PROP_DISPLAY::update_props_from_list`), to the far plane 120 ahead of the eye (`CampaignTrees::prop_drawn`), the eye some
/// 50 units from the target; the trees' reach.
const LARGE_PROP_REACH: f64 = TREE_REACH as f64;

/// A prop is large when its model's bounds' half-diagonal times its transform's largest axis scale is over this (world units;
/// `campaign_prop_large_size_threshold`, 1.0): drawn at any distance (flag 0x80, `CAMPAIGN_PROP_DISPLAY::update_props_from_list`).
const PROP_LARGE_SIZE_THRESHOLD: f32 = 1.0;

/// Each prop model's bounds' half-diagonal (model units; the file's meshes' boxes, every LOD), read on a thread for a props list.
type ModelSizes = Arc<std::sync::OnceLock<HashMap<String, f32>>>;

/// The half-diagonal of the rigid model at `path`'s bounds (the union of its meshes' boxes); none: unread.
fn model_half_diagonal(files: &dyn wce_vfs::files::Files, path: &str) -> Option<f32> {
    let bytes = files.read(path).ok()?;
    let model = wce_formats::rigid_model::decode(&bytes).ok()?;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for block in model.lods().iter().flat_map(|l| l.mesh_blocks()) {
        let (a, b) = (block.mesh().min_bb(), block.mesh().max_bb());
        for i in 0..3 {
            lo[i] = lo[i].min(a[i]);
            hi[i] = hi[i].max(b[i]);
        }
    }

    (lo[0] <= hi[0]).then(|| 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt())
}

impl Prop {
    /// Whether it is large (`PROP_LARGE_SIZE_THRESHOLD`) by its model's half-diagonal in `sizes`; an unread model: not.
    fn large(&self, sizes: &HashMap<String, f32>) -> bool {
        let m = &self.matrix;
        let scale = (0..3).map(|c| (m[c * 4].powi(2) + m[c * 4 + 1].powi(2) + m[c * 4 + 2].powi(2)).sqrt()).fold(0.0f32, f32::max);
        sizes.get(&self.model).is_some_and(|h| h * scale > PROP_LARGE_SIZE_THRESHOLD)
    }
}

/// A prop: its key (a `.terry` entity's id, else MARKER_KEY | its record), `.terry` position, model and transform (`campaign::matrix`'s
/// layout), and the item a click selects (u64::MAX: none).
struct Prop {
    key: u64,
    at: [f64; 3],
    model: String,
    matrix: [f32; 16],
    item: u64,

    /// The seasons it shows in (`ECSeasonMask`, the markers' `seasons`: spring 1, summer 2, autumn 4, winter 8): main_attila_map's
    /// fallen leaves are autumn's alone, many of its animals spring's (the game's spring frame draws no leaves).
    seasons: u32,
}

/// The key of a prop of the packs' markers.
const MARKER_KEY: u64 = 1 << 59;

/// The key of a placed effect (its record in `particle_emitter_marker.markers`).
const EFFECT_KEY: u64 = 1 << 58;

/// The key of the effect of a `.terry` entity.
fn effect_key(entity: u64) -> u64 {
    EFFECT_KEY | entity & (EFFECT_KEY - 1)
}

/// The placed effects within this many campaign world units of the camera's target are handed to the renderer, which plays those in
/// view within 80 units of the eye (`wce_render::particles::CAMPAIGN_EFFECT_REACH`): the eye is up to some 50 units from the target at
/// the campaign's zooms.
const EFFECT_RADIUS: f64 = 130.0;

/// A campaign map's placed effect (`particle_emitter_marker.markers`: the packs', or what BOB makes of the `.terry`'s `ECVFX`): its
/// effect (`vfx/<effect>.xml`), position and transform in the `.terry`'s frame, scale, seasons (spring 1, summer 2, autumn 4, winter 8).
struct PlacedEffect {
    key: u64,
    at: [f64; 3],
    effect: String,
    matrix: [f32; 16],
    scale: f32,
    seasons: u32,

    /// `visible_inside_snow_zone`, `visible_outside_snow_zone`.
    snow: [bool; 2],

    /// `visible_outside_destruction_zone`: the map at its start has no destruction zone, so without it the effect does not play
    /// (`CAMPAIGN_TERRAIN_VFX::update_visible_vfx`).
    outside_destruction: bool,
}

/// A campaign snow mask (`snow_mask_*.dds`: L8, row 0 the map's north edge) for the placed effects' snow zone.
struct SnowGrid {
    width: usize,
    height: usize,
    values: Vec<u8>,
}

impl SnowGrid {
    /// An uncompressed 8-bit DDS (the masks' format); None for another.
    fn parse(b: &[u8]) -> Option<Self> {
        let u32_at = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        if b.get(..4)? != b"DDS " || u32_at(88)? != 8 {
            return None;
        }

        let (height, width) = (u32_at(12)? as usize, u32_at(16)? as usize);
        let values = b.get(128..128 + width * height)?.to_vec();
        Some(Self { width, height, values })
    }

    /// The mask at a `.terry` point (x east, z north from the map's south-west corner) over a map `size` wide: the weather node's reading
    /// (row from the north; RenderDoc: only the flipped reading fits the captures' snow and rain spots).
    fn at(&self, x: f64, z: f64, size: f64) -> u8 {
        let cell = size / self.width as f64;
        let col = (x / cell).floor();
        let row = self.height as f64 - 1.0 - (z / cell).floor();
        if col < 0.0 || row < 0.0 || col >= self.width as f64 || row >= self.height as f64 {
            return 0;
        }

        self.values[row as usize * self.width + col as usize]
    }

    /// The value at a point given as fractions of the map (u east, v south from the north edge), rounded to the nearest pixel as a tree's
    /// display position is (`CAMPAIGN_VIEW::has_deep_snow_at_display_position`).
    fn at_fraction(&self, u: f64, v: f64) -> u8 {
        let col = ((u * self.width as f64).round().max(0.0) as usize).min(self.width - 1);
        let row = ((v * self.height as f64).round().max(0.0) as usize).min(self.height - 1);
        self.values[row * self.width + col]
    }
}

/// A placed effect (and a prop) is in the snow zone where the season's mask is one of these values exactly
/// (`CAMPAIGN_TERRAIN_VFX::change_season`, `CAMPAIGN_PROP_DISPLAY::season_change`, `CAMPAIGN_VIEW::has_deep_snow_at_display_position`).
fn snow_zone(v: u8) -> bool {
    v == 0xC4 || v == 0xFF
}

/// The effects of a `particle_emitter_marker.markers` (their group's key the effect).
fn marker_effects(bytes: &[u8]) -> Vec<PlacedEffect> {
    use wce_formats::markers::{MarkersFile, Value};
    let Ok(f) = MarkersFile::parse(bytes) else { return vec![] };
    let mut effect_of = vec![String::new(); f.records.len()];
    for g in f.groups.iter().flatten() {
        let key = group_key(&g.key);
        for &i in &g.indices {
            if let Some(m) = effect_of.get_mut(i as usize) {
                m.clone_from(&key);
            }
        }
    }

    effect_of
        .into_iter()
        .enumerate()
        .filter(|(_, n)| !n.is_empty())
        .filter_map(|(i, effect)| {
            let fields = f.fields(i).ok()?;
            let get = |name: &str| fields.iter().find(|(n, _)| *n == name).map(|(_, v)| v);
            let Some(Value::Matrix(matrix)) = get("transform") else { return None };
            let scale = match get("scale") {
                Some(Value::F32(s)) => *s,
                _ => 1.0,
            };
            let seasons = match get("seasons") {
                Some(Value::U32(s)) => *s,
                _ => 15,
            };
            let flag = |name: &str| !matches!(get(name), Some(Value::U8(0)));
            let snow = [flag("visible_inside_snow_zone"), flag("visible_outside_snow_zone")];
            let at = [f64::from(matrix[12]), f64::from(matrix[13]), f64::from(matrix[14])];
            let outside_destruction = flag("visible_outside_destruction_zone");
            Some(PlacedEffect { key: EFFECT_KEY | i as u64, at, effect, matrix: *matrix, scale, seasons, snow, outside_destruction })
        })
        .collect()
}

/// A markers group key's text.
fn group_key(key: &[wce_formats::markers::KeyPart]) -> String {
    use wce_formats::markers::KeyPart;
    key.iter()
        .find_map(|k| match k {
            KeyPart::Wide(w) => Some(String::from_utf16_lossy(w)),
            KeyPart::Narrow(n) => Some(String::from_utf8_lossy(n).into_owned()),
            KeyPart::U32(_) => None,
        })
        .unwrap_or_default()
}

/// The props of a campaign map's `prop_marker.markers` in the packs (records with a `transform`, their group's key the model).
fn marker_props(bytes: &[u8]) -> Vec<Prop> {
    use wce_formats::markers::{MarkersFile, Value};
    let Ok(f) = MarkersFile::parse(bytes) else { return vec![] };
    let mut model_of = vec![String::new(); f.records.len()];
    for g in f.groups.iter().flatten() {
        let key = group_key(&g.key);
        for &i in &g.indices {
            if let Some(m) = model_of.get_mut(i as usize) {
                m.clone_from(&key);
            }
        }
    }

    model_of
        .into_iter()
        .enumerate()
        .filter(|(_, m)| !m.is_empty())
        .filter_map(|(i, model)| {
            let fields = f.fields(i).ok()?;
            let Some(Value::Matrix(matrix)) = fields.iter().find(|(n, _)| *n == "transform").map(|(_, v)| v.clone()) else { return None };
            let at = [f64::from(matrix[12]), f64::from(matrix[13]), f64::from(matrix[14])];
            let seasons = fields
                .iter()
                .find(|(n, _)| *n == "seasons")
                .and_then(|(_, v)| match v {
                    Value::U32(s) => Some(*s),
                    Value::U8(s) => Some(u32::from(*s)),
                    _ => None,
                })
                .unwrap_or(15);
            Some(Prop { key: MARKER_KEY | i as u64, at, model: model.to_lowercase().replace('\\', "/"), matrix, item: u64::MAX, seasons })
        })
        .collect()
}

pub struct PropModels {
    pub on: bool,

    /// Props within this many cells of the camera's target get their model.
    pub radius_cells: f64,
    layer: LayerId,

    /// The static props' own layer (`CAMPAIGN_PROP_LAYER`: the renderer draws them by the game's reach from the eye).
    prop_layer: LayerId,

    /// The drawn models by key (a prop's `.terry` id, an effect's, a settlement building's; the trees: `trees_drawn`): a camera move adds
    /// and removes only the difference.
    drawn: wce_foundation::id_hash::IdMap<u64, EntityId>,
    built: Option<Built>,

    /// What the models were last drawn for besides the camera: (document, `.terry` revision and season), which draws them all again,
    /// and the ground (tiles loaded, the settlements read), which stands the settlements' buildings again (the only ones on it: the
    /// props, effects and trees stand at their own heights). Drawn all again as tiles came, a pan's rebuilds took 25 - 40 ms.
    built_full: Option<(DocumentId, u64)>,
    built_ground: Option<u64>,

    /// The trees drawn by their index in the list, and the disc they were drawn for (centre cell, radius in cells): a move adds and
    /// removes those of the two discs' difference (looking at every tree of the disc each rebuild was most of its time).
    trees_drawn: wce_foundation::id_hash::IdMap<u64, EntityId>,
    tree_disc: Option<(f32, f32, f32)>,
    pub count: usize,

    /// The shown map's props (document, `.terry` revision; per prop its key, `.terry` position, model and transform), made again when the
    /// `.terry` changes: walking its 14 644 entities for their world positions at every camera step cost up to 100 ms. A map without a
    /// `.terry` (Rome 2's built campaign maps) has the packs' `prop_marker.markers` (the same frame and transforms: what BOB makes of a
    /// `.terry`); its props are not pickable.
    props: Option<PropList>,

    /// How often the scene changed otherwise than by props moving.
    scene_changes: u64,

    /// The props list's models' sizes (its document and `.terry` revision), which pick the large props gathered past `radius_cells`.
    sizes: Option<(DocumentId, u64, ModelSizes)>,

    /// The shown campaign's trees (its document and the season they were read for; none: no list).
    trees: Option<(DocumentId, u64, Option<CampaignTrees>)>,

    /// The trees are what a click picks (the Entities page's trees), not the props; as those drawn are.
    pub pick_trees: bool,
    picked_trees: bool,

    /// The land's move under the trees, being made on a worker; the season and snow those drawn are of, and the document's land they stand on.
    lift: Option<(DocumentId, Lifting)>,
    land_moved: bool,
    trees_of: (u64, usize),

    /// The shown campaign's settlements at its start (`wce_terrain_io::attila::cities`), read on a thread (the startpos and the db
    /// tables take seconds): none until they are, or when they can't be.
    cities: Option<(DocumentId, SettlementsCell)>,

    /// The ones of the start made again, asked for (none yet) or being read.
    cities_next: Option<Option<(DocumentId, SettlementsCell)>>,
    cities_reads: u64,
    pub city_count: usize,
    pub tree_count: usize,

    /// With the fog of war on, the faction's shroud: no tree where it has not explored (RenderDoc: Rome 2's captures of unexplored land
    /// only, E, G, L2 and M, draw no tree; A, C, F1, S and W, over explored land, 500 to 1 400). The one the trees were drawn with.
    pub sight: Option<Arc<wce_terrain_io::attila::shroud::CampaignShroud>>,
    trees_sight: Option<usize>,

    /// The farmland the trees were last built against (its hex cells hide the removable trees), and its key (the roads' pointer).
    farms: Option<Farms>,

    /// The shown map's placed effects (document, `.terry` revision), and the view's season as a bit of their `seasons` (spring 1,
    /// summer 2, autumn 4, winter 8; the tool sets it); those of the season near the camera are drawn.
    effects: Option<(DocumentId, u64, Vec<PlacedEffect>)>,
    pub season_bit: u32,

    /// The effects the packs don't have, as the log told of them.
    effects_missing: Vec<String>,

    /// The scene's snow mask (its path) read for the effects' snow zone; none: no mask (nothing in the snow zone).
    snow: Option<(String, Option<SnowGrid>)>,
    pub effect_count: usize,

    /// The placed effects handed over, by effect (for `terrain_props`).
    pub effect_names: std::collections::BTreeMap<String, usize>,

    /// The drawn effect nearest the camera's target: its effect and position in the view (`terrain_props`).
    pub effect_near: Option<(String, [f32; 3])>,

    /// Per drawn tree within the props' radius: the file's y and the ground's height in the list's units (the view's over k)
    /// (`terrain_props`).
    pub heights: Vec<(f32, f32)>,

    /// The props near the camera that move (a model with its own clip: the fauna, `wce_render::animated_prop`): key, world, model;
    /// posed every frame (`pose_animated`), not drawn as models.
    animated: Vec<(u64, Float4x4, String)>,

    /// Each model's clip (none: it has none, or it does not load), and whether a model has one.
    clips: std::collections::HashMap<String, Option<Arc<wce_render::animated_prop::AnimatedProp>>>,
    has_clip: std::collections::HashMap<String, bool>,
    animated_drawn: std::collections::HashMap<u64, EntityId>,
    pub animated_count: usize,
}

impl Default for PropModels {
    fn default() -> Self {
        Self {
            on: true,
            radius_cells: 96.0,
            layer: 0,
            prop_layer: 0,
            drawn: Default::default(),
            built_full: None,
            built_ground: None,
            trees_drawn: Default::default(),
            tree_disc: None,
            pick_trees: false,
            picked_trees: false,
            lift: None,
            land_moved: false,
            trees_of: (0, 0),
            built: None,
            count: 0,
            props: None,
            scene_changes: 0,
            sizes: None,
            trees: None,
            tree_count: 0,
            sight: None,
            trees_sight: None,
            farms: None,
            effects: None,
            effects_missing: vec![],
            snow: None,
            season_bit: 2,
            effect_count: 0,
            effect_names: std::collections::BTreeMap::new(),
            effect_near: None,
            cities: None,
            cities_next: None,
            cities_reads: 0,
            city_count: 0,
            heights: vec![],
            animated: vec![],
            clips: Default::default(),
            has_clip: Default::default(),
            animated_drawn: Default::default(),
            animated_count: 0,
        }
    }
}

type SettlementsCell = Arc<std::sync::OnceLock<Option<Arc<Settlements>>>>;

/// Starts the read of a map's settlements at its start, away from the UI.
fn read_settlements(e: &Editor, d: &MapDocument) -> SettlementsCell {
    let cell = Arc::new(std::sync::OnceLock::new());
    let (_, name) = crate::tool::map_kind(&d.name);
    let name = name.to_owned();
    let game = e.game();
    let (files, dir) = (e.files(), e.settings_ref().game_dir());
    let out = cell.clone();
    let made = d.start.made.clone();
    std::thread::spawn(move || {
        let cities = (|| {
            let source = CampaignSource::open(files?, game, dir).ok()?.with_start(made);
            let tables = wce_terrain_io::attila::cities::DisplayTables::read(&source);
            let map_data = source.map_file(&name, "map_data.esf").ok()?;
            let start = source.start(&name).ok()?;
            let cities = wce_terrain_io::attila::cities::read(&map_data, &start.startpos, &tables).ok()?;
            let thrones = game.key == wce_foundation::game::GameProfile::THRONES_OF_BRITANNIA.key;
            let flags = flag_colours(&source, thrones);
            Some(Arc::new(Settlements { cities, flags }))
        })();
        let _ = out.set(cities);
    });
    cell
}

impl PropModels {
    /// The start changed: its settlements are read again at the next update.
    pub fn forget_start(&mut self) {
        self.cities = None;
        self.built = None;
    }

    /// The start was made again: its settlements are read beside the ones drawn, which stay until then.
    pub fn follow_start(&mut self) {
        self.cities_next = Some(None);
    }

    /// Waits up to `max` for the settlements' read (scripts: `terrain_settle`). False: still reading.
    pub fn wait_cities(&self, max: std::time::Duration) -> bool {
        let next = self.cities_next.as_ref().and_then(Option::as_ref);
        let Some((_, cell)) = next.or(self.cities.as_ref()) else { return true };
        let t0 = std::time::Instant::now();
        while cell.get().is_none() {
            if t0.elapsed() >= max {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// `ground`: the drawn ground at a frame point (the LF and the tiles' own heights, `MapView::ground_at`), which the props, trees and
    /// buildings stand on; `loaded`: the view's tiles in memory, which build the models again as more come (each brings its ground).
    /// The land's heights were edited: the trees follow.
    pub fn land_moved(&mut self) {
        self.land_moved = true;
    }

    /// Finds, on a worker, how far the land of the document has moved since its trees were read. `wait`: until it is known.
    pub fn follow_land(&mut self, e: &mut Editor, doc: DocumentId, wait: bool) {
        let Some(d) = e.docs.find_as_mut::<MapDocument>(doc) else { return };
        loop {
            if self.lift.as_ref().is_none_or(|(id, _)| *id != doc) || self.land_moved && matches!(self.lift, Some((_, Lifting::Known))) {
                self.land_moved = false;
                let land = d.lf_field(LfRole::Land).map(|f| PagedU16::from_grid(f.grid().clone()));
                let Some(((file, land), built)) = d.forest_file().zip(land).zip(d.model().map(|m| m.built)) else {
                    self.lift = Some((doc, Lifting::Known));
                    return;
                };
                let cell = Arc::new(std::sync::OnceLock::new());
                let out = cell.clone();
                std::thread::spawn(move || {
                    let _ = out.set(file.lift(&land, built).map(Arc::new));
                });
                self.lift = Some((doc, Lifting::Asked(cell)));
            }
            let Some((_, state @ Lifting::Asked(_))) = &mut self.lift else { return };
            let Lifting::Asked(cell) = &*state else { return };
            let known = if wait { Some(cell.wait()) } else { cell.get() };
            let Some(known) = known.cloned() else { return };
            d.forest_lift = known;
            *state = Lifting::Known;
            if !self.land_moved {
                return;
            }
        }
    }

    pub fn trees(&self, doc: DocumentId) -> Option<&CampaignTrees> {
        self.trees.as_ref().filter(|(id, ..)| *id == doc)?.2.as_ref()
    }

    pub fn update(&mut self, e: &mut Editor, doc: DocumentId, frame: Option<Arc<Frame>>, ground: &dyn Fn(f64, f64) -> f32, loaded: usize) {
        let Some(frame) = frame.filter(|_| self.on) else { return self.clear(e) };
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return self.clear(e) };
        // A map without a `.terry` (Rome 2's built campaign maps) still has its settlements and forests.
        let p = d.project();
        let tf = d.terry_frame;
        if !tf.y_from_lf {
            // Battle maps: their props come with the tiles.
            return self.clear(e);
        }

        let cam = e.viewport.camera();
        let (tx, tz) = tf.from_frame(f64::from(cam.target.x), f64::from(cam.target.z));
        let quarter = (self.radius_cells / 4.0).max(1.0) * tf.cell;
        // The start made again: its settlements take the place of the drawn ones once read.
        match &self.cities_next {
            Some(None) => self.cities_next = Some(Some((doc, read_settlements(e, d)))),
            Some(Some((_, cell))) if cell.get().is_some() => {
                self.cities = self.cities_next.take().flatten();
                self.cities_reads += 1;
            }
            _ => {}
        }

        // The settlements arriving (read on a thread) build the models again.
        let cities_ready = self.cities.as_ref().is_some_and(|(id, c)| *id == doc && c.get().is_some());
        // The season's snow mask too: it decides which trees are in deep snow.
        let mask_key = e.scene.campaign_snow.as_ref().map_or(0, |s| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s.mask.hash(&mut h);
            h.finish() & 0xffff
        });
        // The scene: its props that moved alone are drawn again, anything else draws every model again.
        let terry_rev = d.terry_revision.now();
        let mut moved = HashSet::new();
        if self.props.as_ref().is_none_or(|l| l.doc != doc || l.revision != terry_rev) {
            wce_foundation::wce_prof!("props.index");
            match p.and_then(|p| self.props.as_mut()?.follow(doc, d, p)) {
                Some(ids) => moved = ids,
                None => {
                    let of_file = || {
                        let (_, name) = crate::tool::map_kind(&d.name);
                        let bytes = e.files().and_then(|f| f.read(&format!("terrain/campaigns/{name}/prop_marker.markers")).ok());
                        PropList { doc, revision: terry_rev, list: bytes.map_or_else(Vec::new, |b| marker_props(&b)), at: None }
                    };
                    self.props = Some(p.map_or_else(of_file, |p| PropList::read(doc, terry_rev, p)));
                    self.scene_changes += 1;
                }
            }
        }

        let full = (self.scene_changes * 16 + u64::from(self.season_bit & 15)) * 65_536 + mask_key;
        // The settlements' buildings again as tiles come (in steps: each brings the ground they stand on).
        // The props' model sizes arriving too (the large props far from the target).
        let sizes_ready = self.sizes.as_ref().is_some_and(|(id, _, s)| *id == doc && s.get().is_some());
        let ground_rev =
            ((loaded / LOADED_STEP) as u64 * 2 + u64::from(cities_ready)) * 2 + u64::from(sizes_ready) + self.cities_reads * 10_007;
        let revision = full * 1_000_003 + ground_rev;
        // The season's snow mask (the scene's), which decides the effects' snow zone and the trees' snow.
        let mask = e.scene.campaign_snow.as_ref().map(|s| s.mask.clone());
        if self.snow.as_ref().map(|s| &s.0) != mask.as_ref() {
            self.snow = mask.map(|m| {
                let grid = e.files().and_then(|f| f.read(&m).ok()).and_then(|b| SnowGrid::parse(&b));
                (m, grid)
            });
            self.built = None;
        }

        // Another fog of war: the trees again (`sight`).
        if self.sight.as_ref().map(|s| Arc::as_ptr(s) as usize) != self.trees_sight {
            self.built = None;
        }

        // The trees edited, on land that was, or picked now.
        let trees_stale = self.trees.as_ref().is_some_and(|(id, rev, _)| *id != doc || *rev != d.forest_revision())
            || self.trees_of.1 != d.forest_lift.as_ref().map_or(0, |l| Arc::as_ptr(l) as usize)
            || self.picked_trees != self.pick_trees;

        let key = (doc, revision, ((tx / quarter).floor() as i64, (tz / quarter).floor() as i64));
        if self.built == Some(key) && !trees_stale && moved.is_empty() {
            return;
        }

        // The settlements: read once a map, away from the UI (its campaign's startpos: `wce_terrain_io::attila::start`).
        if self.cities.as_ref().is_none_or(|(id, _)| *id != doc) {
            self.cities = Some((doc, read_settlements(e, d)));
        }

        let cities = self.cities.as_ref().and_then(|(_, c)| c.get().cloned().flatten());

        // The forest: the document's (its edits followed tree by tree), or the game's of a map that is only looked at.
        let forest_rev = d.forest_revision();
        let mut trees_changed = vec![];
        match &mut self.trees {
            Some((id, rev, trees)) if *id == doc => {
                if *rev != forest_rev
                    && let Some((trees, forest)) = trees.as_mut().zip(d.forest())
                {
                    trees_changed = trees.follow(forest.clone());
                }
                *rev = forest_rev;
            }
            _ => {
                wce_foundation::wce_prof!("props.tree_list");
                let (_, name) = crate::tool::map_kind(&d.name);
                let path = wce_terrain_io::attila::campaign_heights::tree_list(name);
                let game = || Forest::parse(&e.files()?.read(&path).ok()?).ok().map(Arc::new);
                let forest = d.forest().cloned().or_else(game);
                self.trees = Some((doc, forest_rev, forest.map(|f| CampaignTrees::new(f, frame.map.width, frame.map.height))));
            }
        }

        if self.sizes.as_ref().is_none_or(|(id, rev, _)| *id != doc || *rev != self.scene_changes) {
            let cell: ModelSizes = Arc::new(std::sync::OnceLock::new());
            let mut models: Vec<String> = self.props.as_ref().map_or_else(Vec::new, |l| l.list.iter().map(|p| p.model.clone()).collect());
            models.sort_unstable();
            models.dedup();
            let (files, out) = (e.files(), cell.clone());
            std::thread::spawn(move || {
                let sizes = files.map_or_else(HashMap::new, |f| {
                    models.into_iter().filter_map(|m| model_half_diagonal(f.as_ref(), &m).map(|h| (m, h))).collect()
                });
                let _ = out.set(sizes);
            });
            self.sizes = Some((doc, self.scene_changes, cell));
        }

        // The placed effects: the `.terry`'s `ECVFX` as BOB exports them (`campaign::particle_markers`), else the packs' file.
        if self.effects.as_ref().is_none_or(|(id, rev, _)| *id != doc || *rev != self.scene_changes) {
            let (_, name) = crate::tool::map_kind(&d.name);
            let bytes = match p {
                Some(p) => wce_terrain_io::attila::campaign::particle_markers(p).ok(),
                None => e
                    .files()
                    .and_then(|f| f.read(&format!("terrain/campaigns/{name}/particle_emitter_marker.markers")).ok())
                    .map(|b| b.to_vec()),
            };
            let mut list = bytes.map_or_else(Vec::new, |b| marker_effects(&b));
            // By their entities, whose order the records have: an effect added or deleted leaves the others as they are.
            if let Some(p) = p {
                let ids = p.entities.iter().filter(|x| matches!(p.kind(x), EntityKind::Vfx(_))).map(|x| x.id).collect::<Vec<_>>();
                for fx in &mut list {
                    if let Some(id) = ids.get((fx.key & !EFFECT_KEY) as usize) {
                        fx.key = effect_key(*id);
                    }
                }
            }
            // Effects the packs do not have (TDD names `gaul_campaign_vfx_blossom_vfx_autumn_leaves`): the game finds nothing and shows
            // nothing; left out, listed once.
            if let Some(files) = e.files() {
                let mut missing: Vec<String> = vec![];
                list.retain(|fx| {
                    let found = files.exists(&format!("vfx/{}.xml", fx.effect));
                    if !found && !missing.contains(&fx.effect) {
                        missing.push(fx.effect.clone());
                    }

                    found
                });
                if !missing.is_empty() && missing != self.effects_missing {
                    wce_foundation::log::info(format!(
                        "terrain {name}: placed effects naming no effect in the packs, not drawn (as in the game): {}",
                        missing.join(", ")
                    ));
                }
                self.effects_missing = missing;
            }

            self.effects = Some((doc, self.scene_changes, list));
        } else if let Some(((_, _, list), p)) = self.effects.as_mut().zip(p)
            && !moved.is_empty()
        {
            for (id, x) in moved.iter().filter_map(|id| Some((*id, p.entity(*id)?))) {
                if let Some(fx) = list.iter_mut().find(|fx| fx.key == effect_key(id)) {
                    fx.matrix = wce_terrain_io::attila::campaign::matrix(p, x);
                    fx.at = [12, 13, 14].map(|i| f64::from(fx.matrix[i]));
                }
            }
        }

        wce_foundation::wce_prof!("props.build");
        let r = self.radius_cells * tf.cell;
        let k = (1.0 / tf.unit) as f32;
        // (key, world, payload, the item a click selects); no payload: already in the scene as it is (a tree kept from the last build).
        let mut out: Vec<(u64, Float4x4, Option<Payload>, u64)> = vec![];
        // A `.terry` edit (or another document) draws every model again (below); otherwise those drawn stay.
        let again = self.built.is_none() || self.built_full != Some((doc, full));
        let ground_again = self.built_ground != Some(ground_rev);
        let mut animated: Vec<(u64, Float4x4, String)> = vec![];
        let files = e.files();
        let props = self.props.as_ref().map_or(&[][..], |l| l.list.as_slice());
        // With the fog of war on, none where the faction has not explored (Rome 2's L1: the palms of the props under the clouds,
        // which the game draws nothing of).
        let sight = self.sight.clone();
        let unexplored = |x: f64, z: f64| sight.as_deref().is_some_and(|s| !s.explored(x, z * tf.z_stretch));
        // Past `r`, the large props alone (to `LARGE_PROP_REACH`), once their models' sizes are read.
        let sizes = self.sizes.as_ref().and_then(|(_, _, s)| s.get());
        for prop in props.iter().filter(|p| p.seasons & self.season_bit != 0) {
            let (w, m) = (prop.at, prop.matrix);
            let d = (w[0] - tx).hypot(w[2] - tz);
            if d > LARGE_PROP_REACH || (d > r && !sizes.is_some_and(|s| prop.large(s))) || unexplored(w[0], w[2]) {
                continue;
            }

            let (fx, fz) = tf.to_frame(w[0], w[2]);
            let mut world = Float4x4::IDENTITY;
            for row in 0..3 {
                for col in 0..3 {
                    // The marker's row `col` is the transform's column `col`.
                    world.m[row][col] = m[col * 4 + row] * k;
                }
            }

            world.m[0][3] = fx as f32;
            // At the marker's own height: most stand on the LF (the ground less the marker's height, 25 / 50 / 75 %: 1 / 10 / 33
            // frame units near Emyn Muil), but the rocks and cliff pieces are sunk into it (`cliff_med02` at 1.748, 480 units under
            // the LF there; 10 % of the props over 105): stood on the ground they floated over the hills.
            world.m[1][3] = (w[1] / tf.unit) as f32;
            world.m[2][3] = fz as f32;
            // A model with its own clip moves (the fauna): posed every frame instead.
            let moves = *self.has_clip.entry(prop.model.clone()).or_insert_with(|| {
                wce_render::animated_prop::clip_path(&prop.model).is_some_and(|c| files.as_ref().is_some_and(|f| f.exists(&c)))
            });
            if moves {
                animated.push((prop.key, world, prop.model.clone()));
                continue;
            }
            let p16 = DEFAULT_INSTANCE_PARAMS;
            let mesh = MeshInstance {
                model: prop.model.clone(),
                casts_shadow: true,
                lod: true,
                p4: [p16[0], p16[1], p16[2], p16[3]],
                p5: [p16[4], p16[5], p16[6], p16[7]],
                p6: [p16[8], p16[9], p16[10], p16[11]],
                p7: [p16[12], p16[13], p16[14], p16[15]],
                burning: false,
                faction_colours: None,
                cloth: None,
            };
            out.push((prop.key, world, Some(Payload::MeshInstance(mesh)), prop.item));
        }

        // The placed effects of the season near the camera, in the props' frame; their scale in the shaders' units (the renderer's
        // `scale * units`) is the marker's, as the game's instances (RenderDoc: the instance's scale the marker's).
        self.effect_count = 0;
        self.effect_names.clear();
        self.effect_near = None;
        let mut near = f64::MAX;
        let effects = self.effects.as_ref().map_or(&[][..], |(_, _, l)| l.as_slice());
        for fx in effects {
            let w = fx.at;
            if fx.seasons & self.season_bit == 0 || !fx.outside_destruction || (w[0] - tx).hypot(w[2] - tz) > EFFECT_RADIUS {
                continue;
            }

            // The snow zone: the season's mask at the marker (flag bits 2 / 4; no mask: outside).
            let inside = self
                .snow
                .as_ref()
                .and_then(|s| s.1.as_ref())
                .is_some_and(|g| snow_zone(g.at(w[0], w[2], f64::from(frame.map.width) * tf.cell)));
            if !fx.snow[usize::from(!inside)] {
                continue;
            }

            let (fx_x, fx_z) = tf.to_frame(w[0], w[2]);
            let mut world = Float4x4::IDENTITY;
            for row in 0..3 {
                for col in 0..3 {
                    world.m[row][col] = fx.matrix[col * 4 + row] * k;
                }
            }

            (world.m[0][3], world.m[1][3], world.m[2][3]) = (fx_x as f32, (w[1] / tf.unit) as f32, fx_z as f32);
            let vfx = VfxEmitter { effect: fx.effect.clone(), scale: fx.scale * k, mesh: None, started: false };
            let dist = (w[0] - tx).hypot(w[2] - tz);
            if dist < near {
                near = dist;
                self.effect_near = Some((fx.effect.clone(), [world.m[0][3], world.m[1][3], world.m[2][3]]));
            }

            out.push((fx.key, world, Some(Payload::VfxEmitter(vfx)), u64::MAX));
            self.effect_count += 1;
            *self.effect_names.entry(fx.effect.clone()).or_default() += 1;
        }

        // The forests near the camera: by cells (the trees' own frame), within the same radius. Those of the new disc not drawn come, those
        // of the old one outside the new go; all again for a `.terry` edit or another radius.
        let trees_scope = wce_foundation::profile::Scope::new(TREES_SLOT.get_or_init(|| wce_foundation::profile::slot("props.trees")));
        self.heights.clear();
        let mut trees_new: Vec<(TreeId, Float4x4, Payload)> = vec![];
        let mut trees_gone: Vec<TreeId> = vec![];
        // Another fog (or none): every tree again.
        let sight_key = self.sight.as_ref().map(|s| Arc::as_ptr(s) as usize);
        // A scene's edit leaves them where they are.
        let trees_of = (u64::from(self.season_bit) << 32 | mask_key, d.forest_lift.as_ref().map_or(0, |l| Arc::as_ptr(l) as usize));
        let mut trees_all = self.built.is_none_or(|b| b.0 != doc)
            || sight_key != self.trees_sight
            || self.trees_of != trees_of
            || self.picked_trees != self.pick_trees;
        self.trees_of = trees_of;
        self.trees_sight = sight_key;
        // Another farmland (or none): every tree again.
        let roads = d.view_roads.clone().filter(|_| d.roads_at_start);
        if roads.as_ref().map(Arc::as_ptr) != self.farms.as_ref().map(|f| Arc::as_ptr(&f.roads)) {
            self.farms = roads.map(|roads| Farms { cells: roads.farms.iter().map(|(c, _)| *c).collect(), roads });
            trees_all = true;
        }
        if let Some((_, _, Some(trees))) = &self.trees {
            let (cx, cy) = frame.cell_of(f64::from(cam.target.x), f64::from(cam.target.z));
            let rc = self.radius_cells as f32;
            let (a, b) = (frame.from_map.apply(0.0, 0.0), frame.from_map.apply(1.0, 0.0));
            // Drawn by the game's `rigidcampaignvegetation` (the renderer's `MeshKind::CampaignVegetation`): its instance is the list's
            // position (plus 0.4 x the mesh's pivot, the draw set's) and the turn, its vertices 0.4 of the world's units a model unit, as
            // the game's (RenderDoc, capture A: docs/re/terry.md "Forests"). The matrix's scale is that, for the culling's bounds; its
            // turn about y is what the draw set reads as the angle (the list's byte times 60 degrees).
            let k = (b.0 - a.0).hypot(b.1 - a.1) as f32;
            let unit = trees.cells_per_unit * k;
            let size = 0.4 / e.scene.game_units.max(1e-9);
            let (cx, cy) = (cx as f32, cy as f32);
            let reach = (TREE_REACH * trees.cells_per_unit).max(rc);
            // A tree in deep snow takes its model's snow diffuse (`CAMPAIGN_TREE_DISPLAY::season_change`, the season's mask 0xC4 or 0xFF
            // at it; `RIGID_MESH_CAMPAIGN_VEGETATION_V5::set_instance_batch_changes`): filed under its `#snow` model.
            let snow_grid = self.snow.as_ref().and_then(|s| s.1.as_ref());
            let (mw, mh) = (f64::from(frame.map.width.max(1)), f64::from(frame.map.height.max(1)));
            let season = self.season_bit;
            let stands = |id: &TreeId| trees.forest.tree(*id).is_some_and(|t| u32::from(t.seasons) & season != 0);
            let tree = |id: TreeId| {
                let t = trees.forest.tree(id).copied().unwrap_or(Tree { at: [0.0; 3], removable: 0, turn: 0, seasons: 0, gone: true });
                let (turn, (x, y)) = (t.turn, trees.cell(t.at));
                // The land as it is now, where it was edited.
                let file_y = t.at[1] + d.lift_at(&trees.forest, t.at) as f32;
                let snowy = snow_grid.is_some_and(|g| snow_zone(g.at_fraction(f64::from(x) / mw, f64::from(y) / mh)));
                let (fx, fz) = frame.from_map.apply(f64::from(x), f64::from(y));
                let (s, c) = (f32::from(turn) * std::f32::consts::FRAC_PI_3).sin_cos();
                let mut world = Float4x4::IDENTITY;
                world.m[0] = [c * size, 0.0, s * size, fx as f32];
                // At the list's own height, as the props at their markers'.
                world.m[1] = [0.0, size, 0.0, file_y * unit];
                world.m[2] = [-s * size, 0.0, c * size, fz as f32];
                let p16 = DEFAULT_INSTANCE_PARAMS;
                let model = &trees.models[id.kind as usize];
                let mesh = MeshInstance {
                    model: if snowy { format!("{model}{}", wce_scene::render_scene::MODEL_SNOW_SUFFIX) } else { model.clone() },
                    casts_shadow: true,
                    lod: true,
                    p4: [p16[0], p16[1], p16[2], p16[3]],
                    p5: [p16[4], p16[5], p16[6], p16[7]],
                    p6: [p16[8], p16[9], p16[10], p16[11]],
                    p7: [p16[12], p16[13], p16[14], p16[15]],
                    burning: false,
                    faction_colours: None,
                    cloth: None,
                };
                (id, world, Payload::MeshInstance(mesh))
            };

            // Where the faction has explored (the game's world: the `.terry`'s with z stretched, from the south-west corner).
            // Not under the farmland drawn.
            let sight = self.sight.as_deref();
            let farms = self.farms.as_ref();
            let explored = |i: &TreeId| {
                let seen = sight.is_none_or(|s| {
                    let (x, y) = trees.cell_of(*i);
                    let (fx, fz) = frame.from_map.apply(f64::from(x), f64::from(y));
                    let (gx, gz) = tf.from_frame(fx, fz);
                    s.explored(gx, gz * tf.z_stretch)
                });
                stands(i) && seen && farms.is_none_or(|f| !trees.hidden_by(*i, f))
            };
            match self.tree_disc.filter(|d| !trees_all && d.2 == reach) {
                Some((ox, oy, _)) if (ox, oy) == (cx, cy) => {}
                Some((ox, oy, _)) => {
                    trees_new.extend(
                        trees
                            .near_not((cx, cy), (ox, oy), reach)
                            .filter(|i| !self.trees_drawn.contains_key(&tree_item(*i)))
                            .filter(explored)
                            .map(tree),
                    );
                    trees_gone.extend(trees.near_not((ox, oy), (cx, cy), reach));
                }
                None => {
                    trees_all = true;
                    trees_new.extend(trees.near(cx, cy, reach).filter(explored).map(tree));
                }
            }

            // The edited ones again: those of the disc before are taken away, those of the new one drawn as they are now.
            if !trees_all {
                let new: HashSet<TreeId> = trees_new.iter().map(|t| t.0).collect();
                let there = |id: &TreeId| {
                    let t = trees.cell_of(*id);
                    (t.0 - cx).hypot(t.1 - cy) <= reach
                };
                trees_new.extend(trees_changed.iter().copied().filter(|i| there(i) && !new.contains(i)).filter(explored).map(tree));
                trees_gone.extend(trees_changed);
            }

            self.tree_disc = Some((cx, cy, reach));
            // The diagnostic's sample: those near the target (the LF read under all of them was a third of a rebuild).
            for i in trees.near(cx, cy, rc) {
                let Some(t) = trees.forest.tree(i) else { continue };
                let ((x, y), file_y) = (trees.cell(t.at), t.at[1]);
                let (fx, fz) = frame.from_map.apply(f64::from(x), f64::from(y));
                self.heights.push((file_y, frame.lift(fx, fz) / unit));
            }
        } else {
            trees_all = true;
            self.tree_disc = None;
        }

        drop(trees_scope);

        // The settlements' buildings near the camera at their cell's centre, standing on the ground, at the models' scale
        // (`Cities::model_scale`).
        self.city_count = 0;
        if let Some(Settlements { cities: c, flags }) = cities.as_deref() {
            let (w, h) = (f64::from(frame.map.width), f64::from(frame.map.height));
            let (a, b) = (frame.from_map.apply(0.0, 0.0), frame.from_map.apply(1.0, 0.0));
            // Frame units a model unit: the frame's per world unit times the models' world units a unit (their footprint decal, 0.405).
            let k = ((b.0 - a.0).hypot(b.1 - a.1) * w / c.grid.world.0 * c.model_scale) as f32;
            let (cx, cy) = frame.cell_of(f64::from(cam.target.x), f64::from(cam.target.z));
            // None where the faction has not explored, each model at its own point, as the trees (RenderDoc, Rome 2's L1: a walled
            // town, a resource's grove and a port's piers under the clouds that the game draws nothing of; its instances there are the
            // terrain's, the lakes' and the rivers'). A settlement whose main slot is explored can have slots that are not.
            let hidden = |at: (f64, f64)| self.sight.as_deref().is_some_and(|s| !s.explored(at.0, at.1));
            for (i, slot) in c.slots.iter().enumerate() {
                let Some(model) = &slot.model else { continue };
                let (x, y) = (slot.world.0 / c.grid.world.0 * w, (1.0 - slot.world.1 / c.grid.world.1) * h);
                if (x - cx).hypot(y - cy) > self.radius_cells {
                    continue;
                }
                if hidden(slot.world) {
                    continue;
                }

                // Turned as the sprawl is, by its sixths (a port's from its coast; the others 0 until their rule is known).
                let (fx, fz) = frame.from_map.apply(x, y);
                let (s, co) = (slot.turn as f32 * std::f32::consts::FRAC_PI_3).sin_cos();
                // A port stands on the sea's level (capture A: Salona's at y 0, its cell 35 m under the sea): on the sea bed it sank.
                let y = if slot.kind == "port" { ground(fx, fz).max(frame.sea_y()) } else { ground(fx, fz) };
                let mut world = Float4x4::IDENTITY;
                world.m[0] = [co * k, 0.0, s * k, fx as f32];
                world.m[1] = [0.0, k, 0.0, y];
                world.m[2] = [-s * k, 0.0, co * k, fz as f32];
                let p16 = DEFAULT_INSTANCE_PARAMS;
                let mesh = MeshInstance {
                    model: model.clone(),
                    casts_shadow: true,
                    lod: true,
                    p4: [p16[0], p16[1], p16[2], p16[3]],
                    p5: [p16[4], p16[5], p16[6], p16[7]],
                    p6: [p16[8], p16[9], p16[10], p16[11]],
                    p7: [p16[12], p16[13], p16[14], p16[15]],
                    burning: false,
                    faction_colours: c.owners.get(&slot.region).and_then(|o| flags.get(o)).copied(),
                    cloth: None,
                };
                out.push((CITY_KEY | i as u64, world, Some(Payload::MeshInstance(mesh)), u64::MAX));
                self.city_count += 1;
            }

            // The aqueducts of the regions with an aqueduct building, turned clockwise (seen from above) by their rotation, on the ground.
            for (i, aq) in c.aqueducts.iter().enumerate() {
                let (x, y) = (aq.world.0 / c.grid.world.0 * w, (1.0 - aq.world.1 / c.grid.world.1) * h);
                if (x - cx).hypot(y - cy) > self.radius_cells || hidden(aq.world) {
                    continue;
                }

                let (fx, fz) = frame.from_map.apply(x, y);
                let (s, co) = (aq.rotation as f32).sin_cos();
                let mut world = Float4x4::IDENTITY;
                world.m[0] = [co * k, 0.0, s * k, fx as f32];
                world.m[1] = [0.0, k, 0.0, ground(fx, fz)];
                world.m[2] = [-s * k, 0.0, co * k, fz as f32];
                let p16 = DEFAULT_INSTANCE_PARAMS;
                let mesh = MeshInstance {
                    model: aq.model.clone(),
                    casts_shadow: true,
                    lod: true,
                    p4: [p16[0], p16[1], p16[2], p16[3]],
                    p5: [p16[4], p16[5], p16[6], p16[7]],
                    p6: [p16[8], p16[9], p16[10], p16[11]],
                    p7: [p16[12], p16[13], p16[14], p16[15]],
                    burning: false,
                    faction_colours: None,
                    cloth: None,
                };
                out.push((CITY_KEY | AQUEDUCT_KEY | i as u64, world, Some(Payload::MeshInstance(mesh)), u64::MAX));
                self.city_count += 1;
            }

            // The sprawl pieces, turned clockwise (seen from above) by their sixths (the hex's neighbours go clockwise from north,
            // RPFM's `coords.rs`; ASSUMPTION: a piece's model has its first edge north).
            for (i, sp) in c.sprawl.iter().enumerate() {
                let Some(model) = &sp.model else { continue };
                let (x, y) = (sp.world.0 / c.grid.world.0 * w, (1.0 - sp.world.1 / c.grid.world.1) * h);
                if (x - cx).hypot(y - cy) > self.radius_cells || hidden(sp.world) {
                    continue;
                }

                let (fx, fz) = frame.from_map.apply(x, y);
                let (s, co) = (sp.turn as f32 * std::f32::consts::FRAC_PI_3).sin_cos();
                let mut world = Float4x4::IDENTITY;
                world.m[0] = [co * k, 0.0, s * k, fx as f32];
                // The walls 0.01 world units up (`SprawlPiece::is_wall`).
                let lift = if sp.is_wall() { 0.01 / e.scene.game_units.max(1e-9) } else { 0.0 };
                world.m[1] = [0.0, k, 0.0, ground(fx, fz) + lift];
                world.m[2] = [-s * k, 0.0, co * k, fz as f32];
                let p16 = DEFAULT_INSTANCE_PARAMS;
                let mesh = MeshInstance {
                    model: model.clone(),
                    casts_shadow: true,
                    lod: true,
                    p4: [p16[0], p16[1], p16[2], p16[3]],
                    p5: [p16[4], p16[5], p16[6], p16[7]],
                    p6: [p16[8], p16[9], p16[10], p16[11]],
                    p7: [p16[12], p16[13], p16[14], p16[15]],
                    burning: false,
                    faction_colours: c.owners.get(&sp.region).and_then(|o| flags.get(o)).copied(),
                    cloth: None,
                };
                out.push((CITY_KEY | SPRAWL_KEY | i as u64, world, Some(Payload::MeshInstance(mesh)), u64::MAX));
                self.city_count += 1;
            }
        }

        if self.layer == 0 || e.scene.layer(self.layer).is_none() || e.scene.layer(self.prop_layer).is_none() {
            for l in [self.layer, self.prop_layer] {
                if l != 0 && e.scene.layer(l).is_some() {
                    e.scene.remove_layer(l);
                }
            }
            self.layer = e.scene.add_layer(doc, "prop models");
            self.prop_layer = e.scene.add_layer(doc, wce_scene::render_scene::CAMPAIGN_PROP_LAYER);
            self.drawn.clear();
            self.trees_drawn.clear();
        }

        wce_foundation::wce_prof!("props.scene");
        // A `.terry` edit (or another document): every model again; a camera move: only the difference.
        // Removed in one pass (the scene's `remove` moves its whole list each time: 55 ms a rebuild).
        let mut gone: Vec<std::ops::Range<EntityId>> = vec![];
        // The effects that are what they were play on, moved if they are: made again, each would start again beside what is left of it.
        for (k, world, payload, _) in out.iter().filter(|o| o.0 & EFFECT_KEY != 0) {
            let Some(&ent) = self.drawn.get(k) else { continue };
            let was = e.scene.find(ent).map(|en| (en.world, payload.as_ref() == Some(&en.payload)));
            match was {
                Some((at, true)) => {
                    if at != *world {
                        e.scene.carry_emitter(ent, *world);
                    }
                }
                _ => {
                    self.drawn.remove(k);
                    gone.push(ent..ent + 1);
                }
            }
        }
        if again {
            let same = self.built_full.is_some_and(|(d, _)| d == doc);
            self.drawn.retain(|k, ent| {
                let stay = same && k & EFFECT_KEY != 0;
                if !stay {
                    gone.push(*ent..*ent + 1);
                }

                stay
            });
        } else if ground_again {
            // The settlements' buildings on the ground as it is now.
            self.drawn.retain(|k, ent| {
                let city = k & CITY_KEY != 0;
                if city {
                    gone.push(*ent..*ent + 1);
                }

                !city
            });
        }

        if trees_all {
            gone.extend(self.trees_drawn.drain().map(|(_, ent)| ent..ent + 1));
        }

        for i in trees_gone {
            gone.extend(self.trees_drawn.remove(&tree_item(i)).map(|ent| ent..ent + 1));
        }

        gone.extend(moved.iter().filter_map(|id| self.drawn.remove(id)).map(|ent| ent..ent + 1));
        let keep: wce_foundation::id_hash::IdSet<u64> = out.iter().map(|o| o.0).collect();
        self.drawn.retain(|k, ent| {
            let stay = keep.contains(k);
            if !stay {
                gone.push(*ent..*ent + 1);
            }

            stay
        });
        e.scene.remove_ranges(&gone);

        self.count = out.len() - self.city_count - self.effect_count;
        for (k, world, payload, item) in out {
            let Some(payload) = payload.filter(|_| !self.drawn.contains_key(&k)) else { continue };

            // The props (not the settlements' pieces nor the effects) on their own layer.
            let layer = if k & (CITY_KEY | EFFECT_KEY) == 0 { self.prop_layer } else { self.layer };
            let ent = e.scene.add(layer, world, payload, SourceRef { doc, item });
            // The settlements can't be picked (nothing of the document's to select).
            if (item == u64::MAX || self.pick_trees)
                && let Some(en) = e.scene.find_mut(ent)
            {
                en.locked = true;
            }

            self.drawn.insert(k, ent);
        }

        // The trees are picked on their own page, and the props on theirs.
        for (id, world, payload) in trees_new {
            let item = tree_item(id);
            let ent = e.scene.add(self.layer, world, payload, SourceRef { doc, item });
            if !self.pick_trees
                && let Some(en) = e.scene.find_mut(ent)
            {
                en.locked = true;
            }

            self.trees_drawn.insert(item, ent);
        }
        if self.picked_trees != self.pick_trees {
            for (k, ent) in &self.drawn {
                if k & (CITY_KEY | EFFECT_KEY) == 0
                    && let Some(en) = e.scene.find_mut(*ent)
                {
                    en.locked = self.pick_trees;
                }
            }
            self.picked_trees = self.pick_trees;
        }

        self.tree_count = self.trees_drawn.len();
        self.animated = animated;
        self.built = Some(key);
        (self.built_full, self.built_ground) = (Some((doc, full)), Some(ground_rev));
    }

    /// The props that move, posed for the editor's clock: their clips loaded as they come (once a model), each at a phase of its own.
    pub fn pose_animated(&mut self, e: &mut Editor, doc: DocumentId) {
        if self.layer == 0 || e.scene.layer(self.layer).is_none() {
            self.animated_drawn.clear();
            self.animated_count = 0;
            return;
        }
        let files = e.files();
        let read = |p: &str| files.as_ref().and_then(|f| f.read(p).ok()).map(|b| b.to_vec());
        let keep: HashSet<u64> = self.animated.iter().map(|a| a.0).collect();
        let gone: Vec<std::ops::Range<EntityId>> =
            self.animated_drawn.iter().filter(|(k, _)| !keep.contains(k)).map(|(_, &ent)| ent..ent + 1).collect();
        self.animated_drawn.retain(|k, _| keep.contains(k));
        e.scene.remove_ranges(&gone);
        let time = e.clock.time() as f32;
        let mut count = 0;
        for (key, world, model) in &self.animated {
            let Some(clip) = self
                .clips
                .entry(model.clone())
                .or_insert_with(|| wce_render::animated_prop::AnimatedProp::load(&read, model).map(Arc::new))
                .clone()
            else {
                continue;
            };
            let ent = *self.animated_drawn.entry(*key).or_insert_with(|| {
                let ent =
                    e.scene.add(self.layer, Float4x4::IDENTITY, Payload::CameraRig(Default::default()), SourceRef { doc, item: u64::MAX });
                if let Some(en) = e.scene.find_mut(ent) {
                    en.locked = true;
                }
                ent
            });
            // Not in step: a phase from the key.
            let phase = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / (1u64 << 24) as f32 * clip.duration();
            e.scene.update_pose(ent, *world, clip.pose(time + phase, true));
            count += 1;
        }
        self.animated_count = count;
    }

    pub fn clear(&mut self, e: &mut Editor) {
        for l in [self.layer, self.prop_layer] {
            if l != 0 {
                e.scene.remove_layer(l);
            }
        }

        (self.layer, self.prop_layer, self.built, self.count) = (0, 0, None, 0);
        (self.built_full, self.built_ground, self.tree_disc) = (None, None, None);
        self.drawn.clear();
        self.trees_drawn.clear();
        self.animated_drawn.clear();
        self.animated.clear();
    }
}

/// A campaign's settlements and their owners' flag colours.
struct Settlements {
    cities: wce_terrain_io::attila::cities::Cities,

    /// By faction: what its settlements' models take (`settlement_colours`).
    flags: HashMap<String, FactionColours>,
}

/// The factions' settlement colours (`Settlements::flags`), from their `faction_banners` (sRGB, made linear). Attila: the owner's banner
/// primary in every channel, on every model of the settlement (`CAMPAIGN_SETTLEMENT_DISPLAY` takes `m_primary_banner_colour`,
/// `CAMPAIGN_BUILDING_RENDER_OBJECT::set_colour` gives it to the whole colour group). Thrones (`thrones`): its primary, secondary,
/// tertiary and black on the flags (`GpuMesh::flag`) alone, the rest white (capture V2: Gwined's FCFCFC / A91400 / 000000 / 0 on the
/// flags, the walls white).
fn flag_colours(source: &CampaignSource, thrones: bool) -> HashMap<String, FactionColours> {
    let linear = |hex: Option<&String>| -> [f32; 3] {
        let hex = hex.map_or("", |h| h.trim().trim_start_matches('#'));
        std::array::from_fn(|i| {
            let c = hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).map_or(0.0, |b| f32::from(b) / 255.0);
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
    };
    let mut out = HashMap::new();
    for r in source.rows("faction_banners_tables") {
        let Some(key) = r.get("key") else { continue };
        let primary = linear(r.get("primary_hex"));
        let colours = if thrones {
            FactionColours { colours: [primary, linear(r.get("secondary_hex")), linear(r.get("tertiary_hex")), [0.0; 3]], flags_only: true }
        } else {
            FactionColours { colours: [primary; 4], flags_only: false }
        };
        out.entry(key.clone()).or_insert(colours);
    }
    out
}

/// The trees' profile slot (a scope ended before the function's end).
static TREES_SLOT: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();
