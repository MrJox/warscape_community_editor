//! A battle map as an editor document: where it comes from, its model (a kit map's folder read into `wce_terrain::MapModel`; a map of the
//! packs has only its built files, shown read-only), the placements it shows (BOB's fill of a kit map, the packs' tile map) and its battle
//! locations. What the map looks like is not published by the document: the Terrain tool streams it around the camera on its own layer
//! (`wce_map_view::MapView`).

use crate::forest::{item_tree, tree_item, trees_of};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_editor_core::autosave::AutosaveMeta;
use wce_editor_core::command::{CommandStack, History};
use wce_editor_core::document::{Document, DocumentCore, SaveTarget};
use wce_scene::render_scene::{LayerId, RenderScene};
use wce_terrain::MapModel;
use wce_terrain::forest::TreeId;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::tile_db::TileDatabase;

/// Where a map comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapSource {
    /// A kit layout's map folder (`raw_data/terrain/battles/<map>`): the projects' or an Assembly Kit's.
    Kit(PathBuf),

    /// A folder of the game's packs (`terrain/battles/<map>`): its built files, read-only.
    Packs(String),
}

/// The placements the view shows of a map whose cells are painted: a kit map's, or a game's own (`built::painted`).
#[derive(Clone)]
pub struct KitFill {
    pub list: Arc<wce_tile::battle_map::tile_list::TileList>,

    /// The cells' colours it was made for (an edit's cells are those that differ).
    pub tiles: Arc<Vec<[u8; 3]>>,

    /// The climates and the explicit tiles' lines it was made for.
    pub climates: Option<Arc<Vec<[u8; 3]>>>,
    pub explicit: Option<Arc<str>>,

    /// The cells with a colour that no tile fits, once an edit asked for them.
    pub bare: Option<Arc<Vec<usize>>>,

    /// What those, the climates and the explicit tiles hash to: an undo comes back to the fill of the same images.
    pub key: u64,

    /// The game's own placements, or edited a place at a time: not what BOB's fill of the images gives, so Save and Export keep the list itself.
    pub local: bool,
}

pub struct MapDocument {
    core: DocumentCore,
    history: CommandStack<Option<MapModel>>,
    // Only live source bytes, never prepared outputs: a partially published normal cannot
    // become the input of the same LF adjustment twice. Released when its LF publishes.
    normal_source_bytes: Arc<std::sync::Mutex<std::collections::BTreeMap<String, Arc<[u8]>>>>,
    io_gate: wce_foundation::operation::Gate,
    pub io_changes: Arc<std::sync::Mutex<wce_foundation::disk_changes::Changes>>,
    #[cfg(test)]
    pub(crate) publication_failure_after: Option<usize>,

    /// The map's name as the map list shows it.
    pub name: String,
    pub source: MapSource,
    pub placed: Arc<PlacedMap>,
    pub locations: Option<BattleLocations>,

    /// The tile database the map was filled with (its sets', tiles' and climates' colours name the cells).
    pub db: Arc<TileDatabase>,

    /// Where Save writes the map's folder (the projects' kit layout: `<projects>/assembly_kit/raw_data/terrain/battles/<map>`, the first
    /// place every loader looks), and what the last save said.
    pub save_dir: Option<PathBuf>,
    message: Option<String>,

    /// The cells its layer edits changed, for the views.
    pub cells: Arc<crate::cells::CellWatch>,

    /// BOB's messages of the last fill ("Failed to find tile for point x x y": a cell no tile fits).
    pub fill_messages: Vec<String>,

    /// The placements the view shows (none for a map edited by the placement, Rome 2's).
    pub kit_fill: Option<KitFill>,

    /// A kit battle map the packs have too, which opened with the game's own placements: BOB's fill has to be said when it is saved.
    pub game_placements: bool,

    /// The `.terry` scene: its revision (moves with every edit), the view's metres a scene unit, and the gizmo's gesture (its id, the
    /// items' positions when it started, the move so far: metres).
    pub terry_revision: crate::terry::TerryRevision,

    /// The generated battle catchment areas as they were when the map was opened, and as the generator made them since (`crate::areas`).
    pub(crate) areas: crate::areas::Seen,

    /// The generator's rules, for the areas made and changed by hand (the tool reads them; none: no kit has them).
    pub area_rules: Option<Arc<wce_terrain::bca::one::Rules>>,

    /// The tile at the centre of the area last inspected (its cell, the placements it was looked for in).
    pub(crate) area_tile: Option<((i32, i32), Arc<PlacedMap>, String)>,

    /// How the `.terry`'s coordinates sit on the view's frame.
    pub terry_frame: TerryFrame,
    gesture: Option<Gesture>,

    /// A campaign's roads at its start (the levels the ppd's roads take from their regions' buildings): the view draws the road tiles upgraded so
    /// ([`Self::shown_placed`]); `placed`, what is edited and saved, keeps the kit's.
    pub view_roads: Option<Arc<wce_terrain_io::attila::roads::CampaignRoads>>,

    /// A campaign's movement map, for the check of its painted tiles.
    pub movement: Option<Arc<wce_terrain_io::attila::movement::Movement>>,

    /// Whether the view draws the roads at the start's levels (else the kit's tiles).
    pub roads_at_start: bool,

    /// A campaign's start as its tables make it (`crate::start`).
    pub start: crate::start::StartState,

    /// A campaign map's trees, beside those of its model (`crate::forest`).
    pub(crate) forest: crate::forest::ForestState,

    /// A campaign map's hexes (`crate::hexes`).
    pub(crate) hexes: crate::hexes::HexState,

    /// How far the land has been moved under them since they were read, as far as it is known (made on a worker).
    pub forest_lift: Option<Arc<wce_terrain_io::attila::campaign_heights::TreeLift>>,

    /// The items of trees that took the place of the selected ones (another model): the tool selects them.
    pub moved_trees: Vec<u64>,

    /// The project's own copy of the map is what it shows: it was opened from it, or saved into it since. Else saving replaces what the
    /// project has of the map.
    pub from_project: bool,

    /// Opened from an autosave copy (the folder it reads its files from: `Editor`'s session keeps it until the session ends): modified
    /// until saved into `save_dir`.
    pub restored_from: Option<PathBuf>,
}

/// An autosave copy of a map: the files its edits made again (under `map/`), and in this file the others, read from where they are
/// (`<path in the map's folder>\t<file>` a line): a map's files are large, and most of them are not edited.
pub const AUTOSAVE_REFS: &str = "refs.txt";

/// The map's folder in an autosave copy.
pub const AUTOSAVE_MAP: &str = "map";

/// How a map's `.terry` coordinates sit on the view's frame (scene units, 128 a cell, the map's centre at 0): `frame = (terry - origin)
/// / unit` in x and z; `cell`: a map cell in `.terry` units. A battle map's `.terry` is in metres from the map's centre, 256 a cell
/// (docs/re/terry.md); a campaign map's from its bottom-left corner, z north, 0.32 a cell (the campaign database's `unit_scale` 0.2 x
/// 1.6: its props' x reach 649.9 on a map 2032 cells wide, 650.24; the game's `prop_marker.markers` has the same numbers).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerryFrame {
    pub unit: f64,
    pub origin: [f64; 2],
    pub cell: f64,

    /// The `.terry`'s y is not the view's height (the campaign's): entities stand on the LF.
    pub y_from_lf: bool,

    /// The view's z over the `.terry`'s (1: none): a campaign map is drawn in the game's world, 2 / sqrt 3 longer north to south (the
    /// game's loaders multiply the `.terry`'s z by `CAMPAIGN_Z_SCALE`).
    pub z_stretch: f64,
}

/// A campaign cell in `.terry` units when the map's world bounds are not known (`TerryFrame::campaign`).
pub const CAMPAIGN_CELL: f64 = 0.32;

impl TerryFrame {
    pub const BATTLE: Self = Self { unit: 2.0, origin: [0.0, 0.0], cell: TERRY_CELL, y_from_lf: false, z_stretch: 1.0 };

