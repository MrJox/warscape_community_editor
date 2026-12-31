//! The Create panel and its Space popup: everything that can be put in a tile, in one list searched by words. Buildings, trees, decals,
//! models and effects (every valid key, `TileDocument::key_catalogue`), lights, prefabs (`wce_tile::prefabs`), the gameplay markers and
//! areas, the AI regions and hints, rivers and roads. A click on an entry starts placing it (clicks on the terrain, previewed under the
//! mouse; R / Shift+R turn it, Esc stops) or drawing it (clicks; a closed shape ends on its first point, an open line with Enter or a
//! middle click). The shapes of a holder (a deployment zone's regions, a siege AI node's or edge's, a capture location's boundary) are not
//! entries: they are drawn from the holder's Inspector (`inspect_holder`). While it is placed or drawn, the Inspector shows its
//! properties (`Draft`), which every copy takes; they are kept per type until reset.
//!
//! As in TEd, the buildings and the prefabs are in folders: a building in its `battlefield_buildings` category (`Tile::building_db`: the
//! tile's own kit's table, then the projects' kit layout's and the Assembly Kits'), a prefab in its folder below `art/prefabs`; the folders come first, then the entries without one. The
//! prefabs of the projects folder (the editor's, whose prefabs placed inside stay references) are marked.

use std::sync::Arc;

use wce_editor::create_list::{self, Category, CreateList, Item, folder_order};
use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_editor_core::document::Document;
use wce_editor_core::inspector::Inspector;
use wce_foundation::math::{Float3, rotation_y, translation};
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::{BoundaryKind, Create, Draft, turned};
use wce_tool_ui::placing::{ALT_TURN_DEG_PER_PX, AltChange, AltPlacing, alt_scale_factor, alt_status};

use wce_tile::vegetation_sets::SetKind;

use crate::settings::{RECENT_KEEP, SETTINGS_ID, TileSettings};
use crate::styled;
use crate::tool::{SetInUse, TileTool, document, primary};

/// The categories, in the panel's order.
const NAMES: [&str; 12] = [
    "Buildings",
    "Vegetation",
    "Decals",
    "Models",
    "Effects",
    "Lights",
    "Prefabs",
    "Gameplay",
    "AI & regions",
    "Siege",
    "Rivers & roads",
    "References",
];

/// The categories' icons, for the rail.
const CATEGORY_ICONS: [&str; NAMES.len()] = [
    icons::HOUSE,
    icons::TREE_PINE,
    icons::IMAGE,
    icons::BOX,
    icons::SPARKLES,
    icons::LIGHTBULB,
    icons::GROUP,
    icons::FLAG,
    icons::BRAIN,
    icons::SWORDS,
    icons::WAVES,
    icons::USER,
];

/// The prefabs' place among them.
const PREFABS: usize = 6;

/// The rail's categories; the prefabs' says where they are kept when there are none.
fn categories() -> [Category; NAMES.len()] {
    std::array::from_fn(|c| Category {
        name: NAMES[c],
        icon: CATEGORY_ICONS[c],
        empty: (c == PREFABS).then_some((
            "No prefabs",
            "TEd keeps prefabs in <Assembly Kit>/raw_data/art/prefabs; new ones are saved in the projects folder's \
             assembly_kit/raw_data/art/prefabs.",
        )),
    })
}

/// The folder of the buildings no table has a category for.
const NO_CATEGORY: &str = "no category";

/// The buildings' catch-all category, with subfolders by the key's first word: its culture or style (1 487 buildings with TDD).
const GENERIC: &str = "generic";

/// A first word of fewer keys than this is not a subfolder of its own: they go to [`OTHER_BUILDINGS`].
const MIN_GROUP: usize = 5;
const OTHER_BUILDINGS: &str = "other";

/// The first word of a building's key, for its subfolder: the numbered blocks (`30_30_10`) together, the kit's two spellings as one.
fn building_group(key: &str) -> String {
    let word = key.split('_').next().unwrap_or_default().to_lowercase();
    match word.as_str() {
        "" => "blocks".to_owned(),
        w if w.starts_with(|c: char| c.is_ascii_digit()) => "blocks".to_owned(),
        "west" => "western".to_owned(),
        "cinematics" => "cinematic".to_owned(),
        _ => word,
    }
}

/// How many of the generic buildings (their keys) each first word has.
fn generic_counts<'a>(keys: impl Iterator<Item = &'a str>) -> std::collections::HashMap<String, usize> {
    let mut counts = std::collections::HashMap::new();
    for key in keys {
        *counts.entry(building_group(key)).or_default() += 1;
    }

    counts
}

/// A generic building's subfolder: its first word's, [`OTHER_BUILDINGS`] for the words with few keys.
fn generic_folder(counts: &std::collections::HashMap<String, usize>, key: &str) -> String {
    let group = building_group(key);
    if counts.get(&group).is_some_and(|&n| n >= MIN_GROUP) { group } else { OTHER_BUILDINGS.to_owned() }
}

/// The types without a key of each fixed category (category, type, drawn).
const FIXED: [(usize, &str, bool); 23] = [
    (11, "WceRefHuman", false),
    (11, "WceRefUnit", false),
    (11, "WceRefShip", false),
    (11, "WceMeasureLine", true),
    (11, "WceAngleFinder", true),
    (11, "WceSightPoint", false),
    (5, "POINT_LIGHT_INSTANCE", false),
    (7, "CaptureLocationInstance", false),
    (7, "DeploymentZonePolygonInstanceGroup", false),
    (7, "CivilianShelter", false),
    (7, "CivilianDeploymentZone", true),
    (7, "ZONE_POLYGON_INSTANCE", true),
    (7, "LiteBuildingZone", true),
    (9, "SiegeAINodeInstance", false),
    (9, "SiegeAIEdgeInstance", true),
    (8, "AI_HINT_POLYGON_INSTANCE", true),
    (8, "NOGO_REGION_POLYGON_INSTANCE", true),
    (8, "GO_REGION_POLYGON_INSTANCE", true),
    (8, "VegetationExclusionPolygonInstance", true),
    (8, "AISeparatorInstance", true),
    (10, "SplineRiverInstance", true),
    (10, wce_tile_editor::tile_document::LAKE, true),
    (10, wce_tile::new_instances::HEIGHT_PATCH, true),
];

/// The types made only inside a holder (`wce_tile::parents`), drawn from the holder's Inspector (`TileTool::inspect_holder`): not entries of
/// the Create panel.
const SHAPES: [&str; 3] = ["DEPLOYMENT_ZONE_POLYGON_INSTANCE", "SIEGE_AI_POLYGON_INSTANCE", "CaptureLocationPolygonInstance"];

/// How a drawn Bounding Box becomes the rectangle the game reads (`bounding_rectangle`, docs/re/siege_ai.md).
const BOUNDING_BOX_NOTE: &str = "The game reads the Bounding Box as a rectangle (any size, turned any way): click its first side's two corners, then a point at its depth (a 4th click is not needed). With 2 points, or more than 4, it is the box around them. Its area is how many units the node holds.";

/// The Bounding Box's note as one short line, the note in its tooltip.
fn bounding_box_hint() {
    gui::text_disabled(&format!("{}  How the Bounding Box is read", icons::INFO));
    if gui::is_item_hovered() {
        gui::set_tooltip(BOUNDING_BOX_NOTE);
    }
}

/// The roads, drawn like the rivers.
const ROAD: (usize, &str, bool) = (10, "SEGMENTED_SPLINE_INSTANCE", true);

/// Not TEd's: a procedural wall (docs/plans/procedural_walls.md), drawn with the siege's types.
const WALL: (usize, &str, bool) = (9, wce_tile_editor::tile_document::WALL_SPLINE, true);

/// Not TEd's: a procedural road (docs/plans/procedural_roads.md), with the roads.
const PROCEDURAL_ROAD: (usize, &str, bool) = (10, wce_tile_editor::tile_document::ROAD_SPLINE, true);

/// Not TEd's: buildings laid along a line (`wce_tile::building_spline`), with the buildings.
const BUILDING_SPLINE: (usize, &str, bool) = (0, wce_tile_editor::tile_document::BUILDING_SPLINE, true);

/// The keyed types of the first categories.
const KEYED: [(usize, &str); 5] =
    [(0, "BUILDING_INSTANCE"), (1, "VEGETATION_INSTANCE"), (2, "ProjectedDecalInstance"), (3, "SIMPLE_MESH_INSTANCE"), (4, "VFXInstance")];

/// The category a set is listed in: Vegetation, or Buildings for a set of buildings.
fn set_category(kind: SetKind) -> usize {
    match kind {
        SetKind::Vegetation => 1,
        SetKind::Building => 0,
    }
}

/// What an entry makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Make {
    /// A type placed by clicks, with its key (empty: none).
    Place { kind: String, key: String },

    /// A drawn type.
    Draw { kind: String },

    /// A prefab, by its key.
    Prefab { key: String },

    /// A vegetation set, by its name (its trees placed or painted, a key picked by the weights for each).
    VegSet { name: String },

    /// A biome's area (docs/plans/auto_detail.md, C), by the biome's name: drawn as a vegetation exclusion polygon with `wce_biome`.
    Biome { name: String },
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub category: usize,
    pub label: String,
    pub make: Make,

    /// Its folder in the category (`/` separated; empty: none): a building's category, a prefab's folder.
    pub folder: String,

    /// A prefab of the projects folder (the editor's: the prefabs placed in it stay references).
    pub project: bool,

    /// Lower case words searched (the label, the type, the folder).
    search: String,
}

impl Entry {
    /// An entry the Create panel does not list (the eyedropper's pick of an element): to make it all the same.
    pub fn picked(label: &str, make: Make) -> Self {
        Self { category: 0, label: label.to_owned(), make, folder: String::new(), project: false, search: String::new() }
    }

    /// The new set (not saved) as an entry, to place or paint with it.
    pub fn new_set_entry(kind: SetKind) -> Self {
        Self {
            category: set_category(kind),
            label: "new set".to_owned(),
            make: Make::VegSet { name: String::new() },
            folder: String::new(),
            project: false,
            search: String::new(),
        }
    }

    /// The key it places.
    fn place_key(&self) -> Option<&str> {
        match &self.make {
            Make::Place { key, .. } => Some(key),
            _ => None,
        }
    }
}