    /// A campaign map `w` x `h` cells in a world of `bounds` (its `map_data.esf`'s: min x, min z, max x, max z). The game scales the
    /// terrain to the world's width: a cell is `width / w` world units along both axes, from the bounds' min corner, rows from the map's
    /// bottom edge (678.5 / 2032 = 0.33391 on Attila's and TDD's maps: by 0.32 TDD's Argonath stood 45 cells east and 30 north of the head
    /// of Rauros, its marsh reeds off its marshes; Attila's fauna fit their land and sea best at 0.3325 .. 0.335). Without bounds, 0.32.
    pub fn campaign(w: u32, h: u32, bounds: Option<[f64; 4]>) -> Self {
        let (cell, min) = match bounds {
            Some([x0, z0, x1, _]) if w > 0 && x1 > x0 => ((x1 - x0) / f64::from(w), [x0, z0]),
            _ => (CAMPAIGN_CELL, [0.0, 0.0]),
        };
        let origin = [min[0] + f64::from(w) / 2.0 * cell, min[1] + f64::from(h) / 2.0 * cell];
        Self { unit: cell / 128.0, origin, cell, y_from_lf: true, z_stretch: wce_scene::campaign_lighting::CAMPAIGN_Z_SCALE }
    }

    /// A `.terry` point (x, z) in the frame (the view's world: z stretched on a campaign map).
    pub fn to_frame(&self, x: f64, z: f64) -> (f64, f64) {
        ((x - self.origin[0]) / self.unit, (z - self.origin[1]) / self.unit * self.z_stretch)
    }

    /// A frame point (x, z) in the `.terry`'s coordinates.
    pub fn from_frame(&self, x: f64, z: f64) -> (f64, f64) {
        (x * self.unit + self.origin[0], z / self.z_stretch * self.unit + self.origin[1])
    }

    /// A `.terry` point's map cell (x right, y down) on a map `w` x `h` cells (its centre at `w / 2`, `h / 2`, whole cells).
    pub fn cell_of(&self, x: f64, z: f64, w: u32, h: u32) -> (f64, f64) {
        ((x - self.origin[0]) / self.cell + f64::from(w / 2), f64::from(h / 2) - (z - self.origin[1]) / self.cell)
    }

    /// A map cell's point in the `.terry`'s coordinates.
    pub fn of_cell(&self, cx: f64, cy: f64, w: u32, h: u32) -> (f64, f64) {
        ((cx - f64::from(w / 2)) * self.cell + self.origin[0], (f64::from(h / 2) - cy) * self.cell + self.origin[1])
    }

    /// A coordinate snapped to the cell grid (`k`: 0 x, 1 z).
    pub fn snap(&self, v: f64, k: usize) -> f64 {
        ((v - self.origin[k]) / self.cell).round() * self.cell + self.origin[k]
    }
}

/// A gizmo gesture on `.terry` entities: the items as they were when it started, and the move so far, in the `.terry`'s units and as the
/// view's matrix.
#[derive(Clone)]
struct Gesture {
    id: u64,
    starts: std::collections::HashMap<u64, GestureStart>,

    /// The regions of a moved battle area's deployment zones, which stand on the map by themselves: each with the area it follows.
    followers: std::collections::HashMap<u64, u64>,
    trees: Vec<(TreeId, wce_terrain::forest::Tree)>,
    moved: [f64; 3],
    delta: wce_foundation::math::Float4x4,
}

/// How far a gizmo's matrix is from no turn at all, past what its own rounding is.
const TURNED: f32 = 1e-4;

/// An entity's `ECTransform` when a gesture started.
#[derive(Clone)]
pub(crate) struct GestureStart {
    /// Its position and its rotation as they were written.
    texts: [String; 2],
    pub(crate) position: [f64; 3],
    scale: [f64; 3],

    /// Its marker's matrix (`campaign::matrix`).
    matrix: [f32; 16],
}

/// Three numbers of an `ECTransform`.
pub(crate) fn texts(v: [f64; 3]) -> String {
    v.map(wce_terrain::terry::number_text).join(" ")
}

/// Cells a side of the map's grid in `.terry` metres (docs/re/terry.md).
pub const TERRY_CELL: f64 = 256.0;

/// The values offered for an enumerated `.terry` attribute (the file's own values are added to them).
/// Placements as the view draws them: with a campaign's roads ([`MapDocument::view_roads`]) their road tiles upgraded to their level's.
pub fn shown_placed(placed: &Arc<PlacedMap>, roads: Option<&wce_terrain_io::attila::roads::CampaignRoads>) -> Arc<PlacedMap> {
    match roads {
        Some(r) => Arc::new(r.apply(placed).0),
        None => placed.clone(),
    }
}

pub(crate) fn choices_of(attr: &str) -> &'static [&'static str] {
    match attr {
        "catchment_type" => &[
            "land_normal",
            "land_ambush",
            "land_bridge",
            "coastal_battle",
            "naval_normal",
            "naval_blockade",
            "naval_breakout",
            "settlement_standard",
            "settlement_sally",
            "settlement_relief",
            "settlement_unfortified",
            "port_assault",
            "unfortified_port",
            "fort_standard",
            "fort_sally",
            "fort_relief",
            "town_normal",
            "battle_arena",
            "unspecified",
        ],
        "deployment_category" => &["DZC_RIVER", "DZC_COAST"],
        "deployment_type" => &["DZT_1V1"],
        "region_type" => &["DZRT_ADDITIVE", "DZRT_SUBTRACTIVE"],
        _ => &[],
    }
}

impl MapDocument {
    pub fn new(
        name: String,
        source: MapSource,
        model: Option<MapModel>,
        placed: Arc<PlacedMap>,
        locations: Option<BattleLocations>,
        db: Arc<TileDatabase>,
    ) -> Self {
        let io_changes = Arc::new(std::sync::Mutex::new(wce_foundation::disk_changes::Changes::new(
            model.as_ref().and_then(|m| m.disk_source.as_deref()),
        )));
        let areas = crate::areas::Seen::of(model.as_ref());
        Self {
            areas,
            area_rules: None,
            area_tile: None,
            io_changes,
            io_gate: Default::default(),
            normal_source_bytes: Default::default(),
            #[cfg(test)]
            publication_failure_after: None,
            core: DocumentCore::new(),
            history: CommandStack::new(model),
            name,
            source,
            placed,
            locations,
            db,
            save_dir: None,
            message: None,
            cells: Arc::default(),
            fill_messages: vec![],
            kit_fill: None,
            game_placements: false,
            terry_revision: Arc::default(),
            terry_frame: TerryFrame::BATTLE,
            gesture: None,
            view_roads: None,
            movement: None,
            roads_at_start: true,
            start: Default::default(),
            forest: Default::default(),
            hexes: Default::default(),
            forest_lift: None,
            moved_trees: vec![],
            restored_from: None,
            from_project: false,
        }
    }

    /// Writes an autosave copy into `dir` (`Document::autosave`): the files the edits made again, and the list of the others.
    ///
    /// # Errors
    ///
    /// The map is read-only, or a file can't be made or written.
    pub fn autosave_to(&self, dir: &Path) -> Result<(), String> {
        let model = self.model().ok_or("a map of the game's packs is read-only")?;
        let mut model = model.clone();
        self.keep_fill(&mut model)?;
        let files = if model.built { wce_terrain_io::built::write(&model, Some(&self.db)) } else { wce_terrain_io::attila::write(&model) }
            .map_err(|e| e.to_string())?;
        let map = dir.join(AUTOSAVE_MAP);
        let mut refs = String::new();
        for (rel, blob) in &files.folder {
            let to = map.join(rel);
            let inside_copy = |src: &Path| self.restored_from.as_deref().is_some_and(|r| src.starts_with(r));
            match blob {
                // A file of a restored copy goes when the session ends: copied, not referred to.
                wce_tile_model::Blob::File(src) if !inside_copy(src) => {
                    refs += &format!("{rel}\t{}\n", src.display());
                    continue;
                }

                _ => {}
            }

            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }

            match blob {
                wce_tile_model::Blob::File(src) => std::fs::copy(src, &to).map(|_| ()),
                wce_tile_model::Blob::Bytes(b) => std::fs::write(&to, b),
            }
            .map_err(|e| format!("{}: {e}", to.display()))?;
        }