impl Item for Entry {
    fn category(&self) -> usize {
        self.category
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn folder(&self) -> &str {
        &self.folder
    }

    fn search(&self) -> &str {
        &self.search
    }

    /// A prefab of the projects folder.
    fn marked(&self) -> bool {
        self.project
    }

    fn pictured(&self) -> bool {
        TileTool::has_thumbnail(self)
    }

    fn id(&self) -> String {
        match &self.make {
            Make::Place { kind, key } => format!("{kind}|{key}"),
            Make::Draw { kind } => format!("{kind}|"),
            Make::Prefab { key } => format!("prefab|{key}"),
            Make::VegSet { name } => format!("vegset|{name}"),
            Make::Biome { name } => format!("biome|{name}"),
        }
    }

    fn icon(&self) -> &'static str {
        match &self.make {
            Make::Place { kind, .. } | Make::Draw { kind } => crate::entity_types::type_icon(kind),
            Make::Prefab { .. } if self.project => PROJECT_PREFAB_ICON,
            Make::Prefab { .. } => icons::COMPONENT,
            Make::VegSet { .. } => icons::TREES,
            Make::Biome { .. } => icons::SHRUB,
        }
    }
}

/// The side of the patch of a biome its thumbnail shows, metres.
const BIOME_PREVIEW_SIDE: f32 = 20.0;

/// The mark of a prefab of the projects folder.
pub(crate) const PROJECT_PREFAB_ICON: &str = icons::LINK_2;

/// What the tooltip of a prefab of the projects folder says.
pub(crate) const PROJECT_PREFAB_TIP: &str =
    "A prefab of the projects folder (the editor's .wce): the prefabs placed in it stay references, and edits of it are saved there.";

impl Entry {
    /// An entry that places a key of a kind (a key picker's cell, for its thumbnail).
    pub(crate) fn placing(kind: &str, key: &str) -> Self {
        Self {
            category: usize::from(kind != "BUILDING_INSTANCE"),
            label: key.to_owned(),
            make: Make::Place { kind: kind.to_owned(), key: key.to_owned() },
            folder: String::new(),
            project: false,
            search: String::new(),
        }
    }
}

/// What the entries were made for: the tile and the prefab library's version.
type EntriesStamp = (DocumentId, u64, u64, u64);

/// What the Create panel shows: the entries (made again for another tile or another prefab library, `version` with them), the list, the
/// favourites and recent entries (the settings' lists, read once), and what is made next.
#[derive(Default)]
pub struct CreateUi {
    entries: Option<(EntriesStamp, Arc<Vec<Entry>>)>,
    version: u64,
    list: CreateList,

    /// The grid view (`TileSettings::create_grid`) was read.
    grid_read: bool,
    marks: Option<(Vec<String>, Vec<String>)>,

    /// The sticky drafts of each type (its values and turn), and the prefab's turn.
    pub drafts: std::collections::HashMap<String, Draft>,
    pub prefab_yaw: f32,

    /// The prefab being placed, turned: its key, the turn and the text.
    turned: Option<(String, f32, Vec<u8>)>,

    /// What the type being drawn goes into (a holder, `wce_tile::parents`), taken from the selection when it started.
    pub holder: Option<usize>,
}

/// What is placed being turned with Alt held (`TileTool::alt_turn_placing`): where it stays, whether that is on the terrain, and the
/// mouse's x and the turn when Alt went down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AltTurn {
    pub point: Float3,
    pub on_terrain: bool,

    /// The surface's normal there: the mouse goes elsewhere meanwhile.
    pub normal: wce_foundation::math::Double3,
    pub alt: AltPlacing,

    /// Ctrl + Alt: the scale (`TileDocument::draft_scale`) when the mouse's x was taken, which it grows or shrinks; None: Alt alone turns.
    pub scale: Option<[f32; 3]>,
}

/// A building being placed raised or sunk with Shift held (`TileTool::shift_raise_placing`): where it stays, as [`AltTurn`]'s.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Raising {
    pub point: Float3,
    pub on_terrain: bool,
    pub normal: wce_foundation::math::Double3,

    /// The mouse's y and the height it had there (none: taken again at the next frame), and metres a pixel.
    from: Option<(f32, f32)>,
    rate: f32,

    /// The camera and the turn when Shift went down: Shift was held for them if they changed.
    eye: Float3,
    yaw: f32,

    /// Shift did something: letting it go is not the press that puts the height back to 0.
    used: bool,
}

impl Raising {
    /// The mouse goes on from the height `now` (another copy's), or from where it is after it did something else.
    pub(crate) fn start_again(&mut self, now: f32) {
        self.from = self.from.map(|_| (f32::NAN, now));
        self.used = true;
    }

    /// The height with the mouse at `y`, once it moved.
    fn height(&mut self, y: f32, now: f32) -> Option<f32> {
        let (y0, base) = *self.from.get_or_insert((y, now));
        if y0.is_nan() {
            self.from = Some((y, base));
            return None;
        }

        self.used |= (y - y0).abs() >= 3.0;
        self.used.then(|| ((base + (y0 - y) * self.rate) * 100.0).round() / 100.0)
    }
}

/// Ctrl + Alt + a left drag in Select mode (`TileTool::alt_scale_begin`): the items that have a scale, the press's x and the drag's undo
/// gesture.
#[derive(Clone, Debug)]
pub(crate) struct AltScale {
    pub items: Vec<wce_scene::render_scene::SourceRef>,
    pub x0: i32,
    pub gesture: u64,
}

/// Alt + a left drag in Select mode (`TileTool::alt_rotate_begin`): the selection, the centre it turns around (the gizmo's space: world
/// metres), the press's x, the turn applied so far (degrees) and the drag's undo gesture.
#[derive(Clone, Debug)]
pub(crate) struct AltRotate {
    pub items: Vec<wce_scene::render_scene::SourceRef>,
    pub centre: Float3,
    pub x0: i32,
    pub applied: f32,
    pub gesture: u64,
}

impl TileTool {
    /// The entries of the open tile (with the prefab library).
    fn create_entries(&mut self, e: &mut Editor) -> Arc<Vec<Entry>> {
        let Some(id) = document(e).map(|d| d.id()) else { return Arc::default() };
        let stamp = (id, self.prefab_version, self.veg_sets.version, self.files_version);
        if let Some((s, entries)) = &self.create.entries
            && *s == stamp
        {
            return entries.clone();
        }

        let mut out = vec![];
        let entry = |category: usize, label: String, make: Make, extra: &str| {
            let search = format!("{label} {extra}").to_lowercase();
            Entry { category, label, make, folder: String::new(), project: false, search }
        };

        // The sets, at the top of the vegetation (or of the buildings, a set of buildings).
        for set in self.vegetation_sets(e).iter() {
            let label = if set.folder.is_empty() { format!("set: {}", set.name) } else { format!("set: {}   {}", set.name, set.folder) };
            let keys = set.entries.iter().map(|en| en.key.as_str()).collect::<Vec<_>>().join(" ");
            let what = if set.kind == SetKind::Building { "building" } else { "vegetation" };
            let mut en = entry(set_category(set.kind), label, Make::VegSet { name: set.name.clone() }, &format!("{what} set {keys}"));
            en.folder = "Sets".to_owned();
            out.push(en);
        }

        // The biomes (the built-in ones and the projects' presets), in the vegetation, to draw an area of (not the shores': along waters).
        for b in self.biome_presets(e).iter().filter(|b| !b.shore) {
            let mut en = entry(1, format!("biome: {}", b.name), Make::Biome { name: b.name.clone() }, "biome area forest wood grove");
            en.folder = "Biomes".to_owned();
            out.push(en);
        }

        for (category, kind) in KEYED {
            for key in self.catalogue(e, kind).iter() {
                // A decal's or a model's path: its file name first, the folder after.
                let label = match key.rsplit_once(['/', '\\']) {
                    Some((folder, file)) => format!("{}   {folder}", file.trim_end_matches(".rigid_model_v2")),
                    None => key.clone(),
                };

                let mut en = entry(category, label, Make::Place { kind: kind.to_owned(), key: key.clone() }, kind);
                // A tree or a shrub in its species' folder (oak, acacia ...).
                if kind == "VEGETATION_INSTANCE"
                    && let Some((species, _)) = key.split_once('.')
                {
                    en.folder = species.to_owned();
                    en.search.push_str(&format!(" {}", species.to_lowercase()));
                }

                if kind == "BUILDING_INSTANCE" {
                    let c = document(e).and_then(|d| d.tile().building_category(key)).unwrap_or_else(|| NO_CATEGORY.to_owned());
                    en.search.push_str(&format!(" {}", c.to_lowercase()));
                    en.folder = c;
                }

                out.push(en);
            }
        }

        // The types the game has (Rome 2's tiles have no civilians or lite building zones), and those whose pieces or units the editor
        // knows.
        let features = e.game().features;
        let has = |kind: &str| match kind {
            "CivilianShelter" | "CivilianDeploymentZone" => features.civilians,
            "LiteBuildingZone" => features.lite_buildings,
            wce_tile_editor::tile_document::LAKE | wce_tile_editor::tile_document::WALL_SPLINE => features.piece_tables,
            "WceRefHuman" | "WceRefUnit" | "WceRefShip" => crate::ref_units::has_units(e),
            _ => true,
        };
        for (category, kind, drawn) in
            FIXED.iter().chain([&ROAD, &WALL, &PROCEDURAL_ROAD, &BUILDING_SPLINE]).filter(|(_, kind, _)| has(kind))
        {
            let make =
                if *drawn { Make::Draw { kind: (*kind).to_owned() } } else { Make::Place { kind: (*kind).to_owned(), key: String::new() } };
            out.push(entry(*category, crate::entity_types::type_name(kind).to_owned(), make, kind));
        }

        let lib = self.prefab_library(e);
        let projects = self.prefab_folders(e).into_iter().next();
        for p in lib.entries() {
            let project = projects.as_ref().is_some_and(|r| *r == p.root);
            let mut en = entry(
                6,
                p.key.clone(),
                Make::Prefab { key: p.key.clone() },
                &format!("prefab {}{}", p.folder, if project { " project" } else { "" }),
            );
            en.folder.clone_from(&p.folder);
            en.project = project;
            out.push(en);
        }

        // The generic buildings' subfolders.
        let counts = generic_counts(out.iter().filter(|en| en.folder == GENERIC).filter_map(Entry::place_key));
        for en in out.iter_mut().filter(|en| en.folder == GENERIC) {
            if let Some(folder) = en.place_key().map(|key| generic_folder(&counts, key)) {
                en.folder = format!("{GENERIC}/{folder}");
            }
        }

        // By category, then folder (stable: the order within a folder stays the catalogue's).
        out.sort_by_cached_key(|en| (en.category, folder_order(&en.folder)));
        let entries = Arc::new(out);
        self.create.entries = Some((stamp, entries.clone()));
        self.create.version += 1;
        entries
    }

    /// The favourite and the recent entries' ids, read from the settings once.
    fn create_marks(&mut self, e: &Editor) -> (Vec<String>, Vec<String>) {
        if self.create.marks.is_none() {
            let s = e.tool_settings::<TileSettings>(SETTINGS_ID);
            self.create.marks = Some((s.create_favourites, s.create_recent));
        }

        self.create.marks.clone().unwrap_or_default()
    }

    fn set_create_marks(&mut self, e: &mut Editor, favourites: Vec<String>, recent: Vec<String>) {
        self.create.marks = Some((favourites.clone(), recent.clone()));
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
            s.create_favourites = favourites;
            s.create_recent = recent;
        });
    }

    /// The holder a new `kind` goes into: the selected item, or the item above it, that can hold one (`wce_tile::parents`).
    pub(crate) fn selected_holder(e: &Editor, kind: &str) -> Option<usize> {
        let sel = primary(e)?;
        let id = crate::tool::document_id(e)?;
        e.docs.find_as::<wce_tile_editor::tile_document::TileDocument>(id)?.holder_for(kind, sel)
    }

    /// Starts drawing a shape of a holder, from the buttons of the holder's Inspector (`inspect_holder`): `kind` in the role `role` (`None`:
    /// the first the holder lacks), the holder alone selected. The holders' shapes are made only this way (not in the Create panel).
    pub(crate) fn start_shape(&mut self, e: &mut Editor, holder: usize, kind: &str, role: Option<&str>) {
        let Some(id) = crate::tool::document_id(e) else { return };
        e.selection.set(wce_scene::render_scene::SourceRef { doc: id, item: wce_tile_editor::tile_document::item_of(holder) });
        let label = crate::entity_types::type_name(kind).to_owned();
        let en = Entry {
            category: 0,
            label,
            make: Make::Draw { kind: kind.to_owned() },
            folder: String::new(),
            project: false,
            search: String::new(),
        };
        self.start_making(e, &en);
        if let (Some(role), Some(d)) = (role, &mut self.draft) {
            d.attrs.insert("name".to_owned(), role.to_owned());
        }
    }

    /// The buttons of a holder's Inspector (one holder alone selected): one per shape it can be given (`shape_items`).
    pub(crate) fn inspect_holder(&mut self, e: &mut Editor) {
        let sel = crate::tool::selected(e);
        let ([holder], Some(d)) = (sel.as_slice(), document(e)) else { return };
        let holder = *holder;
        if wce_tile::parents::child_kind(d.tile().tscene().type_of(holder)).is_none() {
            return;
        }

        let items = shape_items(d, holder);
        if items.is_empty() {
            return;
        }

        gui::separator_text("Shapes");
        let full = gui::content_region_avail().x;
        let mut pick = None;
        for (i, it) in items.iter().enumerate() {
            let tip = it.full.as_deref().unwrap_or("Draws this shape for it: the shapes are made only here.");
            if styled::wide_button(&format!("{}  {}##shape{i}", icons::PENCIL, it.label), full, it.full.is_none(), tip) {
                pick = Some(i);
            }
        }

        // A node: its Boundary made for the ground around it, and how its Bounding Box is read.
        // A capture location: its boundary as a preset shape (TEd's), keeping its size (the boundary's Inspector edits size and turn).
        let mut preset = None;
        if d.tile().tscene().type_of(holder) == "CaptureLocationInstance"
            && let Some(b) = d.capture_boundary(holder)
        {
            // The boundary's own shape lit.
            const KINDS: [BoundaryKind; 3] = [BoundaryKind::Circle, BoundaryKind::Semicircle, BoundaryKind::Square];
            let now = d.boundary_shape(b).map(|s| s.kind).and_then(|k| KINDS.iter().position(|&x| x == k));
            let r = styled::inspector_row("Boundary preset", "Makes the capture location's boundary one of TEd's preset shapes.");
            let labels = KINDS.map(BoundaryKind::label);
            if let Some(k) = styled::segmented("boundary_preset", &labels, now, r.width) {
                preset = Some((b, KINDS[k]));
            }
        }

        // A street edge: its two Street boundaries fitted between the nodes it joins.
        let mut fit = false;
        let sc = d.tile().tscene();
        if sc.type_of(holder) == "SiegeAIEdgeInstance" && sc.get(holder, "type").is_none_or(|ty| ty == "SAET_STREET") {
            let joins = d.street_nodes(holder);
            fit = styled::wide_button(
                &format!("{}  Fit the street boundaries", icons::SQUARE_DASHED),
                full,
                joins.is_some(),
                match joins {
                    Some(_) => "Makes its two Street boundaries again along its Street, between the two nodes it joins (one undo entry).",
                    None => "It joins no two nodes: its Street's first and last points must be in two nodes' Bounding Boxes.",
                },
            );
        }

        let mut adjust = None;
        if d.tile().tscene().type_of(holder) == "SiegeAINodeInstance" {
            if styled::wide_button(
                &format!("{}  Adjust the Boundary", icons::SQUARE_DASHED),
                full,
                true,
                "Makes the Boundary again over the free ground around the node, within the range below (one undo entry).",
            ) {
                adjust = Some(());
            }

            // Its range (kept in the Tile settings).
            let mut reach = e.tool_settings::<TileSettings>(SETTINGS_ID).boundary_reach;
            let r = styled::inspector_row(
                "Range",
                "How far the adjusted Boundary may reach from the node's centre, at least to its Bounding Box's corners. \
                 Automatic: 30 m past those corners.",
            );
            gui::set_next_item_width((r.width - gui::frame_height() - gui::item_spacing().x).max(40.0));
            let format = if reach > 0.0 { "%.1f m" } else { "Automatic" };
            if crate::units::drag_m("##boundary_reach", &mut reach, self.scene_unit, 0.5, 0.0, 400.0, format) {
                e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.boundary_reach = reach.max(0.0));
            }

            gui::same_line();
            if gui::reset_button("boundary_reach", reach <= 0.0, "Back to automatic.") {
                e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.boundary_reach = 0.0);
            }

            bounding_box_hint();
        }

        if let Some(it) = pick.map(|i| &items[i]) {
            self.start_shape(e, it.holder, it.kind, it.role);
        }

        let reach = e.tool_settings::<TileSettings>(SETTINGS_ID).boundary_reach;
        if let (Some((b, kind)), Some(d)) = (preset, document(e))
            && let Some(shape) = d.boundary_preset(b, kind)
        {
            self.status = match d.set_boundary_shape(b, shape, Some(holder)) {
                Ok(_) => format!("the boundary is a {} now", kind.label().to_lowercase()),
                Err(err) => err,
            };
        }

        if fit && let Some(d) = document(e) {
            self.status = match d.fit_street_sides(holder) {
                Ok(()) => "the street boundaries fitted between its nodes".to_owned(),
                Err(err) => err,
            };
        }

        if adjust.is_some()
            && let Some(d) = document(e)
        {
            self.status = match d.adjust_node_boundary(holder, Some(reach).filter(|&r| r > 0.0)) {
                Ok(_) => "the Boundary adjusted to what is around the node".to_owned(),
                Err(err) => err,
            };
        }
    }

    /// What is being drawn looks like once made: its colour (a deployment polygon's by its zone's alliance and its type) and whether it is
    /// closed.
    pub(crate) fn drawing_look(&self, e: &Editor, d: &wce_tile_editor::tile_document::TileDocument) -> ([f32; 3], bool) {
        use wce_tile_editor::tile_document::{
            SIEGE_BOUNDARY, ai_hint_colour, ai_hint_variant, deployment_colour, deployment_variant, is_siege_boundary, polygon_colour,
        };

        let Some(draft) = &self.draft else {
            let [r, g, b, _] = theme::palette().highlight;
            return ([r, g, b], false);
        };
        let kind = draft.kind.as_str();
        let closed = match kind {
            "SIEGE_AI_POLYGON_INSTANCE" => matches!(draft.attrs.get("name").map(String::as_str), Some("Bounding Box" | "Boundary")),
            wce_tile_editor::tile_document::LAKE => true,
            // An AI hint is an area or a line by its type.
            "AI_HINT_POLYGON_INSTANCE" => wce_tile_editor::tile_document::ai_hint_closed(draft.attrs.get("hint_type").map(String::as_str)),
            k => wce_tile_editor::tile_document::FILLED_TYPES.contains(&k),
        };

        let colour = match kind {
            "DEPLOYMENT_ZONE_POLYGON_INSTANCE" => {
                let holder = primary(e).and_then(|s| d.holder_for(kind, s)).or(self.create.holder);
                let alliance = holder.and_then(|h| d.tile().tscene().get(h, "alliance_id"));

                let ty = draft.attrs.get("deployment_polygon_type").map_or("DZPT_ADDITIVE", String::as_str);
                deployment_colour(deployment_variant(&alliance.unwrap_or_default(), ty))
            }

            "SiegeAIEdgeInstance" => polygon_colour("SIEGE_AI_POLYGON_INSTANCE"),
            "SIEGE_AI_POLYGON_INSTANCE" if draft.attrs.get("name").is_some_and(|n| is_siege_boundary(n)) => polygon_colour(SIEGE_BOUNDARY),
            "AI_HINT_POLYGON_INSTANCE" => ai_hint_colour(ai_hint_variant(draft.attrs.get("hint_type").map_or("", String::as_str))),
            k => polygon_colour(k),
        };

        (colour, closed)
    }

    /// How what is drawn is finished: a closed shape by a click on its first point (or the finishing shortcut), an open line by the
    /// shortcut (Enter, a middle click: `tile.finish_drawing`).
    fn finish_hint(&self, e: &Editor) -> String {
        let keys = wce_editor::shortcuts::keys("tile.finish_drawing").iter().flatten().map(|c| c.text()).collect::<Vec<_>>().join(" or ");
        let closed = crate::tool::document_id(e)
            .and_then(|id| e.docs.find_as::<wce_tile_editor::tile_document::TileDocument>(id))
            .is_some_and(|d| self.drawing_look(e, d).1);
        match (closed, keys.is_empty()) {
            (true, true) => "click its first point to close it".to_owned(),
            (true, false) => format!("click its first point to close it ({keys} too)"),
            (false, true) => "set a key to finish it in Settings > Shortcuts".to_owned(),
            (false, false) => format!("{keys} finishes it"),
        }
    }

    /// The Create panel's entry of an id (`Entry::id`), if it has one.
    pub(crate) fn create_entry(&mut self, e: &mut Editor, id: &str) -> Option<Entry> {
        let entries = self.create_entries(e);
        self.create.list.find(&entries, self.create.version, id).and_then(|i| entries.get(i).cloned())
    }

    /// Starts making an entry: placing it, or drawing it.
    pub fn start_making(&mut self, e: &mut Editor, en: &Entry) {
        // A holder's shape goes into the holder selected (`start_shape`).
        if let Make::Draw { kind } = &en.make
            && !wce_tile::parents::holders(kind).is_empty()
            && Self::selected_holder(e, kind).is_none()
        {
            self.status = format!(
                "select {} and use its Inspector's buttons to draw a {}",
                wce_tile::parents::holders_label(kind),
                wce_tile::parents::label(kind)
            );
            return;
        }

        // The new set (not saved) is not one to come back to; nor a holder's shape (not a Create entry).
        let shape = matches!(&en.make, Make::Draw { kind } if !wce_tile::parents::holders(kind).is_empty());
        if !shape && !matches!(&en.make, Make::VegSet { name } if name.is_empty()) {
            let (favourites, mut recent) = self.create_marks(e);
            let id = en.id();
            create_list::made(&mut recent, id, RECENT_KEEP);
            self.set_create_marks(e, favourites, recent);
        }

        // The texture rules or a biome in the Inspector give way to what else is made; so do a brush mode (its chip off) and Flip.
        if !matches!(&en.make, Make::Biome { .. }) {
            self.close_detail_panels();
            self.flip = None;
            if self.mode != crate::tool::TileMode::Select {
                self.mode = crate::tool::TileMode::Select;
            }
        }

        self.drawing = false;
        self.draw_pts.clear();
        self.placing = None;
        self.veg_sets.current = None;
        self.making = Some(en.label.clone());
        match &en.make {
            Make::VegSet { name } => {
                // No name: the new set, not saved yet.
                let set = if name.is_empty() {
                    self.scratch_set.clone()
                } else {
                    self.vegetation_sets(e).iter().find(|s| s.name == *name).cloned()
                };
                let Some(set) = set.filter(|s| !s.entries.is_empty()) else {
                    self.status = format!("the set {name} is empty");
                    self.making = None;
                    return;
                };

                let kind = set.kind.instance_type();
                let mut d = self.create.drafts.get(kind).cloned().unwrap_or_else(|| Draft::new(kind, ""));
                d.key = set.pick(self.random.unit()).map(|en| en.key.clone()).unwrap_or_default();
                self.draft = Some(d);
                self.veg_sets.current = Some(if name.is_empty() { SetInUse::New } else { SetInUse::Saved(name.clone()) });
                self.placing = Some(crate::tool::Placing::Draft);
                self.pick_placing(e);
            }

            Make::Place { kind, key } => {
                let mut d = self.create.drafts.get(kind).cloned().unwrap_or_else(|| Draft::new(kind, key));
                d.key.clone_from(key);
                self.draft = Some(d);
                self.placing = Some(crate::tool::Placing::Draft);
                self.pick_placing(e);
            }

            Make::Biome { name } => {
                let Some(b) = self.biome_presets(e).iter().find(|b| b.name == *name).cloned() else {
                    self.status = format!("no biome {name}");
                    self.making = None;
                    return;
                };

                // The tile takes the biome in first (an undo entry of its own), then the area is drawn.
                if let Some(d) = document(e) {
                    d.adopt_biome(&b);
                }

                let kind = wce_tile::biomes::AREA_TYPE;
                let mut draft = Draft::new(kind, "");
                draft.attrs.insert(wce_tile::biomes::BIOME_ATTR.to_owned(), b.name.clone());
                draft.attrs.insert(wce_tile::biomes::SEED_ATTR.to_owned(), ((self.random.unit() * 1.0e6) as u32).to_string());
                draft.attrs.insert("name".to_owned(), b.name.clone());

                // Its settings in the Inspector; an area drawn at once, its points clicked or painted (the area brush).
                self.open_biomes();
                self.biomes.draft = Some(b);
                self.draft = Some(draft);
                self.start_drawing();
            }

            Make::Draw { kind } => {
                let mut draft = self.create.drafts.get(kind).cloned().unwrap_or_else(|| Draft::new(kind, ""));

                // Inside the selected holder; a shape's role (its name) one of the holder's, the first it lacks unless one was chosen.
                self.create.holder = Self::selected_holder(e, kind);
                if let (Some(h), Some(d)) = (self.create.holder, document(e))
                    && !d.holder_roles(h).is_empty()
                    && kind != "DEPLOYMENT_ZONE_POLYGON_INSTANCE"
                {
                    let named = draft.attrs.get("name").filter(|n| d.holder_roles(h).iter().any(|r| r.name == n.as_str())).cloned();
                    match d.shape_role(h, named.as_deref()).or_else(|_| d.shape_role(h, None)) {
                        Ok(role) => {
                            draft.attrs.insert("name".to_owned(), role.name.to_owned());
                        }

                        Err(_) => {
                            draft.attrs.remove("name");
                        }
                    }
                }

                self.draft = Some(draft);
                self.start_drawing();
            }

            Make::Prefab { key } => {
                self.draft = None;
                self.placing = Some(crate::tool::Placing::Prefab(key.clone()));
            }
        }

        // Its values, before the first click.
        e.pending_focus = Some("Inspector".to_owned());
        self.status = match &en.make {
            Make::Draw { .. } | Make::Biome { .. } if self.painting_draft() => {
                format!("{}: drag the brush in the viewport (Ctrl takes away); Esc stops", en.label)
            }
            Make::Draw { .. } => format!("{}: click the terrain for its points; {}; Esc cancels", en.label, self.finish_hint(e)),
            Make::Biome { .. } => format!("{}: click the terrain for the area's points; {}; Esc cancels", en.label, self.finish_hint(e)),
            _ => format!(
                "{}: click the terrain to place (R / Shift+R turn it, Shift + mouse raises or sinks a building, Esc stops)",
                en.label
            ),
        };
    }

    /// Something was picked in the Scene panel: what was being made ends (a line being drawn is finished with the points it has, what was
    /// being placed or painted stops), and the Inspector shows the pick (its tab in front; the keyboard stays with the Scene tree).
    pub fn leave_for_selection(&mut self, e: &mut Editor) {
        if self.drawing && self.draw_pts.len() >= 2 {
            // Finishing selects what it made (a hint the tool takes next frame) and inserts it, which moves the elements after it along:
            // the pick stays, moved with them.
            let picked: Vec<wce_scene::render_scene::SourceRef> = e.selection.items().to_vec();
            let before = document(e).map_or(0, |d| d.tile().tscene().doc().elements().len());
            self.finish_drawing(e);
            if let Some(d) = document(e) {
                let added = d.tile().tscene().doc().elements().len().saturating_sub(before) as u64;
                let at = d.take_selection_hint().and_then(|h| h.first().copied());
                e.selection.clear();
                for mut r in picked {
                    // (A building's piece is not an element: it does not move.)
                    if let Some(at) = at
                        && r.item >= at
                        && wce_tile_editor::tile_document::elem_of(r.item).is_some()
                    {
                        r.item += added;
                    }

                    e.selection.add(r);
                }
            }
        }

        if self.making.is_some() || self.placing.is_some() || self.drawing {
            self.stop_making();
        }

        if self.mode != crate::tool::TileMode::Select {
            self.set_mode(crate::tool::TileMode::Select);
        }

        // The Inspector's tab comes to the front with the new selection (`Editor::raise_inspector`), without the keyboard: the Scene tree
        // keeps it, so that Up / Down go on through its rows (focusing the Inspector here took them).
    }

    /// Stops placing or drawing.
    pub fn stop_making(&mut self) {
        self.veg_sets.current = None;
        self.placing = None;
        self.drawing = false;
        self.draw_pts.clear();
        self.making = None;
        self.create.holder = None;
    }

    /// Keeps the draft's values for the next time its type is made.
    pub(crate) fn keep_draft(&mut self) {
        if let Some(d) = &self.draft {
            self.create.drafts.insert(d.kind.clone(), d.clone());
        }
    }

    /// Turns what is being placed by `deg`.
    pub fn turn_placing(&mut self, deg: f32) {
        if let Some(yaw) = self.placing_yaw() {
            self.set_placing_yaw(yaw + deg);
        }
    }

    /// The turn of what is being placed (degrees).
    fn placing_yaw(&self) -> Option<f32> {
        match self.placing {
            Some(crate::tool::Placing::Prefab(_)) => Some(self.create.prefab_yaw),
            Some(crate::tool::Placing::Draft) => self.draft.as_ref().map(|d| d.yaw),
            None => None,
        }
    }

    fn set_placing_yaw(&mut self, deg: f32) {
        let deg = deg.rem_euclid(360.0);
        match self.placing {
            Some(crate::tool::Placing::Prefab(_)) => self.create.prefab_yaw = deg,
            Some(crate::tool::Placing::Draft) => {
                if let Some(d) = &mut self.draft {
                    d.yaw = deg;
                }

                self.keep_draft();
            }

            None => {}
        }
    }

    /// Alt pressed with the left button over the viewport in Select mode: the selection starts turning around its centre with the mouse
    /// (left / right). False without a selection that can turn.
    pub(crate) fn alt_rotate_begin(&mut self, e: &mut Editor, x: i32) -> bool {
        let Some(id) = crate::tool::document_id(e) else { return false };
        let items = e.selection.items().iter().copied().filter(|r| r.doc == id).collect::<Vec<_>>();
        let Some(d) = e.docs.find_as_mut::<wce_tile_editor::tile_document::TileDocument>(id) else { return false };
        let at =
            items.iter().filter_map(|&r| d.item_transform(r)).map(|m| Float3::new(m.m[0][3], m.m[1][3], m.m[2][3])).collect::<Vec<_>>();
        if at.is_empty() {
            return false;
        }

        let n = at.len() as f32;
        let centre = at.iter().fold(Float3::default(), |c, &p| c + p) * (1.0 / n);
        let gesture = d.next_gesture();
        self.gesture = Some(crate::gesture::Gesture::AltRotate(AltRotate { items, centre, x0: x, applied: 0.0, gesture }));
        self.status = "turning the selection (Alt + drag; Shift: by the rotate step)".to_owned();
        true
    }

    /// Ctrl + Alt pressed with the left button over the viewport in Select mode: the selected items that have a scale start growing (the
    /// mouse right) or shrinking (left), each about its own place, as the Scale gizmo does. False when none has a scale.
    pub(crate) fn alt_scale_begin(&mut self, e: &mut Editor, x: i32) -> bool {
        let Some(id) = crate::tool::document_id(e) else { return false };
        let Some(d) = e.docs.find_as_mut::<wce_tile_editor::tile_document::TileDocument>(id) else { return false };
        let items = e.selection.items().iter().copied().filter(|&r| d.item_scalable(r)).collect::<Vec<_>>();
        if items.is_empty() {
            return false;
        }

        let gesture = d.next_gesture();
        self.gesture = Some(crate::gesture::Gesture::AltScale(AltScale { items, x0: x, gesture }));
        self.status = "scaling the selection (Ctrl + Alt + drag: right grows, left shrinks; Shift: by the scale snap)".to_owned();
        true
    }

    /// The drag of `alt_scale_begin`: the scale since the press, one undo entry for the drag (the document scales from what each had then).
    pub(crate) fn alt_scale_drag(&mut self, e: &mut Editor, x: i32, shift: bool) {
        let Some(crate::gesture::Gesture::AltScale(s)) = &self.gesture else { return };
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        let f = alt_scale_factor((x - s.x0) as f32 / density, shift.then_some(e.viewport.snap_scale));
        if let Some(d) = e.docs.find_mut(s.items[0].doc) {
            d.scale_items(&s.items, [f; 3], &wce_foundation::math::Float4x4::IDENTITY, s.gesture);
        }

        self.status = format!("scaled x{f:.2} (Ctrl + Alt + drag; Shift: steps of {})", e.viewport.snap_scale);
    }

    /// The drag of `alt_rotate_begin`: the selection turned about the vertical through its centre by the mouse's way left or right since the
    /// press (0.5 degree a pixel; Shift: whole rotate steps), one undo entry for the drag.
    pub(crate) fn alt_rotate_drag(&mut self, e: &mut Editor, x: i32, shift: bool) {
        let Some(crate::gesture::Gesture::AltRotate(r)) = &self.gesture else { return };
        let mut r = r.clone();
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        let mut total = (x - r.x0) as f32 / density * ALT_TURN_DEG_PER_PX;
        if shift && self.angle_step > 0.0 {
            total = (total / self.angle_step).round() * self.angle_step;
        }

        let step = total - r.applied;
        if step.abs() < 1e-4 {
            return;
        }

        // The turn as the gizmo's world-space delta: about the vertical through the centre.
        let c = r.centre;
        let delta = translation(c) * rotation_y(step.to_radians()) * translation(Float3::new(-c.x, -c.y, -c.z));
        if let Some(d) = e.docs.find_mut(r.items[0].doc) {
            d.transform_items(&r.items, &delta, r.gesture);
        }

        r.applied = total;
        self.status = format!("turned {total:.1} deg (Alt + drag; Shift: steps of {} deg)", self.angle_step);
        self.gesture = Some(crate::gesture::Gesture::AltRotate(r));
    }

    /// Per frame while placing: Alt held keeps what is placed where it was when Alt went down and turns it with the mouse (left / right;
    /// Shift: by the rotate step), so that it is placed already turned; with Ctrl too it grows (right) or shrinks (left) instead (Shift:
    /// by the gizmo's scale snap), what has a scale. A click places it there, letting Alt go puts it back under the mouse.
    pub(crate) fn alt_turn_placing(&mut self, e: &Editor) {
        let io = gui::io();
        let Some(yaw) = self.placing_yaw().filter(|_| io.KeyAlt && (e.viewport.hovered || self.alt_turn.is_some())) else {
            self.alt_turn = None;
            return;
        };

        let doc = crate::tool::document_id(e).and_then(|id| e.docs.find_as::<wce_tile_editor::tile_document::TileDocument>(id));
        let scale_now = (io.KeyCtrl && matches!(self.placing, Some(crate::tool::Placing::Draft)))
            .then(|| self.draft.as_ref().zip(doc).and_then(|(dr, d)| d.draft_scale(dr)))
            .flatten();
        if io.KeyCtrl && scale_now.is_none() {
            // Nothing to scale (a prefab, or a type without a scale): Ctrl + Alt does nothing.
            self.status = "this has no scale to change (Ctrl + Alt + mouse)".to_owned();
            return;
        }

        // Ctrl pressed or let go while Alt is held: the other change starts from here, where the item already is.
        let x = io.MousePos.x;
        if let Some(t) = &mut self.alt_turn
            && t.alt.scaling != io.KeyCtrl
        {
            (t.alt, t.scale) = (AltPlacing::new(x, yaw, io.KeyCtrl), scale_now);
        }

        // Alt with the mouse is not a trip to the menu bar.
        gui::cancel_alt_menu_toggle();
        let Some(t) = self.alt_turn else {
            if self.terrain_hit {
                let (point, on_terrain) = self.place_point();
                let d = crate::tool::document_id(e).and_then(|id| e.docs.find_as::<wce_tile_editor::tile_document::TileDocument>(id));
                let normal = d.map_or(wce_foundation::math::Double3::new(0.0, 1.0, 0.0), |d| self.surface_normal(d));
                self.alt_turn = Some(AltTurn { point, on_terrain, normal, alt: AltPlacing::new(x, yaw, io.KeyCtrl), scale: scale_now });
            }

            return;
        };

        let steps = (self.angle_step, e.viewport.snap_scale);
        let change = t.alt.change(x, io.DisplayFramebufferScale.x, io.KeyShift, steps.0, steps.1);
        match change {
            AltChange::Scale(f) => {
                if let (Some(base), Some(dr), Some(d)) = (t.scale, &mut self.draft, doc) {
                    d.set_draft_scale(dr, base.map(|v| v * f));
                }

                self.keep_draft();
            }

            AltChange::Turn(deg) => self.set_placing_yaw(deg),
        }

        self.status = alt_status(change, steps.0, steps.1);
    }

    /// How far over (under: negative) where it goes what is placed stands, metres: a building's.
    pub(crate) fn placing_rise(&self) -> f32 {
        self.draft.as_ref().filter(|_| self.placing_building()).map_or(0.0, |d| d.rise)
    }

    pub(crate) fn set_placing_rise(&mut self, rise: f32) {
        if self.placing_building()
            && let Some(d) = &mut self.draft
        {
            d.rise = rise;
            self.keep_draft();
        }
    }

    /// Per frame while a building is placed: Shift held keeps it where it was when Shift went down, and the mouse raises (up) or sinks
    /// (down) it, about as far as the mouse goes; a click places it there. Shift pressed and let go alone puts it back at 0.
    pub(crate) fn shift_raise_placing(&mut self, e: &Editor) {
        let io = gui::io();
        let was_held = std::mem::replace(&mut self.shift_held, io.KeyShift);
        let pressed = io.KeyShift && !was_held;
        if !self.placing_building() || io.KeyAlt || io.KeyCtrl {
            self.raising = None;
            return;
        }

        let (eye, yaw, now) = (e.viewport.camera().eye, self.preview_yaw(), self.placing_rise());
        if !io.KeyShift {
            if self.raising.take().is_some_and(|r| !r.used && r.eye == eye && r.yaw == yaw) {
                self.set_placing_rise(0.0);
                self.status = "height over the ground: 0 m".to_owned();
            }

            return;
        }

        let Some(mut r) = self.raising else {
            if pressed && self.terrain_hit && e.viewport.hovered && !io.WantTextInput {
                let (point, on_terrain) = self.place_point();
                let d = crate::tool::document_id(e).and_then(|id| e.docs.find_as::<wce_tile_editor::tile_document::TileDocument>(id));
                let normal = d.map_or(wce_foundation::math::Double3::new(0.0, 1.0, 0.0), |d| self.surface_normal(d));
                // About a pixel of the view at that distance.
                let far = wce_foundation::math::length(point - eye);
                let rate = (far * 0.001).max(0.002);
                self.raising = Some(Raising { point, on_terrain, normal, from: Some((io.MousePos.y, now)), rate, eye, yaw, used: false });
            }

            return;
        };

        // The camera's drags and keys (Shift: faster) and R are not about the height.
        if gui::is_mouse_down(1) || gui::is_mouse_down(2) || r.eye != eye || r.yaw != yaw {
            r.start_again(now);
            (r.eye, r.yaw) = (eye, yaw);
        }

        if let Some(rise) = r.height(io.MousePos.y, now) {
            self.set_placing_rise(rise);
            self.status = format!("height over the ground: {rise:+.2} m (Shift + mouse; Shift alone: 0)");
        }

        self.raising = Some(r);
    }

    /// What is placed at `at` put at its height over it: a landscape item keeps its height over the ground, any other gets it as its place.
    fn raised(
        &self,
        d: &wce_tile_editor::tile_document::TileDocument,
        text: Vec<u8>,
        (at, on_terrain): (Float3, bool),
        rise: f32,
    ) -> (Vec<u8>, Float3, bool) {
        if rise == 0.0 {
            return (text, at, on_terrain);
        }

        if self.modes.unwrap_or_default().0 == crate::settings::SurfaceMode::Landscape && self.bridge_over.is_none() {
            let value = wce_tile::properties::format_float(rise);
            let attr = wce_tile::project_files::GROUND_OFFSET_ATTR;
            return (wce_tile_editor::tile_document::with_root_attr(&text, attr, &value), at, on_terrain);
        }

        let y = if on_terrain { d.tile().terrain_height(at.x, at.z) } else { at.y };
        (text, Float3::new(at.x, y + rise, at.z), false)
    }

    /// What the preview turns its text by: the turn being placed (`placing_preview`).
    pub(crate) fn preview_yaw(&self) -> f32 {
        self.placing_yaw().unwrap_or(0.0)
    }

    /// The text of the preview: what a click places, neither turned nor tilted, for the preview to do both by a matrix
    /// ([`Self::preview_yaw`], `preview_normal`): every step of a turn, and of the mouse over the ground, would make it again otherwise.
    pub(crate) fn placing_preview(&mut self, e: &mut Editor) -> Option<Vec<u8>> {
        wce_foundation::wce_prof!("tile.placing_preview");
        self.placement_modes(e);
        let text = match self.placing.clone()? {
            crate::tool::Placing::Draft => document(e)?.draft_text(&Draft { yaw: 0.0, ..self.draft.clone()? })?,
            crate::tool::Placing::Prefab(key) => self.prefab_text(e, &key).filter(|t| !t.is_empty())?,
        };

        Some(self.apply_placement_modes_on(text, None))
    }

    /// A prefab's reference text, not turned.
    fn prefab_text(&mut self, e: &mut Editor, key: &str) -> Option<Vec<u8>> {
        if self.placing_prefab_text.as_ref().is_none_or(|(k, _)| k != key) {
            let lib = self.prefab_library(e);
            let text = lib.load(key).map(|p| wce_tile_editor::tile_document::prefab_reference_text(&p.group_text, key)).unwrap_or_default();
            self.placing_prefab_text = Some((key.to_owned(), text));
        }

        self.placing_prefab_text.as_ref().map(|(_, t)| t.clone())
    }

    /// The text of what a click places now.
    pub(crate) fn placing_text(&mut self, e: &mut Editor) -> Option<Vec<u8>> {
        let text = self.placing_text_unmoded(e)?;
        self.placement_modes(e);
        let d = document(e)?;
        Some(self.apply_placement_modes(d, text))
    }

    fn placing_text_unmoded(&mut self, e: &mut Editor) -> Option<Vec<u8>> {
        match self.placing.clone()? {
            crate::tool::Placing::Draft => document(e)?.draft_text(self.draft.as_ref()?),
            crate::tool::Placing::Prefab(key) => {
                self.prefab_text(e, &key);

                // Turned once per turn, not every frame (a prefab can be large).
                let yaw = self.create.prefab_yaw;
                if self.create.turned.as_ref().is_none_or(|(k, y, _)| *k != key || *y != yaw) {
                    let text = self.placing_prefab_text.as_ref().map(|(_, t)| turned(t, yaw)).unwrap_or_default();
                    self.create.turned = Some((key, yaw, text));
                }

                self.create.turned.as_ref().map(|(_, _, t)| t.clone()).filter(|t| !t.is_empty())
            }
        }
    }

    /// Places what is being placed at a point on the ground (in the working layer).
    pub fn place_at(&mut self, e: &mut Editor, at: Float3) -> Result<String, String> {
        // From a vegetation set: one of its trees (another if the one picked left the set).
        let set = self.set_in_use(e);
        if let Some(set) = &set {
            let draft = self.draft.as_mut().ok_or("nothing to place")?;
            if !set.entries.iter().any(|en| en.key == draft.key) {
                draft.key = set.pick(self.random.unit()).map(|en| en.key.clone()).ok_or("the set is empty")?;
            }
        }

        let text = self.placing_text(e).ok_or("nothing to place (no key?)")?;
        let (what, name) = match self.placing.clone() {
            Some(crate::tool::Placing::Prefab(key)) => (key.clone(), Some(key)),
            _ => (self.draft.as_ref().map(|d| if d.key.is_empty() { d.kind.clone() } else { d.key.clone() }).unwrap_or_default(), None),
        };

        let d = document(e).ok_or("no tile open")?;
        let into = self.new_items_layer(d).ok_or("this tile has no scene graph")?;
        let (at, on_terrain) = if self.preview_forced && self.bridge_over.is_none() { (at, true) } else { self.place_point() };
        // Upright on the slope where it goes (the Follow slope chip).
        let text = if self.modes.unwrap_or_default().1 == crate::settings::RotationMode::Slope {
            d.tile().slope_tilted_text(&text, at)
        } else {
            text
        };
        let rise = self.placing_rise();
        let d = document(e).ok_or("no tile open")?;
        let (text, at, on_terrain) = self.raised(d, text, (at, on_terrain), rise);
        let placed = d.place_text(&format!("Add {what}"), &text, into, at, name.as_deref(), on_terrain).map(|_| format!("added {what}"));

        // Still placing (TEd's way: as many as there are clicks, Esc stops): the new one is not selected, and the selection there was
        // goes (the insert renumbers the elements after it).
        if placed.is_ok() {
            d.take_selection_hint();
            e.selection.clear();
        }

        // From a vegetation set: the next one is another of its trees.
        if let (Some(set), Some(draft)) = (set, self.draft.as_mut())
            && let Some(en) = set.pick(self.random.unit())
        {
            draft.key.clone_from(&en.key);
        }

        // The next one's turn, scale and height, when they are random.
        if placed.is_ok() {
            if let Some(r) = &mut self.raising {
                r.start_again(rise);
            }

            self.pick_placing(e);
        }

        placed
    }

    /// The thumbnail id of a building's entry.
    pub(crate) fn building_thumbnail(&self, key: &str) -> String {
        Entry::placing("BUILDING_INSTANCE", key).id()
    }

    /// Puts a building on the ground where a ray meets it, selected, ready for the gizmo; without a ray, it is placed by the next clicks.
    ///
    /// # Errors
    ///
    /// No tile is open, or the ray does not meet its ground.
    pub(crate) fn place_building(&mut self, e: &mut Editor, key: &str, ray: Option<(Float3, Float3)>) -> Result<String, String> {
        document(e).ok_or("no tile is open")?;
        let Some((from, towards)) = ray else {
            self.start_making(e, &Entry::placing("BUILDING_INSTANCE", key));
            return Ok(format!("Click where {key} goes (Esc stops)"));
        };

        self.stop_making();
        self.set_mode(crate::tool::TileMode::Select);
        self.placement_modes(e);
        let d = document(e).ok_or("no tile is open")?;
        let at = d.tile().pick_terrain(from, towards).ok_or("there is no ground where it was dropped")?;
        let at = self.snap_point(d, at, None);
        let into = self.new_items_layer(d).ok_or("this tile has no scene graph")?;
        let (text, rise) = self.random_building_text(e, key).ok_or("nothing to place")?;
        let d = document(e).ok_or("no tile is open")?;

        // As a click places it, but the slope under a drop is only the terrain's.
        let text = self.apply_placement_modes_on(text, None);
        let slope = self.modes.unwrap_or_default().1 == crate::settings::RotationMode::Slope;
        let text = if slope { d.tile().slope_tilted_text(&text, at) } else { text };

        // Its selection hint stays: it is selected in the next frame.
        let (text, at, on_terrain) = self.raised(d, text, (at, true), rise);
        d.place_text(&format!("Add {key}"), &text, into, at, None, on_terrain)?;
        Ok(format!("Added {key}"))
    }

    /// Where the shape being drawn goes: a holder's shape (a deployment zone's region, a siege AI node's or edge's shape, a capture
    /// location's boundary) into the holder it was started from (its Inspector's buttons), while it is still one, the selected one else;
    /// anything else into the layer new items go to.
    ///
    /// # Errors
    ///
    /// A holder's shape with no holder, or a tile without a scene graph.
    pub(crate) fn drawing_into(&self, d: &wce_tile_editor::tile_document::TileDocument, sel: Option<usize>) -> Result<usize, String> {
        let kind = self.draft.as_ref().map_or("", |dr| dr.kind.as_str());
        let needs_holder = !wce_tile::parents::holders(kind).is_empty();
        let holder = self.create.holder.filter(|&h| d.holder_for(kind, h) == Some(h)).or_else(|| sel.and_then(|s| d.holder_for(kind, s)));
        match (needs_holder, holder) {
            (true, Some(h)) => Ok(h),
            (true, None) => Err(format!("select {} to draw it in", wce_tile::parents::holders_label(kind))),
            _ => self.new_items_layer(d).ok_or_else(|| "this tile has no scene graph".to_owned()),
        }
    }

    /// Finishes a drawn type with the drawn points.
    pub fn finish_drawing(&mut self, e: &mut Editor) {
        if !self.drawing {
            return;
        }

        // Painted: the strokes made the areas already.
        if self.painting_draft() {
            self.stop_making();
            self.status = "done painting".to_owned();
            return;
        }

        let sel = primary(e);
        let Some(draft) = self.draft.clone() else { return };
        let Some(d) = document(e) else { return };
        self.drawing = false;
        let kind = draft.kind.as_str();
        let into = self.drawing_into(d, sel);
        let added = into.and_then(|into| {
            // A lake: its water plane over the outline (`lakes.rs`).
            if kind == wce_tile_editor::tile_document::LAKE {
                d.create_lake(into, &self.draw_pts, None)
            } else {
                d.create_with(kind, into, &Create::Line(self.draw_pts.clone()), &draft.key, &draft.attrs)
            }
        });

        // A river drawn to a river link is snapped to it whole (its water, width, direction and the ground there), in the same undo entry.
        if let Ok(el) = added
            && kind == "SplineRiverInstance"
            && self.snap_river_links
        {
            let before = d.history().position();
            if let Err(err) = d.snap_river_to_links(el).and_then(|_| d.settle_river_on_rivers(el)) {
                wce_foundation::log::warn(format!("river links: {err}"));
            }

            let n = d.history().position() - before;
            if n > 0 {
                d.join_last(n + 1, "Draw river");
            }
        }
        self.create.holder = None;
        self.draw_pts.clear();
        self.poly_point = None;
        self.making = None;
        self.status = match added {
            Ok(el) => format!("added {kind} in {}", Self::layer_label(d, d.tile().layer_of(el).unwrap_or(el))),
            Err(err) => err,
        };
    }

    /// The Inspector while something is placed or drawn: its properties (a prefab: what it is). False when nothing is.
    pub fn inspect_making(&mut self, e: &mut Editor, ins: &mut dyn Inspector) -> bool {
        if self.placing.is_none() && !self.drawing {
            return false;
        }

        // A closed shape: its points clicked or painted.
        self.area_paint_rows();

        if let Some(crate::tool::Placing::Prefab(key)) = self.placing.clone() {
            let lib = self.prefab_library(e);
            ins.section(&format!("New prefab {key}"));
            if let Some(p) = lib.get(&key) {
                ins.text("folder", "folder", &p.folder);
                ins.text("file", "file", &p.path.display().to_string());
                let project = self.prefab_folders(e).first() == Some(&p.root);
                ins.text(
                    "source",
                    "from",
                    if project {
                        "the projects folder: prefabs placed in it stay references"
                    } else {
                        "an Assembly Kit (TEd's): prefabs placed in it are copies"
                    },
                );
            }

            let mut yaw = self.create.prefab_yaw;
            if ins.edit_float("yaw", "turn (deg; R / Shift+R)", &mut yaw, 1.0, -360.0, 360.0) {
                self.create.prefab_yaw = yaw;
            }

            return true;
        }

        // The saved set in use (the brush's settings are above it, `Tool::inspect`); a painted tree's draft is not shown: the brush picks
        // the keys, scales and turns.
        self.inspect_veg_set(e);
        if self.painting_trees(e) {
            return true;
        }

        if let Some(d) = document(e) {
            ins.begin(d.id(), u64::MAX - 7);
        }

        self.inspect_place_random(e, ins);
        let Some(mut draft) = self.draft.clone() else { return false };
        let holder = (self.drawing && !wce_tile::parents::holders(&draft.kind).is_empty())
            .then(|| Self::selected_holder(e, &draft.kind).or(self.create.holder))
            .flatten();
        let Some(d) = document(e) else { return false };
        ins.begin(d.id(), u64::MAX - 7);

        // A holder's shape: which of its shapes it is (TEd tells them apart by their names; one of a role it has once replaces it).
        let roles = holder.filter(|_| draft.kind != "DEPLOYMENT_ZONE_POLYGON_INSTANCE").map(|h| d.holder_roles(h)).unwrap_or_default();
        let mut role_changed = false;
        if !roles.is_empty() {
            ins.section(&format!("New {}", wce_tile::parents::label(&draft.kind)));
            let names = roles.iter().map(|r| r.name.to_owned()).collect::<Vec<_>>();
            let tips = roles
                .iter()
                .map(|r| match (r.most, r.closed) {
                    (1, _) => format!("{}: it has one (drawing it again replaces it)", r.name),
                    (n, _) if n > 1 => format!("{}: it has up to {n}", r.name),
                    (_, true) => format!("{}: a closed shape", r.name),
                    _ => format!("{}: an open line", r.name),
                })
                .collect::<Vec<_>>();
            let mut idx = draft.attrs.get("name").and_then(|n| names.iter().position(|x| x == n)).unwrap_or(0) as i32;
            if ins.edit_choice_tips("wce_role", "shape", &mut idx, &names, &tips) {
                draft.attrs.insert("name".to_owned(), names[idx.max(0) as usize].clone());
                role_changed = true;
            }

            if draft.attrs.get("name").is_some_and(|n| n == "Bounding Box") {
                bounding_box_hint();
            }
        }

        if d.inspect_draft(&mut draft, !self.drawing, ins) || role_changed {
            self.draft = Some(draft.clone());
            self.keep_draft();
        }

        let mut reset = false;
        if styled::wide_button(
            &format!("{}  Reset to the defaults", icons::UNDO_2),
            gui::content_region_avail().x,
            true,
            "Puts the settings of what you are making back to their defaults, its turn too.",
        ) && let Some(dr) = &mut self.draft
        {
            let role = dr.attrs.get("name").cloned().filter(|_| !roles.is_empty());
            dr.attrs.clear();
            dr.attrs.extend(role.map(|r| ("name".to_owned(), r)));
            dr.yaw = 0.0;
            dr.rise = 0.0;
            self.keep_draft();
            reset = true;
        }

        // Where it goes: the holder's own values, as they are now (changed here as when it is selected).
        match holder {
            Some(h) if self.drawing => {
                let sc = d.tile().tscene();
                gui::separator();
                gui::text_disabled(&format!("Inside the {} {}", wce_tile::parents::label(sc.type_of(h)), sc.name(h)));
                let item = wce_scene::render_scene::SourceRef { doc: d.id(), item: wce_tile_editor::tile_document::item_of(h) };
                ins.begin(item.doc, item.item);
                d.inspect(item, ins);
            }

            _ => {}
        }

        if reset {
            self.pick_placing(e);
        }

        true
    }

    /// The models an entry places, for its thumbnail: a building, a tree, a model or a prefab (nothing for the others).
    fn thumbnail_parts(&mut self, e: &mut Editor, en: &Entry) -> Vec<(wce_foundation::math::Float4x4, wce_scene::render_scene::Payload)> {
        let text = match &en.make {
            Make::Place { kind, key }
                if !key.is_empty()
                    && matches!(
                        kind.as_str(),
                        "BUILDING_INSTANCE" | "VEGETATION_INSTANCE" | "SIMPLE_MESH_INSTANCE" | "VFXInstance" | "ProjectedDecalInstance"
                    ) =>
            {
                document(e).and_then(|d| d.draft_text(&Draft::new(kind, key)))
            }

            Make::Prefab { key } => {
                let lib = self.prefab_library(e);
                lib.load(key).map(|p| wce_tile_editor::tile_document::prefab_reference_text(&p.group_text, key)).ok()
            }

            // A patch of the biome.
            Make::Biome { name } => {
                let biome = self.biome_presets(e).iter().find(|b| b.name == *name).cloned();
                let sets = self.vegetation_sets(e);
                return match (biome, document(e)) {
                    (Some(b), Some(d)) => d.tile().biome_preview_parts(&b, &sets, BIOME_PREVIEW_SIDE),
                    _ => vec![],
                };
            }

            _ => None,
        };

        match (text, document(e)) {
            (Some(text), Some(d)) => d.tile().item_parts(&text),
            _ => vec![],
        }
    }

    /// Whether an entry can have a thumbnail.
    fn has_thumbnail(en: &Entry) -> bool {
        match &en.make {
            Make::Place { kind, key } => {
                !key.is_empty()
                    && matches!(
                        kind.as_str(),
                        "BUILDING_INSTANCE" | "VEGETATION_INSTANCE" | "SIMPLE_MESH_INSTANCE" | "VFXInstance" | "ProjectedDecalInstance"
                    )
            }
            Make::Prefab { .. } | Make::Biome { .. } => true,
            _ => false,
        }
    }

    /// Lets the biomes' pictures go from the Create panel, for them to be made again (a biome saved).
    pub(crate) fn forget_biome_thumbnails(&mut self) {
        self.create.list.pictures.retain(|k, _| !k.starts_with("biome|"));
    }

    /// The id an entry's thumbnail is kept by: its own, a biome's with its values (an edited biome gets a new picture).
    fn thumbnail_id(&mut self, e: &mut Editor, en: &Entry) -> String {
        let Make::Biome { name } = &en.make else { return en.id() };
        let Some(b) = self.biome_presets(e).iter().find(|b| b.name == *name).cloned() else { return en.id() };
        // The patch's size too: a picture of another patch is another.
        let mut text = wce_tile::biomes::text(&[b]);
        text.extend(BIOME_PREVIEW_SIDE.to_le_bytes());
        let h = text.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &c| (h ^ u64::from(c)).wrapping_mul(0x0100_0000_01b3));
        format!("{}|{h:016x}", en.id())
    }

    /// An entry's thumbnail when it is ready; asks for it when it was never made (`first`: before the others).
    pub(crate) fn thumbnail(&mut self, e: &mut Editor, en: &Entry, first: bool) -> Option<wce_editor::images::ImageRef> {
        let dir = crate::thumbnails::cache_dir(e);
        if self.thumbs.dir != dir {
            self.thumbs = crate::thumbnails::Thumbnails::default();
            self.thumbs.dir = dir;
        }

        let id = self.thumbnail_id(e, en);
        if let Some(img) = self.thumbs.get(e, &id) {
            return Some(img);
        }

        if !self.thumbs.known(&id) {
            let parts = self.thumbnail_parts(e, en);
            self.thumbs.request(&id, parts, first);
        }

        None
    }

    /// A prefab's thumbnail, the Create panel's (one cache, `prefab|<key>`): `Some` once it is on the GPU. A missing one is made only while a
    /// tile document is open (the stage, or the Tile tool's tile: drawing it needs one); the ones made before show either way.
    pub(crate) fn prefab_thumbnail(&mut self, e: &mut Editor, key: &str) -> Option<wce_editor::images::ImageRef> {
        let en = Entry {
            category: 0,
            label: key.to_owned(),
            make: Make::Prefab { key: key.to_owned() },
            folder: String::new(),
            project: false,
            search: String::new(),
        };
        if document(e).is_some() {
            return self.thumbnail(e, &en, false);
        }

        let dir = crate::thumbnails::cache_dir(e);
        if self.thumbs.dir != dir {
            self.thumbs = crate::thumbnails::Thumbnails::default();
            self.thumbs.dir = dir;
        }

        self.thumbs.get(e, &en.id())
    }

    /// The tooltip of the entry under the mouse: its thumbnail, or why there is none yet.
    fn thumbnail_tooltip(&mut self, e: &mut Editor, en: &Entry) {
        if !Self::has_thumbnail(en) {
            return;
        }

        if en.project && gui::begin_tooltip() {
            gui::text_colored(theme::palette().success, &format!("{PROJECT_PREFAB_ICON}  {PROJECT_PREFAB_TIP}"));
            gui::end_tooltip();
        }

        let img = self.thumbnail(e, en, true);
        if !gui::begin_tooltip() {
            return;
        }

        match img {
            Some(img) => gui::image(img.id, gui::v2(img.w as f32, img.h as f32)),
            None if self.thumbs.failed(&en.id()) => gui::text_disabled("no model to show"),
            None => gui::text_disabled("making the thumbnail..."),
        }

        gui::end_tooltip();
    }

    /// Shows the Create panel as a grid of pictures or a list, and keeps that.
    pub fn set_create_grid(&mut self, e: &mut Editor, on: bool) {
        (self.create.list.grid, self.create.grid_read) = (on, true);
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.create_grid = on);
    }

    /// Chooses the type of item the Create panel lists, by its name (none: only the favourites and the recent ones).
    ///
    /// # Errors
    ///
    /// No such type.
    pub fn set_create_category(&mut self, name: Option<&str>) -> Result<(), String> {
        self.create.list.category = match name {
            Some(name) => Some(
                NAMES.iter().position(|c| c.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no type '{name}': {}", NAMES.join(", ")))?,
            ),
            None => None,
        };

        Ok(())
    }

    /// Sets the Create panel's search (a script).
    pub fn set_create_filter(&mut self, words: &str) {
        words.clone_into(&mut self.create.list.filter);
    }

    /// The Create panel.
    pub(crate) fn draw_create_panel(&mut self, e: &mut Editor) {
        gui::set_next_window_size(gui::v2(360.0, 480.0), gui::COND_FIRST_USE_EVER);
        if let Some(dock) = self.left_dock.filter(|&d| d != 0) {
            gui::set_next_window_dock_id(dock, gui::COND_FIRST_USE_EVER);
        }

        if self.create_focus_frames > 0 {
            self.create_focus_frames -= 1;
            gui::set_window_focus("Create");
        }

        if !gui::begin("Create", None, 0) {
            gui::end();
            return;
        }

        if document(e).is_none() {
            gui::text_disabled("Open a tile first.");
            gui::end();
            return;
        }

        // A set from the selected trees.
        if self.set_keys_selected(e) {
            if gui::small_button(&format!("{}  New set from the selected trees or buildings", icons::TREES)) {
                self.request_new_vegetation_set();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Saves the selected trees, or buildings, as a set, each kind weighted by how many there are.");
            }
        }

        let entries = self.create_entries(e);
        let (mut favourites, recent) = self.create_marks(e);
        if !std::mem::replace(&mut self.create.grid_read, true) {
            self.create.list.grid = e.tool_settings::<TileSettings>(SETTINGS_ID).create_grid;
        }
        let grid = self.create.list.grid;
        let busy = self.thumbs.busy().then_some(create_list::Making { made: self.thumbs.made, asked: self.thumbs.asked });
        let label = self.making.clone().filter(|_| self.placing.is_some() || self.drawing);
        let footer = label.map(|label| create_list::Footer {
            label,
            drawing: self.drawing,
            hint: if self.drawing {
                format!("{} points: {}", self.draw_pts.len(), self.finish_hint(e))
            } else {
                "Click the terrain to place; R / Shift+R turn it".to_owned()
            },
        });
        let tips = (
            "Searches every type: Enter places the first found (Space in the viewport opens a quick add).\n\
             Ctrl + click or Ctrl + Enter on a tree adds it to a new set.",
            "Renders a picture of every building, tree, model and prefab the list shows (filter it first: there are thousands), kept in \
             the cache folder. Hover an entry to see its picture; one hovered without a picture is made then.",
        );
        let marks = create_list::Marks { favourites: &favourites, recent: &recent };
        let (version, making) = (self.create.version, self.making.clone());
        let asked = self.create.list.draw(&entries, version, &categories(), marks, making.as_deref(), footer, busy, tips);
        if let Some(i) = asked.hovered.filter(|_| !grid) {
            self.thumbnail_tooltip(e, &entries[i]);
        }
        gui::end();

        if let Some(on) = asked.grid {
            self.set_create_grid(e, on);
        }
        if asked.cancel {
            self.thumbs.cancel();
        }
        for i in asked.picture {
            self.thumbnail(e, &entries[i], false);
        }
        for i in asked.seen {
            if let Some(img) = self.thumbnail(e, &entries[i], false) {
                self.create.list.pictures.insert(entries[i].id(), img);
            }
        }
        if asked.stop {
            self.stop_making();
        }
        if let Some(i) = asked.star {
            create_list::star(&mut favourites, entries[i].id());
            self.set_create_marks(e, favourites, recent);
        }
        if let Some(i) = asked.start {
            // Ctrl + Enter on a tree: into the new set, and the search keeps the keyboard.
            self.create.list.refocus = asked.entered && gui::io().KeyCtrl && self.set_entries_of(e, &entries[i]).is_some();
            self.make_or_add(e, &entries[i], self.create.list.refocus);
        }
    }

    /// A click on an entry: makes it; with Ctrl, a tree (or a set) goes into the new vegetation set instead.
    /// With `keep_focus` (the Space popup staying open, a search after Ctrl + Enter) the Inspector is not focused: that would close the
    /// popup or take the keyboard from the search.
    fn make_or_add(&mut self, e: &mut Editor, en: &Entry, keep_focus: bool) {
        match self.set_entries_of(e, en).filter(|_| gui::io().KeyCtrl) {
            Some((kind, keys)) => {
                self.add_to_new_set(e, kind, &keys);
                e.pending_focus = (!keep_focus).then(|| "Inspector".to_owned());
            }

            None => self.start_making(e, en),
        }
    }

    /// What an entry adds to the new set: a tree or a building, or a set's; `None` for anything else.
    fn set_entries_of(&mut self, e: &mut Editor, en: &Entry) -> Option<(SetKind, Vec<wce_tile::vegetation_sets::SetEntry>)> {
        match &en.make {
            Make::Place { kind, key } if !key.is_empty() => SetKind::of_type(kind)
                .map(|k| (k, vec![wce_tile::vegetation_sets::SetEntry { key: key.clone(), weight: 1.0, scale: None }])),

            Make::VegSet { name } => self.vegetation_sets(e).iter().find(|s| s.name == *name).map(|s| (s.kind, s.entries.clone())),
            _ => None,
        }
    }

    /// Asks for the Space popup (it opens on the next frame, at the mouse).
    pub fn request_quick_add(&mut self) {
        self.create.list.request_quick_add();
    }

    /// The Space popup (`CreateList::draw_quick_add`): it stays open while trees are added to the new set (Ctrl + click), to add more.
    pub(crate) fn draw_quick_add(&mut self, e: &mut Editor) {
        if !self.create.list.quick_shown() {
            return;
        }
        let entries = self.create_entries(e);
        let (_, recent) = self.create_marks(e);
        let (mut list, version) = (std::mem::take(&mut self.create.list), self.create.version);
        let adds = |en: &Entry| gui::io().KeyCtrl && self.set_entries_of(e, en).is_some();
        let taken = list.draw_quick_add(&entries, version, &categories(), &recent, adds);
        self.create.list = list;
        if let Some((i, adding)) = taken {
            self.make_or_add(e, &entries[i], adding);
        }
    }
}