        self.autosave_start(dir)?;
        self.autosave_forest(dir)?;
        self.autosave_hexes(dir)?;
        std::fs::create_dir_all(&map).map_err(|e| format!("{}: {e}", map.display()))?;
        std::fs::write(dir.join(AUTOSAVE_REFS), refs).map_err(|e| format!("{}: {e}", dir.join(AUTOSAVE_REFS).display()))
    }

    /// An autosave copy made whole to be opened (`autosave_to`'s): the files it refers to are copied into its `map/` folder, and every
    /// file there is dated now, so that the first Save writes them all (it leaves a file that looks as new as the target's). Returns the
    /// map's folder.
    ///
    /// # Errors
    ///
    /// A file it refers to is gone, or can't be copied.
    pub fn complete_autosave(copy: &Path) -> Result<PathBuf, String> {
        let map = copy.join(AUTOSAVE_MAP);
        let refs = std::fs::read_to_string(copy.join(AUTOSAVE_REFS)).unwrap_or_default();
        for line in refs.lines().filter(|l| !l.is_empty()) {
            let (rel, src) = line.split_once('\t').ok_or_else(|| format!("{AUTOSAVE_REFS}: a bad line: {line}"))?;
            let to = map.join(rel);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }

            std::fs::copy(src, &to).map_err(|e| format!("{src}: {e}"))?;
        }

        let now = std::time::SystemTime::now();
        let mut pending = vec![map.clone()];
        while let Some(d) = pending.pop() {
            for e in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?.flatten() {
                if e.path().is_dir() {
                    pending.push(e.path());
                } else if let Ok(f) = std::fs::File::options().write(true).open(e.path()) {
                    let _ = f.set_modified(now);
                }
            }
        }

        Ok(map)
    }

    /// The placements as the view draws them: a campaign's road tiles at its start's levels (`view_roads`), else `placed`.
    pub fn shown_placed(&self) -> Arc<PlacedMap> {
        shown_placed(&self.placed, self.start_roads().as_deref())
    }

    /// The campaign's roads at its start when the view draws them.
    pub fn start_roads(&self) -> Option<Arc<wce_terrain_io::attila::roads::CampaignRoads>> {
        self.view_roads.clone().filter(|_| self.roads_at_start)
    }

    /// The map's files as data (a kit map; none for a map of the packs).
    pub fn model(&self) -> Option<&MapModel> {
        self.history.model().as_ref()
    }

    pub(crate) fn model_mut(&mut self) -> Option<&mut MapModel> {
        self.history.model_mut().as_mut()
    }

    /// A field of the model to paint on (a kit map's LF; none for a map of the packs). The dabs of a stroke change it directly (the
    /// file is marked edited); the finished stroke goes on the history with `push_stroke`.
    pub fn lf_field_mut(&mut self, role: wce_terrain::LfRole) -> Option<&mut wce_terrain::paged::PagedU16> {
        self.history.model_mut().as_mut().and_then(|m| m.lf_mut(role)).map(|item| item.edit())
    }

    pub fn lf_field(&self, role: wce_terrain::LfRole) -> Option<&wce_terrain::paged::PagedU16> {
        self.model().and_then(|m| m.lf(role)).map(|item| item.get())
    }

    /// The `.terry` scene (a kit map's).
    pub fn project(&self) -> Option<&wce_terrain::terry::TerryProject> {
        self.model().and_then(|m| m.project.as_ref()).map(|p| p.get())
    }

    /// The `.terry` scene to change (the file is marked edited); a structural edit goes on the history with `push_terry` after.
    pub fn project_mut(&mut self) -> Option<&mut wce_terrain::terry::TerryProject> {
        self.history.model_mut().as_mut().and_then(|m| m.project.as_mut()).map(|p| p.edit())
    }

    /// A `.terry` edit onto the history (applied by pushing it, or already done: `TerrySpliceCommand::done`).
    pub fn push_terry(&mut self, cmd: Box<dyn wce_editor_core::command::Command<Option<MapModel>>>) {
        self.history.push(cmd);
    }

    /// Adds, takes away or changes entities of the `.terry`, `f` making the splices: one step on the history.
    ///
    /// # Errors
    ///
    /// The map has no `.terry`, or what `f` says.
    pub fn edit_scene(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut wce_terrain::terry::TerryProject) -> Result<Vec<wce_formats::xml_doc::XmlSplice>, String>,
    ) -> Result<(), String> {
        let revision = self.terry_revision.clone();
        let p = self.project_mut().ok_or("this map has no .terry project")?;
        p.take_touched();
        let splices = f(p)?;
        let touched = p.take_touched().into();
        self.push_terry(Box::new(crate::terry::TerrySpliceCommand { name: name.to_owned(), splices, touched, done: true, revision }));
        Ok(())
    }

    /// Names an entity of the scene.
    pub fn rename_entity(&mut self, id: u64, name: &str) {
        let revision = self.terry_revision.clone();
        let Some(before) = self.project().and_then(|p| p.entity(id)).map(|x| x.name.clone()).filter(|b| b != name) else { return };
        let (component, attr, after) = (String::new(), "name".to_owned(), name.to_owned());
        self.push_terry(Box::new(crate::terry::TerryAttrCommand { id, component, attr, before, after, key: 0, revision }));
    }

    /// What was done to the scene since a revision of it, with all that hangs from what was; none: too long ago, read it again.
    pub fn scene_since(&self, revision: u64) -> Option<crate::terry::SceneChanges> {
        let mut c = self.terry_revision.since(revision)?;
        if let Some(p) = self.project() {
            c.changed = p.with_descendants(c.changed);
            c.moved = p.with_descendants(c.moved);
            c.moved.retain(|id| !c.changed.contains(id));
        }
        Some(c)
    }

    /// An entity's position in the view's frame (scene units).
    pub fn frame_position(&self, id: u64) -> Option<wce_foundation::math::Float3> {
        let p = self.project()?;
        let e = p.entity(id)?;
        // A deployment zone has no place: its regions'.
        let w = if p.component(e, "ECTransform").is_none() && !e.children.is_empty() {
            // The middle of their outlines.
            let middle = |c: u64| {
                let w = p.world_position(c);
                let pts = p.entity(c).and_then(|r| p.polyline(r)).map_or(vec![], |l| l.0);
                let (lo, hi) = pts.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), q| {
                    ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
                });
                if pts.is_empty() { w } else { [w[0] + (lo[0] + hi[0]) / 2.0, w[1], w[2] + (lo[1] + hi[1]) / 2.0] }
            };
            let at: Vec<[f64; 3]> = e.children.iter().map(|&c| middle(c)).collect();
            std::array::from_fn(|k| at.iter().map(|v| v[k]).sum::<f64>() / at.len() as f64)
        } else {
            p.world_position(id)
        };
        let t = self.terry_frame;
        let (x, z) = t.to_frame(w[0], w[2]);
        Some(wce_foundation::math::Float3::new(x as f32, (w[1] / t.unit.max(1e-9)) as f32, z as f32))
    }

    /// The LF height (metres) under a `.terry` point (metres from the map's centre).
    pub fn lf_metres_at(&self, x: f64, z: f64) -> f64 {
        let (cx, cy) = self.terry_frame.cell_of(x, z, self.placed.width, self.placed.height);
        self.placed.lf_metres(cx, cy)
    }

    /// The `.terry` y of a new entity standing on the LF at a point: a battle map's the LF's metres; a campaign map's as its props and
    /// trees have theirs, 5 / 128 of a cell an LF metre (the medians of `main_attila_map`'s 14 329 props and 123 029 trees over
    /// their ground agree within 4 %), the drawn ground's own scale.
    pub fn terry_y_at(&self, x: f64, z: f64) -> f64 {
        let m = self.lf_metres_at(x, z);
        if !self.terry_frame.y_from_lf {
            return m;
        }

        m / 0.2 * self.terry_frame.unit
    }

    /// A cell layer of the model to paint on (its index in `MapModel::layers`; the file is marked edited); the finished stroke goes on the
    /// history with `push_cells`.
    pub fn cell_layer_mut(&mut self, k: usize) -> Option<&mut wce_terrain::cells::CellLayer> {
        self.history.model_mut().as_mut().and_then(|m| m.layers.get_mut(k)).map(|(_, item)| item.edit())
    }

    pub fn cell_layer(&self, k: usize) -> Option<&wce_terrain::cells::CellLayer> {
        self.model().and_then(|m| m.layers.get(k)).map(|(_, item)| item.get())
    }

    /// A finished cell stroke onto the history (in the layer already).
    pub fn push_cells(&mut self, cmd: crate::cells::CellStrokeCommand) {
        use wce_editor_core::command::History;
        self.history.push(Box::new(cmd));
        self.history.break_merge();
    }

    /// A no-go map made from the tiles of a battle map that has none, on the history. Its layer.
    ///
    /// # Errors
    ///
    /// The map has one, or takes none.
    pub fn make_nogo(&mut self) -> Result<usize, String> {
        use wce_terrain::{LayerRole, MapKind, nogo};
        use wce_terrain_io::attila::nogo::FILE;
        let m = self.model().filter(|m| !m.built && m.kind == MapKind::Battle).ok_or("only a battle map's project takes a no-go map")?;
        // (One that doesn't read as its kind is kept as it is.)
        if m.layer(&LayerRole::NoGo).is_some() || m.carried.keys().any(|k| k.eq_ignore_ascii_case(FILE)) {
            return Err(format!("the map has a {FILE} already"));
        }

        let origin = wce_tile_model::Blob::Bytes(Arc::from(&[][..]));
        let mut item = wce_terrain::Item::new(FILE, nogo::from_tiles(&self.placed), origin);
        item.edit();
        self.push_command(Box::new(crate::cells::NewLayerCommand { role: LayerRole::NoGo, item }));
        Ok(self.model().map_or(0, |m| m.layers.len() - 1))
    }

    /// Finished edits onto the history as one step (they are in the model already).
    pub fn push_steps(&mut self, cmd: crate::cells::StepsCommand) {
        self.push_command(Box::new(cmd));
    }

    /// An edit of the explicit tiles onto the history (applied by pushing it).
    pub fn push_explicit(&mut self, cmd: crate::cells::ExplicitCommand) {
        use wce_editor_core::command::History;
        self.history.push(Box::new(cmd));
        self.history.break_merge();
    }

    /// An edit of a built map's placements onto the history (applied).
    pub fn push_tile_list(&mut self, cmd: crate::cells::TileListCommand) {
        use wce_editor_core::command::History;
        self.history.push(Box::new(cmd));
        self.history.break_merge();
    }

    /// A finished stroke onto the history (it is in the field already: applying it again changes nothing).
    pub fn push_stroke(&mut self, cmd: crate::lf::LfStrokeCommand) {
        self.push_command(Box::new(cmd));
    }

    /// An edit of the trees onto the history: one of a gesture's goes in the step before.
    pub(crate) fn push_forest(&mut self, cmd: Box<dyn wce_editor_core::command::Command<Option<MapModel>>>) {
        use wce_editor_core::command::History;
        let alone = cmd.merge_key() == 0;
        self.history.push(cmd);
        if alone {
            self.history.break_merge();
        }
    }

    pub(crate) fn push_command(&mut self, cmd: Box<dyn wce_editor_core::command::Command<Option<MapModel>>>) {
        use wce_editor_core::command::History;
        self.history.push(cmd);
        self.history.break_merge();
    }

    /// A line for the panel: the map's size and what it holds.
    pub fn summary(&self) -> String {
        let m = &self.placed;
        let mut s = format!("{} x {} cells, {} placements", m.width, m.height, m.placements.len());
        if let Some(lf) = &m.lf {
            s += &format!(", LF {} x {}", lf.w, lf.h);
        }

        if let Some(l) = &self.locations {
            s += &format!(", {} battle locations", l.types.iter().map(|(_, v)| v.len()).sum::<usize>());
        }

        if let Some(p) = self.model().and_then(|m| m.project.as_ref()) {
            s += &format!(", {} .terry entities", p.get().entities.len());
        }

        s
    }

    /// [`Self::summary`] as (what, how much) rows (the Terrain panel's table).
    pub fn summary_rows(&self) -> Vec<(&'static str, String)> {
        let m = &self.placed;
        // Thousands apart: "431 153".
        let n = |v: usize| {
            let d = v.to_string();
            d.chars().enumerate().fold(String::new(), |mut o, (i, c)| {
                if i > 0 && (d.len() - i).is_multiple_of(3) {
                    o.push(' ');
                }
                o.push(c);
                o
            })
        };
        let mut s = vec![("cells", format!("{} x {}", n(m.width as usize), n(m.height as usize))), ("placements", n(m.placements.len()))];
        if let Some(lf) = &m.lf {
            s.push(("LF samples", format!("{} x {}", n(lf.w as usize), n(lf.h as usize))));
        }

        if let Some(l) = &self.locations {
            s.push(("battle locations", n(l.types.iter().map(|(_, v)| v.len()).sum::<usize>())));
        }

        if let Some(p) = self.model().and_then(|m| m.project.as_ref()) {
            s.push((".terry entities", n(p.get().entities.len())));
        }

        s
    }
}