/// Places what the Create panel makes now from a script: `kind` (a type, `building` with a key, `prefab` with its key).
/// Script: asks for an entry's thumbnail (`building`, a keyed type or `prefab`, and its key); its file when it is made.
pub fn thumbnail_for_script(t: &mut TileTool, e: &mut Editor, what: &str, key: &str) -> Result<Option<std::path::PathBuf>, String> {
    let make = match what {
        "building" => Make::Place { kind: "BUILDING_INSTANCE".to_owned(), key: key.to_owned() },
        "prefab" => Make::Prefab { key: key.to_owned() },
        "biome" => Make::Biome { name: key.to_owned() },
        kind => Make::Place { kind: kind.to_owned(), key: key.to_owned() },
    };

    let en = Entry { category: 0, label: key.to_owned(), make, folder: String::new(), project: false, search: String::new() };
    if !TileTool::has_thumbnail(&en) {
        return Err(format!("{what} has no thumbnails"));
    }

    t.thumbnail(e, &en, true);
    let id = t.thumbnail_id(e, &en);
    if t.thumbs.failed(&id) {
        return Err(format!("no model to show for {key}"));
    }

    Ok(t.thumbs.file(&id))
}

pub fn make_for_script(t: &mut TileTool, e: &mut Editor, what: &str, key: &str) -> Result<(), String> {
    let make = match what {
        "building" => Make::Place { kind: "BUILDING_INSTANCE".to_owned(), key: key.to_owned() },
        "prefab" => Make::Prefab { key: key.to_owned() },
        "biome" => Make::Biome { name: key.to_owned() },
        kind if FIXED.iter().chain([&ROAD, &WALL, &PROCEDURAL_ROAD, &BUILDING_SPLINE]).any(|(_, k, drawn)| *k == kind && *drawn)
            || SHAPES.contains(&kind) =>
        {
            Make::Draw { kind: kind.to_owned() }
        }
        kind if FIXED.iter().any(|(_, k, _)| *k == kind) || KEYED.iter().any(|(_, k)| *k == kind) => {
            Make::Place { kind: kind.to_owned(), key: key.to_owned() }
        }
        kind => return Err(format!("{kind} can't be created here")),
    };

    let label = if key.is_empty() { crate::entity_types::type_name(what).to_owned() } else { key.to_owned() };
    let en = Entry { category: 0, label, make, folder: String::new(), project: false, search: String::new() };
    t.start_making(e, &en);

    // A holder's shape goes only into the holder selected (as its Inspector's buttons start it).
    if SHAPES.contains(&what) && !t.drawing {
        return Err(t.status.clone());
    }

    Ok(())
}

/// Places or paints a vegetation set from a script, as its Create panel entry does.
pub fn make_set_for_script(t: &mut TileTool, e: &mut Editor, name: &str) -> Result<(), String> {
    let Some(kind) = t.vegetation_sets(e).iter().find(|s| s.name == name).map(|s| s.kind) else {
        return Err(format!("no vegetation set '{name}'"));
    };

    let en = Entry {
        category: set_category(kind),
        label: format!("set: {name}"),
        make: Make::VegSet { name: name.to_owned() },
        folder: String::new(),
        project: false,
        search: String::new(),
    };
    t.start_making(e, &en);
    Ok(())
}

impl TileTool {
    /// The biome presets (the built-in ones first, but in a game whose plants and rocks they don't have), read once; again after a preset
    /// is saved or deleted.
    pub(crate) fn biome_presets(&mut self, e: &mut Editor) -> Arc<Vec<wce_tile::biomes::Biome>> {
        if let Some(b) = &self.biome_presets {
            return b.clone();
        }

        let root = wce_tile::biomes::presets_root(&Self::workspace_dir(e).join("raw_data"));
        let mut presets = wce_tile::biomes::scan_presets(&root);
        if !e.game().features.piece_tables {
            presets.retain(|b| b.folder != wce_tile::biomes::BUILTIN_FOLDER);
        }

        let b = Arc::new(presets);
        self.biome_presets = Some(b.clone());
        b
    }
}