/// After another version of a map was saved over a project's: the sources only the replaced one had go (its placements would be taken for
/// this map's), files that are no source stay. Returns the files removed.
fn drop_replaced(dir: &Path, written: &std::collections::BTreeMap<String, wce_tile_model::Blob>) -> Vec<PathBuf> {
    let mut gone = vec![];
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let left = wce_terrain_io::attila::is_source(&name) && !written.keys().any(|k| k.eq_ignore_ascii_case(&name));
        if left {
            match std::fs::remove_file(f.path()) {
                Ok(()) => gone.push(f.path()),
                Err(e) => wce_foundation::log::warn(format!("{}: of the replaced map, not removed: {e}", f.path().display())),
            }
        }
    }

    gone
}

impl Document for MapDocument {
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
        self.name.clone()
    }

    fn kind(&self) -> String {
        "battle_map".to_owned()
    }

    /// Nothing of its own: the tool's map view is on the scene.
    fn publish(&mut self, _scene: &mut RenderScene, _layer: LayerId) {}

    fn can_save(&self) -> bool {
        self.model().is_some() && self.save_dir.is_some()
    }

    fn modified(&self) -> bool {
        self.history.modified() || self.restored_from.is_some() || self.start_unsaved()
    }

    fn revert(&mut self) -> Result<String, String> {
        if self.restored_from.is_some() {
            return Err(format!("{} was restored from an autosave: close it without saving and open it again", self.name));
        }

        let to = self
            .history
            .saved_position()
            .ok_or("the saved state is no longer in the history: close it without saving and open it again")?;
        self.history.jump_to(to);
        Ok(format!("{} as saved (Redo brings the edits back)", self.name))
    }

    fn autosave_meta(&self) -> Option<AutosaveMeta> {
        Some(AutosaveMeta {
            kind: self.kind(),
            title: self.name.clone(),
            target: self.save_dir.clone().filter(|_| self.model().is_some())?,
            open: self.name.clone(),
            inner: AUTOSAVE_MAP.to_owned(),
            ..AutosaveMeta::default()
        })
    }

    fn autosave(&mut self, dir: &Path) -> Result<(), String> {
        self.autosave_to(dir)
    }

    fn save_destination(&self) -> Option<PathBuf> {
        self.save_dir.clone()
    }

    fn save_message(&self) -> Option<String> {
        self.message.clone()
    }

    /// Stage the complete native output before per-file publication; exact content is retained.
    fn save(&mut self, target: &SaveTarget) -> Result<(), String> {
        self.save_native(target, false)
    }
    fn save_overwrite(&mut self, target: &SaveTarget) -> Result<(), String> {
        self.save_native(target, true)
    }
    fn save_changes(&self, target: &SaveTarget) -> Result<Option<String>, String> {
        if self.io_gate.busy() {
            return Err("Busy: this document is already saving or exporting".into());
        }
        let dir = if target.path.as_os_str().is_empty() { self.save_dir.as_ref().ok_or("no save destination")? } else { &target.path };
        let changed = self.io_changes.lock().map_err(|e| e.to_string())?.reason(dir)?;
        if changed.is_none() && self.is_save_dir(dir)? {
            return Ok(self.start_changed()?.or(self.forest_changed()?).or(self.image_changed()?).or(self.hexes_changed()?));
        }
        Ok(changed)
    }

    fn source_key(&self) -> String {
        match &self.source {
            MapSource::Packs(folder) => folder.to_lowercase(),
            MapSource::Kit(_) => String::new(),
        }
    }

    fn opened_from(&self, path: &str) -> bool {
        let MapSource::Kit(dir) = &self.source else { return false };
        let p = Path::new(path);
        p == dir || p.parent() == Some(dir.as_path())
    }

    fn shows_scene(&self) -> bool {
        true
    }

    fn describe(&self, item: wce_scene::render_scene::SourceRef) -> String {
        if let Some(id) = item_tree(item.item) {
            return self.describe_tree(id);
        }
        let Some(p) = self.project() else { return String::new() };
        p.entity(item.item).map_or_else(String::new, |e| format!("{} ({})", e.name, p.kind(e).name()))
    }

    /// An entity's name and its components' attributes: numbers, vectors, switches, the enumerated ones as choices.
    /// Several entities: the components they all have, each attribute they all have (the first's value, with how many differ); an edit
    /// sets it on all of them, one step on the history. Three-number attributes (positions, rotations) are shown, not edited.
    fn inspect_many(&mut self, items: &[wce_scene::render_scene::SourceRef], ins: &mut dyn wce_editor_core::inspector::Inspector) -> bool {
        use crate::terry::{TerryAttrCommand, TerryAttrsCommand};
        if let Some(trees) = trees_of(items) {
            self.inspect_trees(&trees, ins);
            return true;
        }
        let Some(p) = self.project() else { return false };
        let ents: Vec<wce_terrain::terry::TerryEntity> = items.iter().filter_map(|s| p.entity(s.item).cloned()).collect();
        if ents.len() < 2 {
            return false;
        }

        let revision = self.terry_revision.clone();
        ins.section(&format!("{} entities", ents.len()));
        let mut kinds: Vec<String> = ents.iter().map(|e| p.kind(e).name()).collect();
        kinds.sort();
        kinds.dedup();
        ins.text("kinds", "kinds", &kinds.join(", "));
        let areas = ents.iter().all(|e| self.is_battle_area(e.id));
        let protect = areas.then(|| self.inspect_protected(&ents.iter().map(|e| e.id).collect::<Vec<_>>(), ins)).flatten();
        let mut edit: Option<(String, String, String)> = None;
        for (cname, c) in &ents[0].components {
            let all: Vec<usize> = ents.iter().filter_map(|e| p.component(e, cname)).collect();
            if all.len() != ents.len() || (areas && cname == "ECProcedural") {
                continue;
            }

            ins.section(cname);
            let attrs: Vec<String> = p.doc.elements()[*c].attrs.iter().map(|a| a.name.clone()).collect();
            for a in attrs {
                let values: Vec<Option<String>> = all.iter().map(|&k| p.doc.get(k, &a)).collect();
                if values.iter().any(Option::is_none) {
                    continue;
                }

                let values: Vec<String> = values.into_iter().flatten().collect();
                let v = values[0].clone();
                let differ = values.iter().filter(|x| **x != v).count();
                let label = if differ == 0 { a.clone() } else { format!("{a} ({differ} differ)") };
                let field = format!("many.{cname}.{a}");
                let nums: Vec<f64> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let all_numbers = !v.is_empty() && nums.len() == v.split_whitespace().count();
                let mut set = |after: String| edit = Some((cname.clone(), a.clone(), after));
                if v == "true" || v == "false" {
                    let mut b = v == "true";
                    if ins.edit_bool(&field, &label, &mut b) {
                        set(b.to_string());
                    }
                } else if !choices_of(&a).is_empty() {
                    let list = self.choices(&a, &v);
                    let mut k = list.iter().position(|x| *x == v).unwrap_or(0) as i32;
                    if ins.edit_choice(&field, &label, &mut k, &list) {
                        set(list[k.max(0) as usize].clone());
                    }
                } else if all_numbers && nums.len() == 1 {
                    let mut f = nums[0] as f32;
                    if ins.edit_float(&field, &label, &mut f, 1.0, -1.0e9, 1.0e9) {
                        set(wce_terrain::terry::number_text(f64::from(f)));
                    }
                } else if all_numbers {
                    ins.text(&field, &label, &v);
                } else {
                    let mut t = v.clone();
                    if ins.edit_string(&field, &label, &mut t) {
                        set(t);
                    }
                }
            }
        }

        let remake = areas && self.inspect_zones_button(ents.len(), true, ins);
        let ended = ins.gesture_ended();
        if let Some((component, attr, after)) = edit {
            let mut key: u64 = 0xcbf2_9ce4_8422_2325;
            for b in component.bytes().chain(attr.bytes()).chain(ents.iter().flat_map(|e| e.id.to_le_bytes())) {
                key = (key ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }

            let edits = ents
                .iter()
                .filter_map(|e| {
                    let c = p.component(e, &component)?;
                    let before = p.doc.get(c, &attr)?;
                    Some(TerryAttrCommand {
                        id: e.id,
                        component: component.clone(),
                        attr: attr.clone(),
                        before,
                        after: after.clone(),
                        key: 0,
                        revision: revision.clone(),
                    })
                })
                .collect();
            self.push_terry(Box::new(TerryAttrsCommand { edits, key: key | 1 }));
        }

        if let Some(on) = protect {
            let ids: Vec<u64> = ents.iter().map(|e| e.id).collect();
            let _ = self.protect_areas(&ids, on);
        }

        if remake {
            self.remake_zones_said(&ents.iter().map(|e| e.id).collect::<Vec<_>>());
        }

        if ended {
            self.history.break_merge();
        }

        true
    }

    fn inspect(&mut self, item: wce_scene::render_scene::SourceRef, ins: &mut dyn wce_editor_core::inspector::Inspector) {
        use crate::terry::TerryAttrCommand;
        if let Some(id) = item_tree(item.item) {
            return self.inspect_trees(&[id], ins);
        }
        let Some(p) = self.project() else { return };
        let Some(e) = p.entity(item.item).cloned() else { return };
        let revision = self.terry_revision.clone();
        let key_of = |c: &str, a: &str| {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ item.item;
            for b in c.bytes().chain(a.bytes()) {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }

            h | 1
        };

        let mut edits: Vec<TerryAttrCommand> = vec![];
        ins.section(&format!("{} ({})", e.name, p.kind(&e).name()));
        let mut name = e.name.clone();
        if ins.edit_string("name", "name", &mut name) {
            edits.push(TerryAttrCommand {
                id: e.id,
                component: String::new(),
                attr: "name".to_owned(),
                before: e.name.clone(),
                after: name,
                key: key_of("", "name"),
                revision: revision.clone(),
            });
        }

        let area = self.is_battle_area(e.id);
        let zone = matches!(p.kind(&e), wce_terrain::terry::EntityKind::DeploymentZone);
        let protect = area.then(|| self.inspect_protected(&[e.id], ins)).flatten();
        ins.text("id", "id", &format!("{:x}", e.id));
        if !zone {
            let w = p.world_position(e.id);
            ins.text("world", "on the map (m)", &format!("{:.1}, {:.1}, {:.1}", w[0], w[1], w[2]));
        }

        let asked = if area {
            self.inspect_area(&e, ins)
        } else if zone {
            self.inspect_zone(&e, ins)
        } else {
            crate::areas::Asked::default()
        };
        let Some(p) = self.project() else { return };
        let known = |n: &str| (area && crate::areas::KNOWN.contains(&n)) || (zone && n == "ECDeploymentZone");
        for (cname, c) in e.components.iter().filter(|(n, _)| !known(n)) {
            ins.section(cname);
            let attrs: Vec<(String, String)> =
                p.doc.elements()[*c].attrs.iter().map(|a| (a.name.clone(), p.doc.get(*c, &a.name).unwrap_or_default())).collect();
            for (a, v) in attrs {
                let field = format!("{cname}.{a}");
                let mut push = |after: String| {
                    edits.push(TerryAttrCommand {
                        id: e.id,
                        component: cname.clone(),
                        attr: a.clone(),
                        before: v.clone(),
                        after,
                        key: key_of(cname, &a),
                        revision: revision.clone(),
                    })
                };
                let nums: Vec<f64> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let all_numbers = !v.is_empty() && nums.len() == v.split_whitespace().count();
                if v == "true" || v == "false" {
                    let mut b = v == "true";
                    if ins.edit_bool(&field, &a, &mut b) {
                        push(b.to_string());
                    }
                } else if !choices_of(&a).is_empty() {
                    let list = self.choices(&a, &v);
                    let mut k = list.iter().position(|x| *x == v).unwrap_or(0) as i32;
                    if ins.edit_choice(&field, &a, &mut k, &list) {
                        push(list[k.max(0) as usize].clone());
                    }
                } else if all_numbers && nums.len() == 3 {
                    let mut f = [nums[0] as f32, nums[1] as f32, nums[2] as f32];
                    if ins.edit_float3(&field, &a, &mut f, 1.0) {
                        push(f.iter().map(|&x| wce_terrain::terry::number_text(f64::from(x))).collect::<Vec<_>>().join(" "));
                    }
                } else if all_numbers && nums.len() == 1 {
                    let mut f = nums[0] as f32;
                    if ins.edit_float(&field, &a, &mut f, 1.0, -1.0e9, 1.0e9) {
                        push(wce_terrain::terry::number_text(f64::from(f)));
                    }
                } else {
                    let mut t = v.clone();
                    if ins.edit_string(&field, &a, &mut t) {
                        push(t);
                    }
                }
            }

            if cname == "ECPolyline"
                && let Some((pts, closed)) = p.polyline(&e)
            {
                ins.text(&format!("{cname}.points"), "points", &format!("{} ({})", pts.len(), if closed { "closed" } else { "open" }));
            }
        }

        let ended = ins.gesture_ended();
        for cmd in edits {
            self.push_terry(Box::new(cmd));
        }

        if let Some(on) = protect {
            let _ = self.protect_areas(&[e.id], on);
        }

        self.do_area_asked(e.id, asked);

        if ended {
            self.history.break_merge();
        }
    }

    fn item_transform(&self, item: wce_scene::render_scene::SourceRef) -> Option<wce_foundation::math::Float4x4> {
        if let Some(id) = item_tree(item.item) {
            return self.tree_transform(id);
        }
        let p = self.frame_position(item.item)?;
        let mut m = wce_foundation::math::Float4x4::IDENTITY;
        if self.terry_frame.y_from_lf
            && let Some(s) = self.gesture_start(item.item)
        {
            // Its own axes, for the gizmo: not its size.
            for c in 0..3 {
                let a = &s.matrix[c * 4..c * 4 + 3];
                let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
                if n > 0.0 {
                    (m.m[0][c], m.m[1][c], m.m[2][c]) = (a[0] / n, a[1] / n, a[2] / n);
                }
            }
        }
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (p.x, p.y, p.z);
        Some(m)
    }

    /// Moves entities by the gizmo's delta: an `ECTileAlignment` one snapped to the cell grid (256 m), a battle map's root
    /// `ECLandscapeAbove` one put on the LF; a campaign map's rises and falls with the ground it is moved over, and turns too. One undo
    /// step a gesture.
    fn transform_items(&mut self, items: &[wce_scene::render_scene::SourceRef], delta: &wce_foundation::math::Float4x4, gesture: u64) {
        let u = self.terry_frame.unit;
        let d = [f64::from(delta.m[0][3]) * u, f64::from(delta.m[1][3]) * u, f64::from(delta.m[2][3]) * u / self.terry_frame.z_stretch];
        self.begin_gesture(items, gesture);
        let Some(g) = self.gesture.as_mut() else { return };
        g.moved = [g.moved[0] + d[0], g.moved[1] + d[1], g.moved[2] + d[2]];
        g.delta = *delta * g.delta;
        let g = g.clone();
        if !g.trees.is_empty() {
            self.transform_trees(&g.trees, &g.delta, gesture);
        }
        let turned = g.delta.m.iter().take(3).enumerate().any(|(i, r)| (0..3).any(|j| (r[j] - f32::from(u8::from(i == j))).abs() > TURNED));
        let Some(p) = self.project() else { return };
        let (acc, campaign) = (g.moved, self.terry_frame.y_from_lf);
        let mut sets = vec![];
        // What each battle area moved by, once it stands on the cells' grid.
        let mut went = std::collections::HashMap::new();
        for (&id, start) in g.starts.iter().filter(|s| !g.followers.contains_key(s.0)) {
            let Some(e) = p.entity(id) else { continue };
            if campaign && turned {
                sets.extend(self.turned(id, start, &g.delta, g.starts.len() == 1));
                continue;
            }
            let was = &start.texts;
            let start = start.position;
            let parent = p.transform_parent_of(id).map_or([0.0; 3], |q| p.world_position(q));
            let mut l = [start[0] + acc[0], start[1] + acc[1], start[2] + acc[2]];
            if p.component(e, "ECTileAlignment").is_some() {
                for k in [0, 2] {
                    l[k] = self.terry_frame.snap(parent[k] + l[k], k / 2) - parent[k];
                }
            }

            if campaign {
                l[1] += self.terry_y_at(l[0], l[2]) - self.terry_y_at(start[0], start[2]);
            } else if p.component(e, "ECLandscapeAbove").is_some() && p.transform_parent_of(id).is_none() {
                l[1] = self.lf_metres_at(l[0], l[2]);
            }

            went.insert(id, [l[0] - start[0], l[2] - start[2]]);
            sets.push((id, "position", if l == start { was[0].clone() } else { texts(l) }));
            if campaign {
                // Both of them in every step of a gesture, or its steps would not be one.
                sets.push((id, "rotation", was[1].clone()));
            }
        }

        for (&id, area) in &g.followers {
            if let Some((start, by)) = g.starts.get(&id).zip(went.get(area)) {
                sets.push((id, "position", self.region_moved(start, *by)));
            }
        }

        self.set_transforms(sets, gesture);
    }

    /// Scales a campaign map's entities each on its own place, along its own axes.
    fn scale_items(
        &mut self,
        items: &[wce_scene::render_scene::SourceRef],
        factor: [f32; 3],
        _delta: &wce_foundation::math::Float4x4,
        gesture: u64,
    ) {
        if !self.terry_frame.y_from_lf {
            return;
        }
        self.begin_gesture(items, gesture);
        let Some(g) = &self.gesture else { return };
        let scaled = |s: &GestureStart| [0, 1, 2].map(|i| (s.scale[i] * f64::from(factor[i]) * 1e6).round() / 1e6);
        let sets = g.starts.iter().map(|(&id, s)| (id, "scale", texts(scaled(s)))).collect();
        self.set_transforms(sets, gesture);
    }

    /// Copies of the entities where they are.
    fn duplicate_items(&mut self, items: &[wce_scene::render_scene::SourceRef]) -> Vec<wce_scene::render_scene::SourceRef> {
        let doc = items.first().map_or(0, |i| i.doc);
        let copies = self.copy_items(&items.iter().map(|i| i.item).collect::<Vec<_>>(), 0.0).unwrap_or_default();
        copies.into_iter().map(|item| wce_scene::render_scene::SourceRef { doc, item }).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::TerryFrame;

    #[test]
    fn a_campaign_frame_scales_to_the_world_width() {
        // TDD's rom_third_age_map: 2032 x 1441 cells in a world 678.5 wide; the Argonath's marker stands at the head of Rauros (its lake
        // tile from row 732, x 1052 .. 1074).
        let f = TerryFrame::campaign(2032, 1441, Some([0.0, 0.0, 678.5, 556.1439]));
        let (cx, cy) = f.cell_of(353.5, 236.4, 2032, 1441);
        assert!((cx - 1058.7).abs() < 0.1 && (cy - 732.5).abs() < 0.1, "{cx} {cy}");
        // Without bounds: 0.32 a cell.
        assert!((TerryFrame::campaign(2032, 1441, None).cell - 0.32).abs() < 1e-12);
    }
}

/// Entities under the gizmo.
impl MapDocument {
    /// The values offered for an enumerated attribute: the kit's own battle area types, when it has them; the file's `v` with them.
    fn choices(&self, attr: &str, v: &str) -> Vec<String> {
        let mut list = if attr == "catchment_type" { self.area_types() } else { vec![] };
        if list.is_empty() {
            list = choices_of(attr).iter().map(|s| (*s).to_owned()).collect();
        }
        if !list.iter().any(|x| x == v) {
            list.push(v.to_owned());
        }
        list
    }

    pub(crate) fn gesture_start(&self, id: u64) -> Option<GestureStart> {
        let p = self.project()?;
        let e = p.entity(id)?;
        let scale = p.component(e, "ECTransform").and_then(|c| p.doc.get(c, "scale")).unwrap_or_default();
        let s: Vec<f64> = scale.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        let text = |attr: &str| p.component(e, "ECTransform").and_then(|c| p.doc.get(c, attr)).unwrap_or_default();
        Some(GestureStart {
            texts: ["position", "rotation"].map(text),
            position: p.local_position(e)?,
            scale: if let [x, y, z] = s[..] { [x, y, z] } else { [1.0; 3] },
            matrix: wce_terrain_io::attila::campaign::matrix(p, e),
        })
    }

    fn begin_gesture(&mut self, items: &[wce_scene::render_scene::SourceRef], id: u64) {
        if self.gesture.as_ref().is_some_and(|g| g.id == id) {
            return;
        }
        let (ids, followers) = self.moved_with(items.iter().map(|i| i.item));
        let starts = ids.into_iter().filter_map(|i| Some((i, self.gesture_start(i)?))).collect();
        let trees = self
            .forest()
            .map_or_else(Vec::new, |f| items.iter().filter_map(|i| item_tree(i.item)).filter_map(|id| Some((id, *f.tree(id)?))).collect());
        self.gesture = Some(Gesture { id, starts, followers, trees, moved: [0.0; 3], delta: wce_foundation::math::Float4x4::IDENTITY });
    }

    /// The turn a gesture gives an entity, and the place when others turn with it: its new attributes.
    fn turned(&self, id: u64, s: &GestureStart, delta: &wce_foundation::math::Float4x4, alone: bool) -> [(u64, &'static str, String); 2] {
        let (t, d) = (self.terry_frame, &delta.m);
        let mut m = s.matrix;
        for c in 0..3 {
            let a = [s.matrix[c * 4], s.matrix[c * 4 + 1], s.matrix[c * 4 + 2]];
            for r in 0..3 {
                m[c * 4 + r] = d[r][0] * a[0] + d[r][1] * a[1] + d[r][2] * a[2];
            }
        }
        let rotation = (id, "rotation", texts(wce_terrain_io::built::turn_and_scale(&m).0));
        // One turned about itself stays exactly where it is.
        if alone {
            return [(id, "position", s.texts[0].clone()), rotation];
        }
        let (x, z) = t.to_frame(s.position[0], s.position[2]);
        let from = [x, s.position[1] / t.unit, z];
        let to: [f64; 3] = std::array::from_fn(|r| (0..3).map(|c| f64::from(d[r][c]) * from[c]).sum::<f64>() + f64::from(d[r][3]));
        let (x, z) = t.from_frame(to[0], to[2]);
        let ground = self.terry_y_at(x, z) - self.terry_y_at(s.position[0], s.position[2]);
        [(id, "position", texts([x, to[1] * t.unit + ground, z])), rotation]
    }

    /// Sets attributes of entities' `ECTransform`, as steps of a gesture.
    pub(crate) fn set_transforms(&mut self, sets: Vec<(u64, &'static str, String)>, gesture: u64) {
        let Some(p) = self.project() else { return };
        let mut edits = vec![];
        for (id, attr, after) in sets {
            let before = p.entity(id).and_then(|e| p.component(e, "ECTransform")).and_then(|c| p.doc.get(c, attr));
            let Some(before) = before else { continue };
            edits.push(crate::terry::TerryAttrCommand {
                id,
                component: "ECTransform".to_owned(),
                attr: attr.to_owned(),
                before,
                after,
                key: 0,
                revision: self.terry_revision.clone(),
            });
        }
        if edits.iter().any(|e| e.before != e.after) {
            edits.sort_by(|a, b| (a.id, &a.attr).cmp(&(b.id, &b.attr)));
            self.push_terry(Box::new(crate::terry::TerryAttrsCommand { edits, key: gesture | 1 << 63 }));
        }
    }

    /// Stands the scene's entities on the ground of the view (a campaign map's: they have no parents). How many.
    pub(crate) fn stand_entities(&mut self, ids: &[u64], ground: &dyn Fn(f64, f64) -> f32) -> usize {
        let t = self.terry_frame;
        let sets: Vec<_> = ids
            .iter()
            .filter_map(|&id| {
                let [x, _, z] = self.gesture_start(id)?.position;
                let (fx, fz) = t.to_frame(x, z);
                Some((id, "position", texts([x, f64::from(ground(fx, fz)) * t.unit, z])))
            })
            .collect();
        let n = sets.len();
        self.set_transforms(sets, 0);
        wce_editor_core::document::Document::history_mut(self).break_merge();
        n
    }

    /// Copies of entities and trees, `east` frame units to the east of them: one undo step.
    ///
    /// # Errors
    ///
    /// They can't be copied.
    pub fn copy_items(&mut self, items: &[u64], east: f64) -> Result<Vec<u64>, String> {
        let trees: Vec<_> = items.iter().filter_map(|&i| item_tree(i)).collect();
        let ids: Vec<u64> = items.iter().copied().filter(|&i| item_tree(i).is_none()).collect();
        let mut copies = vec![];
        if !trees.is_empty() {
            copies.extend(self.copy_trees(&trees, east as f32)?.into_iter().map(tree_item));
        }
        if !ids.is_empty() {
            copies.extend(self.copy_entities(&ids, east)?);
            if !trees.is_empty() {
                wce_editor_core::document::Document::history_mut(self).join_last(2, "Duplicate");
            }
        }
        Ok(copies)
    }

    /// Copies entities with their descendants (new ids, the references among them renamed), `east` further east: one step on the history.
    /// The copies' ids.
    ///
    /// # Errors
    ///
    /// The map has no scene, or a copy can't be put in it.
    pub fn copy_entities(&mut self, ids: &[u64], east: f64) -> Result<Vec<u64>, String> {
        let p = self.project().ok_or("this map has no .terry project")?;
        let roots: Vec<u64> = ids.iter().copied().filter(|&id| p.parent_of(id).is_none_or(|q| !ids.contains(&q))).collect();
        let (mut next, mut copies) = (p.next_id(), vec![]);
        let mut xml = String::new();
        for &root in &roots {
            let texts = p.entity_text(root);
            let map: std::collections::HashMap<u64, u64> = texts
                .iter()
                .map(|(old, _)| {
                    next += 1;
                    (*old, next - 1)
                })
                .collect();

            copies.extend(map.get(&root));
            for (old, text) in texts {
                let mut t = text;
                for (a, b) in &map {
                    t = t.replace(&format!("id=\"{a:x}\""), &format!("id=\"{b:x}\""));
                }

                // A cell to the east: each copied entity placed on its own (the root, a BCA's zones' regions: no transform parent in the copy).
                if p.transform_parent_of(old).is_none_or(|q| !map.contains_key(&q))
                    && let Some(pos) = p.entity(old).and_then(|x| p.local_position(x))
                {
                    let n = |v: f64| wce_terrain::terry::number_text(v);
                    t = t.replacen(
                        &format!("position=\"{} {} {}\"", n(pos[0]), n(pos[1]), n(pos[2])),
                        &format!("position=\"{} {} {}\"", n(pos[0] + east), n(pos[1]), n(pos[2])),
                        1,
                    );
                }

                // The text's own lines lose the indent of the scene's entities (insert_entities puts it back).
                let lines: Vec<&str> = t.lines().collect();
                let indent =
                    lines.iter().skip(1).filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
                for (k, l) in lines.iter().enumerate() {
                    let l = l.trim_end_matches('\r');
                    xml += if k == 0 { l } else { l.get(indent..).unwrap_or(l.trim_start()) };
                    xml.push('\n');
                }
            }
        }

        let xml = xml.trim_end().to_owned();
        // A copy of a generated battle catchment area is not the generator's: it would take it away.
        let campaign = self.terry_frame.y_from_lf;
        self.edit_scene("duplicate entities", |p| {
            let mut s = p.insert_entities(&xml).map_err(|e| e.to_string())?;
            if !campaign {
                s.extend(p.set_generated(&copies, false).map_err(|e| e.to_string())?);
            }
            Ok(s)
        })?;
        Ok(copies)
    }
}

impl MapDocument {
    pub fn begin_io(&self) -> Result<wce_foundation::operation::Lease, String> {
        self.io_gate.acquire()
    }
    pub fn normal_inputs(&self) -> Arc<std::sync::Mutex<std::collections::BTreeMap<String, Arc<[u8]>>>> {
        self.normal_source_bytes.clone()
    }
    /// The shown placements into the files the model writes, when they are not BOB's fill of a kit map.
    fn keep_fill(&self, model: &mut MapModel) -> Result<(), String> {
        match &self.kit_fill {
            Some(f) if model.built => wce_terrain_io::built::keep_placements(model, &f.list).map_err(|e| e.to_string())?,
            Some(f) => wce_terrain_io::attila::keep_placements(model, f.local.then_some(&*f.list), self.game_placements),
            None => {}
        }

        Ok(())
    }

    pub fn publication_model(&self) -> Result<MapModel, String> {
        let mut model = self.model().ok_or("a map of the game's packs is read-only")?.clone();
        for (key, bytes) in &*self.normal_source_bytes.lock().map_err(|e| e.to_string())? {
            model.carried.insert(key.clone(), wce_tile_model::Blob::Bytes(bytes.clone()));
        }
        self.keep_fill(&mut model)?;
        Ok(model)
    }
    pub fn observe_save_destination(&self) -> Result<(), String> {
        if let Some(dir) = &self.save_dir {
            self.io_changes.lock().map_err(|e| e.to_string())?.set_destination(dir)?;
        }
        Ok(())
    }
    fn is_save_dir(&self, dir: &Path) -> Result<bool, String> {
        let own = self.save_dir.as_ref().map(|own| wce_foundation::save_path::key(own)).transpose()?;
        Ok(own == Some(wce_foundation::save_path::key(dir)?))
    }
    fn save_native(&mut self, target: &SaveTarget, overwrite: bool) -> Result<(), String> {
        let _lease = self.begin_io()?;
        let dir = if target.path.as_os_str().is_empty() {
            self.save_dir.clone().ok_or("no projects folder to save into")?
        } else {
            target.path.clone()
        };
        let model = self.model().ok_or("a map of the game's packs is read-only")?;
        let attempt = std::cell::RefCell::new(self.io_changes.lock().map_err(|e| e.to_string())?.begin(&dir, overwrite)?);
        let writing = self.publication_model()?;
        let files = if writing.built {
            wce_terrain_io::built::write_project(&writing, Some(&self.db))
        } else {
            wce_terrain_io::attila::write(&writing)
        }
        .map_err(|e| e.to_string())?;
        let retained = crate::save_validation::preflight(model, &files, &dir, attempt.borrow().target_names())?;
        let outputs = files
            .folder
            .iter()
            .filter(|(name, _)| !retained.contains(*name))
            .map(|(name, blob)| {
                let source = match blob {
                    wce_tile_model::Blob::File(p) => wce_foundation::publication::Source::File(p.clone()),
                    wce_tile_model::Blob::Bytes(b) => wce_foundation::publication::Source::Bytes(b.clone()),
                };
                let mut output = wce_foundation::publication::Output::new(dir.join(name), source);
                output.priority = wce_terrain_io::publication_priority(name);
                output
            })
            .collect();
        let staged = wce_foundation::publication::Staged::prepare_changes(outputs).map_err(|e| e.to_string())?;
        let mut normal_sources = vec![];
        for (key, blob) in &files.folder {
            if key.to_ascii_lowercase().starts_with("normals/") && matches!(blob,wce_tile_model::Blob::Bytes(_)) && !self.normal_source_bytes.lock().map_err(|e|e.to_string())?.contains_key(key)
                && let Some(source)=model.carried.get(key).filter(|b|matches!(b,wce_tile_model::Blob::File(p) if wce_foundation::save_path::key(p).ok()==wce_foundation::save_path::key(&dir.join(key)).ok())) {
                normal_sources.push((key.clone(),source.bytes().map_err(|e|e.to_string())?));
            }
        }
        attempt.borrow().recheck()?;
        let owned = self.is_save_dir(&dir)?;
        // The start's tables have a folder of their own: a copy of the map elsewhere goes without them.
        let start = if owned { self.save_start(overwrite)? } else { 0 };
        let image = owned && self.save_image(overwrite)?;
        let trees = owned && self.save_forest(overwrite)?;
        let hexes = owned && self.save_hexes(overwrite)?;
        // Preflight rejection leaves active/history/dirty state untouched. A successful save publishes a completed stroke only.
        self.normal_source_bytes.lock().map_err(|e| e.to_string())?.extend(normal_sources);
        let model = self.model().ok_or("no map model")?;
        // Detach this document's mapped LF before replacement on Windows. Publication uses
        // rename exclusively; it never falls back to truncating a mapped backing file.
        for (_, item) in &model.lf {
            if !retained.contains(&item.path)
                && matches!(&item.origin,wce_tile_model::Blob::File(p)if wce_foundation::save_path::key(p)?==wce_foundation::save_path::key(&dir.join(&item.path))?)
            {
                item.get().grid().detach();
            }
        }
        let lf_source = model.lf(wce_terrain::LfRole::Land).and_then(|i| match &i.origin {
            wce_tile_model::Blob::File(p) => wce_foundation::save_path::key(p).ok(),
            _ => None,
        });
        #[cfg(test)]
        let mut failure_after = self.publication_failure_after.take();
        let result = staged.publish_checked(
            |path| {
                #[cfg(test)]
                if let Some(n) = failure_after.as_mut() {
                    if *n == 0 {
                        return Err("injected publication failure".into());
                    }
                    *n -= 1;
                }
                attempt.borrow().check_target(path)
            },
            |path| {
                attempt.borrow_mut().published(path)?;
                self.io_changes.lock().map_err(|e| e.to_string())?.published(&attempt.borrow(), path)?;
                if lf_source.as_ref().is_some_and(|source| wce_foundation::save_path::key(path).as_ref() == Ok(source)) {
                    self.normal_source_bytes.lock().map_err(|e| e.to_string())?.clear();
                }
                Ok(())
            },
        );
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.message = Some(error.to_string());
                return Err(error.to_string());
            }
        };
        let written = report.published.len();
        let kept = retained.len() + report.retained.len();

        {
            let mut changes = self.io_changes.lock().map_err(|e| e.to_string())?;
            if owned {
                changes.finish(attempt.into_inner());
            } else {
                changes.finish_copy(attempt.into_inner());
            }
        }
        if owned {
            self.history.mark_saved();
            self.restored_from = None;
            if !self.from_project && !writing.built {
                let mut changes = self.io_changes.lock().map_err(|e| e.to_string())?;
                for gone in drop_replaced(&dir, &files.folder) {
                    changes.note_owned(&gone)?;
                }
            }

            self.from_project = true;
        }
        let mut message = format!("{}: {written} files written, {kept} already there", dir.display());
        match self.own_start().map(|t| &t.campaign) {
            Some(campaign) if owned => message += &format!("; the start of {campaign}: {start} files written"),
            Some(_) => message += "; without the campaign's start (it is the project's)",
            None => {}
        }
        if trees {
            message += "; its trees written";
        } else if !owned && self.own_forest().is_some() {
            message += "; without the map's trees (they are the project's)";
        }
        if image {
            message += "; the image of its trees written";
        }
        if hexes {
            message += "; its regions and towns written";
        } else if !owned && self.own_hexes().is_some() {
            message += "; without its regions and towns (they are the project's)";
        }
        self.message = Some(message);
        Ok(())
    }
}