#[cfg(test)]
mod generic_tests {
    use super::*;

    #[test]
    fn generic_buildings_go_by_their_first_word_and_the_rare_ones_together() {
        let mut keys = (0..5).map(|n| format!("roman_villa_{n}")).collect::<Vec<_>>();
        keys.extend((0..3).map(|n| format!("west_house_{n}")));
        keys.extend((0..2).map(|n| format!("western_house_{n}")));
        keys.extend(["30_30_10", "60_60_30", "90_30_10", "120_30_10", "_odd"].map(str::to_owned));
        keys.push("colossus_of_rhodes".to_owned());
        let counts = generic_counts(keys.iter().map(String::as_str));
        let group = |key: &str| generic_folder(&counts, key);
        assert_eq!(group("roman_villa_3"), "roman");
        assert_eq!(group("west_house_1"), "western", "one word for both spellings");
        assert_eq!(group("western_house_0"), "western");
        assert_eq!(group("30_30_10"), "blocks");
        assert_eq!(group("colossus_of_rhodes"), OTHER_BUILDINGS);
    }
}

/// A button drawing a shape of a holder (`shape_items`).
pub(crate) struct ShapeItem {
    pub label: String,
    pub holder: usize,
    pub kind: &'static str,
    pub role: Option<&'static str>,

    /// It has as many of that shape as it may (a street edge's two boundaries): why it can't be drawn.
    pub full: Option<String>,
}

/// What can be drawn in the holder `elem` is, or is in (a deployment zone's regions, a siege AI node's or edge's shapes, a capture
/// location's boundary): one item per role, a button of the holder's Inspector (`TileTool::inspect_holder`).
pub(crate) fn shape_items(d: &wce_tile_editor::tile_document::TileDocument, elem: usize) -> Vec<ShapeItem> {
    const KINDS: [&str; 3] = ["DEPLOYMENT_ZONE_POLYGON_INSTANCE", "SIEGE_AI_POLYGON_INSTANCE", "CaptureLocationPolygonInstance"];
    let Some((holder, kind)) = KINDS.iter().find_map(|&k| d.holder_for(k, elem).map(|h| (h, k))) else { return vec![] };
    if kind == "DEPLOYMENT_ZONE_POLYGON_INSTANCE" {
        return vec![ShapeItem { label: "Draw a deployment region".to_owned(), holder, kind, role: None, full: None }];
    }

    let sc = d.tile().tscene();
    let kids = sc.children(holder);
    d.holder_roles(holder)
        .iter()
        .map(|r| {
            let count = kids.iter().filter(|&&c| sc.name(c) == r.name).count();
            let has = count > 0;
            let full = (r.most > 1 && count >= r.most)
                .then(|| format!("It has its {} {}s: delete one to draw another.", r.most, r.name.to_lowercase()));
            let label = match r.most {
                1 if has => format!("Draw its {} again (replaces it)", r.name),
                1 => format!("Draw its {}", r.name),
                _ => format!("Draw a {}", r.name.to_lowercase()),
            };

            ShapeItem { label, holder, kind, role: Some(r.name), full }
        })
        .collect()
}
