//! The tool: documents, the mouse and the keys in the viewport, the per-frame update, and the Tile and Tiles panels.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::tool::{ImportedAsset, Tool, UseAt, ViewportEvent, ViewportEventKind};
use wce_editor::{gui, icons, settings_window, theme};
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_editor_core::document::Document;
use wce_formats::tile_entry::TileEntry;
use wce_formats::tile_index::TileIndex;
use wce_foundation::log;
use wce_foundation::math::{Float3, Float4x4, dot, length, translation};
use wce_foundation::settings::{Settings, env_value};
use wce_render::model_cache::State as ModelState;
use wce_scene::render_scene::{DocumentId, Overlay, SourceRef, overlay_colour};
use wce_tile::tile_project::{TileProject, kit_raw_root};
use wce_tile_editor::terrain_bake::{TerrainLook, TerrainView};
use wce_tile_editor::tile_document::siege::AUTOGEN_LAYER;
use wce_tile_editor::tile_document::{
    BrushKind, BrushSettings, GROUND_ERASE, OffTerrain, PieceState, PieceStatus, TERRAIN, TileDocument, WALL_SPLINE, WallLayout, elem_of,
    piece_of,
};

use wce_tool_ui::{Brushes, SculptBrush};

use crate::gesture::{End, Gesture, Grab};
use crate::settings::{PACKS_SOURCE, RECENT_KEEP, SETTINGS_ID, TileRef, TileSettings, source_of};
use crate::styled;

/// The polygon types `add_polygon` makes (the `add_polygon` command; the Create panel makes them with `create_with`); the last is not
/// TEd's: a procedural wall (docs/plans/procedural_walls.md).
pub const POLYGON_TYPES: [&str; 6] = [
    "AI_HINT_POLYGON_INSTANCE",
    "NOGO_REGION_POLYGON_INSTANCE",
    "GO_REGION_POLYGON_INSTANCE",
    "VegetationExclusionPolygonInstance",
    "SIEGE_AI_POLYGON_INSTANCE",
    WALL_SPLINE,
];

pub const HINTS: [&str; 16] = [
    "AIH_FORT_APPROACH",
    "AIH_DEFENSIVE_HILL",
    "AIH_FORT_PERIMETER",
    "AIH_AMBUSH_CAVALRY_LINE",
    "AIH_AMBUSH_MELEE_LINE",
    "AIH_AMBUSH_MISSILE_LINE",
    "AIH_AMBUSH_ASSAULT_AREA",
    "AIH_AMBUSH_DEFENDER_INITIAL_PATH",
    "AIH_AMBUSH_FOREST",
    "AIH_AMBUSH_FIREBALL_LINE",
    "AIH_BEACH_LANDING",
    "AIH_DEFAULT_DEPLOYMENT_LINE",
    "AIH_RIVER_EDGE",
    "AIH_BRIDGE_CROSSING",
    "AIH_COVER_LINE",
    "AIH_BEACH_LANDING_FORT_APPROACH",
];

/// What the Scene tree's override marks were found for: the tile, its history's version (every edit moves it, a merged one too) and the
/// library's version.
pub(crate) type OverrideMarksKey = (DocumentId, u64, u64);

/// The vegetation set being placed or painted: the new one (not saved) or a saved one by its name. It is read each time a tree is picked, so
/// it follows the edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SetInUse {
    New,
    Saved(String),
}

/// What clicks on the terrain place, with a preview under the mouse until then (the Create panel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placing {
    /// The draft (`TileTool::draft`): a type with its key and values.
    Draft,

    /// A prefab of the library.
    Prefab(String),
}

/// What the left mouse button does in the viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileMode {
    #[default]
    Select,
    Raise,
    Lower,
    Smooth,
    Flatten,
    Level,

    /// Roughens the ground with fractal noise.
    Noise,

    /// Stamps the brush's shape as a height, one click at a time.
    Stamp,

    /// Paints the blend map (the ground's textures).
    Paint,

    /// Paints ground_type_map.png (the ground types).
    Ground,

    /// Softens the ground's textures (the blend map) as Smooth softens the heights.
    SmoothTextures,

    /// Steps the ground into terraces (a sculpt brush; last, so that the modes' numbers before it stay).
    Terrace,

    /// Pinches the ground towards the stroke's line (a sculpt brush).
    Pinch,
}

/// A building key's category (or its model's folder).
type PackCategories = Arc<std::collections::HashMap<String, String>>;

/// What the water depth view shows (its tooltip).
pub(crate) const WATER_VIEW_TIP: &str = "The water's depth over the ground, as BOB works out the tile's water map (hf_water_map.data) from the rivers and \
    water planes: cyan shallow to dark blue 6 m and deeper, dark where there is no water. The edges of the areas painted as deep water \
    (ground types) are white, of shallow water yellow: where units can cross is what the painted ground types say, not the water.";

/// What Paint water ground types does (its tooltip).
pub(crate) const PAINT_WATER_TIP: &str = "Paints the water ground types from the depth: shallow water between the two depths, deep water from the second; \
    water painted where the water is shallower than the first (or gone) is cleared, other ground types where there is no water are kept. \
    The defaults come from the kit's river tiles (painted shallow water 0.2 .. 1.25 m deep, deep water 4.4 .. 5.7 m, quartiles). One undo step.";

/// What Snap river ends to link targets does (its tooltip).
pub(crate) static RIVER_SNAP_TIP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "Moves every river end at the tile's edge whose cell the tile offers as a river link: level with the cell's centre along the edge, and \
     {} m past the edge unless it is past it already (as the kit's rivers end, so that the neighbour's river meets it). The ends' handles move \
     with them; their height stays. An end already within a few metres of its cell's centre is centred too, but on a river with its terrain \
     patch off (the kit's): that one already meets its link and keeps its line, its bed carved for it. Ends at cells without a river \
     link are left alone. One undo step.",
        wce_tile_editor::tile_document::river_links::RIVER_END_OVERSHOOT_M
    )
});

/// What the Tint freeform view filter does (its tooltip).
const FREEFORM_TINT_TIP: &str = "View filter: lays a blue tint over every freeform instance (MSM_FREEFORM, in effect through its groups: it keeps its own height \
     instead of following the terrain), to tell them from the landscape ones. Only the viewport shows it; the tile and the game do not change.";

/// A row of a list of items (the Problems, the off-terrain report): what its click does.
pub(crate) const SELECT_AND_FRAME_TIP: &str = "Click: selects it and frames it in the viewport.";

/// The brushes' shortcuts (`SHORTCUTS`: no keys until set) and the brush each picks.
pub(crate) const BRUSH_SHORTCUTS: [(&str, TileMode); 12] = [
    ("tile.brush.raise", TileMode::Raise),
    ("tile.brush.lower", TileMode::Lower),
    ("tile.brush.smooth", TileMode::Smooth),
    ("tile.brush.flatten", TileMode::Flatten),
    ("tile.brush.level", TileMode::Level),
    ("tile.brush.noise", TileMode::Noise),
    ("tile.brush.stamp", TileMode::Stamp),
    ("tile.brush.terrace", TileMode::Terrace),
    ("tile.brush.pinch", TileMode::Pinch),
    ("tile.brush.paint", TileMode::Paint),
    ("tile.brush.smooth_textures", TileMode::SmoothTextures),
    ("tile.brush.ground", TileMode::Ground),
];

pub const MODE_NAMES: [&str; 13] =
    ["select", "raise", "lower", "smooth", "flatten", "level", "noise", "stamp", "paint", "ground", "smooth_textures", "terrace", "pinch"];
const MODES: [TileMode; 13] = [
    TileMode::Select,
    TileMode::Raise,
    TileMode::Lower,
    TileMode::Smooth,
    TileMode::Flatten,
    TileMode::Level,
    TileMode::Noise,
    TileMode::Stamp,
    TileMode::Paint,
    TileMode::Ground,
    TileMode::SmoothTextures,
    TileMode::Terrace,
    TileMode::Pinch,
];

impl TileMode {
    pub fn from_index(i: usize) -> Self {
        MODES[i.min(MODES.len() - 1)]
    }

    pub fn index(self) -> usize {
        MODES.iter().position(|&m| m == self).unwrap_or(0)
    }

    /// Whether it is a sculpt brush (the heights').
    pub fn sculpts(self) -> bool {
        self.sculpt().is_some()
    }

    /// Its sculpt brush, if it is one.
    pub fn sculpt(self) -> Option<SculptBrush> {
        SculptBrush::from_name(MODE_NAMES[self.index()])
    }

    /// The mode of a sculpt brush.
    pub fn of_sculpt(b: SculptBrush) -> Self {
        Self::from_index(MODE_NAMES.iter().position(|n| *n == b.name()).unwrap_or(0))
    }

    /// Its brush's name in the settings (`Brushes`); none in Select.
    pub fn brush_name(self) -> Option<&'static str> {
        (self != Self::Select).then(|| MODE_NAMES[self.index()])
    }

    /// The brush of a terrain mode (the channel of a paint brush is the tool's, `TileTool::brush_kind`).
    fn brush(self) -> Option<BrushKind> {
        match self {
            Self::Select => None,
            Self::Paint | Self::SmoothTextures => Some(BrushKind::Paint(0)),
            Self::Ground => Some(BrushKind::Ground(GROUND_ERASE)),
            Self::Raise => Some(BrushKind::Raise),
            Self::Lower => Some(BrushKind::Lower),
            Self::Smooth => Some(BrushKind::Smooth),
            Self::Flatten => Some(BrushKind::Flatten),
            Self::Level => Some(BrushKind::Level),
            Self::Noise => Some(BrushKind::Noise),
            Self::Stamp => Some(BrushKind::Stamp),
            Self::Terrace => Some(BrushKind::Terrace),
            Self::Pinch => Some(BrushKind::Pinch),
        }
    }
}

/// A row of the Scene panel's flattened tree.
#[derive(Clone, Debug)]
pub(crate) struct TreeRow {
    pub elem: usize,
    pub depth: usize,
    pub key: String,
    pub layer: bool,

    /// It opens to show what it holds: a layer or a group, or a holder (`wce_tile::parents`: a deployment zone's regions, a siege AI node's
    /// or edge's shapes, a capture location's boundary).
    pub branch: bool,
    pub open: bool,
    pub kids: usize,
}

/// A tile saved as an exported tile (`TileTool::export_to`).
pub(crate) struct Exported {
    /// The exported folder (`<out>/terrain/tiles/...`).
    pub dir: PathBuf,

    /// The pack of a tile with procedural walls (the tile, its database and the walls' pieces and rows).
    pub pack: Option<PathBuf>,

    /// The compile's notes (in the log).
    pub notes: usize,
}

/// An export's inputs (`TileTool::export_inputs`): everything the compile reads, owned, so that it can run on another thread.
pub(crate) struct ExportInputs {
    /// The game's packs as the editor mounted them, and the Assembly Kits (`kit_raws`).
    files: Arc<wce_vfs::Vfs>,
    kits: Vec<PathBuf>,

    /// The game's tile data if it was read before (else read by `run`), or being read (`TileTool::game_preload`).
    pub game: Option<Arc<wce_tile_io::attila::workflow::Game>>,
    pub(crate) pending: Option<std::sync::mpsc::Receiver<Result<Arc<wce_tile_io::attila::workflow::Game>, String>>>,
    /// The projects to compile, each a variation folder with its scene as tile.wce text and its kit walls as the editor laid them
    /// (`TileDocument::kit_walls_for_export`): the open project's, or a combined project's variations written as projects of their own
    /// (`TileDocument::materialize_variations`), each with its own.
    parts: Vec<ExportPart>,

    /// A tile with procedural walls: the game files and rpfm's schema (its path).
    walls: Option<(Arc<dyn wce_vfs::files::Files>, PathBuf)>,

    /// The game's non-vanilla features are on: buildings keep their own scale (twdll's building scale; else it is left out).
    building_scale: bool,
}

/// A project an export compiles: its variation folder, its scene as tile.wce text, its kit walls as the editor laid them, and whether
/// it makes buildings (walls, road bridges: lowered with the walls' export); and its radar when it can't lie in that folder
/// ([`crate::minimap_panel::ExportRadar::put`]).
pub(crate) type ExportPart = (PathBuf, Vec<u8>, Vec<wce_walls::export::KitWall>, bool, Option<Vec<u8>>);

/// The parts of a combined project's export (`TileDocument::materialize_variations`): each variation's folder, scene, kit walls and
/// whether it makes buildings.
///
/// # Errors
///
/// A variation's tile.wce does not read.
fn variation_parts(made: Vec<wce_tile_editor::tile_document::kit::VariationExport>) -> Result<Vec<ExportPart>, String> {
    made.into_iter()
        .map(|x| {
            std::fs::read(x.made.dir.join(wce_tile::project_files::WCE_FILE))
                .map(|t| (x.made.dir.clone(), t, x.kit_walls, x.generated, None))
                .map_err(|err| format!("{}: {err}", x.made.dir.display()))
        })
        .collect()
}

/// The parts of a tile's export ([`TileTool::export_parts`]).
///
/// # Errors
///
/// A variation is not written, or a scene does not read.
fn parts_of(radar: &crate::minimap_panel::ExportRadar, d: &mut TileDocument, only: &[String]) -> Result<Vec<ExportPart>, String> {
    if d.project().is_combined() {
        let made = d.materialize_variations_with(only, false, &mut |tile, dir| {
            // A folder of the export's own.
            radar.put(tile, dir, true);
            Ok(())
        })?;
        return variation_parts(made);
    }

    let text = d.text_for_export(false)?;
    let generated = d.tile().has_generated_buildings();
    let dir = d.project().dir.clone();
    // An Assembly Kit's tile that was not changed is compiled from the kit's folder, which nothing may be written into.
    let own = dir.join(wce_tile::project_files::WCE_FILE).is_file();
    let radar = radar.put(d.tile_mut(), &dir, own);
    Ok(vec![(dir, text, d.tile_mut().kit_walls_for_export(), generated, radar)])
}

/// Writes the radar an exported folder could not take from its project's ([`ExportPart`]).
///
/// # Errors
///
/// The file can't be written.
fn write_radar(saved: &Path, radar: Option<Vec<u8>>) -> Result<(), String> {
    let Some(bytes) = radar else { return Ok(()) };
    let path = saved.join(crate::minimap_panel::RADAR_FILE);
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

impl ExportInputs {
    /// The scenes compiled, as tile.wce text.
    pub(crate) fn scenes(&self) -> impl Iterator<Item = &[u8]> {
        self.parts.iter().map(|p| p.1.as_slice())
    }

    /// Whether the tile has procedural walls (exported with their pieces and database rows into a pack).
    pub fn has_walls(&self) -> bool {
        self.walls.is_some()
    }

    /// The game's tile data: the one read before, else read now (slow the first time: the packs' databases, buildings and models).
    ///
    /// # Errors
    ///
    /// The game's data doesn't read.
    pub fn game(&mut self) -> Result<Arc<wce_tile_io::attila::workflow::Game>, String> {
        if let Some(g) = &self.game {
            return Ok(g.clone());
        }

        // Being read already: waited for.
        if let Some(Ok(Ok(g))) = self.pending.take().map(|rx| rx.recv()) {
            self.game = Some(g.clone());
            return Ok(g);
        }

        let game = Arc::new(wce_tile_io::attila::workflow::Game::from_vfs(self.files.clone(), &self.kits)?);
        for w in &game.warnings {
            log::warn(format!("exported tiles: {w}"));
        }

        self.game = Some(game.clone());
        Ok(game)
    }

    /// Compiles the tile into an exported tile under `out` (as `TileTool::save_exported`), each part (a combined project's variations)
    /// into its folder; also returns the game's tile data, to keep.
    ///
    /// # Errors
    ///
    /// The game's data or the project doesn't read, the compile fails, or a file can't be written.
    pub fn run(mut self, out: &Path) -> Result<(Vec<Exported>, Arc<wce_tile_io::attila::workflow::Game>), String> {
        let game = self.game()?;
        let schema = match &self.walls {
            Some((_, schema)) => Some(rpfm_lib::schema::Schema::load(schema, None).map_err(|err| format!("{}: {err}", schema.display()))?),
            None => None,
        };

        let mut done = vec![];
        for (project_dir, text, kit_walls, generated, radar) in std::mem::take(&mut self.parts) {
            // A tile with procedural walls: lowered to buildings of their own, which go into a pack with the tile.
            if let (true, Some((files, _)), Some(schema)) = (generated, &self.walls, &schema) {
                let (pack, saved, notes) = wce_walls::export::save_exported_walls(
                    &game,
                    files.as_ref(),
                    schema,
                    &project_dir,
                    text,
                    out,
                    &kit_walls,
                    self.building_scale,
                )?;
                no_terrain(&saved.display().to_string(), &notes)?;
                for n in &notes {
                    log::info(format!("{}: {n}", saved.display()));
                }

                write_radar(&saved, radar)?;
                done.push(Exported { dir: saved, pack: Some(pack), notes: notes.len() });
                continue;
            }

            let (scene, _) = wce_tile::project_files::to_ted_for_compile(text, self.building_scale)?;
            let (saved, notes) = wce_tile_io::attila::workflow::save_exported_scene(&game, &project_dir, Some(scene), out)?;
            no_terrain(&saved.display().to_string(), &notes.notes)?;
            for n in &notes.notes {
                log::info(format!("{}: {n}", saved.display()));
            }

            write_radar(&saved, radar)?;
            done.push(Exported { dir: saved, pack: None, notes: notes.notes.len() });
        }

        Ok((done, game))
    }

    /// Compiles the tile into a mod pack (To mod pack), each part (a combined project's variations) into its folder of the pack, telling
    /// `step` what it starts (what, parts done, parts). Returns the parts' folders in the pack, the compile's notes counted, and the
    /// game's tile data, to keep.
    ///
    /// # Errors
    ///
    /// The game's data or the project doesn't read, the compile fails or makes no terrain, or the pack can't be written.
    pub(crate) fn run_into_pack(
        mut self,
        pack: &Path,
        step: &dyn Fn(String, usize, usize),
    ) -> Result<(Vec<String>, usize, Arc<wce_tile_io::attila::workflow::Game>), String> {
        let parts = std::mem::take(&mut self.parts);
        if self.game.is_none() {
            step("Reading the game's tile data".to_owned(), 0, parts.len());
        }

        let game = self.game()?;
        let schema = match &self.walls {
            Some((_, schema)) => Some(rpfm_lib::schema::Schema::load(schema, None).map_err(|err| format!("{}: {err}", schema.display()))?),
            None => None,
        };

        let (total, mut folders, mut count) = (parts.len(), vec![], 0);
        for (i, (dir, text, kit_walls, generated, radar)) in parts.into_iter().enumerate() {
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            step(format!("Compiling {name} (stages A, B and C)"), i, total);

            // A tile with procedural walls: lowered to buildings of their own, whose pieces and rows go into the pack with the tile.
            let (folder, notes) = if let (true, Some((files, _)), Some(schema)) = (generated, &self.walls, &schema) {
                let (folder, notes) = wce_walls::export::save_walls_to_pack(
                    &game,
                    files.as_ref(),
                    schema,
                    &dir,
                    text,
                    pack,
                    &kit_walls,
                    self.building_scale,
                )?;
                no_terrain(&folder, &notes)?;
                if let Some(bytes) = radar {
                    wce_vfs::mod_pack::write_files(
                        &game.profile,
                        pack,
                        &[],
                        &[(format!("{folder}/{}", crate::minimap_panel::RADAR_FILE), bytes)],
                    )?;
                }

                (folder, notes)
            } else {
                // Compiled first, written only with its terrain.
                let (scene, _) = wce_tile::project_files::to_ted_for_compile(text, self.building_scale)?;
                let (folder, mut files, notes) = wce_tile_io::attila::workflow::exported_pack_files(&game, &dir, Some(scene), &|_| None)?;
                no_terrain(&folder, &notes.notes)?;
                if let Some(bytes) = radar {
                    let name = format!("{folder}/{}", crate::minimap_panel::RADAR_FILE);
                    files.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
                    files.push((name, bytes));
                }

                wce_tile_io::attila::workflow::keep_pack_entries(&game, pack, &folder, &mut files)?;
                wce_tile_io::attila::workflow::write_to_pack(&game, pack, &folder, &files)?;
                (folder, notes.notes)
            };

            for n in &notes {
                log::info(format!("{folder}: {n}"));
            }

            count += notes.len();
            folders.push(folder);
        }

        Ok((folders, count, game))
    }
}

/// Refuses a compile whose stage B made nothing (the reason in its notes): the tile would reach the game without terrain.
///
/// # Errors
///
/// The notes say stage B was not compiled.
fn no_terrain(what: &str, notes: &[String]) -> Result<(), String> {
    match notes.iter().find(|n| n.starts_with("stage B not compiled (")) {
        Some(n) => Err(format!("{what}: {n}: the tile would have no terrain")),
        None => Ok(()),
    }
}

/// What a Tile tool is for: the Tile tool's tiles, or the Prefab tool's stage (`prefab_tool`), which leaves out what is the tile's only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    #[default]
    Tile,
    Prefab,
}

pub struct TileTool {
    /// The Tiles panel (the tile browser): its kit, filter, rows and marks, the packs' and the extracted tiles, the tile asked for.
    pub(crate) browse: Browse,

    /// Launch in game: the launched game, the prompt, the job preparing it and its progress window.
    pub(crate) launch: Launch,

    /// The Scene panel's tree: its rows, what is open, the filter, the renaming and the scroll.
    pub(crate) tree: SceneTree,

    /// The off-terrain report (the Problems are the document's check pass, `problems_panel.rs`).
    pub(crate) checks: Checks,

    /// The vegetation sets: the list, the one painted with, the new set being named.
    pub(crate) veg_sets: VegSets,

    pub status: String,
    pub(crate) profile: Profile,
    pub(crate) layers: crate::layers_panel::LayersUi,
    pub(crate) mode: TileMode,
    /// The terrain brush in use, its falloff curve and picture, and each brush's own settings (`wce_tool_ui`).
    pub(crate) brushes: Brushes,

    /// Where the last brush stroke on a tile ended: Ctrl + Shift + a click with a brush strokes a straight line from there (`stroke_line`).
    pub(crate) last_stroke_end: Option<(DocumentId, Float3)>,
    pub(crate) snap_grid: bool,
    pub(crate) grid_m: f32,

    /// TEd's grid_snap_tolerance: 0 snaps to the grid always; above, an axis snaps only when within this of a grid line (metres).
    pub(crate) snap_tolerance: f32,

    /// TEd's SF_SNAP_TO_VERTICES: onto the nearest instance or polygon point within the tolerance (1.5 m when it is 0).
    pub(crate) snap_vertices: bool,

    /// Snap to edges (wce's): onto the nearest polygon or line edge or building footprint side within reach.
    pub(crate) snap_edges: bool,

    /// The grid snaps heights too (a freeform item moved up or down with the gizmo).
    pub(crate) snap_heights: bool,

    /// Snap to road links (wce's): a procedural road's point, drawn or dragged, goes onto the middle of a tile edge a road leaves by
    /// (`Tile::road_link_points`) within [`ROAD_LINK_REACH`], so that it meets the neighbour's road. On by default.
    pub(crate) snap_road_links: bool,

    /// A river's point, drawn or dragged, goes onto a river link of the tile (`Tile::river_link_points`) within [`ROAD_LINK_REACH`], and
    /// the river is then snapped to it whole (`TileDocument::snap_river_to_links`: its water, width and direction, and the ground there
    /// as the export makes it). On by default.
    pub(crate) snap_river_links: bool,

    /// Where a kit bridge being placed was snapped onto a river (`snap_bridge_to_river`): placed there, freeform.
    pub(crate) bridge_over: Option<Float3>,

    /// The road link the cursor is snapped to now (drawing a procedural road or dragging its point), on the ground.
    pub(crate) road_link_hit: Option<Float3>,

    /// The hit is a tile link (not a river's middle line).
    pub(crate) road_link_is_link: bool,

    /// Headings snap to whole rotate steps (north-aligned) when this close (degrees); 0: off.
    pub(crate) angle_tolerance: f32,

    /// The cursor on the ground with the snapping applied (what placing uses).
    pub(crate) snapped_cursor: Float3,

    /// A grab's offset along the surface normal (PageUp / PageDown; freeform items only), metres.
    pub(crate) grab_normal_offset: f32,
    pub(crate) angle_step: f32,

    /// While placing with Alt held: what is placed stays where it was when Alt went down and turns with the mouse (`AltTurn`).
    pub(crate) alt_turn: Option<crate::create_panel::AltTurn>,

    /// A building being placed raised or sunk with Shift held, and whether Shift was held the last frame.
    pub(crate) raising: Option<crate::create_panel::Raising>,
    pub(crate) shift_held: bool,

    /// What the left button (or G) is doing in the viewport: a grab, a stroke, a handle's drag, a turn (`gesture::Gesture`); one at a
    /// time, ended in one place (`end_gesture_in`).
    pub(crate) gesture: Option<crate::gesture::Gesture>,

    /// Flip mode (the plane, in the viewport and the Inspector).
    pub(crate) flip: Option<crate::flip_tool::FlipMode>,

    /// The menu's Flip..., for the next update.
    pub(crate) flip_asked: bool,

    /// TEd's working layer: the tile (document) and the layer's name path (`scene_panel::layer_key`). New items go into it (placed buildings,
    /// drawn polygons, groups, ungrouped items); without one they go to the scene graph.
    pub(crate) working_layer: Option<(DocumentId, String)>,

    /// The prefab library (`prefab_panel.rs`), scanned on first use; its changes (a rescan, a new prefab, an edit started or ended) are
    /// counted so that the Scene tree is built again.
    pub(crate) prefabs: Option<Arc<wce_tile::prefabs::PrefabLibrary>>,
    pub(crate) prefab_version: u64,

    /// The library's prefab contents, read once each and shared with the open tiles' projects (`TileProject::prefab_base`: a save keeps
    /// what the references differ by as their overrides), and the index of their contents (`prefab_refs::ContentIndex`).
    pub(crate) prefab_base: crate::prefab_panel::SharedBase,

    /// The copy opened for its items (`prefab_panel::opened_copy`): the tile and its name path; the selection the frame before (a click on an
    /// item of a copy selected then opens it).
    pub(crate) prefab_open: Option<(DocumentId, String)>,
    pub(crate) prefab_sel_before: Vec<usize>,

    /// The Scene tree's override marks: each reference's overridden items (`TileDocument::overridden_items`), found when a row of it is
    /// drawn, for the (tile, history, library) they were found for.
    pub(crate) override_rows: (OverrideMarksKey, HashMap<usize, HashSet<usize>>),

    /// "Save as prefab": the group's name path, the name and the folder typed.
    pub(crate) prefab_save: Option<(String, String, String)>,
    pub(crate) delete_confirm: bool,
    pub(crate) delete_weight: usize,

    // The cursor on the terrain (from the last hover / press).
    pub(crate) terrain_hit: bool,

    /// While drawing a closed shape: the mouse is on its first point, where a click closes and finishes it (`closes_drawing`).
    pub(crate) close_hover: bool,

    /// The mouse is on a point of the selected polygon or line: a press there drags the point, not the selection by the gizmo's
    /// centre (a river's instance is at its first point, TEd's layout: its first point could not be dragged).
    pub(crate) over_point: bool,
    pub(crate) cursor: Float3,

    /// The blend channel the paint brush lays (4 * group + variation), and whether the stroke going on erases (Ctrl: paints channel 0).
    pub(crate) paint_channel: u8,
    pub(crate) paint_erase: bool,

    /// The stroke's direction at the dab being laid (world x, z), from the one before it: the pinch brush's line; `None` at a press.
    pub(crate) stroke_dir: Option<[f32; 2]>,

    /// While Shift is held with a sculpt brush: the brush Smooth stands in for (`shift_smooth`).
    pub(crate) shift_smoothing: wce_tool_ui::brushes::ShiftSmooth<TileMode>,

    /// The game's metres in a scene unit of the open tile (`units.rs`), as of this frame's update: for the rows that show lengths.
    pub(crate) scene_unit: f32,

    /// The ground type the ground types brush paints (`wce_tile::ground_types`), and the tile and look the ground types view replaced
    /// while it is active.
    pub(crate) ground_type: u8,
    pub(crate) view_before_ground: Option<(DocumentId, TerrainLook)>,

    /// The tile in view and its viewport settings as kept (`view_memory.rs`).
    pub(crate) view_memory: crate::view_memory::ViewMemory,

    /// A turn (degrees) added to the battle's frame, as a battle places the tile turned (`tile_turn`, to match in-game captures of a tile
    /// opened alone): the sun, the sky and the wind turn with it.
    pub(crate) extra_turn: f32,

    /// The Create panel's thumbnails.
    pub(crate) thumbs: crate::thumbnails::Thumbnails,

    /// The name typed for a camera view to save.
    pub(crate) view_name: String,

    /// The box select, the selections saved for the session and the name typed for one.
    pub(crate) box_select: wce_editor::box_select::BoxSelect,
    pub(crate) saved_selections: Vec<crate::selection_tools::SavedSelection>,
    pub(crate) selection_name: String,

    /// The Tile links editor: the picked target (true) or rule and its index, the kit's link set names, whether a number is being typed.
    pub(crate) link_pick: Option<(bool, usize)>,

    /// Picking a link moves the camera to its cell.
    pub(crate) link_follow: bool,
    pub(crate) link_sets: Option<(std::path::PathBuf, Vec<String>)>,
    pub(crate) link_typing: bool,
    pub(crate) prop_typing: bool,

    /// The opacity of the minimap's ground colour over the Tile panel's valid cells (0: not shown).
    pub(crate) cells_ground: f32,

    /// The ground texture pictures that could not be made (`ground_thumbs`).
    ground_thumbs_failed: HashSet<String>,

    /// The Save tile as and Resize tile dialogs.
    pub(crate) save_as: Option<crate::save_tile_as::SaveAsUi>,
    pub(crate) resize: Option<crate::resize_tile::ResizeUi>,

    /// Tile > Variations > Combine...'s dialog, while it is open.
    pub(crate) combine: Option<crate::combine_ui::CombineUi>,

    /// A combined project's variations to show, asked for (the Scene panel's Show): shown once the viewport has drawn "Updating..." over
    /// itself (the switch takes seconds on a big tile: the polygons and the vegetation are made again), and the frames the overlay stays.
    pub(crate) shown_pending: Option<(Vec<String>, u8)>,
    pub(crate) shown_overlay: u8,

    /// Tile > Variations > Separate's variation, asked about before it is done (`draw_separate_confirm`).
    pub(crate) separate_ask: Option<String>,
    pub(crate) separate_opening: bool,

    /// The Tile database window.
    pub(crate) tile_db: Option<crate::tile_database::DbUi>,

    /// The tiles that can follow (Tile links): for which tile and history version, the open tile as the database reads it, the candidates,
    /// the database.
    #[allow(clippy::type_complexity)]
    pub(crate) link_candidates: Option<(
        (DocumentId, u64),
        wce_tile::battle_map::tile_db::Tile,
        Vec<wce_tile::battle_map::link_candidates::Candidate>,
        std::sync::Arc<wce_tile::battle_map::tile_db::TileDatabase>,
    )>,

    /// What Copy / Cut took (any tile of the session can paste it).
    pub(crate) clipboard: Vec<wce_tile_editor::tile_document::CopiedItem>,

    /// The water depth view (`water_view.rs`): the tile and version its depth was worked out for, and the version last seen with when it
    /// started being (the settling after an edit).
    pub(crate) water_for: Option<(DocumentId, u64)>,
    pub(crate) water_seen: Option<(DocumentId, u64)>,
    pub(crate) water_since: f64,

    /// The same for the automatic no-go areas (worked out with the depth, from the same final heights, while they show).
    pub(crate) nogo_for: Option<(DocumentId, u64)>,

    /// Stage B working them out off the editor's thread: for which tile and version, and with the no-go areas.
    pub(crate) water_job: Option<crate::water_view::WaterJob>,

    /// Paint water ground types' depths: shallow water from the first, deep water from the second (metres).
    pub(crate) water_shallow_m: f32,
    pub(crate) water_deep_m: f32,

    /// The paint brush's Blendmap Filters: each on or off, with its range (kept while off), as TEd's dialog has them.
    pub(crate) filter_height_on: bool,
    pub(crate) filter_height: [f32; 2],
    pub(crate) filter_slope_on: bool,
    pub(crate) filter_slope: [f32; 2],

    /// Auto-Flange's threshold and Normal (Grouped)'s variation, kept while another paint mode is picked.
    pub(crate) flange_threshold: f32,
    pub(crate) grouped_variation: f32,

    pub(crate) poly_point: Option<usize>,

    /// The line `poly_point` is a point of (the Inspector shows the point only while that line is selected).
    pub(crate) poly_point_line: Option<usize>,

    /// The spline values panel edits every point, not only the selected one; the gesture of the value being dragged.
    spline_all: bool,
    value_gesture: u64,
    pub(crate) drawing: bool,

    pub(crate) draw_pts: Vec<Float3>,

    /// What the Create panel makes: clicks on the terrain place it now (`placing`) or draw it (`drawing`); the draft (its type, key and
    /// values; none for a prefab) and its label.
    pub(crate) placing: Option<Placing>,

    /// The reference unit.
    pub(crate) ref_units: crate::ref_units::RefUnits,

    /// The sight points' units: the projectiles given to the tile, the Inspector's combo.
    pub(crate) sight_units: crate::sight_ui::SightUnits,

    /// The Tile panel's Changes since saved is open: the document compares and marks them.
    pub(crate) changes_open: bool,

    /// `tile_changes show`: marked whether the section is open or not.
    pub(crate) changes_pinned: bool,

    /// `tile_changes show` opens the section too, once.
    pub(crate) changes_reveal: bool,

    /// The Changes list shows the elements that only followed the ground.
    pub(crate) changes_followers: bool,

    /// The Tile panel's Battle checks is open (the unit tables are read for it), and its combos' filters.
    pub(crate) battle_open: bool,

    /// `tile_battle` opens the section, once.
    pub(crate) battle_reveal: bool,
    pub(crate) battle_ui: crate::battle_ui::BattleUi,
    pub(crate) bspline_ui: crate::building_spline_ui::BuildingSplineUi,

    /// The selected river's profile and ramp (`river_ui.rs`).
    pub(crate) river_ui: crate::river_ui::RiverUi,

    /// A drag held open by a script (`tile_hold_drag`): the edits made meanwhile are taken as a drag's (the walls' draft previews).
    pub(crate) held_drag: bool,
    pub(crate) draft: Option<wce_tile_editor::tile_document::Draft>,
    pub(crate) making: Option<String>,
    pub(crate) create: crate::create_panel::CreateUi,

    /// The dock node of the Tiles panel (where the Create panel goes the first time).
    pub(crate) left_dock: Option<gui::ImGuiID>,

    /// The viewport's right-click menu opens on the next frame.
    pub(crate) context_menu: bool,

    /// The element the right click that opened the menu was on (its Pick this).
    pub(crate) context_pick: Option<usize>,

    /// The placement chips' modes (read from the settings on first use), the surface under the mouse for Entity: Above (and the pixel it
    /// was found at), and the chips' width last frame.
    pub(crate) modes: Option<(crate::settings::SurfaceMode, crate::settings::RotationMode)>,
    pub(crate) surface_hit: Option<crate::placement_modes::SurfacePoint>,
    pub(crate) surface_px: Option<(i32, i32)>,
    pub(crate) place_chips_width: f32,

    /// The ground views' chip's width (ground_views.rs), last frame.
    pub(crate) ground_chip_width: f32,

    /// The Areas chip: its width, and the polygons' look, read from the settings at first use.
    pub(crate) areas_chip_width: f32,

    pub(crate) areas: Option<wce_tile_editor::tile_document::PolygonLook>,

    /// The buildings' categories in the packs and their model folders where they are not the key, and what they were read from.
    pack_categories: Option<(Arc<wce_vfs::Vfs>, [PackCategories; 2])>,

    /// The building technology chip's width (tech_chip.rs), last frame.
    pub(crate) tech_chip_width: f32,

    /// Random placement's settings (read from the settings on first use).
    pub(crate) place_random: Option<crate::settings::PlaceRandom>,

    /// The vegetation brush's settings (read from the settings on first use) and its random numbers (its stroke: `gesture`).
    pub(crate) veg: Option<crate::settings::VegBrush>,
    pub(crate) random: crate::veg_brush::Random,

    /// The "New tile" dialog (and whether it opens on the next frame).
    pub(crate) new_tile: Option<crate::new_tile_dialog::NewTileDialog>,

    /// Tile > Import height map...'s dialog, and whether it opens at the next frame.
    pub(crate) height_import: Option<crate::height_import_dialog::HeightImportDialog>,
    pub(crate) height_import_open: bool,
    pub(crate) new_tile_open: bool,

    /// The question before an exported tile is extracted over a project (and whether it opens on the next frame).
    pub(crate) extract_prompt: Option<crate::extract_prompt::ExtractPrompt>,
    pub(crate) extract_prompt_open: bool,

    /// The question when a launch or an export meets a height map at another density than its entry's (`terrain_prompt.rs`).
    pub(crate) terrain_prompt: Option<crate::terrain_prompt::TerrainPrompt>,
    pub(crate) terrain_prompt_open: bool,

    /// File > Export > To mod pack's dialog (`pack_export.rs`), and whether to open it this frame.
    pub(crate) pack_dialog: Option<crate::pack_export::PackDialog>,
    pub(crate) pack_dialog_open: bool,

    /// A To mod pack running on its thread (`pack_export.rs`), and whether its window opens this frame.
    pub(crate) pack_running: Option<crate::pack_export::PackRunning>,
    pub(crate) pack_progress_open: bool,

    /// The tile maps of the mounted packs (`tile_maps.rs`), and their scan running for a mount.
    pub(crate) tile_maps: Option<Arc<crate::tile_maps::TileMaps>>,
    pub(crate) tile_maps_job: Option<(u64, std::sync::mpsc::Receiver<crate::tile_maps::TileMaps>)>,

    /// The river whose baking is being asked about (`river_ui::draw_bake_prompt`), and whether the question opens on the next frame.
    pub(crate) bake_prompt: Option<usize>,
    pub(crate) bake_prompt_open: bool,

    /// The question which of several kits "Save for Assembly Kit" writes to (`kit_prompt.rs`).
    pub(crate) kit_prompt: Option<crate::kit_prompt::KitPrompt>,
    pub(crate) kit_prompt_open: bool,

    /// An import of a shared project or prefab that replaces files or lacks something, asked about (`share_prompt.rs`).
    pub(crate) import_prompt: Option<crate::share_prompt::ImportPrompt>,
    pub(crate) import_prompt_open: bool,

    /// A shared prefab just imported: the Prefab tool opens it on its stage (`prefab_tool.rs`).
    pub(crate) imported_prefab: Option<String>,

    /// What a share or an import has to tell (its failure, or the prefabs it left out or lacks), in a dialog; whether it has to open.
    pub(crate) share_notice: Option<crate::share_prompt::ShareNotice>,
    pub(crate) share_notice_open: bool,

    /// The new vegetation set (not saved; Ctrl + click on trees in the Create panel) and the name it will be saved with.
    pub(crate) scratch_set: Option<wce_tile::vegetation_sets::VegetationSet>,
    pub(crate) scratch_name: String,

    /// The snapping's outlines (`Tile::snap_outlines`) and what they were made for: the tile (its history's version, its structure's) and
    /// the item left out. Made again only when one of those changes, not on every frame the mouse moves.
    snap_outlines: std::cell::RefCell<Option<((DocumentId, u64, u64, Option<usize>), Arc<Vec<(Vec<Float3>, bool)>>)>>,

    /// The texture rules' window.
    pub(crate) rules_ui: crate::texture_rules_panel::RulesUi,

    /// The selection when the texture rules or a biome were shown in the Inspector: another one shows it instead.
    pub(crate) detail_selection: Option<u64>,

    /// The key lists' pictures and picker (`key_picker.rs`).
    pub(crate) key_picker: crate::key_picker::KeyPicker,

    /// The biomes' window.
    /// The area brush (any closed polygon painted).
    pub(crate) area_brush: crate::area_brush::AreaBrushUi,
    pub(crate) biomes: crate::biomes_panel::BiomesUi,
    pub(crate) generate: crate::generate_panel::GenerateUi,
    /// Tile > Generate variations... and its run (`batch_generate.rs`).
    pub(crate) batch: crate::batch_generate::BatchUi,

    /// The biome presets (`create_panel::biome_presets`), read on first use.
    pub(crate) biome_presets: Option<Arc<Vec<wce_tile::biomes::Biome>>>,

    /// Whether the viewport shows the check pass's platform edges (`problems_panel.rs`).
    pub(crate) bridge_overlay: bool,

    /// The tile and map context frame the document's neighbour river ends were made for (`feed_neighbour_ends`).
    pub(crate) neighbour_ends_for: Option<(DocumentId, usize)>,

    /// The next open takes a kit's tile as it is in the kit, not its project (Import from Assembly Kit).
    pub(crate) open_kit_copy: bool,

    /// A road point's fence damage being dragged in the Polygon panel (road, point, value): written when let go.
    pub(crate) road_damage_draft: Option<(usize, usize, f32)>,

    /// A road point's own width being dragged (road, point, metres): written when let go, as the damage's.
    pub(crate) road_width_draft: Option<(usize, usize, f32)>,

    /// A kit's tile with a project too, the kit's copy chosen (`kit_copy_prompt.rs`): its folder opens as itself, not as the project.
    pub(crate) kit_choice: Option<PathBuf>,
    pub(crate) copy_prompt: Option<crate::kit_copy_prompt::CopyPrompt>,
    pub(crate) copy_prompt_open: bool,

    /// A document is being made from an autosave copy (`restore`): its groups are the tile's as saved, not a kit's to recognise.
    restoring: bool,

    /// The weather chips' width last frame (they go beside the compass when there is room).
    chips_width: f32,

    /// The right click ended a grab: its release opens no menu.
    right_used: bool,

    /// The dock node of the Tile panel.
    pub(crate) right_dock: Option<gui::ImGuiID>,

    /// The keys of each type, per tile.
    catalogues: HashMap<(DocumentId, String), Arc<Vec<String>>>,

    /// Counts the changes of the buildings' files (an import): the Create panel's entries are listed again.
    pub(crate) files_version: u64,

    /// The text of the prefab being placed (read once per placing).
    pub(crate) placing_prefab_text: Option<(String, Vec<u8>)>,

    /// The preview is shown at `cursor` without the mouse over the viewport (`place_preview`, for scripts).
    pub(crate) preview_forced: bool,
    camera_set_for: DocumentId,

    /// The tile the gestures (grab, strokes, handle drags) were last seen on: when another is shown, what is still open is closed on it.
    gesture_tile: DocumentId,

    /// mark_height values for the tests.
    pub(crate) marks: HashMap<String, f32>,

    /// Frames left to bring the Scene tree to the front (a tile opened).
    pub(crate) scene_focus_frames: u8,

    /// Frames the Create panel is brought to the front for (`create_view`).
    pub(crate) create_focus_frames: u8,

    /// A whole-tile flip waiting for its busy message to show (`flip_tool.rs`): the axis and the frames left.
    pub(crate) flip_tile_pending: Option<(wce_tile_editor::tile_document::TileFlipAxis, u8)>,

    /// The raw_data folders of the workspaces exported tiles were opened into this session (besides the settings' one): their tiles are the
    /// packs' in the recent tiles.
    workspaces: HashSet<String>,

    /// The Weather section (which environment file lights the tile).
    pub(crate) weather: crate::weather_panel::WeatherUi,

    /// The Minimap panel.
    pub(crate) minimap: crate::minimap_panel::MinimapUi,

    /// The reference image laid over the tile (reference_image.rs).
    pub(crate) reference: crate::reference_image::ReferenceUi,

    /// The Map context section (the tiles around the open one).
    pub(crate) context: crate::context_panel::ContextUi,

    /// The window saying a tile is opening (`open_progress.rs`).
    pub(crate) opening: crate::open_progress::OpenProgress,

    /// The game's tile data for opening and saving exported tiles (read once per game folder).
    pub(crate) exported_game: Option<Arc<wce_tile_io::attila::workflow::Game>>,

    /// A combined project's variations File > Export leaves out (unticked there); the others are exported.
    pub(crate) export_skip: Vec<String>,

    /// The game's tile data being read on a thread once a tile is open, so that an export or a launch finds it read.
    pub(crate) game_preload: Option<std::sync::mpsc::Receiver<Result<Arc<wce_tile_io::attila::workflow::Game>, String>>>,
    pub(crate) game_preload_tried: bool,

    /// The selected wall's summary in the Inspector (its lines, warnings marked) and what it was made for: the document, the wall, its
    /// history's and terrain's versions. Laying a wall and finding its doors walks the tile's buildings: once per edit, not per frame.
    pub(crate) wall_rows: Option<((DocumentId, usize, u64, u64), Vec<(String, bool)>)>,

    /// A river point's waterfall drop being dragged in the Inspector (set when the drag ends: one undo entry).
    pub(crate) falls_drag: Option<f32>,
}

/// The Tiles panel (the tile browser): its kit, filter, rows and marks, the packs' and the extracted tiles, the tile asked for.
pub(crate) struct Browse {
    /// The Tiles panel's extracted tiles (keys of the projects' rows), and the list and kit they were looked for in: looked for again
    /// only when those change (it reads each tile's folder), not at each key typed in the filter.
    extracted: std::collections::HashSet<String>,
    extracted_for: (usize, usize),

    /// The projects' combined tiles (their tile folder's tile.wce lists their variations; docs/plans/tile_variations.md), found with
    /// the extracted ones.
    combined: std::collections::HashSet<String>,
    // The tile browser (Tiles panel), and the entry a pending open comes from (consumed by `open`).
    filter: String,

    /// Frames left in which the Tiles panel takes the focus (the first time the tool is shown).
    focus_frames: u8,
    kit: usize,
    kind: i32,

    /// The entry's key (normalised location) selected in the list.
    selected: String,
    pending_entry: Option<PathBuf>,
    pending_variation: Option<usize>,

    /// kit_roots, looked up at most every two seconds (the panel draws every frame).
    roots: Vec<PathBuf>,
    roots_time: f64,

    /// The filtered, listed rows: indices of the index's entries (rebuilt when the kit, kind, filter or index changed).
    rows: Vec<usize>,
    rows_key: String,
    index: Option<Arc<TileIndex>>,

    /// The kit index's rows, shared as the packs' are (copied when the index changes).
    kit_rows: Arc<Vec<wce_formats::tile_index::TileIndexEntry>>,

    /// The favourite and the recent tiles (the settings' lists: read on first use, written through), and a count of their changes.
    marks: Option<(Vec<TileRef>, Vec<TileRef>)>,
    marks_version: u64,

    /// The listed favourites and recent tiles of the source, filtered as the list: rows of the source (and, for a recent one, the variation
    /// opened), and the keys of the source's favourites (the stars of every row).
    fav_rows: Vec<usize>,
    recent_rows: Vec<(usize, String)>,
    fav_keys: HashSet<String>,

    /// The Tiles panel's "game packs" source: the tile databases in effect as index rows (no entry file), or why they could not load.
    /// The packs' tiles for the Tiles panel and the mount they were read from (`Files::mount_id`): read again for another (a failure
    /// before the packs were mounted, a list of the mods before).
    packs: Option<(u64, Result<Arc<Vec<wce_formats::tile_index::TileIndexEntry>>, String>)>,
}

impl Default for Browse {
    fn default() -> Self {
        Self {
            extracted: Default::default(),
            extracted_for: (0, usize::MAX),
            combined: Default::default(),
            filter: String::new(),
            focus_frames: 3,
            kit: 0,
            kind: 0,
            selected: String::new(),
            pending_entry: None,
            pending_variation: None,
            roots: vec![],
            roots_time: -1e9,
            rows: vec![],
            rows_key: String::new(),
            index: None,
            kit_rows: Arc::default(),
            marks: None,
            marks_version: 0,
            fav_rows: vec![],
            recent_rows: vec![],
            fav_keys: HashSet::new(),
            packs: None,
        }
    }
}

/// Launch in game: the launched game, the prompt, the job preparing it and its progress window.
#[derive(Default)]
pub(crate) struct Launch {
    /// Launch in game (`launch_prompt.rs`): the game launched (waited for, then its launch pack removed), whether a pack left by an earlier
    /// run was looked for, and the question about stray movie-type packs (their names; opens on the next frame).
    pub(crate) launched: Option<crate::launch::Running>,
    pub(crate) swept: bool,
    pub(crate) prompt: Option<Vec<String>>,
    pub(crate) prompt_open: bool,

    /// The launch being prepared on a thread, and whether its window opens on the next frame.
    pub(crate) job: Option<crate::launch_prompt::LaunchJob>,
    pub(crate) worker: Option<std::thread::JoinHandle<()>>,
    pub(crate) progress_open: bool,

    /// A combined project's variation to launch (Tile > Launch in game's choice; none: the first shown).
    pub(crate) variation: Option<String>,

    /// The map of the next launch instead of the settings' (`tile_launch_game --map`).
    pub(crate) map: Option<crate::settings::LaunchMap>,

    /// The next launch's battle XML from a file instead of the generated one (`tile_launch_game --xml`; the in-game gates of
    /// docs/plans/launch_in_game_rework.md).
    pub(crate) test_xml: Option<crate::launch_prompt::TestXml>,

    /// The next launch's configuration (`tile_launch_game --config` / `--quick`); None: the variation's last one, else the preset.
    pub(crate) config: Option<crate::launch_prompt::ConfigSource>,

    /// Tile > Launch in game...: the battle setup dialog and the game's lists it shows (`launch_dialog.rs`).
    pub(crate) setup: wce_tool_ui::launch_dialog::LaunchUi,
}

/// The Scene panel's tree: its rows, what is open, the filter, the renaming and the scroll.
#[derive(Default)]
pub(crate) struct SceneTree {
    pub(crate) rows: Vec<TreeRow>,

    /// The drawn tree: its renaming, its scroll, the row the keys step from.
    pub(crate) ui: wce_editor::scene_tree::Tree,
    pub(crate) open: HashSet<String>,

    /// The root (the scene graph) is open unless closed by the user: a new tile shows its layers.
    pub(crate) root_closed: bool,
    pub(crate) doc: DocumentId,
    pub(crate) version: Option<u64>,
    pub(crate) open_version: u64,
    pub(crate) open_version_seen: Option<u64>,

    /// The Scene panel's filter (name or type, case-insensitive) and the one the rows were built for.
    pub(crate) filter: String,
    pub(crate) filter_seen: String,

    /// The hidden types the tree was built with (the type toggles).
    pub(crate) hidden_seen: Option<Vec<String>>,
    pub(crate) prefab_seen: u64,

    /// The selection came from a click on a Scene tree row this frame: an item of a copy picked there opens the copy.
    pub(crate) picked: bool,

    /// The first selected element the tree last followed (a new one picked elsewhere is opened up to and scrolled into view).
    pub(crate) synced: Option<usize>,

    /// Frames waited for the selection to be the layer to rename.
    pub(crate) rename_wait: i32,

    /// A layer just created by a button or a menu, whose name goes into edit mode once the selection is it.
    pub(crate) begin_rename_next: Option<usize>,
}

/// The off-terrain report of the Tile panel's Debug section.
pub(crate) struct Checks {
    // The off-terrain report of the Tile panel.
    off_tol: f32,
    off_list: Vec<OffTerrain>,
    off_doc_version: Option<u64>,
    off_doc: DocumentId,
}

impl Default for Checks {
    fn default() -> Self {
        Self { off_tol: 0.5, off_list: vec![], off_doc_version: None, off_doc: 0 }
    }
}

/// The vegetation sets: the list, the one painted with, the new set being named.
#[derive(Default)]
pub(crate) struct VegSets {
    /// The vegetation sets (read on first use, again after a change, counted by the version) and the one being placed or painted.
    pub(crate) list: Option<std::sync::Arc<Vec<wce_tile::vegetation_sets::VegetationSet>>>,
    pub(crate) version: u64,
    pub(crate) current: Option<SetInUse>,

    /// The "New vegetation set" dialog's name (and whether it opens on the next frame).
    pub(crate) new_name: Option<String>,
    pub(crate) new_open: bool,
}

impl Default for TileTool {
    fn default() -> Self {
        Self {
            browse: Browse::default(),
            launch: Launch::default(),
            tree: SceneTree::default(),
            checks: Checks::default(),
            veg_sets: VegSets::default(),
            status: String::new(),
            profile: Profile::Tile,
            layers: Default::default(),
            mode: TileMode::Select,
            brushes: Brushes::default(),
            last_stroke_end: None,
            snap_grid: false,
            grid_m: 6.0,
            snap_tolerance: 0.0,
            snap_vertices: false,
            snap_edges: false,
            snap_road_links: true,
            snap_river_links: true,
            bridge_over: None,
            road_link_hit: None,
            road_link_is_link: false,
            snap_heights: false,
            angle_tolerance: 0.0,
            snapped_cursor: Float3::default(),
            grab_normal_offset: 0.0,
            angle_step: 15.0,
            alt_turn: None,
            raising: None,
            shift_held: false,
            gesture: None,
            working_layer: None,
            prefabs: None,
            prefab_version: 0,
            prefab_base: Default::default(),
            prefab_open: None,
            prefab_sel_before: vec![],
            override_rows: Default::default(),
            prefab_save: None,
            delete_confirm: false,
            delete_weight: 0,
            terrain_hit: false,
            cursor: Float3::default(),
            paint_channel: 0,
            paint_erase: false,
            shift_smoothing: Default::default(),
            scene_unit: 1.0,
            stroke_dir: None,
            ground_type: 1,
            view_before_ground: None,
            view_memory: Default::default(),
            extra_turn: 0.0,
            thumbs: Default::default(),
            view_name: String::new(),
            box_select: Default::default(),
            saved_selections: vec![],
            selection_name: String::new(),
            link_pick: None,
            link_sets: None,
            link_typing: false,
            prop_typing: false,
            cells_ground: 0.75,
            ground_thumbs_failed: HashSet::new(),
            link_follow: true,
            save_as: None,
            resize: None,
            combine: None,
            shown_pending: None,
            shown_overlay: 0,
            separate_ask: None,
            separate_opening: false,
            tile_db: None,
            link_candidates: None,
            clipboard: vec![],
            water_for: None,
            water_seen: None,
            water_since: 0.0,
            nogo_for: None,
            water_job: None,
            water_shallow_m: 0.3,
            water_deep_m: 2.5,
            filter_height_on: false,
            filter_height: [-1000.0, 1000.0],
            filter_slope_on: false,
            filter_slope: [wce_tile::blend_field::NOGO_SLOPE_DEGREES, 90.0],
            flange_threshold: 0.0,
            grouped_variation: 1.5,
            poly_point: None,
            poly_point_line: None,
            spline_all: false,
            value_gesture: 0,
            ref_units: Default::default(),
            sight_units: Default::default(),
            changes_open: false,
            changes_pinned: false,
            changes_reveal: false,
            changes_followers: false,
            battle_open: false,
            battle_reveal: false,
            battle_ui: Default::default(),
            bspline_ui: Default::default(),
            river_ui: Default::default(),
            held_drag: false,
            drawing: false,
            flip: None,
            flip_asked: false,
            ground_chip_width: 0.0,
            areas_chip_width: 0.0,
            pack_categories: None,
            areas: None,
            tech_chip_width: 0.0,
            draw_pts: vec![],
            close_hover: false,
            over_point: false,
            placing: None,
            draft: None,
            making: None,
            create: Default::default(),
            left_dock: None,
            right_dock: None,
            context_menu: false,
            context_pick: None,
            modes: None,
            surface_hit: None,
            surface_px: None,
            place_chips_width: 0.0,
            place_random: None,
            veg: None,
            random: crate::veg_brush::Random::new(),
            new_tile: None,
            new_tile_open: false,
            height_import: None,
            height_import_open: false,
            extract_prompt: None,
            extract_prompt_open: false,
            terrain_prompt: None,
            terrain_prompt_open: false,
            pack_dialog: None,
            pack_dialog_open: false,
            pack_running: None,
            pack_progress_open: false,
            tile_maps: None,
            tile_maps_job: None,
            bake_prompt: None,
            bake_prompt_open: false,
            kit_prompt: None,
            kit_prompt_open: false,
            import_prompt: None,
            import_prompt_open: false,
            imported_prefab: None,
            share_notice: None,
            share_notice_open: false,
            scratch_set: None,
            scratch_name: String::new(),
            rules_ui: Default::default(),
            detail_selection: None,
            key_picker: Default::default(),
            biome_presets: None,
            area_brush: Default::default(),
            biomes: Default::default(),
            generate: Default::default(),
            batch: Default::default(),
            snap_outlines: Default::default(),
            neighbour_ends_for: None,
            bridge_overlay: true,
            open_kit_copy: false,
            road_damage_draft: None,
            road_width_draft: None,
            kit_choice: None,
            copy_prompt: None,
            copy_prompt_open: false,
            restoring: false,
            chips_width: 0.0,
            right_used: false,
            catalogues: HashMap::new(),
            files_version: 0,
            placing_prefab_text: None,
            preview_forced: false,
            camera_set_for: 0,
            gesture_tile: 0,
            marks: HashMap::new(),
            scene_focus_frames: 0,
            create_focus_frames: 0,
            flip_tile_pending: None,
            workspaces: HashSet::new(),
            weather: Default::default(),
            minimap: Default::default(),
            reference: Default::default(),
            context: Default::default(),
            opening: Default::default(),
            exported_game: None,
            export_skip: vec![],
            game_preload: None,
            game_preload_tried: false,
            wall_rows: None,
            falls_drag: None,
        }
    }
}

/// The tile the tool works on: the Tile tool's document (the Prefab tool's stage while that tool is active).
pub fn document_id(e: &Editor) -> Option<DocumentId> {
    // The Prefab tool's stage is a tile too: each tool sees its own (another tool, as the Weather tool, sees the tile).
    let owner = if e.active_tool_id() == crate::prefab_tool::PREFAB_TOOL_ID { crate::prefab_tool::PREFAB_TOOL_ID } else { TILE_TOOL_ID };
    e.docs.of_tool(owner).filter(|&id| e.docs.find_as::<TileDocument>(id).is_some())
}

/// Whether tiles can be made new for the game: another tile, size or variation, the generator's (`GameFeatures::new_tiles`).
///
/// # Errors
///
/// They can't; the text says why.
pub(crate) fn can_make_tiles(e: &Editor) -> Result<(), String> {
    let game = e.game();
    if game.features.new_tiles {
        return Ok(());
    }

    Err(format!("Not for {} yet: only a tile extracted from the game can be exported.", game.display_name))
}

/// Whether Launch in game can start the game's battles (`GameFeatures::launch`).
///
/// # Errors
///
/// It can't; the text says why.
pub(crate) fn can_start_battles(e: &Editor) -> Result<(), String> {
    let game = e.game();
    if game.features.launch {
        return Ok(());
    }

    Err(format!("Not for {} yet: save the tile to a mod pack and start the battle in the game.", game.display_name))
}

/// How far the camera stands from a prefab on its stage when it opens (world units).
const STAGE_ORBIT_M: f32 = 70.0;

/// The Tile tool's id: the owner of its documents.
pub const TILE_TOOL_ID: &str = "tile";

/// The File > Export > As exported tile entry's key for its last destination (`Editor::export_dir`).
pub const EXPORTED_TILE_KEY: &str = "exported_tile";

/// The viewport pixel a point of the open tile is drawn at (`Tile::shown_point`).
pub(crate) fn on_screen(e: &Editor, p: Float3) -> Option<(f32, f32)> {
    let d = document_id(e).and_then(|id| e.docs.find_as::<TileDocument>(id));
    e.viewport.project(d.map_or(p, |d| d.tile().shown_point(p)))
}

pub fn document(e: &mut Editor) -> Option<&mut TileDocument> {
    let id = document_id(e)?;
    e.docs.find_as_mut::<TileDocument>(id)
}

/// The selected elements of the tile (not the terrain).
pub fn selected(e: &Editor) -> Vec<usize> {
    let Some(id) = document_id(e) else { return vec![] };
    let count = e.docs.find_as::<TileDocument>(id).map_or(0, |d| d.tile().tscene().doc().elements().len());

    // A piece of a building stands for its building (the viewport shows the building's box); an element that is gone (removed, undone) is
    // not selected.
    e.selection
        .items()
        .iter()
        .filter(|r| r.doc == id && r.item != TERRAIN)
        .filter_map(|r| elem_of(r.item).or_else(|| piece_of(r.item).map(|(e, _)| e)))
        .filter(|&el| el < count)
        .collect()
}

/// Takes what is gone (removed, undone: its index is past the tile's elements) out of the editor's selection.
pub(crate) fn drop_gone_from_selection(e: &mut Editor) {
    let Some(id) = document_id(e) else { return };
    let count = e.docs.find_as::<TileDocument>(id).map_or(0, |d| d.tile().tscene().doc().elements().len());
    let gone = |r: &SourceRef| {
        r.doc == id && r.item != TERRAIN && elem_of(r.item).or_else(|| piece_of(r.item).map(|(e, _)| e)).is_some_and(|el| el >= count)
    };
    if e.selection.items().iter().any(gone) {
        let keep = e.selection.items().iter().filter(|r| !gone(r)).copied().collect::<Vec<_>>();
        e.selection.clear();
        for r in keep {
            e.selection.add(r);
        }
    }
}

/// The first selected instance element.
pub fn primary(e: &Editor) -> Option<usize> {
    let d = e.docs.find_as::<TileDocument>(document_id(e)?)?;
    selected(e).into_iter().find(|&el| d.tile().is_instance(el))
}

pub fn select_elem(e: &mut Editor, elem: Option<usize>, add: bool) {
    let Some(id) = document_id(e) else { return };
    let Some(elem) = elem else {
        if !add {
            e.selection.clear();
        }

        return;
    };

    let r = SourceRef { doc: id, item: wce_tile_editor::tile_document::item_of(elem) };
    if add {
        e.selection.add(r);
    } else {
        e.selection.set(r);
    }
}

fn tile_dir_of(path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_dir() { p } else { p.parent().map(Path::to_path_buf).unwrap_or_default() }
}

/// The entries (file, bytes) of a projects' raw_data whose location is `location` (`terrain/tiles/<kind>/...`, `/` separated).
fn project_entries(raw: &Path, location: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let kind = location.split('/').nth(2).unwrap_or("battle");
    let Ok(read) = std::fs::read_dir(raw.join("terrain/tiles").join(kind).join("_tile_database/TILES")) else { return vec![] };
    read.flatten()
        .map(|f| f.path())
        .filter_map(|f| {
            let bytes = std::fs::read(&f).ok()?;
            let entry = TileEntry::parse(bytes.clone()).ok()?;
            (wce_formats::tile_entry::normalize_location(&entry.location()) == location).then_some((f, bytes))
        })
        .collect()
}

/// Runs `f` on the tile tool (a command reaching its tool).
pub(crate) fn with_tile(e: &mut Editor, f: impl FnOnce(&mut TileTool, &mut Editor) -> CommandResult) -> CommandResult {
    // The Prefab tool's own Tile tool while it is the active one: its stage, its brushes, its selection.
    if e.active_tool_id() == crate::prefab_tool::PREFAB_TOOL_ID {
        return e
            .with_tool::<crate::prefab_tool::PrefabTool, _>(|p, e| f(&mut p.tile, e))
            .unwrap_or_else(|| CommandResult::fail("the prefab tool is not available"));
    }

    e.with_tool::<TileTool, _>(f).unwrap_or_else(|| CommandResult::fail("the tile tool is not available"))
}

impl TileTool {
    pub fn mode(&self) -> TileMode {
        self.mode
    }

    /// The Blendmap Filters into the brush.
    pub(crate) fn sync_paint_filter(&mut self) {
        let f = wce_tile::blend_field::PaintFilter {
            height: self.filter_height_on.then_some(self.filter_height),
            slope: self.filter_slope_on.then_some(self.filter_slope),
        };

        self.brushes.brush.filter = f.is_active().then_some(f);
    }

    /// The brush the left button strokes with: the mode's, a paint brush with its channel (channel 0 while erasing).
    pub(crate) fn brush_kind(&self) -> Option<BrushKind> {
        match self.mode.brush()? {
            BrushKind::Paint(_) => Some(BrushKind::Paint(if self.paint_erase { 0 } else { self.paint_channel })),
            BrushKind::Ground(_) => Some(BrushKind::Ground(if self.paint_erase { GROUND_ERASE } else { self.ground_type })),
            kind => Some(kind),
        }
    }

    /// The brush's settings as a stroke takes them: Smooth textures is the paint brush in `PaintMode::Smooth`, everywhere (the paint
    /// brush's filters are its own).
    pub(crate) fn stroke_brush(&self) -> BrushSettings {
        let mut b = self.brushes.brush.clone();
        b.stroke_dir = self.stroke_dir;
        b.pinch_spread = self.paint_erase && self.mode == TileMode::Pinch;
        if self.mode == TileMode::SmoothTextures {
            b.paint_mode = wce_tile::blend_field::PaintMode::Smooth;
            b.filter = None;
        }

        b
    }

    /// A brush mode stops what was being placed, drawn or painted (a tree set's brush took the press before the mode's brush), and takes
    /// the Inspector for its settings: the texture rules, the biomes and Flip close (Paint mode's Edit opens the rules over it afterwards).
    pub fn set_mode(&mut self, m: TileMode) {
        self.mode = m;
        self.brushes.switch(m.brush_name());
        if m != TileMode::Select {
            self.stop_making();
            self.close_detail_panels();
            self.flip = None;
        }
    }

    pub fn start_drawing(&mut self) {
        self.drawing = true;
        self.draw_pts.clear();
    }

    /// The raw_data folders the tile browser lists: `$WCE_TILE_KITS` (';' separated, for the tests), else the game's Assembly Kits
    /// (`Settings::assembly_kit_raw_dirs`) that have tiles, and the projects in the kit's layout (`tile.wce` tiles, extracted ones among them).
    pub fn kit_roots(&self, e: &mut Editor) -> Vec<PathBuf> {
        // The index of the kits' tile database entries keeps its rows in the cache folder between runs.
        TileIndex::set_cache_dir(&e.settings_ref().paths().cache_dir().join("tile_index"));
        if let Some(kits) = env_value("WCE_TILE_KITS") {
            return kits.split(';').filter(|k| !k.is_empty()).map(PathBuf::from).collect();
        }

        let mut roots = e.settings_ref().assembly_kit_raw_dirs();
        roots.retain(|raw| raw.join("terrain").join("tiles").is_dir());
        let projects = Self::workspace_dir(e).join("raw_data");
        if projects.join("terrain").join("tiles").is_dir() {
            roots.insert(0, projects);
        }

        roots
    }

    /// The working layer of the tile `id`, if one is set and still there. On a prefab's stage, the prefab's group when none is: the root is
    /// never the working layer there (what is outside the group is not the prefab's).
    pub(crate) fn working_layer_of(&self, d: &TileDocument) -> Option<usize> {
        let set = self
            .working_layer
            .as_ref()
            .filter(|(doc, _)| *doc == d.id())
            .and_then(|(_, key)| crate::scene_panel::layer_by_key(d.tile().tscene(), key));
        set.or_else(|| self.stage_group(d))
    }

    /// The prefab's group, on a prefab's stage.
    pub(crate) fn stage_group(&self, d: &TileDocument) -> Option<usize> {
        if self.profile == Profile::Prefab { d.stage_group() } else { None }
    }

    /// Whether a layer can be the working layer: a layer or the root in a tile; on a prefab's stage (`stage`: its group), the prefab's group
    /// or a layer in it.
    pub(crate) fn can_work_in(stage: Option<usize>, sc: &wce_tile::ted_scene::TedScene, layer: usize) -> bool {
        match stage {
            Some(g) => layer == g || (sc.type_of(layer) == "LayerInstance" && sc.is_descendant(layer, g)),
            None => matches!(sc.type_of(layer), "LayerInstance" | "SCENE_GRAPH"),
        }
    }

    /// The keys of a type in the open tile's files (read once per tile).
    pub(crate) fn catalogue(&mut self, e: &mut Editor, kind: &str) -> Arc<Vec<String>> {
        let Some(d) = document(e) else { return Arc::default() };
        self.catalogues.entry((d.id(), kind.to_owned())).or_insert_with(|| Arc::new(d.tile().key_catalogue(kind))).clone()
    }

    /// Where new items go in the tile: the working layer, else the scene graph (on a prefab's stage, the prefab's group).
    pub(crate) fn new_items_layer(&self, d: &TileDocument) -> Option<usize> {
        self.working_layer_of(d).or_else(|| d.tile().tscene().scene_graph())
    }

    /// A layer's path including itself (`root` for the scene graph).
    pub(crate) fn layer_label(d: &TileDocument, layer: usize) -> String {
        let sc = d.tile().tscene();
        if sc.type_of(layer) == "SCENE_GRAPH" {
            return "root".to_owned();
        }

        let above = sc.layer_path(layer);
        if above.is_empty() { sc.name(layer) } else { format!("{above}/{}", sc.name(layer)) }
    }

    /// Makes a layer the working layer (`None`: none, new items go to the scene graph).
    pub fn set_working_layer(&mut self, d: &TileDocument, layer: Option<usize>) -> Result<String, String> {
        let Some(layer) = layer.filter(|&l| Some(l) != self.stage_group(d)) else {
            self.working_layer = None;
            return Ok(if self.stage_group(d).is_some() {
                "working layer: the prefab"
            } else {
                "no working layer: new items go to the root"
            }
            .to_owned());
        };

        if !Self::can_work_in(self.stage_group(d), d.tile().tscene(), layer) {
            return Err(if self.stage_group(d).is_some() {
                "only the prefab or a layer in it can be the working layer"
            } else {
                "only a layer can be the working layer"
            }
            .to_owned());
        }

        let sc = d.tile().tscene();

        let key = crate::scene_panel::layer_key(sc, layer).ok_or("that layer is not in the scene graph")?;
        self.working_layer = Some((d.id(), key));
        Ok(format!("working layer: {}", Self::layer_label(d, layer)))
    }

    /// Groups the selection into an instance group in the working layer (Ctrl+G).
    pub fn group_selection(&mut self, e: &mut Editor) -> Result<String, String> {
        let sel = selected(e);
        let Some(d) = document(e) else { return Err("no tile open".to_owned()) };
        let into = self.new_items_layer(d).ok_or("this tile has no scene graph")?;
        d.group_instances(&sel, into, "").map(|_| "grouped".to_owned())
    }

    /// Takes the selected instance groups apart into the working layer (Ctrl+U).
    pub fn ungroup_selection(&mut self, e: &mut Editor) -> Result<String, String> {
        let sel = selected(e);
        let Some(d) = document(e) else { return Err("no tile open".to_owned()) };
        let into = self.new_items_layer(d).ok_or("this tile has no scene graph")?;
        d.ungroup(&sel, into).map(|freed| format!("ungrouped: {} items", freed.len()))
    }

    /// The Tiles panel's source as a [`TileRef`] source: the kit's raw_data folder, or the packs.
    pub(crate) fn browse_source(&self) -> String {
        match self.browse.roots.get(self.browse.kit) {
            Some(root) => source_of(root),
            None => PACKS_SOURCE.to_owned(),
        }
    }

    /// The favourite and the recent tiles, read from the settings on first use.
    pub(crate) fn marks(&mut self, e: &Editor) -> &(Vec<TileRef>, Vec<TileRef>) {
        if self.browse.marks.is_none() {
            let s = e.tool_settings::<TileSettings>(SETTINGS_ID);
            self.browse.marks = Some((s.favourites, s.recent));
        }

        self.browse.marks.as_ref().expect("read above")
    }

    fn save_marks(&mut self, e: &mut Editor) {
        let Some((favourites, recent)) = self.browse.marks.clone() else { return };
        self.browse.marks_version += 1;
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
            s.favourites = favourites;
            s.recent = recent;
        });
    }

    /// Stars a tile of a source in the Tiles panel, or takes its star away; true when it is a favourite now.
    pub fn toggle_favourite(&mut self, e: &mut Editor, source: &str, key: &str) -> bool {
        self.marks(e);
        let (favourites, _) = self.browse.marks.as_mut().expect("read above");
        let now = match favourites.iter().position(|r| r.source == source && r.key == key) {
            Some(i) => {
                favourites.remove(i);
                false
            }

            None => {
                favourites.push(TileRef { source: source.to_owned(), key: key.to_owned(), variation: String::new() });
                true
            }
        };

        self.save_marks(e);
        now
    }

    /// Puts a tile that opened first in the recent tiles: its kit's source (the packs for an exported tile in the workspace), its entry and
    /// the variation. A tile without an entry or a kit is not listed in the Tiles panel and is not kept.
    fn note_recent(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let p = d.project();
        let (Some(entry), Some(raw_root)) = (&p.entry, &p.raw_root) else { return };
        let mut key = wce_formats::tile_entry::normalize_location(&entry.location());
        // A combined project's folder is the tile's, not a variation's: its first variation shown (it opens the combined project).
        let mut variation = match p.view.as_ref().filter(|_| p.is_combined()) {
            Some(view) => view.variation.clone(),
            None => p.dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        // Known by its folder alone, as its row is (`browser_rows`).
        if !e.game().features.tile_variations {
            key = format!("{key}/{}", std::mem::take(&mut variation).to_lowercase());
        }

        // A tile of the projects (extracted ones too) is listed with the projects' source.
        let raw_root = source_of(raw_root);
        let exported = self.workspaces.contains(&raw_root) && raw_root != source_of(&Self::workspace_dir(e).join("raw_data"));
        let source = if exported { PACKS_SOURCE.to_owned() } else { raw_root };
        self.marks(e);
        let (_, recent) = self.browse.marks.as_mut().expect("read above");
        recent.retain(|r| r.source != source || r.key != key);
        recent.insert(0, TileRef { source, key, variation });
        recent.truncate(RECENT_KEEP);
        self.save_marks(e);
    }

    /// Shows or hides the sea at 0 m: the tile's plane and the map context's sea; kept in the settings for the next tiles.
    pub fn set_show_sea(&mut self, e: &mut Editor, id: DocumentId, on: bool) {
        if let Some(d) = e.docs.find_as_mut::<TileDocument>(id) {
            d.tile_mut().display_mut().show_sea = on;
            d.tile_mut().display_changed();
        }

        self.context.show_sea(e, on);
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.show_sea = on);
    }

    /// Opens a tile by its database entry (an _tile_database/TILES/*.xml path, or a name like "assembly_kit/osgiliath_test" / the entry's
    /// file name), by a variation folder, a tile folder or a tile.ted. `variation` picks one of the entry's variations (a leaf folder name or a
    /// number; empty = the first).
    ///
    /// # Errors
    ///
    /// What could not be found or opened.
    pub fn open_tile(&mut self, e: &mut Editor, target: &str, variation: &str) -> Result<String, String> {
        // The tables from their files (read again on each opening: the user's custom ones may have changed).
        load_tables(e);
        let p = Path::new(target);
        let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy().to_lowercase())).unwrap_or_default();
        let mut entry_xml = None;
        if p.is_file() && ext == ".xml" {
            entry_xml = Some(p.to_path_buf());
        } else if !p.exists() {
            // A name: the entry's file name, "<set>/<tile>" or its location.
            for root in self.kit_roots(e) {
                if let Some(entry) = TileIndex::shared(&root).find_name(target) {
                    entry_xml = Some(entry.xml.clone());
                    break;
                }
            }

            if entry_xml.is_none() {
                return Err(format!("no file, folder or tile entry '{target}'"));
            }
        } else if p.is_dir() && !wce_tile::tile_project::has_tile(p) {
            // A tile folder: its entry lists the variations.
            let found = kit_raw_root(p).and_then(|root| TileIndex::shared(&root).resolve(p).entry.map(|entry| entry.xml.clone()));
            match found {
                Some(xml) => entry_xml = Some(xml),
                None => return Err(format!("no tile.ted in {target} and no tile database entry for it")),
            }
        }

        let Some(entry_xml) = entry_xml else { return self.open_folder(e, target) };
        let entry = TileEntry::load(&entry_xml).map_err(|err| err.to_string())?;
        let file_name = entry_xml.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(root) = entry.raw_root() else {
            return Err(format!("{} is not inside <kit>/raw_data/terrain/tiles/<kind>/_tile_database/TILES", entry_xml.display()));
        };

        let vars = entry.variations();
        let names = vars.iter().map(|v| v.location.as_str()).collect::<Vec<_>>().join(", ");
        let mut v = 0;
        if !variation.is_empty() {
            let n = match variation.parse::<i64>() {
                Ok(n) => usize::try_from(n).ok(),
                Err(_) => entry.find_variation(variation),
            };

            // Not one of its variations, its tile combined (a recent entry of a combined project kept its folder's name, the tile's):
            // the combined project, from its first variation.
            let combined = (0..vars.len()).any(|i| wce_tile::variations::combined_for(&entry.variation_folder(&root, i)).is_some());
            match n.filter(|&n| n < vars.len()) {
                Some(n) => v = n,
                None if combined => v = 0,
                None => return Err(format!("the entry {file_name} has no variation '{variation}' (it has: {names})")),
            }
        }

        if vars.is_empty() {
            return Err(format!("{file_name} lists no variations"));
        }

        // A variation the project does not have yet (its entry lists every variation; a save brings one in): it opens from where it comes
        // from, the packs for an extracted tile (one of its variations in the project is marked), else the kit's copy.
        let mut entry_xml = entry_xml;
        let mut ted = entry.ted_path(&root, v);
        let projects = Self::workspace_dir(e).join("raw_data");

        // A variation of a combined project (docs/plans/tile_variations.md): the project's tile.wce, viewing it.
        let combined = if wce_tile::tile_project::has_tile(&entry.variation_folder(&root, v)) {
            None
        } else {
            wce_tile::variations::combined_for(&entry.variation_folder(&root, v))
        };
        if let Some(tile) = &combined {
            ted = tile.join(wce_tile::project_files::WCE_FILE);
            let open =
                e.docs.of_tool(TILE_TOOL_ID).filter(|&id| e.docs.find(id).is_some_and(|d| d.opened_from(&ted.display().to_string())));
            if open.is_some() {
                return Ok(format!(
                    "{} is a variation of the open combined project: the Scene panel's Show shows it or hides it",
                    vars[v].location
                ));
            }
        }

        if combined.is_none() && !wce_tile::tile_project::has_tile(&entry.variation_folder(&root, v)) && root == projects {
            let folder = wce_tile_editor::tile_document::kit::tile_folder(&entry.variation_folder(&root, v)).unwrap_or_default();
            if (0..vars.len()).any(|i| wce_tile::project_files::is_extracted_dir(&entry.variation_folder(&root, i))) {
                return self.open_exported(e, &folder, None, false);
            }

            let kind = folder.split('/').nth(2).unwrap_or("battle").to_owned();
            // The first kit that has the tile and its entry.
            let rel = entry_xml.strip_prefix(&root).ok().map(Path::to_path_buf);
            let found = self.kits_for(e, &kind).into_iter().find_map(|kit| {
                let kit_entry = kit.join(rel.as_ref()?);
                (kit_entry.is_file() && wce_tile::tile_project::has_tile(&kit.join(&folder))).then_some((kit, kit_entry))
            });
            match found {
                Some((kit, kit_entry)) => {
                    ted = entry.ted_path(&kit, v);
                    entry_xml = kit_entry;
                }

                None => return Err(format!("the project has no {folder} and no Assembly Kit has a copy of it")),
            }
        }

        // A project's variation folder holds tile.wce.
        let wce = ted.with_file_name(wce_tile::project_files::WCE_FILE);
        if !ted.exists() && wce.exists() {
            ted = wce;
        }

        // A kit's tile the projects have a copy of too (saved before): which one is asked (`kit_copy_prompt.rs`); a script gets the project's.
        if let Some(msg) = self.kit_or_project(e, &ted, target, variation)? {
            return Ok(msg);
        }

        // The open tile gives way to another (asked about first when it has unsaved changes: the open goes on after the prompt's Save or
        // Discard). Asked here: the entry the open reads is the tool's state only during this call.
        let ted_path = ted.display().to_string();
        let same = e.docs.of_tool(TILE_TOOL_ID).and_then(|id| e.docs.find(id)).is_some_and(|d| d.opened_from(&ted_path));
        if !same {
            let (again, again_variation) = (target.to_owned(), variation.to_owned());
            let retry = Box::new(move |e: &mut Editor| {
                e.with_tool::<Self, _>(|t, e| t.open_tile(e, &again, &again_variation))
                    .unwrap_or_else(|| Err("the Tile tool is busy".to_owned()))
            });
            if !e.clear_to_replace(TILE_TOOL_ID, retry)? {
                return Ok(format!("asking about the tile's unsaved changes before opening {target}"));
            }
        }

        self.browse.pending_entry = Some(entry_xml.clone());
        self.browse.pending_variation = Some(v);
        let opened = e.open_path_from(self, &ted.display().to_string(), false, true);
        self.browse.pending_entry = None;
        self.browse.pending_variation = None;
        let mut msg = opened?;
        if vars.len() > 1 {
            msg += &format!("  (entry {file_name}, variation {} of: {names})", vars[v].location);
        }

        Ok(msg)
    }

    /// The game's tile data for exported tiles (the mounted packs' databases, buildings and models, the kit's vegetation parameters),
    /// read on first use; again when the packs are mounted again.
    pub(crate) fn exported_game(&mut self, e: &mut Editor) -> Result<Arc<wce_tile_io::attila::workflow::Game>, String> {
        let vfs = e.vfs().cloned().ok_or("the game's packs are not mounted (setup <game folder>)")?;
        let kits = kit_raws(e);
        if let Some(g) = self.exported_game.as_ref().filter(|g| Arc::ptr_eq(&g.files, &vfs) && g.made_for(&kits)) {
            return Ok(g.clone());
        }

        // Being read on a thread already: waited for.
        if let Some(Ok(Ok(g))) = self.game_preload.take().map(|rx| rx.recv())
            && Arc::ptr_eq(&g.files, &vfs)
            && g.made_for(&kits)
        {
            self.exported_game = Some(g.clone());
            return Ok(g);
        }

        let game = Arc::new(wce_tile_io::attila::workflow::Game::from_vfs(vfs, &kits)?);
        for w in &game.warnings {
            log::warn(format!("exported tiles: {w}"));
        }

        self.exported_game = Some(game.clone());
        Ok(game)
    }

    /// [`Self::exported_game`] without waiting: the data when it is read (the one kept, else the background read's once it has finished);
    /// `None` while it is being read, the read started if none is running. For what draws every frame: the caller says it is being read and
    /// asks again (reading the game's tile data takes seconds, which froze the UI).
    pub(crate) fn exported_game_ready(&mut self, e: &mut Editor) -> Option<Result<Arc<wce_tile_io::attila::workflow::Game>, String>> {
        let Some(vfs) = e.vfs().cloned() else { return Some(Err("the game's packs are not mounted (setup <game folder>)".to_owned())) };
        let kits = kit_raws(e);
        if let Some(g) = self.exported_game.as_ref().filter(|g| Arc::ptr_eq(&g.files, &vfs) && g.made_for(&kits)) {
            return Some(Ok(g.clone()));
        }

        let rx = self.game_preload.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let (files, kits) = (vfs.clone(), kits.clone());
            std::thread::spawn(move || {
                let r = wce_tile_io::attila::workflow::Game::from_vfs(files, &kits).map(|g| {
                    for w in &g.warnings {
                        log::warn(format!("exported tiles: {w}"));
                    }

                    Arc::new(g)
                });
                let _ = tx.send(r);
            });
            rx
        });
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.game_preload = None;
                Some(Err("reading the game's tile data stopped".to_owned()))
            }

            Ok(r) => {
                self.game_preload = None;
                match r {
                    // Read for packs or kits mounted before: read again.
                    Ok(g) if !(Arc::ptr_eq(&g.files, &vfs) && g.made_for(&kits)) => None,
                    Ok(g) => {
                        self.exported_game = Some(g.clone());
                        Some(Ok(g))
                    }

                    Err(err) => Some(Err(err)),
                }
            }
        }
    }

    /// The tiles of the game's packs (the tile databases in effect, battle and campaign) as index rows, read on first use (in the
    /// background: `Err` saying so meanwhile, not kept).
    fn pack_entries(&mut self, e: &mut Editor) -> Result<Arc<Vec<wce_formats::tile_index::TileIndexEntry>>, String> {
        let mount = e.vfs().map_or(0, |v| wce_vfs::files::Files::mount_id(v.as_ref()));
        if let Some((m, r)) = &self.browse.packs
            && *m == mount
        {
            return r.clone();
        }

        let Some(game) = self.exported_game_ready(e) else { return Err("reading the game's tiles...".to_owned()) };
        let r = game.map(|game| {
            let mut rows = vec![];
            for kind in ["battle", "campaign"] {
                let Some(db) = game.data.database(kind) else { continue };
                for t in db.tiles() {
                    let location = t.location().clone();
                    rows.push(wce_formats::tile_index::TileIndexEntry {
                        kind: kind.to_owned(),
                        key: wce_formats::tile_entry::normalize_location(&location),
                        location,
                        tile_set: t.tile_set().clone(),
                        width: *t.width(),
                        height: *t.height(),
                        red: *t.red(),
                        green: *t.green(),
                        blue: *t.blue(),
                        variations: t.variations().iter().map(|v| v.location().clone()).collect(),
                        links: t.links().len() as u32,
                        targets: t.link_targets().len() as u32,
                        ..Default::default()
                    });
                }
            }

            browser_rows(e, rows)
        });
        self.browse.packs = Some((mount, r.clone()));
        r
    }

    /// The Tiles panel's source (`packs` or a kit's number, from 0) and filter, as the panel's combo and text field set them.
    ///
    /// # Errors
    ///
    /// No such kit.
    pub fn browse(&mut self, e: &mut Editor, source: &str, filter: &str) -> Result<String, String> {
        let roots = self.kit_roots(e);
        self.browse.kit = match source {
            "packs" => roots.len(),
            n => n
                .parse::<usize>()
                .ok()
                .filter(|&n| n < roots.len())
                .ok_or_else(|| format!("no kit {n}: {} kits, or 'packs'", roots.len()))?,
        };
        self.browse.filter = filter.to_owned();
        gui::set_window_focus("Tiles");
        // Asked for (a script, a command): read now, not in the background as the panel does.
        if source == "packs" {
            self.exported_game(e)?;
        }

        let rows = if source == "packs" { self.pack_entries(e)?.len() } else { TileIndex::shared(&roots[self.browse.kit]).entries().len() };
        Ok(format!("{rows} tiles in the source"))
    }

    /// The projects in the Assembly Kit's layout (`<projects>/assembly_kit`): where tiles are saved (`tile.wce`) and exported tiles are
    /// extracted to; `$WCE_TILE_WORKSPACE` for the tests.
    pub fn workspace_dir(e: &mut Editor) -> PathBuf {
        env_value("WCE_TILE_WORKSPACE").map(PathBuf::from).unwrap_or_else(|| e.settings_ref().kit_projects_dir())
    }

    /// The tile folder (`terrain/tiles/<kind>/.../<variation>`) of an exported tile: a folder on disk or the packs' folder.
    ///
    /// # Errors
    ///
    /// A folder on disk that is not under `terrain/tiles/`.
    pub fn exported_folder(target: &str) -> Result<String, String> {
        let p = Path::new(target);
        if p.is_dir() {
            wce_tile_io::attila::workflow::tile_folder(p).ok_or_else(|| format!("{target} is not under a terrain/tiles/ folder"))
        } else {
            Ok(target.replace('\\', "/").trim_matches('/').to_lowercase())
        }
    }

    /// The project an exported tile would be extracted into, when there is one already (extracted before, or the kit's tile of that name
    /// saved): what extracting it again would replace.
    pub fn extracted_project(e: &mut Editor, target: &str) -> Option<PathBuf> {
        let dir = Self::workspace_dir(e).join("raw_data").join(Self::exported_folder(target).ok()?);
        wce_tile::tile_project::has_tile(&dir).then_some(dir)
    }

    /// Opens an exported tile: a folder on disk (`.../terrain/tiles/<kind>/.../<variation>`) or the packs' (`terrain/tiles/...`). It is
    /// decompiled into a project in the workspace (`workspace`, else [`Self::workspace_dir`]) at its own folder, its `tile.wce` marked as an
    /// extracted tile, which then opens. A project there already (extracted before, or the kit's tile of that name saved) opens instead,
    /// unless `fresh`: then the tile is extracted over it (its variation folder replaced; the entry keeps the other variations' numbers).
    ///
    /// # Errors
    ///
    /// The tile can't be found, read, decompiled or opened, or the project to replace is open with unsaved changes.
    pub fn open_exported(&mut self, e: &mut Editor, target: &str, workspace: Option<&Path>, fresh: bool) -> Result<String, String> {
        use wce_tile::project_files::{TED_FILE, WCE_FILE, mark_extracted_text, to_wce};
        let workspace = workspace.map_or_else(|| Self::workspace_dir(e), Path::to_path_buf);
        self.workspaces.insert(source_of(&workspace.join("raw_data")));
        let folder = Self::exported_folder(target)?;
        let raw = workspace.join("raw_data");
        let dir = wce_foundation::publication::resource_path(&raw, &folder)?;
        let replaced = wce_tile::tile_project::has_tile(&dir);
        if replaced && !fresh {
            let msg = self.open_folder(e, &dir.display().to_string())?;
            return Ok(format!("{msg}  (the projects' copy; open_exported {folder} --fresh extracts the tile over it)"));
        }

        let p = Path::new(target);
        if p.is_dir() {
            crate::extract::distinct(p, &dir)?;
        }
        let game = self.exported_game(e)?;
        let files = if p.is_dir() { game.exported_from_dir(p)? } else { game.exported_from_packs(&folder)? };

        let previous = e
            .docs
            .order()
            .iter()
            .copied()
            .find(|&id| replaced && e.docs.find(id).is_some_and(|d| d.opened_from(&dir.display().to_string())));
        if previous.is_some_and(|id| e.docs.find(id).is_some_and(|d| d.modified())) {
            return Err(format!("{folder} is open with unsaved changes: save or undo them before extracting the tile over it"));
        }

        // The decompile writes the whole entry: a project's entry keeps the other variations' numbers.
        let tile_location = folder.rsplit_once('/').map_or(folder.as_str(), |(t, _)| t).to_owned();
        let variation = folder.rsplit('/').next().unwrap_or_default().to_owned();
        let before = project_entries(&raw, &tile_location);
        // Three Kingdoms' settlements: their objects in the chosen variant (`tk_variant_ui`).
        let variant = crate::tk_variant_ui::current(e);
        let prepare = |into: &Path| -> Result<usize, String> {
            // A fresh extraction has a private raw_data tree until it is ready to open. Seed its shared database files.
            let local = |p: &Path| p.strip_prefix(&workspace).map(|rel| into.join(rel)).map_err(|e| e.to_string());
            if replaced {
                let kind = folder.split('/').nth(2).ok_or("the tile folder has no kind")?.to_lowercase();
                let settings = raw.join("terrain/tiles").join(kind).join("_tile_database/_settings.xml");
                for file in before.iter().map(|(f, _)| f).chain(Some(&settings).filter(|p| p.is_file())) {
                    let copy = local(file)?;
                    std::fs::create_dir_all(copy.parent().ok_or("missing database folder")?).map_err(|e| e.to_string())?;
                    std::fs::copy(file, &copy).map_err(|e| format!("{}: {e}", file.display()))?;
                }
            }
            let (project, losses) = wce_tile_io::attila::workflow::open_exported_variant(&game, &files, &folder, into, Some(&variant))?;
            for n in &losses.notes {
                log::info(format!("{folder}: {n}"));
            }
            for (file, old) in before {
                let file = local(&file)?;
                if let (Ok(mut old), Ok(new)) = (TileEntry::parse(old), TileEntry::load(&file))
                    && let (Some(o), Some(n)) = (old.find_variation(&variation), new.find_variation(&variation))
                {
                    let v = &new.variations()[n];
                    old.set_height_range(o, v.min_height, v.scale);
                    wce_foundation::files::write_replacing(&file, old.save()).map_err(|err| format!("{}: {err}", file.display()))?;
                }
            }

            // Convert before replacing anything. A lazy input can still fail to read at this point.
            let ted = project.join(TED_FILE);
            if ted.is_file() {
                let text = std::fs::read(&ted).map_err(|err| format!("{}: {err}", ted.display()))?;
                wce_foundation::files::write_replacing(project.join(WCE_FILE), mark_extracted_text(to_wce(text)?))
                    .map_err(|err| err.to_string())?;
                std::fs::remove_file(&ted).map_err(|err| err.to_string())?;
            }
            TileIndex::forget_shared();
            Ok(losses.notes.len())
        };
        let mut open = |count: usize| {
            if let Some(id) = previous {
                e.close_document(id);
            }
            let msg = self.open_folder(e, &dir.display().to_string())?;
            Ok(format!("{msg}  (extracted into {}; {count} notes in the log)", dir.display()))
        };
        if replaced { crate::extract::replace(&workspace, &folder, prepare, open) } else { open(prepare(&workspace)?) }
    }

    /// Moves the projects of tiles extracted by older versions (`<tile>_extracted`) to their own names (`project_files::migrate_extracted`);
    /// the open tiles' are left alone. The log lists every tile.
    ///
    /// # Errors
    ///
    /// The projects can't be read.
    pub fn migrate_extracted(&mut self, e: &mut Editor) -> Result<String, String> {
        let raw = Self::workspace_dir(e).join("raw_data");
        let busy =
            e.docs.order().iter().filter_map(|&id| e.docs.find_as::<TileDocument>(id).map(|d| d.project().dir.clone())).collect::<Vec<_>>();
        let m = wce_tile::project_files::migrate_extracted(&raw, &busy)?;
        for line in &m.moved {
            log::info(format!("migrated: {line}"));
        }

        for line in &m.skipped {
            log::warn(format!("not migrated: {line}"));
        }

        self.browse.rows_key.clear();
        Ok(format!("{} old extracted project(s) moved, {} left as they are (see the log)", m.moved.len(), m.skipped.len()))
    }

    /// The Tiles panel looks again for the projects' extracted and combined tiles (a tile was combined or separated).
    pub(crate) fn browse_changed(&mut self) {
        self.browse.extracted_for = (0, usize::MAX);
        self.browse.rows_key.clear();
    }

    /// Asks before an exported tile is extracted over a project (`extract_prompt.rs`), else extracts it.
    pub fn extract_or_ask(&mut self, e: &mut Editor, target: &str) -> String {
        if let Some(dir) = Self::extracted_project(e, target) {
            // Open already: shown.
            let path = dir.display().to_string();
            if e.docs.order().iter().any(|&id| e.docs.find(id).is_some_and(|d| d.opened_from(&path))) {
                return self.open_folder(e, &path).unwrap_or_else(|m| format!("open failed: {m}"));
            }
        }

        self.extract_again(e, target)
    }

    /// [`Self::extract_or_ask`] that asks for an open project as well.
    pub(crate) fn extract_again(&mut self, e: &mut Editor, target: &str) -> String {
        if let Some(dir) = Self::extracted_project(e, target) {
            self.extract_prompt = Some(crate::extract_prompt::ExtractPrompt::new(target, &dir));
            self.extract_prompt_open = true;
            return format!("{} is a project already: open it, or extract the tile over it?", dir.display());
        }

        self.open_exported(e, target, None, false).unwrap_or_else(|m| format!("open failed: {m}"))
    }

    /// Saves the open tile as an exported tile under `out` (`<out>/terrain/tiles/...` and the tile database), after saving its project.
    ///
    /// # Errors
    ///
    /// No tile is open, the project can't be saved, or the compile fails.
    pub fn save_exported(&mut self, e: &mut Editor, out: &Path, only: Option<&[String]>) -> Result<String, String> {
        let all = self.export_to(e, out, only)?;
        let said = all
            .iter()
            .map(|x| match &x.pack {
                Some(pack) => format!(
                    "saved as an exported tile in {} and packed with its walls in {} ({} notes in the log)",
                    x.dir.display(),
                    pack.display(),
                    x.notes
                ),
                None => format!("saved as an exported tile in {} ({} notes in the log)", x.dir.display(), x.notes),
            })
            .collect::<Vec<_>>();
        Ok(said.join("; "))
    }

    /// [`Self::save_exported`]'s work: the exported folder, the pack of a tile with procedural walls, the count of notes (logged).
    ///
    /// # Errors
    ///
    /// As `save_exported`.
    pub(crate) fn export_to(&mut self, e: &mut Editor, out: &Path, only: Option<&[String]>) -> Result<Vec<Exported>, String> {
        let only = match only {
            Some(l) => Some(l.to_vec()),
            None => self.export_variations(e)?,
        };
        let inputs = self.export_inputs(e, only.as_deref())?;
        let (x, game) = inputs.run(out)?;
        self.exported_game = Some(game);
        Ok(x)
    }

    /// The projects an export compiles ([`ExportPart`]): the open project, or a combined project's variations (`only`, empty: all) each
    /// written as a project of its own (docs/plans/tile_variations.md); each with the radar drawn from it (`crate::minimap_panel::
    /// ExportRadar::put`).
    ///
    /// # Errors
    ///
    /// A variation is not written, or a scene does not read.
    pub(crate) fn export_parts(&mut self, e: &mut Editor, id: DocumentId, only: &[String]) -> Result<Vec<ExportPart>, String> {
        let radar = crate::minimap_panel::ExportRadar::of(e);
        let d = e.docs.find_as_mut::<TileDocument>(id).ok_or("no tile is open")?;
        parts_of(&radar, d, only)
    }

    /// [`TileTool::export_inputs`] of a tile that is not open: a document made of its project for this alone.
    ///
    /// # Errors
    ///
    /// As [`TileTool::export_inputs`].
    pub(crate) fn export_inputs_of(&mut self, e: &mut Editor, d: &mut TileDocument) -> Result<ExportInputs, String> {
        d.tile_mut().finish_road_jobs();
        if let Some(problem) = d.project().height_map_size_problem() {
            return Err(format!("the terrain can't be compiled (stage B): {problem}; the Tile panel's Set the density fixes the entry"));
        }

        let parts = parts_of(&crate::minimap_panel::ExportRadar::of(e), d, &[])?;
        self.inputs_with(e, parts)
    }

    /// The inputs of an export of these parts.
    fn inputs_with(&mut self, e: &mut Editor, parts: Vec<ExportPart>) -> Result<ExportInputs, String> {
        let files = e.vfs().cloned().ok_or("the game's packs are not mounted (setup <game folder>)")?;
        let kits = kit_raws(e);
        let game = self.exported_game.clone().filter(|g| Arc::ptr_eq(&g.files, &files) && g.made_for(&kits));
        let generated = parts.iter().any(|p| p.3);
        let walls = if generated { Some((e.files().ok_or("no game files are mounted")?, walls_schema_path(e)?)) } else { None };
        let pending = if game.is_none() { self.game_preload.take() } else { None };
        let building_scale = e.settings().non_vanilla_features();
        Ok(ExportInputs { files, kits, game, pending, parts, walls, building_scale })
    }

    /// What an export needs from the editor, taken on the main thread (the tile saved first if it is modified) so that the compile can run
    /// on another ([`ExportInputs::run`]).
    ///
    /// # Errors
    ///
    /// No tile or game folder, the project can't be saved, or a tile with procedural walls has no game files or schema.
    pub(crate) fn export_inputs(&mut self, e: &mut Editor, only: Option<&[String]>) -> Result<ExportInputs, String> {
        e.vfs().ok_or("the game's packs are not mounted (setup <game folder>)")?;
        let id = document_id(e).ok_or("no tile is open")?;
        // The roads being made finished first: what they change is in the maps the save writes and the compile reads.
        e.docs.find_as_mut::<TileDocument>(id).ok_or("no tile is open")?.tile_mut().finish_road_jobs();
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
        if let Some(problem) = d.project().height_map_size_problem() {
            return Err(format!("the terrain can't be compiled (stage B): {problem}; the Tile panel's Set the density fixes the entry"));
        }

        if d.modified() {
            e.docs.save_one(id)?;
        }

        // The scene as the editor holds it (the prefab references with their contents), as TEd's; each with its radar.
        let parts = self.export_parts(e, id, only.unwrap_or_default())?;
        self.inputs_with(e, parts)
    }

    /// Saves the open tile, then writes it as an exported tile (stages A, B and C) with the tile database's files into a mod pack
    /// (created if missing; the pack's files of the tile's folder replaced), and remembers the pack for the game.
    ///
    /// # Errors
    ///
    /// No tile is open, the project can't be saved, the compile fails, or the pack can't be written.
    pub fn save_to_pack(&mut self, e: &mut Editor, pack: &Path, only: Option<&[String]>) -> Result<String, String> {
        let export = crate::pack_export::PackExport { pack: pack.display().to_string(), map: Some(false), ..Default::default() };
        self.save_to_pack_export(e, &export, &[], only)
    }

    /// [`TileTool::save_to_pack`] with To mod pack's values (`pack_export.rs`): with `export.map` (resolved: `Some(true)`) the tile's
    /// custom battle map, its entry as XML and no `tile_database.bin`; `gone`: an earlier export's maps under another key, taken out.
    ///
    /// # Errors
    ///
    /// No tile is open, the project can't be saved, the compile fails, a map can't be built, or the pack can't be written.
    pub(crate) fn save_to_pack_export(
        &mut self,
        e: &mut Editor,
        export: &crate::pack_export::PackExport,
        gone: &[String],
        only: Option<&[String]>,
    ) -> Result<String, String> {
        let job = self.pack_job(e, export, gone, only)?;
        let (msg, game) = job.run(&|_, _, _| {})?;
        self.pack_done(e, &export.pack, game);
        Ok(msg)
    }

    /// To mod pack's work, made here (the tile saved, its parts taken, what its maps are built from) to run here or on a thread
    /// (`pack_export::PackJob`).
    ///
    /// # Errors
    ///
    /// No tile is open, the terrain can't be compiled, the project can't be saved, or the maps' inputs can't be made.
    pub(crate) fn pack_job(
        &mut self,
        e: &mut Editor,
        export: &crate::pack_export::PackExport,
        gone: &[String],
        only: Option<&[String]>,
    ) -> Result<crate::pack_export::PackJob, String> {
        let only = match only {
            Some(l) => Some(l.to_vec()),
            None => self.export_variations(e)?,
        };
        // A combined project's variations, each written as a project of its own, each into its folder of the pack.
        let inputs = self.export_inputs(e, only.as_deref())?;
        if export.map == Some(true) && crate::pack_export::map_type(&export.map_type).is_none() {
            return Err(crate::pack_export::TYPE_NOT_CHOSEN.to_owned());
        }

        let map_inputs = if export.map == Some(true) { Some(self.map_inputs(e)?) } else { None };
        let tile = document(e).map(|d| wce_editor_core::document::Document::title(d)).unwrap_or_default();
        let uses = crate::project_items::used_by(self.game_files(e), &inputs)?.into_iter().map(|p| (p, tile.clone())).collect();
        Ok(crate::pack_export::PackJob { inputs, export: export.clone(), gone: gone.to_vec(), map_inputs, uses, along: e.pack_along() })
    }

    /// Keeps the open tile's map type (`pack_exports`' `map_type`), shared by To mod pack and Launch in game: what one is given, the
    /// other uses. A tile with no To mod pack values yet gets the dialog's first values with it.
    pub(crate) fn remember_map_type(e: &mut Editor, t: &'static str) -> Option<()> {
        let (key, mut values, _) = Self::pack_export_values(e)?;
        values.map_type = t.to_owned();
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
            s.pack_exports.insert(key.clone(), values.clone());
        });
        Some(())
    }

    /// After a To mod pack: the game's tile data kept for the next export, the pack remembered for the game.
    pub(crate) fn pack_done(&mut self, e: &mut Editor, pack: &str, game: Arc<wce_tile_io::attila::workflow::Game>) {
        self.exported_game = Some(game);
        let key = e.game().key.to_owned();
        let path = pack.to_owned();
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
            s.mod_packs.insert(key, path);
        });
    }

    /// Where the map context's neighbours come from (`wce_tile::sources`): the projects and the kits (looked up again every two seconds),
    /// then the packs, decompiled on demand into a tree in the cache (`workflow::neighbour_root`, written once). For a game whose kit has
    /// tiles the packs are only the fallback, read the first time a tile is in no kit; for one without (Rome 2) they are the neighbours'
    /// tree.
    pub(crate) fn prepare_neighbours(&mut self, e: &mut Editor) {
        if self.context.tile_roots_time.is_none_or(|t| gui::time() - t > 2.0) {
            self.context.tile_roots = self.kit_roots(e);
            self.context.tile_roots_time = Some(gui::time());
        }

        if e.game().features.kit_tiles {
            // Another set of packs (mods enabled or not) is another tree.
            let kits = kit_raws(e);
            let stale = self.context.packs_tree.as_ref().is_some_and(|t| e.vfs().is_none_or(|v| !t.same_sources(v, &kits)));
            if (self.context.packs_fallback.is_none() || stale)
                && let Some(vfs) = e.vfs().cloned()
            {
                let tree = Arc::new(crate::context_panel::PacksTree::new(
                    vfs,
                    kits,
                    &e.settings_ref().paths().cache_dir().join("neighbours"),
                    e.game().key,
                ));
                let t = tree.clone();
                let provide: wce_tile_editor::tile_document::context::TileProvider =
                    Arc::new(move |location: &str, variation: &str| t.tile(location, variation));
                self.context.packs_fallback = Some(provide);
                self.context.packs_tree = Some(tree);
            }

            return;
        }

        // Made again for another mount (mods added or taken away) or other kits: the old one reads the old packs.
        let made_for = (e.vfs().map_or(0, |v| wce_vfs::files::Files::mount_id(v.as_ref())), kit_raws(e));
        if self.context.neighbours.is_some() && self.context.neighbours_for == made_for {
            return;
        }

        self.context.neighbours = None;
        self.context.neighbours_for = made_for;
        let game = match self.exported_game_ready(e) {
            Some(Ok(g)) => g,
            Some(Err(m)) => {
                self.context.status = m;
                return;
            }

            // Being read: the next frame asks again.
            None => {
                self.context.status = "reading the game's tiles...".to_owned();
                return;
            }
        };

        let root = e.settings_ref().paths().cache_dir().join("neighbours").join(game.profile.key);
        match wce_tile_io::attila::workflow::neighbour_root(&game, &root) {
            Ok(raw) => {
                let tree = raw.clone();
                let provide: wce_tile_editor::tile_document::context::TileProvider = Arc::new(move |location: &str, variation: &str| {
                    wce_tile_io::attila::workflow::neighbour_tile(&game, &tree, location, variation)
                });
                self.context.neighbours = Some((raw, provide));
            }

            Err(m) => self.context.status = format!("the neighbours' tiles: {m}"),
        }
    }

    /// The pack "Save to mod pack" offers: the last one of the game, else `<data>/wce_tiles.pack`.
    pub(crate) fn default_mod_pack(e: &Editor) -> PathBuf {
        let game = e.game();
        let last = e.tool_settings::<TileSettings>(SETTINGS_ID).mod_packs.get(game.key).cloned();
        last.map(PathBuf::from)
            .unwrap_or_else(|| e.settings_ref().game_dir().unwrap_or_default().join(game.data_dir).join("wce_tiles.pack"))
    }

    /// The kits a tile of `kind` (`battle`, `campaign`) can be saved for: those of the kits the Tiles panel lists (not the projects) that
    /// have that kind's tile database, in the settings' order.
    pub(crate) fn kits_for(&self, e: &mut Editor, kind: &str) -> Vec<PathBuf> {
        let projects = Self::workspace_dir(e).join("raw_data");
        self.kit_roots(e)
            .into_iter()
            .filter(|r| *r != projects && r.join("terrain/tiles").join(kind).join("_tile_database").is_dir())
            .collect()
    }

    /// The first of [`Self::kits_for`].
    pub(crate) fn kit_for(&self, e: &mut Editor, kind: &str) -> Option<PathBuf> {
        self.kits_for(e, kind).into_iter().next()
    }

    /// The kits (their folders, with `raw_data`) with a battle tile database, in the settings' order: the first is the one a new or
    /// renamed tile's colour is TEd's of; the names and colours taken are every one's. For a game whose kit has no tiles (Rome 2), the
    /// packs' database in the kit's format.
    pub(crate) fn battle_database_roots(&mut self, e: &mut Editor) -> Vec<PathBuf> {
        let raws = if e.game().features.kit_tiles { self.kits_for(e, "battle") } else { self.packs_database(e).into_iter().collect() };
        raws.into_iter().filter_map(|raw| raw.parent().map(Path::to_path_buf)).collect()
    }

    /// The kind (`battle`, `campaign`) of the open tile, from its folder under terrain/tiles.
    fn open_tile_kind(e: &mut Editor) -> Result<String, String> {
        let d = document(e).ok_or("no tile is open")?;
        let folder = wce_tile_editor::tile_document::kit::tile_folder(&d.project().dir).ok_or("the tile is not under terrain/tiles/")?;
        Ok(folder.split('/').nth(2).unwrap_or("battle").to_owned())
    }

    /// "Save for Assembly Kit" from the menus and buttons: into the only kit that fits, or after asking which of several (`kit_prompt.rs`).
    pub fn save_for_kit_ask(&mut self, e: &mut Editor) -> Result<String, String> {
        let kind = Self::open_tile_kind(e)?;
        let kits = self.kits_for(e, &kind);
        if kits.len() > 1 {
            return Ok(self.ask_kit(crate::kit_prompt::KitSave::Tile, kits));
        }

        self.save_for_kit(e, None, None)
    }

    /// "Save for Assembly Kit" of a prefab from the buttons: into the only kit there is, or after asking which of several.
    pub fn save_prefab_for_kit_ask(&mut self, e: &mut Editor, key: &str) -> Result<String, String> {
        let projects = Self::workspace_dir(e).join("raw_data");
        let kits = self.kit_roots(e).into_iter().filter(|r| *r != projects).collect::<Vec<_>>();
        if kits.len() > 1 {
            return Ok(self.ask_kit(crate::kit_prompt::KitSave::Prefab(key.to_owned()), kits));
        }

        self.save_prefab_for_kit(e, key, None)
    }

    /// "Save for Assembly Kit": the open tile (saved first when modified) as TEd reads it, into `kit_raw` (a raw_data folder) or the first kit
    /// of its kind.
    ///
    /// # Errors
    ///
    /// No tile, no kit, or the save fails.
    pub fn save_for_kit(&mut self, e: &mut Editor, kit_raw: Option<PathBuf>, only: Option<&[String]>) -> Result<String, String> {
        let id = document_id(e).ok_or("no tile is open")?;
        e.docs.find_as_mut::<TileDocument>(id).ok_or("no tile is open")?.tile_mut().finish_road_jobs();
        if e.docs.find(id).is_some_and(|d| d.modified()) {
            e.docs.save_one(id)?;
        }

        let kind = Self::open_tile_kind(e)?;
        let kit = match kit_raw {
            Some(k) => k,
            None => self.kit_for(e, &kind).ok_or("no Assembly Kit (set it in the game's settings)")?,
        };

        // The procedural walls are written as their pieces, which go into the game's data (and a tile without walls takes its old ones out).
        let data = e.settings_ref().game_dir().map(|g| g.join("data"));
        // A combined project: a wall any variation has (each is exported viewed in turn).
        let has_walls = e.docs.find_as::<TileDocument>(id).is_some_and(|d| {
            d.tile().has_generated_buildings()
                || (d.project().is_combined()
                    && d.tile().tscene().doc().elements().iter().any(|el| el.name == wce_tile::new_instances::WALL_SPLINE))
        });
        let pack_there = data.as_ref().is_some_and(|d| d.join(wce_walls::pack::PROC_PACK).is_file());
        let files = e.files();
        let schema = if has_walls || pack_there { Some(walls_schema(e)) } else { None };
        let sources = match (&files, schema, &data) {
            (Some(f), Some(Ok(schema)), Some(data)) => Some((f.clone(), schema, data.clone())),
            (_, Some(Err(err)), _) if has_walls => return Err(err),
            _ if has_walls => {
                return Err("the procedural walls need the game's files and its folder (set them in the game's settings)".to_owned());
            }
            _ => None,
        };

        let only = match only {
            Some(l) => Some(l.to_vec()),
            None => self.export_variations(e)?,
        };
        let d = e.docs.find_as_mut::<TileDocument>(id).ok_or("no tile is open")?;
        let walls =
            sources.as_ref().map(|(f, schema, data)| wce_tile_editor::tile_document::kit::WallSources { files: f.as_ref(), schema, data });
        if d.project().is_combined() {
            return d.save_variations_for_kit(&kit, walls, only.as_deref().unwrap_or_default());
        }

        d.save_for_kit(&kit, walls)
    }

    /// The variations of the open combined project its exports write (File > Export's ticks; none unticked: all), `None` for a project
    /// of one variation.
    ///
    /// # Errors
    ///
    /// Every variation is unticked.
    pub(crate) fn export_variations(&self, e: &Editor) -> Result<Option<Vec<String>>, String> {
        let Some(d) = document_id(e).and_then(|id| e.docs.find_as::<TileDocument>(id)) else { return Ok(None) };
        let all = d.tile().variations();
        if all.is_empty() {
            return Ok(None);
        }

        let list = all.iter().filter(|v| !self.export_skip.contains(v)).cloned().collect::<Vec<_>>();
        if list.is_empty() {
            return Err("no variation is ticked to export (File > Export)".to_owned());
        }

        Ok(Some(list))
    }

    /// "Import from Assembly Kit": opens the kit's copy of the open project (its next save replaces the project); an extracted tile is
    /// extracted again from the game.
    ///
    /// # Errors
    ///
    /// No project is open, it has unsaved changes, or the kit has no such tile.
    pub fn import_from_kit(&mut self, e: &mut Editor) -> Result<String, String> {
        let id = document_id(e).ok_or("no tile is open")?;
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
        if d.modified() {
            return Err("the project has unsaved changes: save or undo them first".to_owned());
        }

        let kit_folder =
            wce_tile_editor::tile_document::kit::tile_folder(&d.project().dir).ok_or("the tile is not under terrain/tiles/")?;
        if wce_tile::project_files::is_extracted_dir(&d.project().dir) {
            return self.open_exported(e, &kit_folder, None, true);
        }

        let kind = kit_folder.split('/').nth(2).unwrap_or("battle").to_owned();
        let kits = self.kits_for(e, &kind);
        if kits.is_empty() {
            return Err("no Assembly Kit (set it in the game's settings)".to_owned());
        }

        // The first kit that has the tile.
        let dir = kits
            .iter()
            .map(|k| k.join(&kit_folder))
            .find(|d| wce_tile::tile_project::has_tile(d))
            .ok_or_else(|| format!("no Assembly Kit has {kit_folder}"))?;

        // TEd has the walls' pieces, the project the walls: the pieces go and the walls come back (edits of the pieces in TEd are lost).
        let walls = e.docs.find_as::<TileDocument>(id).map(TileDocument::wall_texts).unwrap_or_default();
        e.close_document(id);
        self.open_kit_copy = true;
        let mut msg = self.open_folder(e, &dir.display().to_string())?;
        if let Some(d) = document(e) {
            match d.restore_walls(&walls) {
                Ok(0) => {}
                Ok(n) => {
                    log::info(format!(
                        "Import from Assembly Kit: the layers '{}' and '{}' replaced by the project's {n} procedural wall(s) and building spline(s); edits of their pieces in TEd are not kept",
                        wce_walls::export::KIT_LAYER,
                        wce_tile_editor::tile_document::building_splines::KIT_LAYER
                    ));
                    msg += &format!("; {n} procedural wall(s) and building spline(s) put back in place of their pieces");
                }
                Err(err) => log::warn(format!("Import from Assembly Kit: the procedural walls could not be put back: {err}")),
            }
        }

        Ok(format!("{msg}  (the Assembly Kit's copy: saving it replaces the project)"))
    }

    /// Opens a tile folder (its tile.wce, else its tile.ted) or either file.
    ///
    /// # Errors
    ///
    /// The tile can't be opened.
    pub fn open_folder(&mut self, e: &mut Editor, dir: &str) -> Result<String, String> {
        use wce_tile::project_files::{TED_FILE, WCE_FILE};

        let tile = Path::new(dir);
        let path =
            if tile.is_dir() { tile.join(if tile.join(WCE_FILE).exists() { WCE_FILE } else { TED_FILE }) } else { tile.to_path_buf() };
        let msg = e.open_path_from(self, &path.display().to_string(), false, true)?;

        // A kit's tile with a project opened as the project (`open`): say so.
        let opened = document(e).map(|d| d.project().dir.clone());
        Ok(match opened {
            Some(d) if !path.starts_with(&d) && !msg.starts_with("already open") => {
                format!("opened the project {} (tile.wce) of {}", d.display(), path.display())
            }
            _ => msg,
        })
    }

    /// Whether a click at the mouse closes the closed shape being drawn: it has 3 points or more and the mouse is within 12 pixels of the
    /// first on screen.
    pub(crate) fn closes_drawing(&self, e: &Editor, ev: &ViewportEvent) -> bool {
        const REACH_PX: f32 = 12.0;
        let Some(&first) = self.draw_pts.first().filter(|_| self.drawing && self.draw_pts.len() >= 3) else { return false };
        let Some(d) = document_id(e).and_then(|id| e.docs.find_as::<TileDocument>(id)) else { return false };
        if !self.drawing_look(e, d).1 {
            return false;
        }

        let reach = REACH_PX * gui::io().DisplayFramebufferScale.x.max(1.0);
        on_screen(e, first).is_some_and(|(x, y)| (x - ev.x as f32).hypot(y - ev.y as f32) <= reach)
    }

    fn handle_size(e: &Editor) -> f32 {
        let c = e.viewport.camera();
        (length(c.eye - c.target) * 0.012).max(0.8)
    }

    /// The image brush at the cursor as the strokes lay it, on the ground.
    fn image_brush_outline(&self, t: &wce_tile_editor::tile_document::Tile, image: &wce_tile::brush_image::BrushImage, o: &mut Overlay) {
        let at = self.brushes.centre(self.cursor);
        let on_ground = |dx: f64, dz: f64| {
            let (x, z) = (at.x + dx as f32, at.z + dz as f32);
            Float3::new(x, t.terrain_height(x, z) + 0.4, z)
        };
        let b = &self.brushes.brush;
        wce_tool_ui::image::image_outline(image, f64::from(b.radius_m), f64::from(b.image_angle).to_radians(), &on_ground, o);
    }

    fn tool_overlay(&self, e: &Editor, d: &TileDocument) -> Overlay {
        wce_foundation::wce_prof!("tile.tool_overlay");
        let mut o = Overlay { depth_test: false, pickable: false, ..Default::default() };
        let t = d.tile();
        self.flip_overlay(t, &selected(e), &mut o);
        self.platform_overlay(d, &mut o);
        self.angle_overlay(e, t, &mut o);
        let gold = overlay_colour(1.0, 0.85, 0.2, 1.0);
        let veg = self.placing == Some(Placing::Draft)
            && self.draft.as_ref().is_some_and(|d| d.kind == "VEGETATION_INSTANCE")
            && self.veg.is_some_and(|b| b.on);
        let biome = self.area_painting(e);
        let radius = if veg {
            self.veg.map_or(1.0, |b| b.radius)
        } else if biome {
            self.area_radius()
        } else {
            self.brushes.brush.radius_m
        };
        // An image brush (the height and paint brushes): its own shape, not the circle.
        let image =
            self.brushes.brush.image.as_ref().filter(|_| !veg && !biome && !matches!(self.mode, TileMode::Select | TileMode::Ground));
        if let Some(image) = image
            && self.terrain_hit
            && e.viewport.hovered
        {
            self.image_brush_outline(t, image, &mut o);
        } else if (self.mode != TileMode::Select || veg || biome) && self.terrain_hit && e.viewport.hovered {
            let n = 64;
            // A biome's: where its falloff starts too.
            let core = if self.painting_biome(e) { radius * (1.0 - self.area_brush.softness) } else { 0.0 };
            if core > 0.5 && core < radius * 0.98 {
                let thin = overlay_colour(1.0, 0.85, 0.2, 0.45);
                let at = |i: i32| {
                    let a = i as f32 * std::f32::consts::TAU / n as f32;
                    let (x, z) = (self.cursor.x + a.cos() * core, self.cursor.z + a.sin() * core);
                    Float3::new(x, t.terrain_height(x, z) + 0.4, z)
                };
                for i in 0..n {
                    o.line(at(i), at(i + 1), thin);
                }
            }

            let mut prev = Float3::default();
            for i in 0..=n {
                let a = i as f32 * std::f32::consts::TAU / n as f32;
                let at = if veg || biome { self.cursor } else { self.brushes.centre(self.cursor) };
                let mut p = Float3::new(at.x + a.cos() * radius, 0.0, at.z + a.sin() * radius);
                p.y = t.terrain_height(p.x, p.z) + 0.4;
                if i != 0 {
                    o.line(prev, p, gold);
                }

                prev = p;
            }
        }

        // Ctrl + Shift held with a brush: the straight stroke a click would paint, from where the last stroke ended to the brush.
        if let Some((_, from)) = self.last_stroke_end.filter(|&(doc, _)| Some(doc) == document_id(e))
            && gui::io().KeyShift
            && gui::io().KeyCtrl
            && self.mode.brush().is_some()
            && self.mode != TileMode::Stamp
            && self.terrain_hit
            && e.viewport.hovered
        {
            let to = self.brushes.centre(self.cursor);
            let n = ((to.x - from.x).hypot(to.z - from.z) / 2.0).ceil().clamp(1.0, 400.0) as usize;
            let at = |f: f32| {
                let (x, z) = (from.x + (to.x - from.x) * f, from.z + (to.z - from.z) * f);
                Float3::new(x, t.terrain_height(x, z) + 0.4, z)
            };
            for i in 0..n {
                o.line(at(i as f32 / n as f32), at((i + 1) as f32 / n as f32), gold);
            }
        }

        // The trees an erasing stroke takes away: red crosses.
        let red = overlay_colour(1.0, 0.25, 0.2, 1.0);
        for p in self.erased_points(d) {
            o.line(Float3::new(p.x - 1.0, p.y + 0.5, p.z - 1.0), Float3::new(p.x + 1.0, p.y + 0.5, p.z + 1.0), red);
            o.line(Float3::new(p.x - 1.0, p.y + 0.5, p.z + 1.0), Float3::new(p.x + 1.0, p.y + 0.5, p.z - 1.0), red);
        }

        // Where a road leaves the tile, while a procedural road is drawn or selected (snap to road links): a ring, filled when snapped to.
        // The selected river's way: arrows on its water every 40 m, pointing from its first point to its last.
        if let Some(river) = primary(e).filter(|&s| t.tscene().type_of(s) == RIVER)
            && let Some(p) = d.river_profile(river)
        {
            let blue = overlay_colour(0.4, 0.8, 1.0, 1.0);
            let size = (Self::handle_size(e) * 3.0).max(3.0);
            let mut next = 20.0;
            for w in p.samples.windows(2) {
                while next <= w[1].along && w[1].along > w[0].along {
                    let f = (next - w[0].along) / (w[1].along - w[0].along);
                    let (x, z) = (w[0].x + (w[1].x - w[0].x) * f, w[0].z + (w[1].z - w[0].z) * f);
                    let y = (w[0].water + (w[1].water - w[0].water) * f) as f32 + 0.3;
                    let (dx, dz) = (w[1].x - w[0].x, w[1].z - w[0].z);
                    let len = dx.hypot(dz).max(1e-6);
                    let (fx, fz) = ((dx / len) as f32, (dz / len) as f32);
                    let tip = Float3::new(x as f32 + fx * size, y, z as f32 + fz * size);
                    let back = |side: f32| {
                        Float3::new(x as f32 - fx * size * 0.6 - fz * size * side, y, z as f32 - fz * size * 0.6 + fx * size * side)
                    };
                    o.line(back(0.7), tip, blue);
                    o.line(back(-0.7), tip, blue);
                    next += 40.0;
                }
            }

            // Its fords: their curved ends on the water, and their handles (start, middle, end) as diamonds.
            let green = overlay_colour(0.35, 1.0, 0.45, 1.0);
            let lift = |p: Float3| Float3::new(p.x, p.y + 0.3, p.z);
            let hs = (Self::handle_size(e) * 1.6).max(1.0);
            for f in d.river_ford_shapes(river) {
                for end in &f.ends {
                    for w in end.windows(2) {
                        o.line(lift(w[0]), lift(w[1]), green);
                    }
                }

                // The sides: the ends' first and last points joined along the river's edges.
                for k in [0, 16] {
                    if let (Some(&a), Some(&b)) = (f.ends[0].get(k), f.ends[1].get(k)) {
                        o.line(lift(a), lift(b), green);
                    }
                }

                for h in f.handles {
                    let c = lift(h);
                    let (n, s, w_, e_) = (
                        Float3::new(c.x, c.y, c.z - hs),
                        Float3::new(c.x, c.y, c.z + hs),
                        Float3::new(c.x - hs, c.y, c.z),
                        Float3::new(c.x + hs, c.y, c.z),
                    );
                    o.line(n, e_, green);
                    o.line(e_, s, green);
                    o.line(s, w_, green);
                    o.line(w_, n, green);
                }
            }
        }

        // The rivers' AI hints an export writes (their banks' river edges, their fords' crossings), with the polygons: orange, on the water.
        if t.display().show_polygons {
            let orange = overlay_colour(1.0, 0.6, 0.15, 1.0);
            let green = overlay_colour(0.2, 0.85, 0.3, 1.0);
            for (kind, closed, pts) in t.river_hint_shapes() {
                let orange = if kind == "GO_REGION" { green } else { orange };
                let lift = |p: Float3| Float3::new(p.x, p.y + 0.4, p.z);
                for w in pts.windows(2) {
                    o.line(lift(w[0]), lift(w[1]), orange);
                }

                if closed && let (Some(&a), Some(&b)) = (pts.first(), pts.last()) {
                    o.line(lift(b), lift(a), orange);
                }
            }
        }

        // A river's links the same way while a river is drawn or selected (snap rivers to river links), where its end goes.
        let line_kind =
            if self.drawing { self.draft.as_ref().map(|dr| dr.kind.clone()) } else { primary(e).map(|s| t.tscene().type_of(s).to_owned()) };
        let rings = match line_kind.as_deref() {
            Some(wce_tile_editor::tile_document::ROAD_SPLINE) if self.snap_road_links => t.road_link_points(),
            Some(RIVER) if self.snap_river_links => t.river_link_points().into_iter().map(|l| l.snapped).collect(),
            _ => vec![],
        };
        if !rings.is_empty() {
            let ring = Self::handle_size(e) * 2.5;
            let cyan = overlay_colour(0.2, 0.9, 1.0, 1.0);
            for p in rings {
                let hit = self.road_link_hit.is_some_and(|q| (q.x - p.x).abs() < 0.01 && (q.z - p.z).abs() < 0.01);
                let mut prev = None;
                for i in 0..=32 {
                    let a = i as f32 * std::f32::consts::TAU / 32.0;
                    let (x, z) = (p.x + a.cos() * ring, p.z + a.sin() * ring);
                    let q = Float3::new(x, t.terrain_height(x, z) + 0.5, z);
                    if let Some(prev) = prev {
                        o.line(prev, q, cyan);
                    }

                    if hit {
                        o.line(Float3::new(p.x, p.y + 0.5, p.z), q, cyan);
                    }

                    prev = Some(q);
                }
            }
        }

        if self.drawing {
            let r = Self::handle_size(e);
            let hot = overlay_colour(1.0, 0.9, 0.1, 1.0);
            for p in &self.draw_pts {
                o.line(Float3::new(p.x - r, p.y + 0.4, p.z), Float3::new(p.x + r, p.y + 0.4, p.z), hot);
                o.line(Float3::new(p.x, p.y + 0.4, p.z - r), Float3::new(p.x, p.y + 0.4, p.z + r), hot);
                o.line(*p, Float3::new(p.x, p.y + r * 1.5, p.z), hot);
            }

            // The edges in the colour the shape will have, on the ground, a little thinner than its finished edges; the way back to the
            // first point (a closed shape) and on to the mouse fainter.
            let ([cr, cg, cb], closed) = self.drawing_look(e, d);
            // As the finished edges are drawn (`edge_strip`: painted, soft, nothing drawn twice), half as wide; a closed shape's points as discs.
            use wce_tile_editor::tile_document::{EdgeColours, edge_strip};
            let solid = EdgeColours { middle: overlay_colour(cr, cg, cb, 0.85), line: overlay_colour(cr, cg, cb, 1.0) };
            let faint = EdgeColours { middle: overlay_colour(cr, cg, cb, 0.4), line: overlay_colour(cr, cg, cb, 0.5) };
            edge_strip(&self.draw_pts, false, closed, DRAWING_HALF, solid, &mut o);

            // On the first point (a click there closes the shape): the line goes to it, and it is ringed.
            let first = self.draw_pts.first().copied().filter(|_| self.close_hover);
            let mouse = first.or((self.terrain_hit && e.viewport.hovered).then_some(self.snapped_cursor));
            if let Some(p) = first {
                let ring = r * 1.6;
                let mut prev = None;
                for i in 0..=24 {
                    let a = i as f32 * std::f32::consts::TAU / 24.0;
                    let q = Float3::new(
                        p.x + a.cos() * ring,
                        t.terrain_height(p.x + a.cos() * ring, p.z + a.sin() * ring) + 0.4,
                        p.z + a.sin() * ring,
                    );
                    if let Some(prev) = prev {
                        o.line(prev, q, hot);
                    }

                    prev = Some(q);
                }
            }

            if let (Some(last), Some(m)) = (self.draw_pts.last(), mouse) {
                edge_strip(&[*last, m], false, false, DRAWING_HALF, faint, &mut o);
            }

            if closed
                && self.draw_pts.len() >= 2
                && let (Some(first), Some(end)) = (self.draw_pts.first(), mouse.or(self.draw_pts.last().copied()))
            {
                edge_strip(&[end, *first], false, false, DRAWING_HALF, faint, &mut o);
            }
        }

        self.area_brush_overlay(&mut o);
        self.lake_cliff_overlay(e, t, &mut o);
        self.rules_overlay(d, &mut o);

        if t.display().show_border {
            let (ex, ez) = (t.extent_x() as f32, t.extent_z() as f32);
            let white = overlay_colour(0.9, 0.9, 0.9, 1.0);
            let seg = 32;
            let mut edge = |x0: f32, z0: f32, x1: f32, z1: f32| {
                let mut prev = Float3::default();
                for i in 0..=seg {
                    let s = i as f32 / seg as f32;
                    let mut p = Float3::new(x0 + (x1 - x0) * s, 0.0, z0 + (z1 - z0) * s);
                    p.y = t.terrain_height(p.x, p.z) + 0.3;
                    if i != 0 {
                        o.line(prev, p, white);
                    }

                    prev = p;
                }
            };

            edge(0.0, 0.0, ex, 0.0);
            edge(ex, 0.0, ex, ez);
            edge(ex, ez, 0.0, ez);
            edge(0.0, ez, 0.0, 0.0);
        }

        o
    }

    // ---- mouse

    fn on_hover(&mut self, e: &mut Editor, ev: &ViewportEvent) {
        wce_foundation::wce_prof!("tile.on_hover");
        self.hover_surface(e, ev);
        self.close_hover = self.closes_drawing(e, ev);
        self.terrain_hit = false;
        let Some((o, dir)) = e.viewport.ray(ev.x, ev.y) else { return };
        let sel = primary(e);
        let Some(d) = document(e) else { return };
        self.over_point = self.gesture.is_none()
            && sel.filter(|&s| d.tile().is_polygon(s)).is_some_and(|s| {
                nearest_handle(d.tile().polygon_display_points(s).into_iter().map(|p| d.tile().shown_point(p)), o, dir).is_some()
                    || (d.tile().tscene().type_of(s) == RIVER && Self::ford_handle_under(d, s, o, dir).is_some())
            });
        if let Some(hit) = d.tile().pick_terrain(o, dir) {
            self.terrain_hit = true;
            self.cursor = hit;
            let snapped = self.snap_point(d, hit, self.grab().map(|g| g.elem));
            self.snapped_cursor = Float3::new(snapped.x, d.tile().terrain_height(snapped.x, snapped.z), snapped.z);
        }

        // A procedural road's point onto the edge a road leaves the tile by, before any other snapping.
        self.road_link_hit = None;
        self.road_link_is_link = false;
        if self.terrain_hit
            && self.road_link_snapping(sel, d)
            && let Some((q, link)) = self.link_hit(d, sel, self.cursor)
        {
            self.road_link_hit = Some(q);
            self.road_link_is_link = link;
            self.snapped_cursor = q;
        }

        self.snap_bridge_to_river(d);

        let grab = self.grab().map(|g| (g.elem, g.y_offset, g.gesture, g.last, g.others.clone()));
        if let (true, Some((g, y_offset, gesture, last, others))) = (self.terrain_hit, grab) {
            let (gx, gz) = (self.snapped_cursor.x, self.snapped_cursor.z);

            // Entity: Above: on what is under the mouse; else at the height it had above the terrain. A freeform one moved along the
            // normal (PageUp / PageDown) is offset along the terrain's normal there.
            let gy = match (self.modes.unwrap_or_default().0, self.surface_hit) {
                (crate::settings::SurfaceMode::Entity, Some(h)) => h.point.y,
                _ => d.tile().terrain_height(gx, gz) + y_offset as f32,
            };

            let n = d.tile().terrain_normal(gx, gz);
            let k =
                if d.tile().placement(g) == wce_tile_editor::tile_document::Placement::Freeform { self.grab_normal_offset } else { 0.0 };
            let at = Float3::new(gx + n.x as f32 * k, gy + n.y as f32 * k, gz + n.z as f32 * k);

            // Snap to points: a fort piece joins the nearest end of another (it takes that one's rotation), within the tolerance (4 m at 0).
            let piece = if self.snap_vertices {
                d.tile().snap_piece(g, Float3::new(self.cursor.x, gy, self.cursor.z), self.piece_reach())
            } else {
                None
            };
            match piece {
                Some(w) => {
                    d.set_world_transform(g, &w, gesture);
                }

                None => {
                    d.set_world_metres(g, at, gesture);
                }
            }

            // The rest of the selection by the grabbed one's step.
            let now = d.tile().world_position(g);
            let (dx, dz) = (now.x - last.x, now.z - last.z);
            if !others.is_empty() && (dx != 0.0 || dz != 0.0) {
                let mut step = Float4x4::IDENTITY;
                (step.m[0][3], step.m[2][3]) = (dx, dz);
                d.transform_items(&others, &step, gesture ^ 0x6f74_6865_7273);
            }

            if let Some(Gesture::Grab(grab)) = &mut self.gesture {
                grab.last = now;
            }

            // An item that follows its surface is tilted to the one it is moved onto (one upright on its slope, to the terrain's).
            if d.tile().tscene().get(g, wce_tile::project_files::ROTATION_ATTR).is_some_and(|v| v == "surface" || v == "slope") {
                let n = match (self.modes.unwrap_or_default().0, self.surface_hit) {
                    (crate::settings::SurfaceMode::Entity, Some(h)) => {
                        wce_foundation::math::Double3::new(f64::from(h.normal.x), f64::from(h.normal.y), f64::from(h.normal.z))
                    }
                    _ => d.tile().terrain_normal(gx, gz),
                };

                d.follow_ground(g, n, gesture);
            }
        }
    }

    // ---- grab, polygons

    pub fn begin_grab(&mut self, e: &mut Editor) -> bool {
        let el = primary(e);
        let Some(d) = document(e) else { return false };
        let Some(el) = el.filter(|_| self.gesture.is_none()) else { return false };
        if !d.tile().draggable(el) {
            self.status = "not draggable: its draggable flag (Inspector) is off, so the mouse does not move it".to_owned();
            return false;
        }

        let p = d.tile().world_position(el);
        let y_offset = f64::from(p.y - d.tile().terrain_height(p.x, p.z));
        let (history, gesture, doc) = (d.history().position(), d.next_gesture(), d.id());
        self.grab_normal_offset = 0.0;
        let others = selected(e)
            .into_iter()
            .filter(|&o| o != el)
            .filter(|&o| document(e).is_some_and(|d| d.tile().draggable(o)))
            .map(|o| SourceRef { doc, item: wce_tile_editor::tile_document::item_of(o) })
            .collect();
        self.gesture = Some(Gesture::Grab(Grab { elem: el, history, gesture, y_offset, others, last: p, drag: false, copied: false }));
        self.status = "grab: move the mouse over the ground, click to confirm, Esc / right click to cancel; PageUp / PageDown: along the ground's normal (freeform)".to_owned();
        true
    }

    /// Duplicate, as Shift + a drag of the gizmo does it (the right-click menu, its key, Shift + a drag of the move gizmo's centre, the
    /// `duplicate` command): copies of the selection in place, selected and picked up as G picks them up, so that they follow the mouse until
    /// a click puts them down (`drag`: the drag's release does); Esc or a right click takes them away again. One undo entry. `grab` false:
    /// the copies stay where they are (a script's).
    ///
    /// # Errors
    ///
    /// No tile, or nothing that can be duplicated.
    pub(crate) fn duplicate_selection(&mut self, e: &mut Editor, grab: bool, drag: bool) -> Result<String, String> {
        if self.gesture.is_some() {
            return Err("finish what the mouse is doing first".to_owned());
        }

        let items = e.selection.items().to_vec();
        let before = document(e).ok_or("no tile open")?.history().position();
        let copies = self.copies_in_working_layer(e, &items)?;

        let n = copies.len();
        e.selection.clear();
        for c in copies {
            e.selection.add(c);
        }

        if grab && self.begin_grab(e) {
            if let Some(Gesture::Grab(g)) = &mut self.gesture {
                (g.history, g.copied, g.drag) = (before, true, drag);
            }

            return Ok(format!(
                "{} picked up: {}",
                if n == 1 { "the copy".to_owned() } else { format!("{n} copies (as one)") },
                if drag { "let go to put it down" } else { "click to put it down, Esc or right click to drop it" }
            ));
        }

        Ok(format!("duplicated {n} item(s) in place"))
    }

    /// Copies of the tile's items among `items`, in the working layer as Paste and new items go (the root without one; the prefab on its
    /// stage), each where its original is in the world: Duplicate's and a Shift + drag of the gizmo's (`TileDocument::duplicate_all`). Not a
    /// building's pieces, not a prefab stage's group.
    ///
    /// # Errors
    ///
    /// No tile, or nothing that can be duplicated.
    pub(crate) fn copies_in_working_layer(&mut self, e: &mut Editor, items: &[SourceRef]) -> Result<Vec<SourceRef>, String> {
        let d = document(e).ok_or("no tile open")?;
        let stage = self.stage_group(d);
        let elems = items
            .iter()
            .filter(|r| r.doc == d.id() && wce_tile_editor::tile_document::piece_of(r.item).is_none())
            .filter_map(|r| elem_of(r.item))
            .filter(|&el| Some(el) != stage)
            .collect::<Vec<_>>();
        let into = self.new_items_layer(d);
        let copies = d.duplicate_all(&elems, into)?;
        Ok(copies.into_iter().map(|c| d.ref_of(c)).collect())
    }

    /// Copies the selection into the tool's clipboard; `cut` deletes it after (one undo entry, as Delete).
    pub(crate) fn copy_selection(&mut self, e: &mut Editor, cut: bool) {
        let all = selected(e);
        let Some(d) = document(e) else { return };
        let items = d.copy_items(&all);
        if items.is_empty() {
            self.status = "nothing to copy".to_owned();
            return;
        }

        let n = items.len();
        self.clipboard = items;
        if cut {
            d.remove_items(&all);
            select_elem(e, None, false);
        }

        self.status = format!("{} {n} item(s)", if cut { "cut" } else { "copied" });
    }

    /// Pastes the clipboard into the working layer: at the mouse on the ground (`at_mouse`; the first item where the mouse is, the rest
    /// around it as they were), else where they were. The pasted items are selected.
    pub(crate) fn paste(&mut self, e: &mut Editor, at_mouse: bool) -> bool {
        let Some(first) = self.clipboard.first().map(|c| c.at) else {
            self.status = "nothing to paste".to_owned();
            return false;
        };

        let offset = if at_mouse && self.terrain_hit { self.snapped_cursor - first } else { Float3::default() };

        // What goes only inside a holder (a deployment zone's region, a siege AI shape) goes into the selected one (or the one the selected
        // item is in: the one it was copied from).
        let needs = self
            .clipboard
            .iter()
            .map(|c| wce_tile_editor::tile_document::text_kind(&c.text))
            .find(|k| !wce_tile::parents::holders(k).is_empty())
            .map(str::to_owned);
        let holder = match needs.as_deref() {
            Some(kind) => match Self::selected_holder(e, kind) {
                Some(h) => Some(h),
                None => {
                    self.status =
                        format!("select {} to paste the {} into", wce_tile::parents::holders_label(kind), wce_tile::parents::label(kind));
                    return false;
                }
            },

            None => None,
        };

        let Some(d) = document(e) else { return false };
        let Some(into) = holder.or_else(|| self.new_items_layer(d)) else { return false };
        let items = self.clipboard.clone();
        match d.paste(&items, into, offset) {
            Ok(new) => {
                select_elem(e, None, false);
                for g in &new {
                    select_elem(e, Some(*g), true);
                }

                self.status = format!("pasted {} item(s)", new.len());
                true
            }

            Err(err) => {
                self.status = err;
                false
            }
        }
    }

    /// How near a fort piece's end must come to another's to join it: the snap tolerance, 4 m when it is 0.
    pub(crate) fn piece_reach(&self) -> f32 {
        if self.snap_tolerance > 0.0 { self.snap_tolerance } else { 4.0 }
    }

    /// A ground point with the snapping applied (x, z): onto the nearest instance or polygon point or building corner (snap to points; not
    /// `skip`'s own), else onto the nearest edge (snap to edges: polygon and line edges, building footprint sides), else to the grid (each
    /// axis, within the tolerance when there is one).
    pub(crate) fn snap_point(&self, d: &TileDocument, p: Float3, skip: Option<usize>) -> Float3 {
        self.snap_axes(d, p, skip, true, true)
    }

    /// The kind of line whose point is being placed (drawing one) or dragged (its point, not a handle): a procedural road or a river,
    /// with its link snapping on.
    fn link_kind(&self, sel: Option<usize>, d: &TileDocument) -> Option<&'static str> {
        use wce_tile_editor::tile_document::ROAD_SPLINE;
        let on = |k: &str| match k {
            ROAD_SPLINE => self.snap_road_links,
            RIVER => self.snap_river_links,
            _ => false,
        };
        let kind = if self.drawing {
            self.draft.as_ref().map(|dr| dr.kind.as_str())
        } else if matches!(self.gesture, Some(Gesture::Point { handle: None, .. })) {
            sel.map(|s| d.tile().tscene().type_of(s))
        } else {
            None
        }?;
        [ROAD_SPLINE, RIVER].into_iter().find(|&k| k == kind && on(k))
    }

    /// Whether a procedural road's or a river's point is being placed or dragged with its link snapping on.
    pub(crate) fn road_link_snapping(&self, sel: Option<usize>, d: &TileDocument) -> bool {
        self.link_kind(sel, d).is_some()
    }

    /// The links a point of the line being drawn or dragged goes onto, with how far a point is from each: a road's link on the edge,
    /// measured from it; a river's past the edge, measured across the edge from anywhere along its cell's side (an end dropped at the
    /// edge of a river's target cell goes onto its link, as *Snap river ends* takes it).
    fn link_targets(&self, sel: Option<usize>, d: &TileDocument, p: Float3) -> Vec<(f32, Float3)> {
        match self.link_kind(sel, d) {
            Some(RIVER) => d
                .tile()
                .river_link_points()
                .into_iter()
                .map(|l| {
                    let (dx, dz) = (p.x - l.on_edge.x, p.z - l.on_edge.z);
                    let along = (dx * -l.inward[1] + dz * l.inward[0]).abs();
                    let across = (dx * l.inward[0] + dz * l.inward[1]).abs();
                    let snapped = (p.x - l.snapped.x).hypot(p.z - l.snapped.z);
                    let dist = if along <= RIVER_LINK_ALONG { (across * 0.5).min(snapped) } else { snapped };
                    (dist, l.snapped)
                })
                .collect(),
            Some(_) => d.tile().road_link_points().into_iter().map(|q| ((q.x - p.x).hypot(q.z - p.z), q)).collect(),
            None => vec![],
        }
    }

    /// The link (a road's or a river's, [`Self::link_targets`]) nearest a point, within [`ROAD_LINK_REACH`] or the snap tolerance when
    /// more.
    /// Also whether it is a tile link (else a river's middle line, a tributary's end).
    pub(crate) fn link_hit(&self, d: &TileDocument, sel: Option<usize>, p: Float3) -> Option<(Float3, bool)> {
        let reach = self.snap_tolerance.max(ROAD_LINK_REACH);
        let near = self.link_targets(sel, d, p).into_iter();
        let link = near.filter(|(dist, _)| *dist <= reach).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, q)| (q, true));

        // A river's point onto another river's middle line (a tributary), when no link is near.
        let river = self.link_kind(sel, d) == Some(RIVER);
        let skip = if self.drawing { None } else { sel };
        link.or_else(|| river.then(|| d.river_join_point(p, skip)).flatten().map(|q| (q, false)))
    }

    /// The selected river, if a river is selected.
    pub(crate) fn selected_river(&self, e: &Editor) -> Option<usize> {
        let d = e.docs.find_as::<TileDocument>(document_id(e)?)?;
        primary(e).filter(|&s| d.tile().tscene().type_of(s) == RIVER)
    }

    /// The ford handle of a river under a ray: the ford's index and its part.
    fn ford_handle_under(
        d: &TileDocument,
        river: usize,
        o: Float3,
        dir: Float3,
    ) -> Option<(usize, wce_tile_editor::tile_document::river_fords::FordPart)> {
        use wce_tile_editor::tile_document::river_fords::FordPart;
        let parts = [FordPart::Start, FordPart::Middle, FordPart::End];
        let mut best: Option<(f32, usize, FordPart)> = None;
        for (i, f) in d.river_ford_shapes(river).iter().enumerate() {
            for (h, part) in f.handles.iter().zip(parts) {
                if let Some(t) = handle_under_ray(d.tile().shown_point(Float3::new(h.x, h.y + 0.3, h.z)), o, dir)
                    && best.is_none_or(|b| t < b.0)
                {
                    best = Some((t, i, part));
                }
            }
        }

        best.map(|b| (b.1, b.2))
    }

    /// A press on the selected river's fords: drawing one (Draw ford on: a new ford where the press is, dragged along the river from
    /// there), else on one's handle (its drag). Whether it began one.
    fn begin_ford_gesture(&mut self, e: &mut Editor, id: DocumentId, ray: Option<(Float3, Float3)>) -> bool {
        use wce_editor_core::document::Document;
        use wce_tile_editor::tile_document::river_fords::{FordPart, MIN_FORD_LENGTH};
        let Some(river) = self.selected_river(e) else { return false };
        let Some((o, dir)) = ray else { return false };
        let (x, z) = (self.cursor.x, self.cursor.z);
        let terrain_hit = self.terrain_hit;
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if self.river_ui.drawing_ford {
            let Some((along, across)) = d.river_along_at(river, x, z).filter(|_| terrain_hit) else { return false };
            let half = d.river_half_width_at(river, along).unwrap_or(0.0);
            if across.abs() > half + 2.0 {
                self.status = "press on the river's water to draw a ford there".to_owned();
                return true;
            }

            let history = d.history().position();
            d.add_river_ford(river, along, MIN_FORD_LENGTH);
            let index = d.river_ford_count(river).saturating_sub(1);
            let gesture = d.next_gesture();
            self.gesture = Some(Gesture::Ford { river, index, part: FordPart::End, anchor: Some(along), gesture, history });
            self.status = "drag along the river to the ford's other end".to_owned();
            return true;
        }

        let Some((index, part)) = Self::ford_handle_under(d, river, o, dir) else { return false };
        let history = d.history().position();
        let gesture = d.next_gesture();
        self.gesture = Some(Gesture::Ford { river, index, part, anchor: None, gesture, history });
        true
    }

    /// While a procedural road or a river is drawn: a point after the first put on a tile link ends it there, as Enter would.
    pub(crate) fn ends_at_link(&self, on_link: bool) -> bool {
        use wce_tile_editor::tile_document::ROAD_SPLINE;
        on_link && self.drawing && self.draw_pts.len() >= 2 && self.draft.as_ref().is_some_and(|d| d.kind == ROAD_SPLINE || d.kind == RIVER)
    }

    /// A river link problem's fix (`RiverFix`): a link added, a river started from a link, an end moved to the neighbour's.
    pub(crate) fn apply_river_fix(&mut self, e: &mut Editor, id: DocumentId, fix: wce_tile_editor::tile_document::river_links::RiverFix) {
        use wce_tile_editor::tile_document::river_links::RiverFix;
        match fix {
            RiverFix::AddLink { cell, past, set } => {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                self.status = match d.add_river_link(cell, past, set) {
                    Ok(_) => format!("{set} link added at cell ({}, {})", cell.0, cell.1),
                    Err(why) => why,
                };
            }

            RiverFix::DrawFrom { at } => {
                let mut draft =
                    self.create.drafts.get(RIVER).cloned().unwrap_or_else(|| wce_tile_editor::tile_document::Draft::new(RIVER, ""));
                draft.kind = RIVER.to_owned();
                self.draft = Some(draft);
                self.making = Some("River".to_owned());
                self.start_drawing();
                self.draw_pts.push(at);
                self.status = "drawing a river from the link: click its points, Enter to finish".to_owned();
            }

            RiverFix::LakeLevel { lake, level } => {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                let g = d.next_gesture();
                self.status = match d.set_lake_water(lake, level, g) {
                    Ok(()) => format!("the lake's water at {:.2} m", level * d.tile().unit() as f32),
                    Err(why) => why,
                };
            }

            RiverFix::CutBed { river } => {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                d.cut_river_bed(river);
                self.status = "the river cuts its bed".to_owned();
            }

            RiverFix::MatchNeighbour { river, point, at, width } => {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                self.status = match d.match_river_end(river, point, at, width) {
                    Ok(()) => "the river's end meets the neighbour's".to_owned(),
                    Err(why) => why,
                };
            }
        }
    }

    /// The rivers' ends of the tiles around the open one in the map context shown on it (their `river_spline<n>.xml`, in the open
    /// tile's frame), none without one.
    pub(crate) fn neighbour_river_ends(&self, d: &TileDocument) -> Option<Vec<wce_tile_editor::tile_document::river_links::NeighbourEnd>> {
        use wce_tile_editor::tile_document::river_links::NeighbourEnd;
        let s = self.context.view.streamer.as_ref().filter(|_| self.context.view.doc() == d.id())?;
        let frame = s.frame();
        let mut roots = self.context.tile_roots.clone();
        roots.extend(self.context.raw_of(d));
        let o = frame.open;
        let mut out = vec![];
        for p in &frame.map.placements {
            let r = p.rect();
            let overlaps = r[0] < o[2] && o[0] < r[2] && r[1] < o[3] && o[1] < r[3];
            let touches = r[0] <= o[2] && o[0] <= r[2] && r[1] <= o[3] && o[1] <= r[3];
            if overlaps || !touches {
                continue;
            }

            let Some(dir) = wce_tile::sources::find_tile_folder(&roots, &p.location, &p.variation) else { continue };
            let to_map = p.to_map();
            for n in 0.. {
                let Ok(text) = std::fs::read_to_string(dir.join(format!("river_spline{n}.xml"))) else { break };
                let pts = wce_tile_editor::tile_document::river_links::file_points(&text);
                for q in [pts.first(), pts.last()].into_iter().flatten() {
                    let (u, v) = to_map.apply(q[0], q[2]);
                    let (x, z) = frame.from_map.apply(u, v);
                    // The file's height is the game's units: the editor's metres are those over the unit.
                    let y = q[1] / d.project().unit_scale;
                    out.push(NeighbourEnd { at: Float3::new(x as f32, y as f32, z as f32), width: q[3] as f32 });
                }
            }
        }

        Some(out)
    }

    /// A kit bridge being placed over a river (snap rivers to river links): on the river's middle line, turned to span across it.
    pub(crate) fn snap_bridge_to_river(&mut self, d: &TileDocument) {
        self.bridge_over = None;
        if self.terrain_hit && self.snap_river_links && matches!(self.placing, Some(Placing::Draft)) {
            let bridge = self
                .draft
                .as_ref()
                .filter(|dr| dr.kind == "BUILDING_INSTANCE")
                .map(|dr| dr.key.clone())
                .filter(|k| d.tile().building_category(k).is_some_and(|c| c.to_lowercase().contains("bridge")));
            if let Some(key) = bridge
                && let Some((q, dir)) = d.river_crossing(self.cursor)
            {
                // Its longer side spans the river: local x turned by yaw a points at -a, local z at 90 - a (degrees, from +x to +z). Its
                // model's bounds unknown (not loaded yet), along z: the kit's `bridge_wood_complete` spans its rivers along its local z.
                let span_x = d.tile().building_model(&key).is_some_and(|m| (m.bmax.x - m.bmin.x).abs() > (m.bmax.z - m.bmin.z).abs());
                let across = dir.to_degrees() + 90.0;
                let yaw = if span_x { -across } else { 90.0 - across };
                // Freeform over the water, as the kit's (`bridge_wood_complete` over its river crossings: its origin 1 m over the water).
                let over = Float3::new(q.x, q.y + BRIDGE_OVER_WATER_M, q.z);
                self.snapped_cursor = over;
                self.bridge_over = Some(over);
                if let Some(dr) = self.draft.as_mut() {
                    dr.yaw = (yaw as f32).rem_euclid(360.0);
                }
            }
        }
    }

    /// The tile's outlines for the snapping, from the cache while the tile and `skip` are the same.
    fn outlines_for(&self, d: &TileDocument, skip: Option<usize>) -> Arc<Vec<(Vec<Float3>, bool)>> {
        let key = (d.id(), d.history().version(), d.tile().structure_version(), skip);
        let mut cache = self.snap_outlines.borrow_mut();
        if let Some((k, o)) = cache.as_ref()
            && *k == key
        {
            return o.clone();
        }

        let o = Arc::new(d.tile().snap_outlines(skip));
        *cache = Some((key, o.clone()));
        o
    }

    /// `snap_point` for a move along some axes only (a gizmo handle): the grid snaps the axes asked for, the points need both.
    pub(crate) fn snap_axes(&self, d: &TileDocument, p: Float3, skip: Option<usize>, snap_x: bool, snap_z: bool) -> Float3 {
        let reach = if self.snap_tolerance > 0.0 { self.snap_tolerance } else { 1.5 };
        let t = d.tile();
        let outlines =
            if (self.snap_vertices || self.snap_edges) && snap_x && snap_z { self.outlines_for(d, skip) } else { Arc::default() };
        if self.snap_vertices && snap_x && snap_z {
            let mut best = (reach * reach, None);
            let mut try_point = |q: Float3| {
                let d2 = (q.x - p.x) * (q.x - p.x) + (q.z - p.z) * (q.z - p.z);
                if d2 < best.0 {
                    best = (d2, Some(q));
                }
            };

            for &e in t.instances() {
                if Some(e) == skip || !t.shown(e) || t.is_polygon(e) {
                    continue;
                }

                try_point(t.world_position(e));
            }

            // The polygons' points and the buildings' footprint corners.
            outlines.iter().flat_map(|(pts, _)| pts.iter().copied()).for_each(&mut try_point);
            if let Some(q) = best.1 {
                return Float3::new(q.x, p.y, q.z);
            }
        }

        if self.snap_edges
            && snap_x
            && snap_z
            && let Some(q) = nearest_on_edges(&outlines, p, reach)
        {
            return Float3::new(q.x, p.y, q.z);
        }

        if self.snap_grid && self.grid_m > 0.01 {
            let g = self.grid_m;
            let axis = |v: f32| {
                let s = (v / g).round() * g;
                if self.snap_tolerance > 0.0 && (s - v).abs() > self.snap_tolerance { v } else { s }
            };

            return Float3::new(if snap_x { axis(p.x) } else { p.x }, p.y, if snap_z { axis(p.z) } else { p.z });
        }

        p
    }

    /// A height on the grid (snap heights), within the tolerance when there is one.
    pub(crate) fn snap_height(&self, y: f32) -> f32 {
        if !(self.snap_grid && self.snap_heights && self.grid_m > 0.01) {
            return y;
        }

        let s = (y / self.grid_m).round() * self.grid_m;
        if self.snap_tolerance > 0.0 && (s - y).abs() > self.snap_tolerance { y } else { s }
    }

    pub fn end_grab(&mut self, e: &mut Editor, commit: bool) {
        if self.grabbing() {
            self.end_gesture(e, if commit { End::Confirm } else { End::Cancel });
        }
    }

    /// Another tile is shown (another tab, a tile opened by a script or a menu): what is still open on the one before is closed there, as
    /// its release would close it (a G grab as Esc does: it was not confirmed), so that none of it goes on in the new tile with the old one's
    /// items, points and history.
    fn follow_tile(&mut self, e: &mut Editor) {
        let now = document_id(e).unwrap_or(0);
        let old = std::mem::replace(&mut self.gesture_tile, now);
        if old == now {
            return;
        }

        self.end_gesture_in(e, old, End::Cancel);
    }

    /// Generate SiegeAI (docs/plans/siege_ai.md): the layout into its own layer, the old one out of the export; the warnings in the log.
    pub fn generate_siege_ai(&mut self, e: &mut Editor) {
        self.status = match self.generate_siege_ai_now(e) {
            Ok(l) => {
                for w in &l.warnings {
                    log::warn(format!("Generate SiegeAI: {w}"));
                }

                format!("SiegeAI generated: {}{}", l.summary(), if l.warnings.is_empty() { "" } else { " (the warnings are in the log)" })
            }
            Err(err) => {
                log::warn(format!("Generate SiegeAI: {err}"));
                format!("Generate SiegeAI failed: {err}")
            }
        };
    }

    /// Generate SiegeAI on the open tile, its steep ground (the automatic no-go areas) worked out first.
    ///
    /// # Errors
    ///
    /// No tile, or the document's [`TileDocument::generate_siege_ai`] failed.
    pub(crate) fn generate_siege_ai_now(&mut self, e: &mut Editor) -> Result<wce_siege::Layout, String> {
        let id = document_id(e).ok_or("no tile open")?;
        let steep = self.refresh_auto_nogos(e, id);
        let d = document(e).ok_or("no tile open")?;
        let mut layout = d.generate_siege_ai()?;
        if let Err(why) = steep {
            layout.warnings.push(format!("the steep ground is not known ({why}): streets may climb it"));
        }

        Ok(layout)
    }

    /// Alt + a click on the selected polygon or spline (user 2026-11-08): on one of its points, removes it; within 4 m of an edge (along its
    /// curve), inserts a point there. Neither: false (Alt + a drag turns the selection then).
    fn alt_point_edit(&mut self, e: &mut Editor, ray: Option<(Float3, Float3)>) -> bool {
        const EDGE: f32 = 4.0;
        let Some(id) = document_id(e) else { return false };
        let sel = primary(e);
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        let (Some((o, dir)), Some(sel)) = (ray, sel.filter(|&s| d.tile().is_polygon(s))) else { return false };
        let pts = d.tile().polygon_display_points(sel);
        if let Some(i) = nearest_handle(pts.iter().map(|&p| d.tile().shown_point(p)), o, dir) {
            self.status = match d.polygon_point(sel, "remove", i, self.cursor, 0) {
                Ok(()) => {
                    self.poly_point = None;
                    "point removed".to_owned()
                }

                Err(err) => err,
            };

            return true;
        }

        if !self.terrain_hit {
            return false;
        }

        let cur = self.cursor;
        let mut at = None;
        let mut bd = EDGE;
        for (i, seg) in d.tile().spline_world_segments(sel).iter().enumerate() {
            for w in seg.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (abx, abz) = (b.x - a.x, b.z - a.z);
                let l2 = abx * abx + abz * abz;
                let t = if l2 > 1e-6 { (((cur.x - a.x) * abx + (cur.z - a.z) * abz) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let dd = (a.x + abx * t - cur.x).hypot(a.z + abz * t - cur.z);
                if dd < bd {
                    bd = dd;
                    at = Some(i);
                }
            }
        }

        let Some(i) = at else { return false };
        self.status = match d.polygon_point(sel, "insert", i, cur, 0) {
            Ok(()) => {
                self.poly_point = Some(i + 1);
                self.poly_point_line = Some(sel);
                "point inserted".to_owned()
            }

            Err(err) => err,
        };

        true
    }

    /// Tile > Screenshot: the viewport's picture into the screenshot folder; says where on the status line.
    fn screenshot(&mut self, e: &mut Editor) {
        match crate::reference_image::save_screenshot(e, None) {
            Ok(p) => e.status(&format!("screenshot saved: {}", p.display()), false),
            Err(m) => e.status(&format!("screenshot failed: {m}"), true),
        }
    }

    /// Shift held with a sculpt brush smooths, as in TEd: the brush becomes Smooth (its own settings) until Shift is released, then the
    /// brush it was comes back. Not while typing, nor with Ctrl (Ctrl + Shift + a click is the straight stroke) or Alt (the image brush's
    /// steps); a stroke going on keeps
    /// its brush until it ends.
    fn shift_smooth(&mut self) {
        self.shift_smooth_held(wce_tool_ui::brushes::ShiftSmooth::<TileMode>::held());
    }

    /// [`Self::shift_smooth`] with Shift held or not.
    pub(crate) fn shift_smooth_held(&mut self, held: bool) {
        if self.gesture.is_some() {
            return;
        }

        if let Some(m) = self.shift_smoothing.step(held, self.mode, self.mode.sculpts(), TileMode::Smooth) {
            self.set_mode(m);
        }
    }

    fn handle_keys(&mut self, e: &mut Editor) {
        use wce_editor::shortcuts::pressed;
        if document_id(e).is_none() {
            return;
        }

        self.shift_smooth();
        let io = gui::io();
        if io.WantTextInput {
            return;
        }

        let sel = primary(e);
        if pressed("tile.screenshot", false) {
            self.screenshot(e);
        }

        // Launch in game (Quick) and its dialog (decision 10); a combined project's Quick launches the variation launched last.
        if self.profile != Profile::Prefab && self.can_launch(e) {
            if pressed("tile.launch_quick", false) {
                let v = self.launch.variation.clone();
                self.quick_launch(e, v.as_deref());
            } else if pressed("tile.launch_dialog", false)
                && let Err(m) = self.open_launch_dialog(e, self.launch.variation.clone().as_deref())
            {
                e.status(&format!("launch failed: {m}"), true);
            }
        }

        // A brush's key picks it, as its chip's row does (its own key again: back to selecting).
        for (id, mode) in BRUSH_SHORTCUTS {
            let prefab_lacks = self.profile == Profile::Prefab && matches!(mode, TileMode::Paint | TileMode::SmoothTextures);
            if !prefab_lacks && pressed(id, false) {
                let on = self.mode == mode;
                self.set_mode(if on { TileMode::Select } else { mode });
                if !on {
                    e.pending_focus = Some("Inspector".to_owned());
                }
            }
        }

        if pressed("tile.cancel", false) {
            if self.flip.take().is_some() {
                self.status = "flip left".to_owned();
            } else if self.box_select.armed {
                self.box_select = Default::default();
                self.status = "box select cancelled".to_owned();
            } else if self.grabbing() {
                self.end_grab(e, false);
            } else if self.biome_stroke_held() {
                self.end_gesture(e, End::Cancel);
            } else if self.drawing || self.placing.is_some() {
                self.stop_making();
            } else if self.area_brush.reshape {
                self.area_brush.reshape = false;
                self.status = "paint its shape: off".to_owned();
            } else if self.mode != TileMode::Select {
                self.mode = TileMode::Select;
            }
        }

        // While grabbing: move a freeform item along the ground's normal (a quarter metre; the "more" keys: a metre).
        if self.grabbing() {
            // The steps in the game's metres; the offset in the scene's units.
            let u = crate::units::unit(e);
            let steps =
                [("tile.grab_raise", 0.25), ("tile.grab_lower", -0.25), ("tile.grab_raise_more", 1.0), ("tile.grab_lower_more", -1.0)];
            let dk: f32 = steps.iter().filter(|(id, _)| pressed(id, true)).map(|(_, d)| d).sum();
            if dk != 0.0 {
                self.grab_normal_offset += dk / u;
                self.status = format!("grab: {:+.2} m along the ground's normal", self.grab_normal_offset * u);
            }
        }

        if self.grabbing() && gui::is_mouse_clicked(1) {
            self.right_used = true;
            self.end_grab(e, false);
        }

        // While placing: turn it (Alt held turns it where it is with the mouse). Over the viewport: the quick-add popup.
        if self.placing.is_some() {
            if pressed("tile.turn_placing", false) {
                self.turn_placing(self.angle_step);
            }

            if pressed("tile.turn_placing_back", false) {
                self.turn_placing(-self.angle_step);
            }
        }

        self.alt_turn_placing(e);
        self.shift_raise_placing(e);
        self.alt_adjust_brush(e);

        if e.viewport.hovered && !gui::is_mouse_down(1) && pressed("tile.quick_add", false) {
            self.request_quick_add();
        }

        let grabbing = self.grabbing();
        if let (Some(s), false) = (sel, grabbing) {
            if pressed("tile.duplicate", false) {
                let _ = s;
                self.status = self.duplicate_selection(e, true, false).unwrap_or_else(|err| err);
            }

            for (id, step) in [("tile.turn", self.angle_step), ("tile.turn_back", -self.angle_step)] {
                if pressed(id, false) {
                    document(e).expect("a tile").rotate(s, step);
                }
            }
        }

        let all = selected(e);
        if !all.is_empty() && !grabbing {
            if pressed("tile.group", false) {
                self.status = self.group_selection(e).unwrap_or_else(|err| err);
            }

            if pressed("tile.ungroup", false) {
                self.status = self.ungroup_selection(e).unwrap_or_else(|err| err);
            }
        }

        // Copy / cut / paste (at the mouse, or where they were).
        if !grabbing {
            if pressed("tile.copy", false) && !e.log_has_keys() {
                self.copy_selection(e, false);
            }

            if pressed("tile.cut", false) {
                self.copy_selection(e, true);
            }

            if pressed("tile.paste", false) {
                self.paste(e, true);
            }

            if pressed("tile.paste_in_place", false) {
                self.paste(e, false);
            }
        }

        if (pressed("tile.flip", false) || std::mem::take(&mut self.flip_asked)) && self.flip.is_none() {
            self.status = self.begin_flip(e).unwrap_or_else(|why| why);
        }

        if pressed("tile.grab", false) && sel.is_some() {
            self.begin_grab(e);
        }

        // Box select (the next drag draws the rectangle).
        if pressed("tile.box_select", false) && !self.grabbing() && self.mode == TileMode::Select && !self.drawing && self.placing.is_none()
        {
            self.box_select.arm();
            self.status = "box select: drag a rectangle (Shift adds, Ctrl takes away; Esc cancels)".to_owned();
        }

        if pressed("tile.delete", false) && !self.grabbing() {
            let is_polygon = sel.is_some_and(|s| document(e).is_some_and(|d| d.tile().is_polygon(s)));
            if let (Some(s), Some(pt), true) = (sel, self.poly_point, is_polygon) {
                let d = document(e).expect("a tile");
                self.status = match d.polygon_point(s, "remove", pt, Float3::default(), 0) {
                    Ok(()) => "point removed".to_owned(),
                    Err(err) => err,
                };
                self.poly_point = None;
            } else if !selected(e).is_empty() {
                // Layers and instances together, one undo entry (asks before a big layer goes).
                self.request_delete(e);
            }
        }

        // A mouse button finishes over the viewport only (a middle click: a middle drag pans).
        if self.drawing && wce_editor::shortcuts::pressed_here("tile.finish_drawing", false, e.viewport.hovered) {
            self.finish_drawing(e);
        }
    }

    // ---- panels

    fn draw_tile_panel(&mut self, e: &mut Editor) {
        gui::set_next_window_size(gui::v2(460.0, 640.0), gui::COND_FIRST_USE_EVER);
        if !gui::begin("Tile", None, 0) {
            gui::end();
            return;
        }

        self.right_dock = Some(gui::window_dock_id());

        let Some(id) = document_id(e) else {
            gui::text_wrapped("No tile open. File > Open file... (a tile.ted), File > Open tile..., or --tile <folder>.");
            gui::end();
            return;
        };

        let mut save = false;
        {
            let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
            let p = d.project();
            // A tile with an entry has its name and variation there.
            if !p.has_entry() {
                let file_name = |p: &Path| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                gui::text(&file_name(&p.dir));
                gui::text_disabled(&p.dir.parent().map(file_name).unwrap_or_default());
            }

            if !p.warning.is_empty() {
                gui::text_colored(theme::warning(), &p.warning);
            }

            // Where the tile is: the Assembly Kit's copy (saving makes its project) or a project (tile.wce).
            if d.is_project() {
                gui::text_disabled(&format!("{}  project (tile.wce)", icons::FOLDER));
            } else {
                gui::text_colored(theme::warning(), &format!("{}  Assembly Kit copy", icons::PACKAGE));
                gui::same_line();
                let key = wce_editor::shortcuts::label("save").map(|k| format!(" ({k})")).unwrap_or_default();
                let folder = d.project_folder().map(|f| f.display().to_string()).unwrap_or_default();
                let label = format!("{}  Save as project", icons::SAVE);
                if styled::icon_button(&label, "save_project", &format!("Saves it as tile.wce in {folder}{key}.")) {
                    save = true;
                }
            }
        }

        if save {
            let msg = e.docs.save_one(id).unwrap_or_else(|m| format!("save failed: {m}"));
            e.status(&msg, false);
        }

        // What the game would show as boxes: not to be missed, unlike the rest of what the tile holds (`draw_tile_info`).
        let fallbacks = e.docs.find_as::<TileDocument>(id).expect("a tile").tile().model_fallbacks().len();
        if fallbacks != 0 {
            gui::text_colored(
                theme::warning(),
                &format!("{}  {fallbacks} building keys have no model (drawn as boxes)", icons::TRIANGLE_ALERT),
            );
            if gui::is_item_hovered() {
                gui::set_tooltip("The log names them.");
            }
        }

        self.draw_entry_section(e, id);
        self.draw_tk_variant(e, id);
        self.prepare_neighbours(e);
        self.context.draw(e, id);
        gui::separator();
        self.reference.draw_section(e);
        gui::separator();
        self.draw_layers_section(e, id);
        self.draw_coast_section(e, id);
        gui::separator();
        self.draw_links_section(e, id);
        gui::separator();
        self.draw_problems_section(e, id);
        gui::separator();
        self.draw_changes_section(e, id);
        gui::separator();
        self.draw_battle_section(e, id);
        gui::separator();
        self.draw_debug_section(e, id);
        if !self.status.is_empty() {
            gui::separator();
            gui::push_text_wrap_pos(0.0);
            gui::text_disabled(&self.status);
            gui::pop_text_wrap_pos();
        }

        gui::end();
    }

    /// Tile links: the entry's link targets and rules, edited (`links_editor`), and a viewport view of the cells they name. They are part
    /// of the database entry, saved to TILES/<tile>.xml (tile_database.bin is compiled from the entries at export).
    fn draw_links_section(&mut self, e: &mut Editor, id: DocumentId) {
        let open = gui::collapsing_header("Tile links", 0);
        if gui::is_item_hovered() {
            gui::set_tooltip("The tile database entry's link targets and rules, and the tiles that can follow this one.");
        }

        if !open {
            return;
        }

        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if !d.project().has_entry() {
            gui::text_disabled("no tile database entry: no links");
            return;
        }

        let show = d.tile().display().show_links;
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        if styled::toggle_chip(
            "links_show",
            "Show on the ground",
            show,
            half,
            "Draws the cells the links name on the ground in the viewport.",
        ) {
            d.tile_mut().display_mut().show_links = !show;
            d.tile_mut().display_changed();
        }

        gui::same_line();
        if styled::toggle_chip("links_follow", "Follow", self.link_follow, half, "Clicking a link below moves the camera to its cell.") {
            self.link_follow = !self.link_follow;
        }

        // The editor; a click on a link looks at its cell. Then the tiles that can follow.
        let look = self.draw_link_editor(e, id);
        self.draw_link_candidates(e, id);
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if let Some((x, y)) = look.filter(|_| self.link_follow) {
            let (x0, z0, x1, z1) = d.tile().cell_rect(x, y);
            let (cx, cz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);

            // Only sideways: the angle, the distance and the height stay as they were, so that going along an edge the view doesn't jump.
            let y = e.viewport.camera().target.y;
            e.viewport.controller().move_pivot(Float3::new(cx, y, cz));
        }
    }

    /// In the Debug section: the cursor, the height map, the file, the undo steps. The size only for a tile without an entry, which has it.
    pub(crate) fn draw_tile_info(&mut self, e: &mut Editor, id: DocumentId) {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        let t = d.tile();
        let p = d.project();
        let u = t.unit() as f32;
        if self.terrain_hit {
            gui::text(&format!(
                "cursor: {:.1}, {:.1}  height {:.2} m",
                self.cursor.x * u,
                self.cursor.z * u,
                t.terrain_height(self.cursor.x, self.cursor.z) * u,
            ));
        } else {
            gui::text_disabled("cursor: -");
        }

        match &p.height {
            Some(h) => {
                gui::text(&format!(
                    "height map {}x{}, {:.2}..{:.2} m (min {:.3} scale {:.3}){}",
                    h.width(),
                    h.height(),
                    h.min_height(),
                    h.min_height() + h.scale(),
                    p.info.min_height,
                    p.info.scale,
                    if p.info.found { "" } else { "  (stretched)" },
                ));
                if !p.info.found && gui::is_item_hovered() {
                    gui::set_tooltip("No tile database entry: the heights are stretched over the tile.");
                }
            }
            None => gui::text_disabled("no height_map_0.png"),
        }

        if !p.has_entry() {
            gui::text(&format!(
                "tile {} x {} cells, {:.0} x {:.0} m",
                p.info.cells_x,
                p.info.cells_y,
                t.extent_x() * t.unit(),
                t.extent_z() * t.unit()
            ));
        }

        gui::text(&format!(
            "tile.ted v{}, {} instances{}",
            t.tscene().project_version(),
            t.instances().len(),
            if d.modified() { "  (modified)" } else { "" },
        ));
        let h = d.history();
        gui::text(&format!("undo {} / redo {}", h.position(), h.size() - h.position()));
    }

    /// In the Debug section. Placement (docs/formats/tile_ted.md): landscape instances stand on the terrain, freeform ones keep any height. The counts, and the report
    /// of the landscape instances that are off the terrain (the selection's placement is in the right-click and Edit menus).
    pub(crate) fn draw_placement_report(&mut self, e: &mut Editor, id: DocumentId) {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        let c = d.tile().placement_counts();
        gui::text(&format!("{} landscape, {} freeform, {} without a mode", c.landscape, c.freeform, c.other));
        let u = d.tile().unit() as f32;
        let tol_tip = "How far from the terrain a landscape instance may be before the report lists it.";
        let r = styled::row("Tolerance", tol_tip);
        gui::set_next_item_width(r.width);
        crate::units::drag_m("##off_tol", &mut self.checks.off_tol, u, 0.05, 0.002, 100.0, "%.3f m");
        if gui::is_item_hovered() {
            gui::set_tooltip(tol_tip);
        }

        let report = format!("{}  Report off-terrain", icons::SEARCH);
        let tip = "Lists the landscape instances further from the terrain than the tolerance, worst first.";
        if styled::wide_button(&report, gui::content_region_avail().x, true, tip) {
            self.checks.off_list = d.tile().off_terrain(self.checks.off_tol, None);
            self.checks.off_doc = id;
            self.checks.off_doc_version = Some(d.history().version());
        }

        let Some(version) = self.checks.off_doc_version.filter(|_| self.checks.off_doc == id) else { return };
        // The report names elements by number: after an edit they may be others (a delete, a paste), or none. Neither the rows nor the
        // buttons act on them then.
        if version != d.history().version() {
            gui::text_disabled("The tile changed since: press Report off-terrain again.");
            return;
        }

        gui::text(&format!(
            "{} landscape instance(s) more than {} m off the terrain",
            self.checks.off_list.len(),
            wce_formats::c_num::printf_g_prec(f64::from(self.checks.off_tol * u), 3),
        ));
        let elems = self.checks.off_list.iter().map(|o| o.elem).collect::<Vec<_>>();
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        let select_them = styled::wide_button(
            &format!("{}  Select them", icons::MOUSE_POINTER_2),
            half,
            !elems.is_empty(),
            "Selects every instance in the report.",
        );
        gui::same_line();
        if styled::wide_button(
            &format!("{}  Snap them", icons::ARROW_DOWN_TO_LINE),
            half,
            !elems.is_empty(),
            "Puts every instance in the report back on the terrain.",
        ) {
            let n = d.snap_to_terrain(&elems, false);
            self.status = format!("{n} snapped to the terrain");
            self.checks.off_list.clear();
            self.checks.off_doc_version = Some(d.history().version());
        }
        let shown = self.checks.off_list.len().min(12);
        let mut pick = None;
        for o in &self.checks.off_list[..shown] {
            let sc = d.tile().tscene();
            let mut n = sc.name(o.elem);
            if n.is_empty() {
                n = sc.type_of(o.elem).to_owned();
            }

            if gui::selectable(&format!("{:+.2} m  {n}##off{}", o.dy * u, o.elem), false, 0) {
                pick = Some(o.elem);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("How far it is above (+) or below (-) the terrain. Click: selects it.");
            }
        }

        if self.checks.off_list.len() > shown {
            gui::text_disabled(&format!("... {} more", self.checks.off_list.len() - shown));
        }

        if select_them {
            e.selection.clear();
            for &el in &elems {
                e.selection.add(d.ref_of(el));
            }
        }

        if let Some(el) = pick {
            e.selection.set(d.ref_of(el));
        }
    }

    /// The tile browser: the entries of the kit's tile database (an index, not a scan), a swatch of the tile's colour, its size and
    /// variations. A double-click opens the first variation, the buttons under the list open one.
    fn draw_browser_panel(&mut self, e: &mut Editor) {
        gui::set_next_window_size(gui::v2(520.0, 340.0), gui::COND_FIRST_USE_EVER);

        // The first time the tool is shown, the Tiles list is the panel in front (a tile is opened from it), its filter ready for typing.
        // A few frames: the dock layout is applied on the first ones and would take the focus back.
        let focus = self.browse.focus_frames > 0;
        if focus {
            gui::set_next_window_focus();
            self.browse.focus_frames -= 1;
        }

        if !gui::begin("Tiles", None, 0) {
            gui::end();
            return;
        }

        self.left_dock = Some(gui::window_dock_id());

        if gui::time() - self.browse.roots_time > 2.0 {
            self.browse.roots = self.kit_roots(e);
            self.browse.roots_time = gui::time();
        }

        // Without a kit (or projects) the list is the game's packs: a game whose kit has no tiles (Rome 2) has only those.
        if self.browse.roots.is_empty() && e.game().features.kit_tiles {
            gui::text_disabled(&format!("{}  No Assembly Kit: the game's packs only", icons::INFO));
            if gui::is_item_hovered() {
                gui::set_tooltip("Set the game folder, or add Assembly Kits, in Settings > Game to list the kits' tiles too.");
            }
        }

        // The kits' raw tiles, then the game's packs (exported tiles, decompiled into the workspace when opened).
        const PACKS_LABEL: &str = "game packs (exported tiles)";
        // The projects are named so; a kit by its folder, or by its whole path when several kits have a folder of that name.
        let projects_raw = Self::workspace_dir(e).join("raw_data");
        let folder_name = |r: &Path| r.parent().and_then(Path::file_name).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let kit_labels = self
            .browse
            .roots
            .iter()
            .map(|r| {
                if *r == projects_raw {
                    return "projects (tile.wce)".to_owned();
                }

                let name = folder_name(r);
                let twins = self.browse.roots.iter().filter(|o| **o != projects_raw && folder_name(o) == name).count();
                if twins > 1 { r.parent().unwrap_or(r).display().to_string() } else { name }
            })
            .collect::<Vec<_>>();
        self.browse.kit = self.browse.kit.min(self.browse.roots.len());
        let packs = self.browse.kit == self.browse.roots.len();
        gui::set_next_item_width(220.0);
        if gui::begin_combo("##kit", &if packs { PACKS_LABEL.to_owned() } else { kit_labels[self.browse.kit].clone() }) {
            for (i, label) in kit_labels.iter().enumerate() {
                if gui::selectable(label, i == self.browse.kit, 0) {
                    self.browse.kit = i;
                }
            }

            if gui::selectable(PACKS_LABEL, packs, 0) {
                self.browse.kit = self.browse.roots.len();
            }

            gui::end_combo();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Where the tiles listed come from: the projects, an Assembly Kit, or the game's packs (exported tiles).");
        }

        let packs = self.browse.kit == self.browse.roots.len();
        // Rows of one folder each have no variation to choose (`browser_rows`).
        let variations = e.game().features.tile_variations;

        gui::same_line();
        gui::set_next_item_width(110.0);
        gui::combo("##kind", &mut self.browse.kind, &["all kinds", "battle", "campaign"]);
        if gui::is_item_hovered() {
            gui::set_tooltip("Lists only the battle tiles, only the campaign tiles, or both.");
        }
        gui::set_next_item_width(-1.0);
        if focus && self.browse.focus_frames == 0 {
            gui::set_keyboard_focus_here(0);
        }

        let hint = if variations { "Set, tile or variation..." } else { "Set or tile..." };
        gui::input_text("##tilefilter", Some(hint), &mut self.browse.filter, 96, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip(if variations {
                "Filters the tiles by set, tile or variation name; all words must match."
            } else {
                "Filters the tiles by set or name; all words must match."
            });
        }
        // The rows' source: the kit's index, or the packs' databases (read on first use: the game's packs, a few seconds).
        let source: Arc<Vec<wce_formats::tile_index::TileIndexEntry>> = if packs {
            match self.pack_entries(e) {
                Ok(rows) => rows,
                Err(err) => {
                    gui::push_text_wrap_pos(0.0);
                    gui::text_colored(theme::error(), &format!("{}  The game's packs did not load: {err}", icons::CIRCLE_X));
                    gui::pop_text_wrap_pos();
                    gui::end();
                    return;
                }
            }
        } else {
            let index = TileIndex::shared(&self.browse.roots[self.browse.kit]);
            if self.browse.index.as_ref().is_none_or(|i| !Arc::ptr_eq(i, &index)) {
                self.browse.kit_rows = browser_rows(e, index.entries().to_vec());
                self.browse.index = Some(index);
            }

            self.browse.kit_rows.clone()
        };

        // The rows, the favourites and the recent tiles of the source, filtered alike (rebuilt when the source, a filter or the marks changed).
        let src = self.browse_source();
        self.marks(e);
        let key = format!(
            "{}|{}|{}|{:p}|{}",
            self.browse.kit,
            self.browse.kind,
            self.browse.filter,
            Arc::as_ptr(&source),
            self.browse.marks_version
        );
        // The projects' extracted tiles (a variation's tile.wce marked), shown so.
        let extracted_for = (Arc::as_ptr(&source) as usize, self.browse.kit);
        if extracted_for != self.browse.extracted_for {
            self.browse.extracted_for = extracted_for;
            self.browse.extracted.clear();
            self.browse.combined.clear();
            if !packs && self.browse.roots[self.browse.kit] == projects_raw {
                let raw = &self.browse.roots[self.browse.kit];
                // A combined project's tile.wce is in its tile's folder (marked there when extracted).
                self.browse.extracted = source
                    .iter()
                    .filter(|en| {
                        wce_tile::project_files::is_extracted_dir(&raw.join(&en.key))
                            || en.variations.iter().any(|v| wce_tile::project_files::is_extracted_dir(&raw.join(&en.key).join(v)))
                    })
                    .map(|en| en.key.clone())
                    .collect();
                self.browse.combined = source
                    .iter()
                    .filter(|en| {
                        !wce_tile::variations::listed_in_file(&raw.join(&en.key).join(wce_tile::project_files::WCE_FILE)).is_empty()
                    })
                    .map(|en| en.key.clone())
                    .collect();
            }
        }

        if key != self.browse.rows_key {
            self.browse.rows_key = key;
            let words = self.browse.filter.split(' ').filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
            let kind = self.browse.kind;
            let pass = |en: &wce_formats::tile_index::TileIndexEntry| {
                let kind_ok = match kind {
                    1 => en.kind == "battle",
                    2 => en.kind == "campaign",
                    _ => true,
                };

                kind_ok && matches_words(en, &words)
            };

            self.browse.rows = source.iter().enumerate().filter(|(_, en)| pass(en)).map(|(i, _)| i).collect();

            let by_key: HashMap<&str, usize> = source.iter().enumerate().map(|(i, en)| (en.key.as_str(), i)).collect();
            let (fav, recent) = self.browse.marks.as_ref().expect("read above");
            let row = |r: &TileRef| (r.source == src).then(|| by_key.get(r.key.as_str()).copied()).flatten().filter(|&i| pass(&source[i]));
            self.browse.fav_keys = fav.iter().filter(|r| r.source == src).map(|r| r.key.clone()).collect();
            self.browse.fav_rows = fav.iter().filter_map(row).collect();
            self.browse.recent_rows = recent.iter().filter_map(|r| row(r).map(|i| (i, r.variation.clone()))).collect();
        }

        let mut open = None;
        let mut star = None;
        let entries = &source[..];
        // Under the list, what it is drawn with: the selected tile's line and its variations' buttons (a combined one's line of text), or
        // the hint; the list takes the rest.
        let selected_row = self.browse.rows.iter().map(|&i| &entries[i]).find(|en| en.key == self.browse.selected);
        let (text, button) = (gui::text_line_height_with_spacing(), gui::frame_height_with_spacing());
        let wrapped = |s: &str| gui::calc_text_size_wrapped(s, gui::content_region_avail().x).y + gui::item_spacing().y;
        let footer = gui::item_spacing().y
            + match (selected_row, self.browse.combined.contains(&self.browse.selected)) {
                (None, _) => text,
                (Some(_), true) => text * 2.0,
                (Some(_), false) if variations => text + button,
                (Some(sel), false) => {
                    let (name, about) = selected_tile_texts(sel, variations);
                    wrapped(name) + wrapped(&about) + button
                }
            };
        let filtered = !self.browse.filter.trim().is_empty();
        if gui::begin_child("tilelist", gui::v2(0.0, -footer), gui::CHILD_BORDERS, 0) {
            let selected_key = &mut self.browse.selected;
            let favs = &self.browse.fav_keys;
            let extracted = &self.browse.extracted;
            let combined = &self.browse.combined;

            // Favourites and recent tiles first: a double-click opens a favourite's first variation, a recent tile's variation opened.
            let open_row = |en: &wce_formats::tile_index::TileIndexEntry, variation: &str| {
                let name = if variation.is_empty() { en.variations.first().cloned().unwrap_or_default() } else { variation.to_owned() };
                (en.xml.display().to_string(), variation.to_owned(), en.key.clone(), name)
            };

            let header = |id: &str, title: String| gui::tree_node_ex_id(id, gui::TREE_DEFAULT_OPEN | gui::TREE_SPAN_AVAIL_WIDTH, &title);
            if header("favourites", format!("{}  Favourites ({})", icons::STAR, self.browse.fav_rows.len())) {
                if self.browse.fav_rows.is_empty() {
                    gui::text_disabled(if filtered { "No favourite matches the filter." } else { "Click a tile's star to add it here." });
                }

                for (i, &r) in self.browse.fav_rows.iter().enumerate() {
                    let en = &entries[r];
                    gui::push_id_int(i as i32);
                    let (clicked, double, starred) =
                        tile_row(en, *selected_key == en.key, true, "", extracted.contains(&en.key), combined.contains(&en.key));
                    if clicked {
                        selected_key.clone_from(&en.key);
                    }

                    if double {
                        open = Some(open_row(en, ""));
                    }

                    if starred {
                        star = Some(en.key.clone());
                    }

                    gui::pop_id();
                }

                gui::tree_pop();
            }

            if header("recent", format!("{}  Recently opened ({})", icons::HISTORY, self.browse.recent_rows.len())) {
                if self.browse.recent_rows.is_empty() {
                    gui::text_disabled(if filtered {
                        "No recent tile matches the filter."
                    } else {
                        "The last tiles you opened show here."
                    });
                }

                for (i, (r, variation)) in self.browse.recent_rows.iter().enumerate() {
                    let en = &entries[*r];
                    gui::push_id_int(i as i32);
                    let note = if variation.is_empty() { String::new() } else { format!("  ({variation})") };
                    let (clicked, double, starred) = tile_row(
                        en,
                        *selected_key == en.key,
                        favs.contains(&en.key),
                        &note,
                        extracted.contains(&en.key),
                        combined.contains(&en.key),
                    );
                    if clicked {
                        selected_key.clone_from(&en.key);
                    }

                    if double {
                        open = Some(open_row(en, variation));
                    }

                    if starred {
                        star = Some(en.key.clone());
                    }

                    gui::pop_id();
                }

                gui::tree_pop();
            }

            let rows = &self.browse.rows;
            gui::separator_text(&format!("All tiles ({} of {})", rows.len(), source.len()));
            gui::push_id("all");
            gui::clipped(rows.len(), |i| {
                let en = &entries[rows[i]];
                gui::push_id_int(i as i32);
                let (clicked, double, starred) = tile_row(
                    en,
                    *selected_key == en.key,
                    favs.contains(&en.key),
                    "",
                    extracted.contains(&en.key),
                    combined.contains(&en.key),
                );
                if clicked {
                    selected_key.clone_from(&en.key);
                }

                if double {
                    open = Some(open_row(en, ""));
                }

                if starred {
                    star = Some(en.key.clone());
                }

                gui::pop_id();
            });
            gui::pop_id();
        }

        gui::end_child();
        if let Some(key) = star {
            self.toggle_favourite(e, &src, &key);
        }

        gui::push_text_wrap_pos(0.0);
        match self.browse.rows.iter().map(|&i| &entries[i]).find(|en| en.key == self.browse.selected) {
            Some(sel) => {
                let (name, about) = selected_tile_texts(sel, variations);
                gui::text(name);
                if variations {
                    gui::same_line();
                }

                gui::text_disabled(&about);
                // A combined project opens whole (its variations shown together): no variation to choose.
                if self.browse.combined.contains(&sel.key) {
                    gui::text_disabled(&format!(
                        "{} Combined: {} in one project; double-click opens it.",
                        icons::LAYERS,
                        sel.variations.join(", ")
                    ));
                } else if !variations {
                    if gui::button(&format!("{}  Open##tile", icons::FOLDER_OPEN)) {
                        open = Some((sel.xml.display().to_string(), String::new(), sel.key.clone(), String::new()));
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip("Opens the tile.");
                    }
                } else {
                    for (v, name) in sel.variations.iter().enumerate() {
                        if v != 0 {
                            gui::same_line();
                        }

                        if gui::button(&format!("{name}##v{v}")) {
                            open = Some((sel.xml.display().to_string(), v.to_string(), sel.key.clone(), name.clone()));
                        }

                        if gui::is_item_hovered() {
                            gui::set_tooltip("Opens this variation of the tile.");
                        }
                    }
                }
            }

            None => {
                gui::text_disabled(if variations {
                    "Select a tile; double-click opens its first variation."
                } else {
                    "Select a tile; double-click opens it."
                });
                if packs && gui::is_item_hovered() {
                    gui::set_tooltip("A tile from the game's packs is decompiled into the workspace when opened.");
                }
            }
        }

        gui::pop_text_wrap_pos();
        gui::end();
        if let Some((xml, variation, key, variation_name)) = open {
            // A pack tile: its folder (`terrain/tiles/<kind>/.../<variation>`) extracted (asked first when a project is there).
            let short = key.strip_prefix("terrain/tiles/").and_then(|k| k.split_once('/')).map_or(key.as_str(), |(_, rest)| rest);
            let title = format!("{short} {variation_name}");
            let folder = format!("{key}/{}", variation_name.to_lowercase());
            let msg = self.open_later(e, title.trim_end(), move |t, e| {
                if packs {
                    t.extract_or_ask(e, folder.trim_end_matches('/'))
                } else {
                    t.open_tile(e, &xml, &variation).unwrap_or_else(|m| format!("open failed: {m}"))
                }
            });
            e.status(&msg, false);
        }
    }

    /// The pictures of the ground's texture groups, by group. One is made per frame, as they are asked for: a texture has to be read to get
    /// at its small mip.
    fn ground_thumbs(&mut self, e: &mut Editor, id: DocumentId) -> HashMap<String, u64> {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return HashMap::new() };
        let (t, mut budget) = (d.tile(), true);
        let look = t.terrain_look();
        let key = |group: &str| format!("ground_thumb/{}/{}/{group}", look.climate, look.season);
        let (mut shown, mut made) = (HashMap::new(), vec![]);
        for group in d.texture_group_names() {
            let k = key(&group);
            if let Some(image) = e.images.get(&k) {
                shown.insert(group, image.id);
            } else if budget && !e.images.knows(&k) && !self.ground_thumbs_failed.contains(&k) {
                budget = false;
                made.push((k, t.ground_thumbnail(&group, GROUND_THUMB)));
            }
        }

        for (k, image) in made {
            match image {
                Some(image) => e.images.submit(&k, image.w, image.h, image.px),
                None => {
                    self.ground_thumbs_failed.insert(k);
                }
            }
        }

        shown
    }

    /// Whether the Inspector shows the texture rules, a biome or the Generate tile panel.
    pub(crate) fn detail_shown(&self) -> bool {
        self.rules_ui.open || self.biomes.open || self.generate.open
    }

    /// Closes the texture rules and the biome in the Inspector (one shows at a time).
    pub(crate) fn close_detail_panels(&mut self) {
        self.biomes.open = false;
        self.generate.open = false;
        self.rules_ui.open = false;
        self.detail_selection = None;
    }

    /// The pictures of the tile's texture groups' four textures each, by group and variation, for the texture rules' and the biomes'
    /// windows; a Three Kingdoms tile's eight textures', each its own first variation. One is made per frame, as [`Self::ground_thumbs`].
    pub(crate) fn ground_swatches(&mut self, e: &mut Editor) -> HashMap<(String, u8), u64> {
        let Some(id) = document_id(e) else { return HashMap::new() };
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return HashMap::new() };
        let (groups, variations) = match d.tile().three_kingdoms_textures() {
            Some(eight) => (eight.to_vec(), 1),
            None => (d.texture_group_slots(), 4),
        };
        let (t, mut budget) = (d.tile(), true);
        let look = t.terrain_look();
        let (mut shown, mut made) = (HashMap::new(), vec![]);
        for group in groups.iter().filter(|g| !g.is_empty()) {
            for v in 0..variations {
                let k = format!("ground_thumb/{}/{}/{group}/{v}", look.climate, look.season);
                if let Some(image) = e.images.get(&k) {
                    shown.insert((group.clone(), v), image.id);
                } else if budget && !e.images.knows(&k) && !self.ground_thumbs_failed.contains(&k) {
                    budget = false;
                    made.push((k, t.ground_variation_thumbnail(group, v, GROUND_THUMB)));
                }
            }
        }

        for (k, image) in made {
            match image {
                Some(image) => e.images.submit(&k, image.w, image.h, image.px),
                None => {
                    self.ground_thumbs_failed.insert(k);
                }
            }
        }

        shown
    }

    /// The tile's database entry: where it is, what the tile is, the ground's texture groups (editable), the variation's height / normal values, the
    /// links.
    fn draw_entry_section(&mut self, e: &mut Editor, id: DocumentId) {
        let open = gui::collapsing_header("Tile database entry", gui::TREE_DEFAULT_OPEN);
        if gui::is_item_hovered() {
            gui::set_tooltip("The tile's entry in the tile database: its size, heights, texture groups and variations.");
        }

        if !open {
            return;
        }

        let thumbs = self.ground_thumbs(e, id);
        let variations = e.game().features.tile_variations;
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let p = d.project();
        let Some(en) = &p.entry else {
            gui::text_colored(theme::warning(), &format!("{}  No tile database entry", icons::TRIANGLE_ALERT));
            if gui::is_item_hovered() {
                gui::set_tooltip("The tile is not inside an Assembly Kit's tile folders, so it has no entry in the tile database.");
            }
            return;
        };

        let vars = en.variations();
        let current = p.variation;

        // What the tile is, in a few lines: the rows it had took half the panel.
        let location = en.location_generic();
        gui::text_disabled(&if variations { location } else { format!("{location}/{}", p.info.variation) });
        if gui::is_item_hovered() {
            gui::set_tooltip(&en.file().display().to_string());
        }

        let info = &p.info;
        let footprint = if en.mask().is_empty() { "" } else { ", footprint mask" };
        styled::row("Size", "The tile's size in cells and in the game's metres.");
        gui::text(&format!(
            "{} x {} cells, {} x {} m{footprint}",
            en.width(),
            en.height(),
            (f64::from(en.width()) * 128.0 * p.unit_scale) as u32,
            (f64::from(en.height()) * 128.0 * p.unit_scale) as u32,
        ));
        styled::row("Heights", "The lowest and highest ground the entry allows; fitted to the terrain at every save.");
        gui::text(&format!("{:.2} to {:.2} m", info.min_height, info.min_height + info.scale));
        styled::row("Tile set", "");
        gui::text(&en.tile_set());
        styled::row("Links", "Edited in the Tile links section.");
        gui::text(&format!("{} target(s), {} rule(s)", en.link_targets().len(), en.links().len()));
        if !en.custom_alpha_blend_texture().is_empty() {
            styled::row("Alpha blend", "The entry's custom alpha blend texture.");
            gui::text_wrapped(&en.custom_alpha_blend_texture());
        }

        if !en.custom_blend_tile().is_empty() {
            styled::row("Blend tile", "The entry's custom blend tile.");
            gui::text_wrapped(&en.custom_blend_tile());
        }

        // The ground's four texture groups (the blend map's groups; the paint brush lays their variations), two by two.
        gui::spacing();
        let g = en.texture_group();
        let names = d.texture_group_names();
        let mut set_group = None;
        let width = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        let thumb = gui::frame_height();
        for (slot, (label, now)) in ["red", "green", "blue", "alpha"].iter().zip([&g.red, &g.green, &g.blue, &g.alpha]).enumerate() {
            if slot % 2 == 1 {
                gui::same_line();
            }

            let tip = format!("The blend map's group {}, in its {label} channel; saved into the entry next to the tile.", slot + 1);
            match thumbs.get(now) {
                Some(&id) => gui::image(id, gui::v2(thumb, thumb)),
                None => gui::dummy(gui::v2(thumb, thumb)),
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&tip);
            }

            gui::same_line();
            gui::set_next_item_width(width - thumb - gui::item_spacing().x);
            if gui::begin_combo(&format!("##texgroup{slot}"), now) {
                for n in &names {
                    if ground_group_row(n, n == now, thumbs.get(n).copied()) && n != now {
                        set_group = Some((slot, n.clone()));
                    }
                }

                gui::end_combo();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&tip);
            }
        }

        // The variations; a click opens one, in its own document.
        gui::spacing();
        let mut reopen = None;
        let common_of = |v: &wce_formats::tile_entry::TileVariation| {
            [v.blend_common.as_str(), v.index_common.as_str(), v.normal_common.as_str()]
                .iter()
                .filter(|m| !m.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let has_common = vars.iter().any(|v| !common_of(v).is_empty());
        // Short headers (the Tile panel is narrow), the full names in their tooltips.
        let all: &[(&str, &str)] = &[
            ("Var.", "Variation"),
            ("Min h", "Min height"),
            ("Scale", "Scale"),
            ("Normal", "Normal strength"),
            ("Overlap", "Overlap border"),
            ("Density", "Density"),
            ("Common", "Common maps"),
        ];
        let columns = if has_common { all } else { &all[..all.len() - 1] };
        if gui::begin_table(
            "variations",
            columns.len() as i32,
            gui::TABLE_SIZING_STRETCH_PROP | gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V,
            gui::v2(0.0, 0.0),
        ) {
            for (c, _) in columns {
                gui::table_setup_column(c, 0, 0.0);
            }

            gui::table_headers_row_tips(columns);
            for (i, v) in vars.iter().enumerate() {
                gui::table_next_row();
                gui::table_next_column();
                let on = Some(i) == current;
                gui::push_style_color(gui::COL_TEXT, theme::v4(if on { theme::palette().highlight } else { theme::text() }));
                if gui::selectable(&format!("{}##variation{i}", v.location), false, gui::SELECTABLE_SPAN_ALL_COLUMNS) && !on {
                    reopen = Some(i);
                }

                gui::pop_style_color(1);
                if gui::is_item_hovered() {
                    gui::set_tooltip(if on { "The variation this document shows." } else { "Opens this variation, in its own document." });
                }

                gui::table_next_column();
                gui::text(&format!("{:.3}", v.min_height));
                gui::table_next_column();
                gui::text(&format!("{:.3}", v.scale));
                gui::table_next_column();
                gui::text(&format!("{:.2}", v.normal_strength));
                gui::table_next_column();
                gui::text(&format!("{:.0}", v.overlap_border_size));
                gui::table_next_column();
                gui::text(&v.raw_data_tri_density.to_string());
                if has_common {
                    gui::table_next_column();
                    gui::text_disabled(&common_of(v));
                }
            }

            gui::end_table();
        }

        // A height map made at another density than its entry's: stage B refuses it (the exports stop), the fix sets the entry's.
        let density_fix = {
            let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
            d.project().height_map_size_problem().map(|problem| {
                let h = d.project().height_size();
                let fits = h.and_then(|h| wce_tile::tile_project::fitting_density((d.project().info.cells_x, d.project().info.cells_y), h));
                (problem, fits)
            })
        };
        let mut fix_density = false;
        if let Some((problem, fits)) = density_fix {
            gui::push_text_wrap_pos(0.0);
            gui::text_colored(theme::error(), &format!("{}  The terrain can't be compiled: {problem}", icons::TRIANGLE_ALERT));
            gui::pop_text_wrap_pos();
            if let Some(d) = fits {
                fix_density = gui::button(&format!("{}  Set the density to {d}", icons::RULER));
                if gui::is_item_hovered() {
                    gui::set_tooltip(
                        "Writes the height map's density into the tile's database entry (the old entry kept as .bak). Launch in game and \
                         the exports stay blocked until the density fits.",
                    );
                }
            }
        }

        if let Some((slot, name)) = set_group {
            let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
            if let Err(m) = d.set_texture_group(slot, &name) {
                e.status(&m, true);
            }

            return;
        }

        if let Some(i) = reopen {
            let file = en.file().display().to_string();
            let title = en.file().file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let msg = self
                .open_later(e, &title, move |t, e| t.open_tile(e, &file, &i.to_string()).unwrap_or_else(|m| format!("open failed: {m}")));
            e.status(&msg, false);
            return;
        }

        if fix_density {
            let r = e.docs.find_as_mut::<TileDocument>(id).expect("a tile").fix_map_density();
            let msg = r.unwrap_or_else(|m| format!("density not set: {m}"));
            log::info(&msg);
            e.status(&msg, false);
            return;
        }

        // The properties TEd's Tile Properties edits (and the flags): colour, normal strength, flags, mask.
        self.draw_tile_properties(e, id);
    }

    /// Below the Inspector of a selected line (a polygon, spline, road or wall; one alone, no point picked): how many points it has (and
    /// a polygon's area), how its points are edited, a spline's *Level the ground* and *Flip direction*, a wall's layout. Its points'
    /// values are the Inspector's when one is picked (`inspect_point`); user 2026-11-28: this was the Tile panel's *Points* section.
    pub(crate) fn inspect_line(&mut self, e: &mut Editor, id: DocumentId) {
        if e.selection.items().len() != 1 {
            return;
        }

        let Some(s) = primary(e) else { return };
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        if !d.tile().is_polygon(s) {
            return;
        }

        let help = if d.has_handles(s) {
            "Click a point to edit it; drag it or its blue handles to bend the line. Alt+click a point removes it; Alt+click near an \
             edge, or Shift+click, inserts one (Shift+click beyond an end of an open line extends it)."
        } else {
            "Click a point to edit it; drag it to move it. Alt+click a point (or Delete) removes it; Alt+click near an edge, or \
             Shift+click, inserts one."
        };
        gui::separator_text("Points");
        if gui::is_item_hovered() {
            gui::set_tooltip(help);
        }

        let sc = d.tile().tscene();
        let n = sc.polygon_points(s).len();
        if d.is_spline(s) {
            gui::text(&format!("{n} points"));
        } else {
            // The area in scene units squared (x, z of the points), shown in square metres.
            let u = d.tile().unit();
            gui::text(&format!("{n} points, area {:.1} m²", sc.polygon_area(s) * u * u));
        }

        gui::text_disabled("Click a point to edit it.");
        if gui::is_item_hovered() {
            gui::set_tooltip(help);
        }

        let wall = d.tile().is_wall(s);
        if d.is_spline(s)
            && let Some((msg, error)) = self.spline_line_actions(d, s)
        {
            self.status = msg.clone();
            e.status(&msg, error);
        }

        if wall {
            self.draw_wall_rows(e, id, s);
        }
    }

    /// The Inspector while a point of the selected polygon, spline, road or wall is picked: that point's own rows alone (where it is, and
    /// its marks and values), not the line's, with a button back to the line's (user 2026-11-16: a click on a point still showed the
    /// whole spline's toggles). False when no point is picked (the selection's own Inspector then).
    fn inspect_point(&mut self, e: &mut Editor) -> bool {
        if self.placing.is_some() || self.drawing || e.selection.items().len() != 1 {
            return false;
        }

        let (Some(id), Some(s), Some(pt)) = (document_id(e), primary(e), self.poly_point) else { return false };
        if self.poly_point_line != Some(s) {
            return false;
        }
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return false };
        if !d.tile().is_polygon(s) || pt >= d.tile().tscene().polygon_points(s).len() {
            return false;
        }

        let name = d.tile().tscene().name(s);
        let kind = d.tile().tscene().type_of(s).to_owned();
        let title = format!("Point {pt} of {} ({kind})", if name.is_empty() { "the line" } else { &name });
        let back = "Back to the line's own rows (Esc, or a click on the line away from its points, does it too).";
        if styled::section(&title, &[(icons::X, "whole_line", back, true)]).is_some() {
            self.poly_point = None;
            return true;
        }

        if let Some(w) = d.tile().polygon_world_points(s).get(pt) {
            let u = d.tile().unit() as f32;
            gui::text(&format!("at x {:.2}  y {:.2}  z {:.2} m", w.x * u, w.y * u, w.z * u));
        }

        if d.is_spline(s) {
            styled::inspector_toggle_row(
                "spline_all",
                "All points",
                &mut self.spline_all,
                "The values below go to every point of the line (they show this point's); off: to this point alone.",
            );
            gui::text_disabled(if self.spline_all { "Edits go to every point" } else { "Edits go to this point" });
        }

        if !self.draw_point_rows(d, s, pt) {
            gui::text_disabled("Nothing to set per point: drag it to move it.");
        }

        true
    }

    /// One point's own rows (`pt` of the line `s`): a road's sharp mark and fence, a wall's sharp mark, a river's or road spline's values.
    /// False for a line whose points have none.
    fn draw_point_rows(&mut self, d: &mut TileDocument, s: usize, pt: usize) -> bool {
        let points = d.tile().tscene().polygon_points(s);
        let Some(&p) = points.get(pt) else { return false };
        if d.tile().is_road(s) {
            // A point turned at by 90 degrees or more is a corner whatever its mark.
            let mut sharp = d.tile().tscene().get(p, "sharp").is_some_and(|v| wce_tile::properties::parse_bool(&v));
            let (_, clicked) = styled::inspector_toggle_row(
                "road_point_sharp",
                "Sharp corner",
                &mut sharp,
                "A corner piece at this point instead of a bend. A turn of 90 degrees or more is a corner whatever the mark.",
            );
            gui::text_disabled(if sharp { "A corner piece" } else { "A bend" });
            if clicked {
                d.set_point_attribute(s, pt, "sharp", wce_tile::properties::format_bool(sharp));
            }

            self.draw_road_point_width(d, s, pt, p);
            if d.tile().lays_pieces() {
                self.draw_road_point_fence(d, s, pt, p);
            }

            true
        } else if d.tile().is_wall(s) {
            let mut sharp = d.tile().tscene().get(p, "sharp").is_some_and(|v| wce_tile::properties::parse_bool(&v));
            let (_, clicked) = styled::inspector_toggle_row(
                "wall_point_sharp",
                "Sharp corner",
                &mut sharp,
                "The wall turns at this point in a mitre instead of a curve.",
            );
            gui::text_disabled(if sharp { "A mitre" } else { "A curve" });
            if clicked {
                d.set_point_attribute(s, pt, "sharp", wce_tile::properties::format_bool(sharp));
            }

            true
        } else if d.is_spline(s) {
            let targets = if self.spline_all { (0..points.len()).collect::<Vec<_>>() } else { vec![pt] };
            self.spline_value_rows(d, s, pt, &targets)
        } else {
            false
        }
    }

    /// A road point's own fence (`road_fence`: a fence piece of the road's type, or none) and damage (`road_fence_damage`): they cover the
    /// fences nearest the point, halfway to its neighbours; unset, the road's settings hold there.
    fn draw_road_point_fence(&mut self, d: &mut TileDocument, road: usize, pt: usize, p: usize) {
        let own = d.tile().tscene().get(p, "road_fence").filter(|v| !v.trim().is_empty());
        let mut choices = d.tile().road_fence_choices(road);
        if let Some(o) = own.as_ref().filter(|o| *o != "none" && !choices.contains(o)) {
            choices.push(o.clone());
        }

        let preview = match own.as_deref() {
            None => "the road's".to_owned(),
            Some("none") => "none (a gap)".to_owned(),
            Some(o) => o.to_owned(),
        };
        let r = styled::inspector_row(
            "Fence",
            "The fence around this point, halfway to its neighbours: a fence piece of the road's type, none for a gap, or the road's. The road's Fences setting still says which sides have them.",
        );
        gui::set_next_item_width(r.width);
        if gui::begin_combo("##road_point_fence", &preview) {
            let mut pick = None;
            if gui::selectable("the road's", own.is_none(), 0) {
                pick = Some(String::new());
            }

            if gui::selectable("none (a gap)", own.as_deref() == Some("none"), 0) {
                pick = Some("none".to_owned());
            }

            for c in &choices {
                if gui::selectable(c, own.as_deref() == Some(c.as_str()), 0) {
                    pick = Some(c.clone());
                }
            }

            gui::end_combo();
            if let Some(v) = pick {
                d.set_point_attribute(road, pt, "road_fence", &v);
            }
        }

        let damage = d.tile().tscene().get(p, "road_fence_damage").and_then(|v| v.trim().parse::<f32>().ok());
        let road_value = d.tile().tscene().get(road, "road_fence_damage").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
        let mut on = damage.is_some();
        let (r, clicked) = styled::inspector_toggle_row(
            "road_point_damage",
            "Fence damage",
            &mut on,
            "Off: the road's fence damage. On: this point's, the chance each fence around it is destroyed.",
        );
        if let Some(saved) = damage.filter(|_| !clicked) {
            // Dragged as a draft, written once when let go (one undo entry, the road made again once).
            let mut v = self.road_damage_draft.filter(|d| d.0 == road && d.1 == pt).map_or(saved, |d| d.2);
            gui::set_next_item_width(r.width);
            if gui::slider_float("##road_point_damage_v", &mut v, 0.0, 1.0, "%.2f") {
                self.road_damage_draft = Some((road, pt, v));
            }

            if gui::is_item_deactivated_after_edit() {
                self.road_damage_draft = None;
                d.set_point_attribute(road, pt, "road_fence_damage", &wce_tile::ted_scene::format_number(f64::from(v)));
            }
        } else {
            gui::text_disabled(&format!("The road's, {road_value:.2}"));
        }

        if clicked {
            let value = if on { wce_tile::ted_scene::format_number(f64::from(road_value)) } else { String::new() };
            d.set_point_attribute(road, pt, "road_fence_damage", &value);
        }
    }

    /// A road point's own width (`road_width` on the point; unset: the road's): the road narrows or widens to it from its neighbours
    /// (`roads::sample_widths`), its terrain, pieces and fences with it.
    fn draw_road_point_width(&mut self, d: &mut TileDocument, road: usize, pt: usize, p: usize) {
        let own = d.tile().tscene().get(p, "road_width").and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0);
        let road_width = d.tile().tscene().get(road, "road_width").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(6.0);
        let mut on = own.is_some();
        let (r, clicked) = styled::inspector_toggle_row(
            "road_point_width",
            "Width",
            &mut on,
            "Off: the road's own width. On: this point's width; the road narrows or widens to it.",
        );
        if let Some(saved) = own.filter(|_| !clicked) {
            // Dragged as a draft, written once when let go (one undo entry, the road made again once).
            let mut v = self.road_width_draft.filter(|d| d.0 == road && d.1 == pt).map_or(saved, |d| d.2);
            gui::set_next_item_width(r.width);
            if gui::slider_float("##road_point_width_v", &mut v, 0.5, 40.0, "%.1f m") {
                self.road_width_draft = Some((road, pt, v));
            }

            if gui::is_item_deactivated_after_edit() {
                self.road_width_draft = None;
                d.set_point_attribute(road, pt, "road_width", &wce_tile::ted_scene::format_number(f64::from(v)));
            }
        } else {
            gui::text_disabled(&format!("The road's, {road_width:.1} m"));
        }

        if clicked {
            let value = if on { wce_tile::ted_scene::format_number(f64::from(road_width)) } else { String::new() };
            d.set_point_attribute(road, pt, "road_width", &value);
        }
    }

    /// The selected wall: its layout, and the selected point's corner mark.
    fn draw_wall_rows(&mut self, e: &mut Editor, id: DocumentId, wall: usize) {
        wce_foundation::wce_prof!("tile.inspector.wall_rows");
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let key = (id, wall, d.history().version(), d.tile().terrain_version());
        if self.wall_rows.as_ref().is_none_or(|(k, _)| *k != key) {
            let rows = d.tile().wall_layout(wall).map_or_else(Vec::new, |l| {
                let ps = wce_walls::pieces::pieces(&l.plan, l.profile);
                let (doors, skipped) = d.tile().wall_doors(&l, &ps);
                let (defences, defences_skipped) = wce_walls::pieces::defence_slots(&l.plan, l.profile);
                let mut rows = vec![
                    (wall_summary(&l), false),
                    (format!("{} piece(s), {} door section(s), {} tower(s) / bastion(s)", ps.len(), doors.len(), defences.len()), false),
                ];
                rows.extend(l.plan.warnings.iter().chain(&skipped).chain(&defences_skipped).map(|w| (w.clone(), true)));
                rows
            });
            self.wall_rows = Some((key, rows));
        }

        for (text, warning) in self.wall_rows.as_ref().map(|(_, r)| r.as_slice()).unwrap_or_default() {
            if *warning {
                gui::push_text_wrap_pos(0.0);
                gui::text_colored(theme::warning(), &format!("{}  {text}", icons::TRIANGLE_ALERT));
                gui::pop_text_wrap_pos();
            } else {
                gui::text(text);
            }
        }
    }

    /// A spline's own actions: *Level the ground* along it, *Flip direction* (a river has its own *Reverse river* in its panel). The
    /// message of the one clicked (and whether it is an error), for the status line.
    fn spline_line_actions(&mut self, d: &mut TileDocument, s: usize) -> Option<(String, bool)> {
        let river = d.tile().tscene().type_of(s) == "SplineRiverInstance";
        let avail = gui::content_region_avail().x;
        let width = if river { avail } else { (avail - gui::item_spacing().x) * 0.5 };
        if styled::wide_button(&format!("{}  Level the ground", icons::RULER), width, true, crate::actions::LEVEL_ALONG_TIP) {
            return Some(
                d.level_along(s, &self.brushes.brush)
                    .map_or_else(|why| (why, true), |n| (format!("ground levelled along the spline: {n} dabs"), false)),
            );
        }

        if river {
            return None;
        }

        gui::same_line();
        let flip = styled::wide_button(
            &format!("{}  Flip direction", icons::REPEAT),
            width,
            true,
            "Reverses the spline: a road runs the other way. The points keep their places and values in the other order; one undo step.",
        );
        flip.then(|| d.flip_spline(s).map_or_else(|why| (why, true), |()| ("flipped: the spline runs the other way".to_owned(), false)))
    }

    /// A river point's own shore (its reeds, stones, decals and cliff banks over the river's, from halfway to the point before to
    /// halfway to the one after): `shown`'s, edited into `targets`, one undo entry each.
    fn river_point_shore_rows(&mut self, d: &mut TileDocument, s: usize, shown: usize, targets: &[usize]) {
        use wce_tile_editor::tile_document::river_cliffs::{CLIFF_ATTR, CLIFF_MARKS};
        use wce_tile_editor::tile_document::river_point_shores::POINT_AMOUNT_ATTRS;
        gui::separator_text("Shore at this point");
        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The shore from halfway to the previous point to halfway to the next: as the river's Shores section, or set here. A value \
                 set here stays when the river's shore is varied again.",
            );
        }

        let t = d.tile();
        let random = t.river_point_random(s, shown);
        let amounts = wce_tile::shores::AMOUNTS.map(|a| a.0);
        let sc = t.tscene();
        let river_amount = |attr: &str| {
            let default = if attr == wce_tile_editor::tile_document::shores::RAPIDS_ATTR { "none" } else { "some" };
            sc.get(s, attr).unwrap_or_else(|| default.to_owned())
        };
        let mut rows: Vec<(&str, &str, Option<&str>, String, Vec<&str>)> = vec![];
        for (attr, label) in POINT_AMOUNT_ATTRS.into_iter().zip(["Reeds", "Stones", "Shore decals", "Bed decals", "Rapids"]) {
            rows.push((attr, label, t.river_point_amount(s, shown, attr), river_amount(attr), amounts.to_vec()));
        }

        let sides = t.river_point_cliff_sides(s, shown);
        let effective = match sides.as_slice() {
            [] => "none",
            [a] if *a > 0.0 => "left",
            [_] => "right",
            _ => "both",
        };
        rows.push((CLIFF_ATTR, "Cliffs", t.river_point_cliff(s, shown), effective.to_owned(), CLIFF_MARKS.to_vec()));
        // A combo, not segmented chips: "as the river" (with the river's value) makes five choices.
        for (attr, label, own, river, values) in rows {
            let mut names = vec![format!("as the river ({river})")];
            names.extend(values.iter().map(|v| (*v).to_owned()));
            let mut idx = own.and_then(|o| values.iter().position(|v| *v == o)).map_or(0, |i| i as i32 + 1);
            let before = idx;
            let labels = names.iter().map(String::as_str).collect::<Vec<_>>();
            let shown_label = if random && own.is_some() { format!("{label} (varied)") } else { label.to_owned() };
            let tip = match attr {
                CLIFF_ATTR => {
                    "Rock cliffs along the left or right bank (as the river runs), or both, the ground behind raised to their top. \
                     Neighbouring points' cliffs on one side join into one."
                }
                a if a == wce_tile_editor::tile_document::shores::RAPIDS_ATTR => {
                    "Rapids here: big rocks out on the water, alone or in clumps, splashing."
                }
                _ => "How much of it the shore has here.",
            };
            let r = styled::inspector_row(&shown_label, tip);
            gui::set_next_item_width(r.width);
            gui::combo(&format!("##point_shore_{attr}"), &mut idx, &labels);
            if gui::is_item_hovered() {
                gui::set_tooltip(tip);
            }

            if idx != before {
                let value = (idx > 0).then(|| values[(idx - 1) as usize]);
                let name = if attr == CLIFF_ATTR { "Point cliff bank" } else { "Point shore" };
                d.set_river_point_shore(s, targets, attr, value, name);
            }
        }
    }

    /// A river point's waterfall: its drop (metres; 0: none), set into `targets` when the drag ends (one undo entry).
    fn river_point_falls_row(&mut self, d: &mut TileDocument, s: usize, shown: usize, targets: &[usize]) {
        gui::separator_text("Waterfall at this point");
        let current = d.tile().river_point_falls(s, shown) as f32;
        let mut v = self.falls_drag.unwrap_or(current);
        let tip = "How far the water falls at this point (0: no waterfall); the river after it runs that much lower. Draws the falling \
                   water, a rocky lip and a pool at its foot, and turns the river's terrain patch on.";
        let r = styled::inspector_row("Drop", tip);
        gui::set_next_item_width(r.width);
        let format = if v > 0.0 { "%.1f m" } else { "none" };
        if gui::drag_float("##river_falls", &mut v, 0.05, 0.0, 60.0, format) {
            self.falls_drag = Some(v.max(0.0));
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }

        if gui::is_item_deactivated_after_edit()
            && let Some(v) = self.falls_drag.take()
        {
            d.set_river_falls(s, targets, (v > 0.0).then_some(f64::from(v)));
        }

        let falls = d.tile().river_falls(s);
        if !falls.is_empty() {
            gui::text_disabled(&format!(
                "{} waterfall(s) on the river: {}",
                falls.len(),
                falls.iter().map(|f| format!("{:.1} m", f.drop())).collect::<Vec<_>>().join(", ")
            ));
        }
    }

    /// A spline's per-point values (a river's width, foam, flow...): `shown`'s, edited into `targets`. False when its kind has none.
    fn spline_value_rows(&mut self, d: &mut TileDocument, s: usize, shown: usize, targets: &[usize]) -> bool {
        let points = d.tile().tscene().polygon_points(s);
        let kind = d.tile().tscene().type_of(s).to_owned();
        if kind == "SplineRiverInstance" && d.tile().lays_pieces() {
            self.river_point_shore_rows(d, s, shown, targets);
            self.river_point_falls_row(d, s, shown, targets);
        }

        let Some(t) = wce_tile::instance_templates::template(&kind) else { return false };
        let river = kind == "SplineRiverInstance";
        // An Attila battle river's foam, flow and fade are drawn by the editor's river shader (a movie pack): on the rivers the editor
        // made, and on any other once one of them is edited (`set_spline_value` marks it); Rome 2's and the campaign map's water draws
        // them on its own (user 2026-11-28: they stayed greyed out on a kit river).
        let editors = river && !d.tile().river_point_values_drawn();
        let mut any = false;
        for &(attr, _) in t.point_attrs.iter().filter(|(a, _)| !matches!(*a, "position" | "controlIn" | "controlOut")) {
            any = true;
            let label = point_value_label(attr);
            // A river's value nothing reads, shown greyed out with why (user 2026-11-28: they seemed to do nothing).
            let unused = river
                && match attr {
                    "terrain_offset" => Some(
                        "TEd's height of the point over the ground when TEd placed it. The game takes a river's height from its points, \
                         so this changes nothing; it is kept as TEd stores it.",
                    ),
                    _ => None,
                }
                .inspect(|why| {
                    let sc = d.tile().tscene();
                    let v = sc.get(points[shown], attr).unwrap_or_default();
                    styled::inspector_row(&label, why);
                    gui::text_disabled(&format!("{}  (unused)", v.trim()));
                    if gui::is_item_hovered() {
                        gui::set_tooltip(why);
                    }
                })
                .is_some();
            if unused {
                continue;
            }

            // A river whose flow follows its widths: the point's flow is the river's (shown, not edited here).
            if river
                && attr == "flow_speed"
                && let Some(flows) = wce_tile::river_files::width_flows(d.tile().tscene(), s)
            {
                let why = "The river's flow follows its widths (its panel's Flow): narrower points flow faster. Untick it there to set \
                           each point's by hand.";
                styled::inspector_row(&label, why);
                gui::text_disabled(&format!("{:.2}  (from the width)", flows.get(shown).copied().unwrap_or_default()));
                if gui::is_item_hovered() {
                    gui::set_tooltip(why);
                }

                continue;
            }

            let how = match attr {
                "foam_amount" if editors => "Foam on the water, 0 to 1 (TEd's default 0.1 shows almost none), more in the shallows.",
                "flow_speed" if editors => "How fast the ripples run down the river: 0.5 as the game's own, 0 still, negative upstream.",
                "alpha_fade" if editors => "The water fades into the bed under it as this goes to 0 (a river's ends).",
                _ => "",
            };
            let tip = if how.is_empty() {
                "This point's value, as TEd stores it. Drag or Ctrl+click to type.".to_owned()
            } else {
                format!(
                    "{how} Drawn in Attila battles only with the editor's river shader pack; editing it marks the river for that shader."
                )
            };
            let r = styled::inspector_row(&label, &tip);
            let sc = d.tile().tscene();
            let mut v = sc.get(points[shown], attr).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
            let speed = if matches!(attr, "width" | "terrain_offset") { 0.1 } else { 0.01 };
            gui::set_next_item_width(r.width);
            let changed = gui::drag_float(&format!("##{attr}"), &mut v, speed, 0.0, 0.0, "%g");
            if gui::is_item_activated() {
                self.value_gesture = d.next_gesture();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&tip);
            }

            if changed {
                d.set_spline_value(s, targets, attr, &wce_tile::ted_scene::format_general(f64::from(v)), self.value_gesture);
            }

            if gui::is_item_deactivated() {
                d.history_mut().break_merge();
            }
        }

        any
    }
}

/// A spline point value's row label: the known attributes by name, any other its attribute name in sentence case.
fn point_value_label(attr: &str) -> String {
    match attr {
        "foam_amount" => "Foam".to_owned(),
        "flow_speed" => "Flow speed".to_owned(),
        "alpha_fade" => "Fade".to_owned(),
        "width" => "Width".to_owned(),
        "terrain_offset" => "Terrain offset".to_owned(),
        _ => {
            let words = attr.replace('_', " ");
            let mut c = words.chars();
            c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
        }
    }
}

/// The Tiles panel's rows of a source, by their keys. In a game whose every tile is one folder (`GameFeatures::tile_variations`) that folder
/// is the tile's key, and there are no variations to choose from.
fn browser_rows(e: &Editor, mut rows: Vec<wce_formats::tile_index::TileIndexEntry>) -> Arc<Vec<wce_formats::tile_index::TileIndexEntry>> {
    let one_folder = !e.game().features.tile_variations;
    for en in &mut rows {
        if one_folder && let Some(v) = en.variations.drain(..).next() {
            en.key = format!("{}/{}", en.key, wce_formats::tile_entry::normalize_location(&v));
        }

        // The packs' have no entry file to be named by.
        if en.name.is_empty() {
            en.name = en.key.trim_start_matches(&format!("terrain/tiles/{}/", en.kind)).replace('/', "_");
        }
    }

    rows.sort_by(|a, b| a.key.cmp(&b.key));
    Arc::new(rows)
}

/// A tile's location in its kind's folder, as the Tiles panel lists it.
fn listed_location(en: &wce_formats::tile_index::TileIndexEntry) -> &str {
    en.key.strip_prefix(&format!("terrain/tiles/{}/", en.kind)).unwrap_or(&en.key)
}

/// The Tiles panel's texts about the selected tile: its name, and what stands beside it. Without variations the name is the tile's folder:
/// it holds the set's name already, and the other text stands below it.
fn selected_tile_texts(en: &wce_formats::tile_index::TileIndexEntry, variations: bool) -> (&str, String) {
    let about = format!(
        "{} x {} cells ({} x {} m), {} links, {} link targets",
        en.width,
        en.height,
        // A battle tile's cell: 128 scene units, 256 of the game's metres.
        en.width * 256,
        en.height * 256,
        en.links,
        en.targets,
    );
    if variations { (en.name.as_str(), format!("{}, {about}", en.tile_set)) } else { (listed_location(en), about) }
}

/// A browser row matches when every word is in its location, file name, set or variation names, in any case.
/// A row of the Tiles panel: the tile's colour, its location, size and variations (and `note`), a package when it is an extracted tile, and
/// its star on the right. Returns whether the row was clicked, double-clicked, and whether the star was.
fn tile_row(
    en: &wce_formats::tile_index::TileIndexEntry,
    selected: bool,
    favourite: bool,
    note: &str,
    extracted: bool,
    combined: bool,
) -> (bool, bool, bool) {
    gui::color_swatch("##c", [en.red / 255.0, en.green / 255.0, en.blue / 255.0, 1.0], gui::v2(12.0, 12.0));
    gui::same_line();
    let shown = listed_location(en);
    // A combined project: the layers icon before its name (seen however narrow the panel), its variations "in one".
    let (lead, vars) = match (combined, en.variations.len()) {
        (true, n) => (format!("{} ", icons::LAYERS), format!("  {n}v in one")),
        (false, n) if n > 1 => (String::new(), format!("  +{n}v")),
        _ => (String::new(), String::new()),
    };
    let width = (gui::content_region_avail().x - gui::frame_height_with_spacing()).max(10.0);
    let mark = if extracted { format!("  {}", icons::PACKAGE) } else { String::new() };
    let clicked = gui::selectable_sized(
        &format!("{lead}{shown}  {}x{}{vars}{note}{mark}", en.width, en.height),
        selected,
        gui::SELECTABLE_ALLOW_DOUBLE_CLICK,
        gui::v2(width, 0.0),
    );
    if gui::is_item_hovered() {
        match (combined, extracted) {
            (true, true) => gui::set_tooltip(&format!(
                "A combined project: its {} variations ({}) in one, worked on together. Extracted from the game's packs.",
                en.variations.len(),
                en.variations.join(", ")
            )),
            (true, false) => gui::set_tooltip(&format!(
                "A combined project: its {} variations ({}) in one, worked on together.",
                en.variations.len(),
                en.variations.join(", ")
            )),
            (false, true) => gui::set_tooltip("Extracted from the game's packs."),
            (false, false) => {}
        }
    }

    let double = clicked && gui::is_mouse_double_clicked(0);
    gui::same_line();
    gui::push_style_color(gui::COL_BUTTON, theme::v4([0.0; 4]));
    gui::push_style_color(
        gui::COL_TEXT,
        theme::v4(if favourite { theme::palette().highlight } else { theme::mix(theme::dim(), theme::palette_background(), 0.4) }),
    );
    let starred = gui::small_button(&format!("{}##star", icons::STAR));
    gui::pop_style_color(2);
    if gui::is_item_hovered() {
        gui::set_tooltip(if favourite { "Remove from the favourites" } else { "Add to the favourites" });
    }

    (clicked, double, starred)
}

pub(crate) fn matches_words(en: &wce_formats::tile_index::TileIndexEntry, words: &[String]) -> bool {
    let mut hay = format!("{} {} {}", en.key, en.name, en.tile_set);
    for v in &en.variations {
        hay += " ";
        hay += v;
    }

    let hay = hay.to_lowercase();
    words.iter().all(|w| hay.contains(&w.to_lowercase()))
}

/// The instance type whose markers are the VFX boxes.
const VFX_TYPE: &str = "VFXInstance";

/// Shows or hides the VFX boxes (the VFXInstance markers; the effects still play) of the open tile, and keeps it in the settings for the next
/// tiles. The same switch as the type's eye in the Scene panel.
pub fn set_vfx_boxes(e: &mut Editor, on: bool) {
    if let Some(d) = document(e) {
        let t = d.tile_mut();
        if on {
            t.display_mut().hidden_types.remove(VFX_TYPE);
        } else {
            t.display_mut().hidden_types.insert(VFX_TYPE.to_owned());
        }

        t.display_changed();
    }

    e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.show_vfx_boxes = on);
}

/// Draws the sea with a battle wind's waves and whitecaps, and keeps it in the settings.
pub fn set_sea_state(e: &mut Editor, key: &str) {
    if let Some(r) = e.renderer() {
        r.settings.sea_state = key.to_owned();
    }

    e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.sea_state = key.to_owned());
}

/// Draws the leaves near the camera even if a mod's shaders cut them, or not, and keeps it in the settings.
pub fn set_near_leaves(e: &mut Editor, on: bool) {
    if let Some(r) = e.renderer() {
        r.settings.near_leaves = on;
    }

    e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.near_leaves = on);
}

/// The Tile tool's keys (Settings > Shortcuts).
const SHORTCUTS: &[wce_editor::shortcuts::Action] = {
    use wce_editor::shortcuts::{Action, Scope};
    const fn a(id: &'static str, group: &'static str, label: &'static str, defaults: &'static [&'static str]) -> Action {
        Action { id, scope: Scope::Tool("tile"), group, label, defaults, held: false }
    }

    &[
        a("tile.cancel", "Tile", "Cancel: stop placing, drawing, grabbing or box select; back to Select", &["Escape"]),
        a("tile.grab", "Tile", "Grab on the ground", &["G"]),
        a("tile.box_select", "Tile", "Box select", &["B"]),
        a("tile.delete", "Tile", "Delete", &["Delete"]),
        a("tile.rename", "Tile", "Rename (Scene tree)", &["F2"]),
        a("tile.duplicate", "Tile", "Duplicate in place (or Shift + drag the gizmo)", &[]),
        a("tile.flip", "Tile", "Flip the selection across a plane...", &["Ctrl+Shift+F"]),
        a("tile.turn", "Tile", "Turn the selection by the rotate step", &["Ctrl+R"]),
        a("tile.turn_back", "Tile", "Turn the selection back by the rotate step", &["Ctrl+Shift+R"]),
        a("tile.group", "Tile", "Group", &["Ctrl+G"]),
        a("tile.ungroup", "Tile", "Ungroup", &["Ctrl+U"]),
        a("tile.copy", "Tile", "Copy", &["Ctrl+C"]),
        a("tile.cut", "Tile", "Cut", &["Ctrl+X"]),
        a("tile.paste", "Tile", "Paste at the mouse", &["Ctrl+V"]),
        a("tile.paste_in_place", "Tile", "Paste in place", &["Ctrl+Shift+V"]),
        a("tile.quick_add", "Tile", "Add here... (the quick-add popup)", &["Space"]),
        Action {
            id: crate::eyedropper::EYEDROPPER,
            scope: Scope::Tool("tile"),
            group: "Tile",
            label: "Eyedropper (held, then click): what is under the cursor becomes what is placed, or the brush's ground",
            defaults: &["I"],
            held: true,
        },
        a("tile.screenshot", "Tile", "Screenshot of the viewport", &["F12"]),
        a("tile.launch_quick", "Tile", "Launch in game (Quick): the variation's last battle setup again", &["F5"]),
        a("tile.launch_dialog", "Tile", "Launch in game...: set the battle up first", &["Ctrl+F5"]),
        a("tile.turn_placing", "Tile: placing and drawing", "Turn what is placed", &["R"]),
        a("tile.turn_placing_back", "Tile: placing and drawing", "Turn what is placed back", &["Shift+R"]),
        a(
            "tile.finish_drawing",
            "Tile: placing and drawing",
            "Finish drawing (an open line; a closed shape: also a click on its first point)",
            &["Enter", "MouseMiddle"],
        ),
        a("tile.grab_raise", "Tile: grabbing", "Raise along the ground's normal (0.25 m)", &["PageUp"]),
        a("tile.grab_lower", "Tile: grabbing", "Lower along the ground's normal (0.25 m)", &["PageDown"]),
        a("tile.grab_raise_more", "Tile: grabbing", "Raise along the ground's normal (1 m)", &["Shift+PageUp"]),
        a("tile.grab_lower_more", "Tile: grabbing", "Lower along the ground's normal (1 m)", &["Shift+PageDown"]),
        // The brushes (the mode strip's Sculpt and Paint chips), no keys until one is set (Settings > Shortcuts); each id is `tile.brush.`
        // and the mode's name (`MODE_NAMES`, `BRUSH_SHORTCUTS`).
        a("tile.brush.raise", "Tile: brushes", "Sculpt: Raise (again: back to selecting)", &[]),
        a("tile.brush.lower", "Tile: brushes", "Sculpt: Lower", &[]),
        a("tile.brush.smooth", "Tile: brushes", "Sculpt: Smooth", &[]),
        a("tile.brush.flatten", "Tile: brushes", "Sculpt: Flatten", &[]),
        a("tile.brush.level", "Tile: brushes", "Sculpt: Level", &[]),
        a("tile.brush.noise", "Tile: brushes", "Sculpt: Noise", &[]),
        a("tile.brush.stamp", "Tile: brushes", "Sculpt: Stamp", &[]),
        a("tile.brush.terrace", "Tile: brushes", "Sculpt: Terrace", &[]),
        a("tile.brush.pinch", "Tile: brushes", "Sculpt: Pinch", &[]),
        a("tile.brush.paint", "Tile: brushes", "Paint: Ground textures", &[]),
        a("tile.brush.smooth_textures", "Tile: brushes", "Paint: Smooth textures", &[]),
        a("tile.brush.ground", "Tile: brushes", "Paint: Ground types", &[]),
    ]
};

/// How big a ground texture's picture is made, and shown in its list (pixels).
const GROUND_THUMB: u32 = 64;
const GROUND_ROW: f32 = 32.0;

/// A row of the ground texture groups' list: the picture and the name. True when clicked.
fn ground_group_row(name: &str, on: bool, thumb: Option<u64>) -> bool {
    let clicked = gui::selectable_sized(&format!("##{name}"), on, 0, gui::v2(0.0, GROUND_ROW));
    let (lo, _) = gui::item_rect();
    if let Some(id) = thumb {
        gui::set_cursor_screen_pos(lo);
        gui::image(id, gui::v2(GROUND_ROW, GROUND_ROW));
    }

    gui::set_cursor_screen_pos(gui::v2(lo.x + GROUND_ROW + gui::item_spacing().x, lo.y + (GROUND_ROW - gui::text_line_height()) * 0.5));
    gui::text(name);

    // The next row starts under the picture, not under the name.
    gui::set_cursor_screen_pos(gui::v2(lo.x, lo.y + GROUND_ROW));
    gui::dummy(gui::v2(0.0, 0.0));
    clicked
}

/// Metres within which a procedural road's point snaps to a road link (or the snap tolerance, when more).
pub(crate) const ROAD_LINK_REACH: f32 = 12.0;

/// How far along the edge from a river link's middle a river's end still goes onto it, metres: half a cell, its target cell's side.
const RIVER_LINK_ALONG: f32 = 64.0;

/// How far over a river's water a kit bridge snapped onto it is placed (metres; the kit's river crossings' `bridge_wood_complete`).
const BRIDGE_OVER_WATER_M: f32 = 1.0;

/// The type of a river.
const RIVER: &str = "SplineRiverInstance";

impl TileTool {
    /// A press in the viewport (no flip under way): ends a grab, starts a gesture (a stroke, a handle's drag, Alt rotation), places or draws.
    fn on_press(&mut self, e: &mut Editor, ev: &ViewportEvent, id: DocumentId, ray: Option<(Float3, Float3)>) -> bool {
        self.on_hover(e, ev);
        if self.grabbing() {
            self.end_grab(e, true);
            return true;
        }

        // The area brush (a closed shape painted, or the selected one's shape) grows an area or makes one (Ctrl: takes away).
        if self.area_painting(e) {
            if self.terrain_hit {
                self.begin_area_stroke(e, ev.ctrl);
            }

            return true;
        }

        if self.drawing {
            // A closed shape closes on its first point: that click finishes it.
            if self.closes_drawing(e, ev) {
                self.finish_drawing(e);
            } else if self.terrain_hit {
                self.draw_pts.push(self.road_link_hit.unwrap_or(self.cursor));

                // A road or a river ends at a tile link it is drawn onto (not its first point: it may start there).
                if self.ends_at_link(self.road_link_hit.is_some() && self.road_link_is_link) {
                    self.finish_drawing(e);
                    return true;
                }

                // An angle finder is done at its third point.
                if self.draw_pts.len() == 3 && self.draft.as_ref().is_some_and(|d| d.kind == wce_tile_editor::tile_document::ANGLE_FINDER) {
                    self.finish_drawing(e);
                }
            }

            return true;
        }

        // The vegetation brush paints (Ctrl: takes away) instead of placing one.
        if self.painting_trees(e) {
            if self.terrain_hit {
                self.begin_stroke(e, ev.ctrl);
            }

            return true;
        }

        if let Some(placing) = self.placing.clone() {
            if self.terrain_hit || self.raising.is_some() {
                let _ = placing;
                self.status = self.place_at(e, self.cursor).unwrap_or_else(|err| err);
            }

            return true;
        }

        // Ctrl + Alt + a left drag on a selection grows or shrinks it (each item about its own place, as the Scale gizmo).
        if ev.alt && ev.ctrl && self.mode == TileMode::Select && self.alt_scale_begin(e, ev.x) {
            return true;
        }

        // Alt + a click on the selected polygon or spline: on a point removes it, near an edge inserts one.
        if ev.alt && self.mode == TileMode::Select && self.alt_point_edit(e, ray) {
            return true;
        }

        // Alt + a left drag on a selection turns it in place (around its centre).
        if ev.alt && self.mode == TileMode::Select && self.alt_rotate_begin(e, ev.x) {
            return true;
        }

        if self.mode.brush().is_some() {
            // Ctrl erases a paint brush; with Shift it is the straight stroke instead.
            self.paint_erase = ev.ctrl && !ev.shift;
            let kind = self.brush_kind().expect("a brush mode");
            self.brushes.turn_by_chance(|| self.random.unit());
            let dt = e.clock.dt();
            let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
            if self.terrain_hit && d.project().has_height() {
                // Ctrl + Shift + a click: a straight stroke from where the last one ended to here, as Shift + a click in Substance
                // Painter (Shift alone smooths, as in TEd: `shift_smooth`; a stamp is a click).
                let from = self.last_stroke_end.filter(|&(doc, _)| doc == id).map(|(_, p)| p);
                if let (true, Some(from), false) = (ev.shift && ev.ctrl, from, self.mode == TileMode::Stamp) {
                    let to = self.cursor;
                    let n = d.stroke_line(kind, (from.x, from.z), (to.x, to.z), &self.stroke_brush());
                    self.last_stroke_end = Some((id, to));
                    self.status = format!(
                        "a straight stroke of {n} dabs, {:.1} m (Ctrl + Shift + click: on from here)",
                        (to.x - from.x).hypot(to.z - from.z) * d.tile().unit() as f32
                    );
                    return true;
                }

                self.gesture = Some(Gesture::TerrainStroke);
                self.last_stroke_end = Some((id, self.cursor));
                self.stroke_dir = None;
                d.brush_step(kind, self.cursor.x, self.cursor.z, self.stroke_brush(), dt);

                // A stamp is one click.
                if self.mode == TileMode::Stamp {
                    d.end_stroke();
                    self.gesture = None;
                }
            }

            return true;
        }

        // The selected river's fords: a press on the river draws a new one (Draw ford), on a ford's handle drags it.
        if self.mode == TileMode::Select && self.begin_ford_gesture(e, id, ray) {
            return true;
        }

        // Select mode: a point light's radius handle starts a drag of the radius.
        let sel = primary(e);
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if let (Some((o, dir)), Some(sel)) = (ray, sel)
            && let Some((k, r)) = d.tile().light_radius_handle(sel)
            && handle_under_ray(d.tile().shown_point(k), o, dir).is_some()
        {
            let c = d.tile().shown_point(d.tile().world_position(sel));
            let grab = light_plane_distance(c, o, dir).map_or(0.0, |at| r - at);
            self.gesture = Some(Gesture::LightRadius { light: sel, grab, gesture: d.next_gesture() });
            return true;
        }

        // A civilian shelter's target handle starts a drag of the target over the ground.
        if let (Some((o, dir)), Some(sel)) = (ray, sel)
            && let Some(k) = d.tile().shelter_target(sel)
            && handle_under_ray(d.tile().shown_point(Float3::new(k.x, k.y + 0.3, k.z)), o, dir).is_some()
        {
            self.gesture = Some(Gesture::ShelterTarget { shelter: sel, gesture: d.next_gesture() });
            return true;
        }

        // A polygon point handle starts a drag, shift + click near an edge inserts a point.
        let (Some((o, dir)), Some(sel)) = (ray, sel.filter(|&s| d.tile().is_polygon(s))) else { return false };
        let pts = d.tile().polygon_display_points(sel);
        let spline = d.is_spline(sel);
        let near = |c: Float3| handle_under_ray(d.tile().shown_point(c), o, dir);

        // A river's width handles (an edge of its water at each point) before its spline's.
        {
            let mut best: Option<(usize, f32)> = None;
            for (i, (q, a, b)) in d.tile().river_width_handles(sel).into_iter().enumerate() {
                for k in [a, b] {
                    if let Some(t) = near(Float3::new(k.x, q.y + 0.4, k.z)).filter(|&t| best.is_none_or(|b| t < b.1)) {
                        best = Some((i, t));
                    }
                }
            }

            if let Some((i, _)) = best {
                self.poly_point = Some(i);
                self.poly_point_line = Some(sel);
                self.gesture = Some(Gesture::RiverWidth { river: sel, point: i, gesture: d.next_gesture() });
                return true;
            }
        }

        // A spline's handles (drawn at their point's height) before its points; the procedural roads' and walls' too.
        if d.has_handles(sel) {
            let mut best = None;
            let mut best_t = 1e30f32;
            for (i, (hin, hout)) in d.tile().spline_world_handles(sel).into_iter().enumerate() {
                for (h, out) in [(hin, false), (hout, true)] {
                    let Some(y) = pts.get(i).map(|p| p.y) else { continue };
                    if let Some(t) = h.and_then(|h| near(Float3::new(h.x, y + 0.4, h.z))).filter(|&t| t < best_t) {
                        best_t = t;
                        best = Some((i, out));
                    }
                }
            }

            if let Some((i, out)) = best {
                self.poly_point = Some(i);
                self.poly_point_line = Some(sel);
                let grab = Float3::default();
                self.gesture =
                    Some(Gesture::Point { handle: Some(out), gesture: d.next_gesture(), press: (ev.x, ev.y), moving: false, grab });
                return true;
            }
        }

        let best = nearest_handle(pts.iter().map(|&p| d.tile().shown_point(p)), o, dir);
        if let Some(i) = best {
            self.poly_point = best;
            self.poly_point_line = Some(sel);
            // Where the point is less where the mouse is on the ground: a drag keeps it so.
            let at = pts.get(i).copied().unwrap_or(self.cursor);
            let grab = Float3::new(at.x - self.cursor.x, 0.0, at.z - self.cursor.z);
            self.gesture = Some(Gesture::Point { handle: None, gesture: d.next_gesture(), press: (ev.x, ev.y), moving: false, grab });
            return true;
        }

        if ev.shift && self.terrain_hit {
            let closed = if spline {
                d.tile().tscene().get(sel, "closed").is_some_and(|v| v == "1")
            } else {
                d.tile().tscene().get(sel, "polygon_closed").is_none_or(|v| v != "0")
            };

            let mut at = 0;
            let mut at_t = 0.5;
            let mut bd = 1e30f32;
            let cur = self.cursor;
            for i in 0..pts.len() {
                if i + 1 == pts.len() && !closed {
                    break;
                }

                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                let (abx, abz) = (b.x - a.x, b.z - a.z);
                let l2 = abx * abx + abz * abz;
                let t = if l2 > 1e-6 { (((cur.x - a.x) * abx + (cur.z - a.z) * abz) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let (dx, dz) = (a.x + abx * t - cur.x, a.z + abz * t - cur.z);
                let dd = dx * dx + dz * dz;
                if dd < bd {
                    bd = dd;
                    at = i;
                    at_t = t;
                }
            }

            // Beyond an end of an open spline, it grows there.
            let (op, index, new_point) = match (spline && !closed, at_t) {
                (true, t) if t <= 0.0 && at == 0 => ("prepend", 0, 0),
                (true, t) if t >= 1.0 && at + 2 == pts.len() => ("insert", at + 1, at + 2),
                _ => ("insert", at, at + 1),
            };

            if d.polygon_point(sel, op, index, cur, 0).is_ok() {
                self.poly_point = Some(new_point);
                self.poly_point_line = Some(sel);
                self.status = "point inserted".to_owned();
            }

            return true;
        }

        false
    }

    /// A drag in the viewport: the gesture under way goes on; none, the camera's (false).
    fn on_drag(&mut self, e: &mut Editor, ev: &ViewportEvent, id: DocumentId, ray: Option<(Float3, Float3)>) -> bool {
        match self.gesture {
            Some(Gesture::AltRotate(_)) => self.alt_rotate_drag(e, ev.x, ev.shift),
            Some(Gesture::AltScale(_)) => self.alt_scale_drag(e, ev.x, ev.shift),
            Some(Gesture::VegStroke(_)) => {
                self.on_hover(e, ev);
                if self.terrain_hit {
                    self.dab(e);
                }
            }

            Some(Gesture::AreaStroke) => {
                self.on_hover(e, ev);
                if self.terrain_hit {
                    self.area_dab(e);
                }
            }

            Some(Gesture::TerrainStroke) => {
                self.on_hover(e, ev);
                let dt = e.clock.dt();
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                self.brushes.turn_by_chance(|| self.random.unit());
                if let (true, Some(kind)) = (self.terrain_hit, self.brush_kind()) {
                    // The direction from the dab before (kept while the mouse has not moved).
                    if let Some((_, last)) = self.last_stroke_end.filter(|&(doc, _)| doc == id) {
                        let dir = [self.cursor.x - last.x, self.cursor.z - last.z];
                        if dir[0].hypot(dir[1]) > 1e-3 {
                            self.stroke_dir = Some(dir);
                        }
                    }

                    d.brush_step(kind, self.cursor.x, self.cursor.z, self.stroke_brush(), dt);
                    self.last_stroke_end = Some((id, self.cursor));
                }
            }

            Some(Gesture::ShelterTarget { shelter, gesture }) => {
                self.on_hover(e, ev);
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                if self.terrain_hit {
                    d.set_shelter_target(shelter, self.cursor, gesture);
                }
            }

            Some(Gesture::LightRadius { light, grab, gesture }) => {
                // The radius: how far from the light, across, the mouse ray meets the light's horizontal plane.
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                let c = d.tile().shown_point(d.tile().world_position(light));
                if let Some(at) = ray.and_then(|(o, dir)| light_plane_distance(c, o, dir)) {
                    d.set_light_radius(light, at + grab, gesture);
                }
            }

            Some(Gesture::Ford { river, index, part, anchor, gesture, .. }) => {
                self.on_hover(e, ev);
                let (x, z) = (self.cursor.x, self.cursor.z);
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                if let (true, Some((along, _))) = (self.terrain_hit, d.river_along_at(river, x, z)) {
                    match anchor {
                        Some(a) => d.place_ford(river, index, a, along, gesture),
                        None => d.move_ford_part(river, index, part, along, gesture),
                    }
                }
            }

            Some(Gesture::RiverWidth { river, point, gesture }) => {
                self.on_hover(e, ev);
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                if self.terrain_hit
                    && let Some(&(q, a, _)) = d.tile().river_width_handles(river).get(point)
                {
                    // Across the river at the point: the mouse's distance from it that way, either side.
                    let (nx, nz) = (a.x - q.x, a.z - q.z);
                    let len = nx.hypot(nz).max(1e-6);
                    let across = ((self.cursor.x - q.x) * nx + (self.cursor.z - q.z) * nz).abs() / len;
                    d.set_river_point_width(river, point, f64::from(across) * 2.0, gesture);
                }
            }

            Some(Gesture::Point { handle, gesture, press, moving, grab }) => {
                self.on_hover(e, ev);
                // A click, not a drag yet: the point stays where it is.
                if !moving {
                    let (dx, dy) = (ev.x - press.0, ev.y - press.1);
                    if dx * dx + dy * dy < crate::gesture::POINT_DRAG_PIXELS * crate::gesture::POINT_DRAG_PIXELS {
                        return true;
                    }

                    if let Some(Gesture::Point { moving, .. }) = &mut self.gesture {
                        *moving = true;
                    }
                }

                let target =
                    self.road_link_hit.unwrap_or_else(|| Float3::new(self.cursor.x + grab.x, self.cursor.y, self.cursor.z + grab.z));
                let sel = primary(e);
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                if let (true, Some(sel), Some(pt)) = (self.terrain_hit, sel, self.poly_point) {
                    let sc = d.tile().tscene();
                    let pts = sc.polygon_points(sel);
                    if let Some(out) = handle {
                        let _ = d.spline_point(sel, if out { "out" } else { "in" }, pt, self.cursor, gesture);
                    } else if let Some(&point) = pts.get(pt) {
                        let before = sc.point_position(point).unwrap_or_default();
                        let after = d.tile().to_local(sel, target);
                        if before != after {
                            let _ = d.polygon_point(sel, "move", pt, target, gesture);
                        }
                    }
                }
            }

            // A G grab follows the mouse in `on_hover`; no gesture: the camera's.
            Some(Gesture::Grab(_)) | None => return false,
        }

        true
    }

    /// A click in the viewport: picks what is under the mouse (a model piece, an instance along the ray, a shape on the ground).
    /// The element a click picks: the model piece under the cursor (exact), else the nearest instance sphere along the ray, else a polygon
    /// or line on the ground there (its outline, else the smallest it is inside), so that a holder's shapes are picked by a click (a
    /// building or a marker there wins).
    pub(crate) fn element_under(&self, e: &Editor, ev: &ViewportEvent, id: DocumentId, ray: Option<(Float3, Float3)>) -> Option<usize> {
        let d = e.docs.find_as::<TileDocument>(id)?;
        let mut hit = (ev.hit_source.doc == id && ev.hit_source.item != TERRAIN).then(|| elem_of(ev.hit_source.item)).flatten();
        if hit.is_none()
            && let Some((o, dir)) = ray
        {
            hit = d.tile().pick_instance(o, dir, true);
        }

        if hit.is_none()
            && let Some((o, dir)) = ray
            && let Some(at) = d.tile().pick_terrain(o, dir)
        {
            hit = d.tile().pick_polygon(at, Self::handle_size(e));
        }

        hit
    }

    fn on_click(&mut self, e: &mut Editor, ev: &ViewportEvent, id: DocumentId, ray: Option<(Float3, Float3)>) -> bool {
        // Placing, drawing or brushing: the click was a point placed or a dab, not a pick (the new building under the mouse would be
        // selected).
        if self.placing.is_some() || self.drawing || self.area_painting(e) {
            return true;
        }

        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let Some(hit) = self.element_under(e, ev, id, ray) else {
            if !ev.ctrl {
                e.selection.clear();
            }

            self.poly_point = None;
            return true;
        };

        let r = d.ref_of(hit);
        if ev.ctrl {
            e.selection.toggle(r);
        } else if ev.shift {
            e.selection.add(r);
        } else {
            e.selection.set(r);
        }

        self.poly_point = None;
        true
    }
}

impl Tool for TileTool {
    fn id(&self) -> &str {
        TILE_TOOL_ID
    }

    fn project_folder(&self) -> &'static str {
        "assembly_kit/raw_data/terrain/tiles/battle"
    }

    fn deactivated(&mut self, e: &mut Editor) {
        // The sight views' shading is the Tile tool's: the next tool's ground shows as it is.
        if let Some(d) = document_id(e).and_then(|id| e.docs.find_as_mut::<TileDocument>(id)) {
            d.tile_mut().hide_sight(&mut e.scene);
            d.tile_mut().hide_changes(&mut e.scene);
        }
    }

    fn game_files_changed(&mut self, e: &mut Editor, paths: &[String]) {
        let changed = paths.iter().filter_map(|p| Some(p.strip_prefix("rigidmodels/buildings/")?.rsplit_once('/')?.0));
        let changed: std::collections::BTreeSet<&str> = changed.collect();
        if changed.is_empty() {
            return;
        }

        self.files_version += 1;
        self.catalogues.clear();
        for key in changed {
            let id = self.building_thumbnail(key);
            self.thumbs.forget(e, &id);
        }

        for id in e.docs.order().to_vec() {
            if let Some(d) = e.docs.find_as_mut::<TileDocument>(id) {
                d.tile_mut().files_changed(&mut e.scene, paths);
            }
        }
    }

    fn import_use(&self, e: &Editor, asset: &ImportedAsset) -> Option<&'static str> {
        (asset.building.is_some() && document_id(e).is_some()).then_some("Place")
    }

    fn use_import(&mut self, e: &mut Editor, asset: &ImportedAsset, at: &UseAt) -> Result<String, String> {
        let key = asset.building.as_deref().ok_or("only buildings are placed on a tile")?;
        let ray = if let UseAt::Ray(from, along) = *at { Some((from, along)) } else { None };
        self.place_building(e, key, ray)
    }

    fn drop_hint(&self, e: &Editor) -> Option<&'static str> {
        document_id(e).map(|_| "A building goes where you drop it; anything else into the project")
    }

    fn game_changed(&mut self, e: &mut Editor) {
        // Everything but the tool's choices belongs to the old game: the map context, the browser's kits and packs, the prefabs. A launch
        // being prepared or a launched game goes on (it knows its game), so that its files are removed when it ends.
        self.context.clear(e);
        self.ref_units.game_changed(e);
        let old = std::mem::take(self);
        *self = Self {
            mode: old.mode,
            brushes: Brushes::new(old.brushes.brush),
            snap_grid: old.snap_grid,
            grid_m: old.grid_m,
            snap_tolerance: old.snap_tolerance,
            snap_vertices: old.snap_vertices,
            snap_edges: old.snap_edges,
            snap_road_links: old.snap_road_links,
            snap_river_links: old.snap_river_links,
            snap_heights: old.snap_heights,
            angle_tolerance: old.angle_tolerance,
            angle_step: old.angle_step,
            left_dock: old.left_dock,
            right_dock: old.right_dock,
            launch: Launch {
                launched: old.launch.launched,
                job: old.launch.job,
                worker: old.launch.worker,
                progress_open: old.launch.progress_open,
                ..Launch::default()
            },
            ..Self::default()
        };
    }

    fn title(&self) -> &str {
        "Tile"
    }

    fn icon(&self) -> &str {
        wce_editor::icons::MAP
    }

    fn game_settings_fields(&self) -> &'static [&'static str] {
        crate::settings::GAME_FIELDS
    }

    fn shortcuts(&self) -> &'static [wce_editor::shortcuts::Action] {
        SHORTCUTS
    }

    fn has_settings(&self) -> bool {
        true
    }

    fn settings_applied(&mut self, _: &mut Editor) {
        // The favourites and recent tiles are read again (the window writes the whole table).
        self.browse.marks = None;
        self.browse.marks_version += 1;

        // The Assembly Kit or the projects folder may have changed.
        self.prefabs = None;
    }

    fn art_updated(&mut self, _: &mut Editor) {
        // The art resources brought prefabs and vegetation sets in (or took some away).
        self.prefabs = None;
        self.rescan_vegetation_sets();
    }

    fn draw_settings(&mut self, draft: &mut Settings) {
        let mut s: TileSettings = draft.tool(SETTINGS_ID);
        let before = s.clone();
        // The folders are the game's (Settings > Game): shown here for reference.
        settings_window::label("Assembly Kits");
        let kits = draft.assembly_kit_dirs();
        if kits.is_empty() {
            gui::text_disabled("none (set them in the game's settings)");
        }

        for (i, kit) in kits.iter().enumerate() {
            if i > 0 {
                gui::set_cursor_pos_x(settings_window::LABEL_WIDTH);
            }

            gui::text_disabled(&kit.display().to_string());
        }

        settings_window::label("Tile projects");
        gui::text_disabled(&draft.kit_projects_dir().display().to_string());
        if draft.game_profile().features.kit_tiles {
            settings_window::help(
                "Tiles are saved as tile.wce in the projects folder (assembly_kit/, in the kit's layout); extracted tiles go there too. Prefabs are read from both raw_data/art/prefabs, new ones go to the projects'. Save for Assembly Kit writes a tile TEd reads into the kit.",
            );
        } else {
            settings_window::help(&format!(
                "Tiles are saved as tile.wce in the projects folder (assembly_kit/, in the kit's layout); {}'s tiles come from its packs (extracted there) and go into mod packs (File > Export > To mod pack...): its kit has no battle tiles.",
                draft.game_profile().display_name
            ));
        }

        gui::separator_text("New tiles");
        gui::set_cursor_pos_x(settings_window::LABEL_WIDTH);
        gui::checkbox("Show the sea at 0 m", &mut s.show_sea);
        if gui::is_item_hovered() {
            gui::set_tooltip("A tile opens with the sea drawn at height 0 (the tile's plane and the Map context's sea).");
        }

        gui::set_cursor_pos_x(settings_window::LABEL_WIDTH);
        gui::checkbox("Show the VFX boxes", &mut s.show_vfx_boxes);
        if gui::is_item_hovered() {
            gui::set_tooltip("A tile opens with the VFXInstance markers drawn; the effects play either way.");
        }
        settings_window::help("What a tile shows when it opens; the Tile panel and the Tile menu change the open tile.");

        gui::separator_text("Screenshots");
        settings_window::folder_field("Folder", &mut s.screenshot_folder, &draft.projects_dir().join("screenshots").display().to_string());
        settings_window::help(
            "Where Tile > Screenshot saves the viewport's picture, named after the tile and numbered; empty: the projects folder's screenshots.",
        );

        gui::separator_text("Launch in game");
        // Two choices each, as chips side by side over the field (`styled::toggle_button`: each with its own tooltip).
        let half = || (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        settings_window::label("Delivery");
        let w = half();
        let pack = s.launch.delivery == crate::settings::LaunchDelivery::Pack;
        if styled::toggle_button(
            "launch_pack",
            "Launch pack",
            pack,
            w,
            "The tile goes into a mod pack (data\\wce_launch.pack) loaded first, with the mod packs chosen in the editor; removed when \
             the game exits.",
        ) {
            s.launch.delivery = crate::settings::LaunchDelivery::Pack;
        }

        gui::same_line();
        if styled::toggle_button(
            "launch_loose",
            "Loose files",
            !pack,
            w,
            "The tile goes into a working folder as loose files, with only the mod packs it needs.",
        ) {
            s.launch.delivery = crate::settings::LaunchDelivery::Loose;
        }

        settings_window::help(
            "A pack's file wins over a loose one: when a pack has one of the tile's files (or the tile has procedural walls), Loose \
             files launches with the launch pack instead.",
        );
        settings_window::label("Map");
        let w = half();
        let alone = s.launch.map == crate::settings::LaunchMap::Tile;
        if styled::toggle_button(
            "launch_tile_alone",
            "Tile alone",
            alone,
            w,
            "The tile on its own, in the climate and season the editor draws its ground with. Choose the default climate in the editor \
             for the game's own look of a tile alone.",
        ) {
            s.launch.map = crate::settings::LaunchMap::Tile;
        }

        gui::same_line();
        if styled::toggle_button(
            "launch_map_context",
            "Map context",
            !alone,
            w,
            "The tile where the Map context places it in its map, with its neighbours, in the map's climate.",
        ) {
            s.launch.map = crate::settings::LaunchMap::MapContext;
        }

        settings_window::help(
            "The placement works in the game's campaign map only (the kit's maps are not in the game's packs); without one the tile alone is used.",
        );
        if !cfg!(windows) {
            settings_window::folder_field("Proton", &mut s.launch.proton, "the one Steam runs the game with");
            settings_window::help(
                "The game's Windows build runs through Proton, in the game's prefix (start the game once from Steam first) and the Steam Linux Runtime the Proton asks for. A native Linux build is not launched.",
            );
        }

        // The armies are the game's (Settings > Game shows which): empty keys are its vanilla ones, shown as the hints.
        let game = draft.game_profile();
        let facts = game.launch;
        let mut rows = vec![
            ("Defender faction", &mut s.launch_army.defender_faction, facts.defender_faction.to_owned()),
            ("Defender unit", &mut s.launch_army.defender_unit, facts.defender_unit.to_owned()),
            ("Attacker faction", &mut s.launch_army.attacker_faction, facts.attacker_faction.to_owned()),
            ("Attacker unit", &mut s.launch_army.attacker_unit, facts.attacker_unit.to_owned()),
            ("Subculture", &mut s.launch_army.subculture, facts.subculture.to_owned()),
        ];
        if facts.tile_upgrades {
            rows.push(("Tile upgrades", &mut s.launch_army.tile_upgrades, "level1 escalation3 (a settlement in the map)".to_owned()));
        }

        for (label, value, hint) in rows {
            settings_window::label(label);
            gui::set_next_item_width(-1.0);
            gui::input_text(&format!("##launch {label}"), Some(&hint), value, 256, 0);
            if gui::is_item_hovered() {
                gui::set_tooltip(&format!(
                    "The {} Launch in game uses (the game's keys); empty: the game's own, the grey hint.",
                    label.to_lowercase()
                ));
            }
        }

        settings_window::help(&format!(
            "{}'s armies: one unit a side; empty keys are the game's vanilla ones (the hints). Vanilla keys are safest: a mod's units may need packs that are not enabled.",
            game.display_name
        ));
        if s != before {
            draft.set_tool(SETTINGS_ID, &s);
        }
    }

    fn opens(&self) -> Vec<String> {
        vec![".ted".to_owned(), ".wce".to_owned()]
    }

    fn default_layout(&self, dockspace: gui::ImGuiID) {
        let (left, center) = gui::dock_builder_split(dockspace, gui::DIR_LEFT, 0.22);
        let (right, center) = gui::dock_builder_split(center, gui::DIR_RIGHT, 0.30);
        let (bottom, center) = gui::dock_builder_split(center, gui::DIR_DOWN, 0.18);
        let (right_bottom, right) = gui::dock_builder_split(right, gui::DIR_DOWN, 0.38);
        gui::dock_builder_dock_window("Viewport", center);
        gui::dock_builder_dock_window("Tiles", left);
        gui::dock_builder_dock_window("Create", left);
        gui::dock_builder_dock_window("Scene", left);
        gui::dock_builder_dock_window("Tile", right);
        gui::dock_builder_dock_window("Inspector", right);
        gui::dock_builder_dock_window("Minimap", right_bottom);
        gui::dock_builder_dock_window("Assets", bottom);
        gui::dock_builder_dock_window("Log", bottom);
        gui::dock_builder_dock_window("History", bottom);
    }

    fn register_commands(&self, commands: &mut CommandRegistry<Editor>) {
        crate::commands::register(commands);
    }

    fn activated(&mut self, e: &mut Editor) {
        if self.profile == Profile::Tile {
            Self::show_tiles(e);
        }

        let settings = e.tool_settings::<TileSettings>(SETTINGS_ID);
        if let Some(r) = e.renderer() {
            r.settings.near_leaves = settings.near_leaves;
            if !settings.sea_state.is_empty() {
                r.settings.sea_state = settings.sea_state;
            }
        }
    }

    fn update(&mut self, e: &mut Editor) {
        self.update_open_progress(e);
        self.follow_tile(e);
        self.update_launch(e);
        self.update_batch(e);
        self.update_generate(e);
        self.scene_unit = crate::units::unit(e);

        // The Inspector's "Open in Prefab tool".
        if self.profile == Profile::Tile {
            let ready = e.with_tool::<crate::prefab_tool::PrefabTool, _>(|_, _| ()).is_some();
            let asked = document(e).and_then(|d| {
                d.set_prefab_tool_ready(ready);
                d.take_prefab_open_request()
            });

            if let Some(key) = asked {
                let r = self.open_key_in_prefab_tool(e, &key);
                if let Err(why) = r {
                    e.status(&why, true);
                }
            }
        }

        crate::biomes_panel::feed_sets(self, e);
        self.spray_biome(e, e.clock.dt());
        let non_vanilla = e.settings().non_vanilla_features();
        if let Some(d) = document(e) {
            d.set_non_vanilla_features(non_vanilla);
        }

        if document(e).is_some_and(|d| d.wants_road_prefabs()) {
            let lib = self.prefab_library(e);
            if let Some(d) = document(e) {
                d.set_road_prefabs(lib);
            }
        }

        let Some(id) = document_id(e) else {
            e.viewport.battle_frame = None;

            // The last tile closed: its weather goes with it.
            if self.camera_set_for != 0 {
                self.camera_set_for = 0;
                let _ = e.set_weather_preview(None);
            }

            return;
        };

        // The neighbours' rivers for the check pass at a save.
        self.feed_neighbour_ends(e, id);
        crate::actions::follow_with_lods(e);

        // A new tile: frame it, and light it with its weather.
        if self.camera_set_for != id {
            self.camera_set_for = id;
            let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
            let (ex, ez) = (d.tile().extent_x(), d.tile().extent_z());
            match self.stage_group(d) {
                // A prefab's stage: around the prefab, close.
                Some(g) => {
                    let p = d.tile().world_position(g);
                    e.viewport.controller().set_orbit(0.8, 0.6, STAGE_ORBIT_M, p);
                }

                None => e.viewport.controller().set_orbit(
                    0.8,
                    0.6,
                    (ex.max(ez) * 1.2) as f32,
                    Float3::new((ex * 0.5) as f32, 0.0, (ez * 0.5) as f32),
                ),
            }

            self.weather.tile_changed(e, id);
            self.note_recent(e, id);

            // The library holds the tile's kit's prefabs too.
            self.prefabs = None;
            self.poly_point = None;
            self.drawing = false;
            self.mode = TileMode::Select;
            self.context.tile_changed(e, id);

            // The Scene tree in front, not the Tiles list.
            self.browse.focus_frames = 0;
            self.scene_focus_frames = 3;
        }

        self.ref_units.update(e, id);

        // The Game view draws the layers the launched battle would load: the escalation upgrades go with a settlement at its map placement.
        let layers = e.viewport.game_view.then(|| {
            let s = e.tool_settings::<TileSettings>(SETTINGS_ID);
            if s.launch.map != crate::settings::LaunchMap::MapContext {
                return 0;
            }

            s.launch_army.tile_upgrades.split_whitespace().fold(0u8, |m, u| match u.to_ascii_lowercase().as_str() {
                "escalation1" => m | 1,
                "escalation2" => m | 2,
                "escalation3" => m | 4,
                _ => m,
            })
        });
        if let Some(d) = e.docs.find_as_mut::<TileDocument>(id) {
            d.tile_mut().set_game_layers(&mut e.scene, layers);
        }

        // The weather follows the tile's climate and season (the chips, a map context's placement, `tile_terrain`).
        if let Some(look) = e.docs.find_as::<TileDocument>(id).map(|d| d.tile().terrain_look().clone()) {
            self.weather.follow_look(e, &look.climate, &look.season);
        }

        // The weather's campaign follows the Map context's map while it shows one.
        let campaign = self.context.loaded.as_ref().filter(|_| self.context.shown).map(|(name, _, _)| name.clone());
        self.weather.follow_campaign(e, campaign.as_deref());
        self.weather.update(e);

        self.brushes.sync::<TileSettings>(e, self.mode.brush_name());
        self.update_water_depth(e, id);
        self.thumbs.update(e);
        self.update_view_memory(e, id);

        // The ground types brush paints over the ground types view; the view before comes back after.
        if self.mode == TileMode::Ground && self.view_before_ground.is_none() {
            let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
            let look = d.tile().terrain_look().clone();
            self.view_before_ground = Some((id, look.clone()));
            d.tile_mut().set_terrain_look(&mut e.scene, TerrainLook { blended: true, view: TerrainView::GroundTypes, ..look });
        } else if self.mode != TileMode::Ground
            && let Some((doc, look)) = self.view_before_ground.take()
            && let Some(d) = e.docs.find_as_mut::<TileDocument>(doc)
        {
            d.tile_mut().set_terrain_look(&mut e.scene, look);
        }

        drop_gone_from_selection(e);
        self.select_whole_prefabs(e);
        self.context.poll(e, id);
        e.viewport.north = self.context.north();
        e.viewport.map_frame = self.context.map_frame();

        // The battle's frame is north-aligned: a tile at a map placement is turned in it as the map turns the tile (the sun, the wind and
        // the game coordinates follow; in-game captures of a coast placement, docs/re/game_command_line.md).
        let [nx, nz] = e.viewport.north;
        let yaw = nx.atan2(nz).to_degrees() + self.extra_turn;
        if (e.scene.world_yaw - yaw).abs() > 1e-3 {
            e.scene.world_yaw = yaw;
        }

        e.viewport.battle_frame = e.docs.find_as::<TileDocument>(id).map(|d| {
            // Alone, the height zero is at the variation's min_height read as scene units (the number in metres, not divided by the unit
            // scale: what the cameras of the in-game captures fit, western_city_rome/small's -12.42).
            let (t, p) = (d.tile(), d.project());
            let low = p.height.as_ref().map_or(0.0, |h| h.min_height());
            let y = e.viewport.map_frame.map_or(low as f32, |m| m.sea_y);
            wce_editor::coords::BattleFrame {
                origin: Float3::new((t.extent_x() * 0.5) as f32, y, (t.extent_z() * 0.5) as f32),
                yaw: e.scene.world_yaw,
            }
        });

        // Structural edits move element indices: the command says what is selected afterwards.
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if let Some(hint) = d.take_selection_hint() {
            // An edit of the line whose point is picked (a value of the point in the Inspector, a mark) selects that line again: its point
            // stays picked (user 2026-11-16: the Inspector went back to the line's rows mid edit). Anything else picks none.
            let line = (hint.len() == 1).then(|| wce_tile_editor::tile_document::elem_of(hint[0])).flatten();
            let still = line.filter(|&l| {
                self.poly_point_line.is_some()
                    && d.tile().is_polygon(l)
                    && self.poly_point.is_some_and(|p| p < d.tile().tscene().polygon_points(l).len())
            });
            e.selection.clear();
            for item in hint {
                e.selection.add(SourceRef { doc: id, item });
            }

            match still {
                Some(l) => self.poly_point_line = Some(l),
                None => self.poly_point = None,
            }
        }

        if let Some(r) = e.renderer.as_mut() {
            let models = r.models();
            d.tile_mut().poll_models(&|piece: &str| {
                let (m, st) = models.peek(piece);

                match m {
                    Some(m) => PieceState { status: PieceStatus::Ready, bmin: m.bmin, bmax: m.bmax },
                    None if st == ModelState::Failed => PieceState { status: PieceStatus::Failed, ..Default::default() },
                    None => PieceState::default(),
                }
            });

            // The building tops the sight views stop at.
            d.tile_mut().poll_tops(&|path: &str| match models.peek(path) {
                (Some(m), _) => Some(m.top.clone()),
                (None, ModelState::Failed) => Some(None),
                (None, _) => None,
            });

            // The trees' bounds the sight views stop at.
            d.tile_mut().poll_tree_bounds(&|path: &str| match models.peek(path) {
                (Some(m), _) => Some(Some((m.bmin, m.bmax))),
                (None, ModelState::Failed) => Some(None),
                (None, _) => None,
            });

            // The collapsing buildings' fragments (queued now: they play once loaded).
            d.tile_mut().poll_collapses(&|model: &str| match models.try_get(model, 0.0) {
                Some(_) => PieceStatus::Ready,
                None if models.state(model) == ModelState::Failed => PieceStatus::Failed,
                None => PieceStatus::Loading,
            });
        }

        let eye = e.viewport.camera().eye;
        let sel = selected(e);
        let handle = Self::handle_size(e);
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let overlay = self.tool_overlay(e, d);
        // The preview: the stroke's trees while the brush paints, else what a click places.
        let painted = self.painting_trees(e);
        let (preview, at, yaw, normal) = if painted {
            // The stroke's trees are where they are, turned as they are.
            (self.stroke_preview(e), Float3::default(), 0.0, None)
        } else if (self.terrain_hit || self.raising.is_some()) && (e.viewport.hovered || self.preview_forced) {
            let text = self.placing_preview(e);
            let (at, yaw) = (self.place_point().0, self.preview_yaw());
            let tilt = e.docs.find_as::<TileDocument>(id).zip(text.as_deref()).and_then(|(d, t)| self.preview_tilt(d, t, at, yaw));
            (text, at, yaw, tilt)
        } else {
            (None, self.place_point().0, 0.0, None)
        };

        let now = e.clock.time();
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        d.tile_mut().update_fire(&mut e.scene, now);
        d.tile_mut().update_pop_in(&mut e.scene, now);
        // A drag under way (in the viewport or the river's profile): the rivers' terrain waits for its end.
        // The viewport's drags too (the gizmo's, a press on an item): the rivers' beds and shores were made again at every step of them
        // (14 ms a frame on western_city_a), not once at the release.
        d.set_drag_open(self.held_drag || self.gesture.is_some() || self.river_ui.dragging() || e.viewport.dragging());
        d.update_view(&mut e.scene, eye);
        self.feed_sight_units(e, id);
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        d.update_sight(&mut e.scene);
        d.want_changes(std::mem::take(&mut self.changes_open) || self.changes_pinned);
        d.update_changes(&mut e.scene);
        d.tile_mut().set_preview_rise(if painted { 0.0 } else { self.placing_rise() });
        d.tile_mut().set_preview(&mut e.scene, preview.as_deref(), at, yaw, normal, painted);
        let hot = if matches!(self.gesture, Some(Gesture::LightRadius { .. })) {
            Some(wce_tile_editor::tile_document::LIGHT_RADIUS_HANDLE)
        } else if matches!(self.gesture, Some(Gesture::ShelterTarget { .. })) {
            Some(wce_tile_editor::tile_document::SHELTER_TARGET_HANDLE)
        } else {
            self.poly_point
        };
        d.tile_mut().set_highlight(&mut e.scene, &sel, hot, handle, &overlay);
    }

    fn draw_panels(&mut self, e: &mut Editor) {
        drop_gone_from_selection(e);
        self.handle_keys(e);
        // The stage of a prefab is no tile of the user's: no Tile panel, no browser of tiles, no minimap.
        let tile = self.profile == Profile::Tile;
        if tile {
            wce_foundation::wce_prof!("tile.panel.tile");
            self.draw_tile_panel(e);
        }

        {
            wce_foundation::wce_prof!("tile.panel.scene");
            crate::scene_panel::draw_layers_panel(self, e);
        }

        if tile {
            wce_foundation::wce_prof!("tile.panel.tiles");
            self.draw_browser_panel(e);
        }

        {
            wce_foundation::wce_prof!("tile.panel.weather");
        }

        if tile {
            wce_foundation::wce_prof!("tile.panel.minimap");
            self.minimap.draw_panel(e, self.right_dock);
        }

        wce_foundation::wce_prof!("tile.panel.create");
        self.draw_create_panel(e);
        self.draw_new_set_popup(e);
        self.draw_new_tile_dialog(e);
        self.draw_save_tile_as(e);
        self.draw_resize_tile(e);
        self.draw_combine(e);
        self.draw_separate_confirm(e);
        self.draw_tile_database(e);
        self.draw_height_import_dialog(e);
        self.brushes.draw_falloff_window::<TileSettings>(e);
        self.draw_extract_prompt(e);
        self.draw_bake_prompt(e);
        self.draw_kit_prompt(e);
        self.draw_copy_prompt(e);
        self.draw_flip_tile_busy(e);
        self.draw_import_prompt(e);
        self.draw_share_notice();
        self.draw_pack_dialog(e);
        self.draw_pack_progress(e);
        self.draw_terrain_prompt(e);
        self.draw_launch_dialog(e);
        self.draw_launch_prompt(e);
        self.draw_launch_progress(e);
        self.draw_quick_add(e);
        self.draw_open_progress(e);
        self.draw_batch(e);
    }

    fn fixes(&self) -> Vec<std::sync::Arc<dyn wce_editor::fixes::Fix>> {
        vec![std::sync::Arc::new(crate::building_effects_fix::BuildingEffectsFix)]
    }

    fn draw_menus(&mut self, e: &mut Editor) {
        if !gui::begin_menu("Tile") {
            return;
        }

        if gui::menu_item(&format!("{}  Tile database...", icons::LIST_TREE), None, false, true) {
            self.open_tile_database(e);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "TEd's Tile Database Management: the battle tile sets of the kit and of the projects with their tiles, and New tile set (into the projects' tile database).",
            );
        }

        let no_new_tiles = can_make_tiles(e).err();
        let new_tile = no_new_tiles.is_none() && document(e).is_some();
        if gui::menu_item(&format!("{}  Resize tile...", icons::SCALE_3D), None, false, new_tile) {
            self.open_resize_tile(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(no_new_tiles.as_deref().unwrap_or(
                "TEd's Resize Tile: a new size in cells, the old tile centred in it (or at a cell you give), the new area flat or carried out from the edges. Saved and opened again; no undo.",
            ));
        }

        if gui::menu_item(&format!("{}  Generate tile...", icons::SPARKLES), None, false, new_tile) {
            self.open_generate(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(no_new_tiles.as_deref().unwrap_or(
                "A new look for the open tile by a seed (its ground, cliffs, woods and textures, from a profile), with its main settings, \
                 and Save as variation. Shown in the Inspector.",
            ));
        }

        let batch = no_new_tiles.is_none() && !self.batch_running();
        if gui::menu_item(&format!("{}  Generate variations...", icons::LAYERS), None, false, batch) {
            self.open_batch(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(no_new_tiles.as_deref().unwrap_or(
                "New variations of every tile of chosen tile sets, each by a random seed with its tile set's profile, saved as the \
                 tiles' next variations, with a review sheet per tile in the projects' tile_gen_review folder.",
            ));
        }

        if gui::menu_item(&format!("{}  Save as variation", icons::SAVE), None, false, new_tile)
            && let Some(id) = document_id(e)
        {
            match self.save_as_variation(e, id) {
                Ok(msg) => e.status(&msg, false),
                Err(why) => e.status(&why, true),
            }
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(no_new_tiles.as_deref().unwrap_or(
                "Saves the open tile as a new variation of its tile (the next free name: aa, ab, ...) in the projects folder; the editor \
                 goes on with the new one.",
            ));
        }

        if gui::menu_item(&format!("{}  Import height map...", icons::MOUNTAIN), None, false, document(e).is_some()) {
            self.open_height_import_dialog(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Sets the open tile's heights from a picture (PNG or DDS), black to white between the heights you give, or adds them to \
                 the heights. One undo step.",
            );
        }

        // Launch in game... (the battle setup dialog) and Launch in game (Quick) (the variation's last setup again; decisions 5, 10).
        let can_launch = self.can_launch(e);
        let no_launch = can_start_battles(e).err();
        let dialog_key = wce_editor::shortcuts::label("tile.launch_dialog");
        if gui::menu_item(&format!("{}  Launch in game...", icons::SWORDS), dialog_key.as_deref(), false, can_launch)
            && let Err(m) = self.open_launch_dialog(e, None)
        {
            e.status(&format!("launch failed: {m}"), true);
        }

        if let Some(why) = no_launch.as_ref().filter(|_| gui::is_item_hovered_allow_disabled()) {
            gui::set_tooltip(why);
        } else if gui::is_item_hovered() {
            gui::set_tooltip(
                "Sets up the battle first: the type, the walls, the weather and both sides' armies, kept per variation for the next launch.",
            );
        }

        let label = &format!(
            "{}  {}",
            icons::PLAY,
            if self.launch.job.is_some() {
                "Launch in game (preparing)"
            } else if self.launch.launched.is_some() {
                "Launch in game (running)"
            } else {
                "Launch in game (Quick)"
            }
        );
        const NO_LAST: &str = "Launches the variation's last battle setup again. None yet: opens Launch in game... to set it up.";
        // A combined project's: which variation (its own export, its zones).
        let launch_vars = document(e).map(|d| d.tile().variations().to_vec()).unwrap_or_default();
        if launch_vars.is_empty() {
            let quick_key = wce_editor::shortcuts::label("tile.launch_quick");
            if gui::menu_item(label, quick_key.as_deref(), false, can_launch) {
                self.quick_launch(e, None);
            }

            if let Some(why) = no_launch.as_ref().filter(|_| gui::is_item_hovered_allow_disabled()) {
                gui::set_tooltip(why);
            } else if gui::is_item_hovered() {
                let tip = self.quick_summary(e, None).map_or_else(|| NO_LAST.to_owned(), |s| format!("Launches the last setup again: {s}"));
                gui::set_tooltip(&tip);
            }
        } else if gui::begin_menu_enabled(label, can_launch) {
            for v in &launch_vars {
                if gui::menu_item(&format!("Launch {v}"), None, false, true) {
                    self.quick_launch(e, Some(v));
                }

                if gui::is_item_hovered() {
                    let tip = self
                        .quick_summary(e, Some(v))
                        .map_or_else(|| NO_LAST.to_owned(), |s| format!("Launches the last setup again: {s}"));
                    gui::set_tooltip(&tip);
                }
            }

            gui::end_menu();
        }

        // A combined project's variations (docs/plans/tile_variations.md); a tile of several, combined. Apart from Launch in game: both
        // list the variations, and a click meant for one landed in the other.
        gui::separator();
        let combined = document(e).is_some_and(|d| !d.tile().variations().is_empty());
        let several = document(e).is_some_and(|d| d.project().entry.as_ref().is_some_and(|en| en.variations().len() > 1));
        if gui::begin_menu_enabled(&format!("{}  Variations", icons::LAYERS), combined || several) {
            if gui::menu_item("Combine...", None, false, several && !combined) {
                self.open_combine(e);
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(
                    "Makes the tile's variations (those you tick) one project in the projects: what they share kept once, each one's own in folders for it. Checked before anything is written; the projects that go in are moved to the backup folder.",
                );
            }

            let names = document(e).map(|d| d.tile().variations().to_vec()).unwrap_or_default();
            if gui::begin_menu_enabled("Separate", combined) {
                for v in &names {
                    // Asked first (`draw_separate_confirm`): it takes the variation out of the combined project.
                    if gui::menu_item(&format!("Separate {v}..."), None, false, true) {
                        self.separate_ask = Some(v.clone());
                        self.separate_opening = true;
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(&format!(
                            "Makes {v} a project of its own again (its folder in the tile's) and takes it out of the combined project; the others stay as they are. The tile is saved first; the old files go to the backup folder."
                        ));
                    }
                }

                gui::end_menu();
            }

            gui::separator();
            if gui::menu_item("Tidy", None, false, combined) {
                let msg = document(e).map_or_else(String::new, |d| match d.tidy_variations() {
                    Ok(0) => "tidy: nothing to do".to_owned(),
                    Ok(n) => format!("tidy: {n} edits (no variation changed)"),
                    Err(m) => m,
                });
                e.status(&msg, false);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Variation folders that hold every variation of their parent are taken away (their contents in their place), empty ones and those of no variation too, and folders side by side with the same contents become one. No variation's export changes. One undo step.",
                );
            }

            // The variations shown (as the Scene panel's header): a filter of the view, not an edit.
            if gui::begin_menu_enabled("Show", combined) {
                self.shown_variation_items(e);
                gui::end_menu();
            }

            gui::end_menu();
        }

        gui::separator();
        if gui::menu_item(
            &format!("{}  Screenshot", icons::CAMERA),
            wce_editor::shortcuts::label("tile.screenshot").as_deref(),
            false,
            document(e).is_some(),
        ) {
            self.screenshot(e);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(&format!(
                "Saves the viewport's picture (the render, without the chips over it) as a PNG named after the tile in {} (Settings > Tile).",
                crate::reference_image::screenshot_folder(e).display()
            ));
        }

        gui::separator();
        if gui::menu_item(&format!("{}  Generate Siege AI", icons::CASTLE), None, false, document(e).is_some()) {
            self.generate_siege_ai(e);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(&format!(
                "Generates the street graph, wall edges, fort perimeter, approach lines and deployment zones into '{AUTOGEN_LAYER}'; the \
                 old layout stops being exported."
            ));
        }

        gui::separator();
        if let Some(d) = document(e) {
            let t = d.tile_mut();
            let mut changed = false;
            let v = t.display_mut();
            changed |= gui::menu_item_toggle("Distance culling of markers", &mut v.lod);
            if gui::is_item_hovered() {
                gui::set_tooltip("Markers further from the camera than the draw distances below are not drawn; off: every marker is.");
            }

            gui::menu_item_toggle("Tile border", &mut v.show_border);
            if gui::is_item_hovered() {
                gui::set_tooltip("Draws the tile's own rectangle, inside the bordered height map.");
            }

            gui::menu_item_toggle("Tint freeform instances", &mut v.tint_freeform);
            if gui::is_item_hovered() {
                gui::set_tooltip(FREEFORM_TINT_TIP);
            }

            let mut vfx = !v.hidden_types.contains(VFX_TYPE);
            if gui::menu_item_toggle("VFX boxes", &mut vfx) {
                set_vfx_boxes(e, vfx);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Draws the VFXInstance markers (the effects play either way); kept in the settings for the next tiles.");
            }

            let Some(d) = document(e) else { return gui::end_menu() };
            let u = d.tile().unit() as f32;
            let t = d.tile_mut();
            let v = t.display_mut();
            gui::separator();
            gui::text("Draw distances (m)");
            gui::set_next_item_width(160.0);
            changed |= crate::units::drag_m("vegetation", &mut v.veg_distance, u, 10.0, 40.0, 40000.0, "%.3f");
            if gui::is_item_hovered() {
                gui::set_tooltip("Tree markers further from the camera than this are not drawn, with distance culling on.");
            }

            gui::set_next_item_width(160.0);
            changed |= crate::units::drag_m("decals", &mut v.decal_distance, u, 10.0, 40.0, 40000.0, "%.3f");
            if gui::is_item_hovered() {
                gui::set_tooltip("Decal markers further from the camera than this are not drawn, with distance culling on.");
            }

            gui::set_next_item_width(160.0);
            changed |= crate::units::drag_m("others", &mut v.other_distance, u, 10.0, 40.0, 80000.0, "%.3f");
            if gui::is_item_hovered() {
                gui::set_tooltip("Every other marker further from the camera than this is not drawn, with distance culling on.");
            }
            if changed {
                t.display_changed();
            }
        }

        gui::end_menu();
    }

    fn file_menu(&mut self, e: &mut Editor, part: wce_editor::tool::FileMenu) {
        use wce_editor::tool::FileMenu;
        match part {
            FileMenu::Open => {
                let no_new_tiles = can_make_tiles(e).err();
                if gui::menu_item(&format!("{}  New tile...", icons::FILE_PLUS), None, false, no_new_tiles.is_none()) {
                    self.open_new_tile_dialog();
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(
                        no_new_tiles
                            .as_deref()
                            .unwrap_or("A new battle tile, flat, as a project in the projects folder (as TEd's New Tile, named at once)."),
                    );
                }

                if gui::menu_item(&format!("{}  Open tile...", icons::FOLDER_OPEN), None, false, true) {
                    let filters = [
                        ("Tile database entry, tile.wce or tile.ted".to_owned(), "*.xml tile.wce tile.ted *.ted".to_owned()),
                        ("Tile (tile.wce, tile.ted)".to_owned(), "tile.wce tile.ted *.ted".to_owned()),
                        ("All files".to_owned(), "*.*".to_owned()),
                    ];
                    e.file_dialog(false, Path::new(""), &filters, |e, p| {
                        e.with_tool::<TileTool, _>(|t, e| {
                            let msg = t.open_later(e, &crate::open_progress::title_of(&p), move |t, e| {
                                t.open_tile(e, &p.display().to_string(), "").unwrap_or_else(|m| format!("open failed: {m}"))
                            });
                            e.status(&msg, false);
                        });
                    });
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Opens a tile from a file: its tile database entry (.xml), a tile.wce or a tile.ted.");
                }

                if gui::menu_item(&format!("{}  Open exported tile...", icons::PACKAGE), None, false, true) {
                    e.pick_folder("Exported tile folder (terrain/tiles/.../<variation>)", Path::new(""), |e, dir| {
                        e.with_tool::<TileTool, _>(|t, e| {
                            let msg = t.open_later(e, &crate::open_progress::title_of(&dir), move |t, e| {
                                t.extract_or_ask(e, &dir.display().to_string())
                            });
                            e.status(&msg, false);
                        });
                    });
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(
                        "Extracts a tile exported by BOB (a terrain/tiles/.../<variation> folder) into a project and opens it; asks before replacing a project.",
                    );
                }
            }

            FileMenu::Save => {
                let no_new_tiles = can_make_tiles(e).err();
                let new_tile = no_new_tiles.is_none() && document(e).is_some();
                if gui::menu_item(&format!("{}  Save tile as...", icons::FILE), None, false, new_tile) {
                    self.open_save_tile_as(e);
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(no_new_tiles.as_deref().unwrap_or(
                        "TEd's Save Tile As: the tile as another battle tile (tile set, name, variation) in the projects folder, with its own database entry; the document goes on as it.",
                    ));
                }
            }

            FileMenu::Revert => {
                // A game without the tiles in its kit (Rome 2) saves into mod packs only.
                if e.game().features.kit_tiles {
                    let project = document(e).map(|d| (d.is_project(), wce_tile::project_files::is_extracted_dir(&d.project().dir)));
                    if gui::menu_item("To the Assembly Kit's version", None, false, project.is_some_and(|p| p.0)) {
                        let msg = self.import_from_kit(e).unwrap_or_else(|m| format!("import failed: {m}"));
                        e.status(&msg, false);
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(
                            "Opens the Assembly Kit's copy of this tile in place of the project (an extracted tile: the game's, extracted again); saving it replaces the project, closing it without saving keeps the project as it was.",
                        );
                    }
                }
            }
        }
    }

    fn viewport_input(&mut self, e: &mut Editor, ev: &ViewportEvent) -> bool {
        self.follow_tile(e);
        let Some(id) = document_id(e) else { return false };
        if self.box_select_input(e, ev.kind, ev.x, ev.y) {
            return true;
        }

        let ray = e.viewport.ray(ev.x, ev.y);
        if ev.kind != ViewportEventKind::Hover && self.eyedropper_held() && self.eyedropper_input(e, ev, id, ray) {
            return true;
        }

        match ev.kind {
            ViewportEventKind::Hover => {
                self.on_hover(e, ev);
                false
            }

            // A grab of the move gizmo's centre: the release confirms it.
            ViewportEventKind::Release if self.grab().is_some_and(|g| g.drag) => {
                self.end_grab(e, true);
                true
            }

            ViewportEventKind::Drag if self.grab().is_some_and(|g| g.drag) => {
                self.on_hover(e, ev);
                true
            }

            // The menu of the selection; not while placing or drawing (only Esc stops them), nor for the click that cancelled a grab.
            ViewportEventKind::ContextMenu => {
                if !std::mem::take(&mut self.right_used) && self.placing.is_none() && !self.drawing {
                    self.context_click(e, ev.hit_source);
                }

                true
            }

            ViewportEventKind::Press if self.flip.is_some() => self.flip_drag(true),
            ViewportEventKind::Drag if self.flip.is_some_and(|f| f.dragging) => self.flip_drag(false),
            ViewportEventKind::Release if self.flip.is_some_and(|f| f.dragging) => {
                if let Some(f) = &mut self.flip {
                    f.dragging = false;
                }

                true
            }

            ViewportEventKind::Click if self.flip.is_some() => true,
            ViewportEventKind::Press => self.on_press(e, ev, id, ray),

            ViewportEventKind::Drag => self.on_drag(e, ev, id, ray),

            // The release ends what the press began (a G grab waits for its click).
            ViewportEventKind::Release => {
                if self.gesture.as_ref().is_some_and(|g| !matches!(g, Gesture::Grab(_))) {
                    self.end_gesture_in(e, id, End::Confirm);
                }

                true
            }

            ViewportEventKind::Click => self.on_click(e, ev, id, ray),
        }
    }

    fn viewport_overlay(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        wce_foundation::wce_prof!("tile.viewport_overlay");
        if document(e).is_none() || size.x < 200.0 {
            return;
        }

        // The reference image under everything else drawn over the image.
        self.reference.draw_overlay(e, origin, size);
        crate::ground_views::draw_contour_labels(e, origin, size);

        // The variations shown being changed: "Updating..." over the image, drawn (and on screen) before the switch blocks a frame.
        self.apply_shown_pending(e);
        if self.shown_pending.is_some() || self.shown_overlay > 0 {
            let dl = gui::window_draw_list();
            let hi = gui::v2(origin.x + size.x, origin.y + size.y);
            // The window's background over the view, and under the text, so the text reads in any theme.
            let bg = theme::palette_background();
            dl.rect_filled(origin, hi, theme::u32([bg[0], bg[1], bg[2], 0.6]), 0.0);
            let text = "Updating the variations shown...";
            let w = gui::calc_text_width(text);
            let at = gui::v2(origin.x + (size.x - w) * 0.5, origin.y + size.y * 0.5 - gui::text_line_height() * 0.5);
            dl.rect_filled(
                gui::v2(at.x - 14.0, at.y - 9.0),
                gui::v2(at.x + w + 14.0, at.y + gui::text_line_height() + 9.0),
                theme::u32([bg[0], bg[1], bg[2], 0.9]),
                6.0,
            );
            dl.text(at, wce_editor::theme::u32(wce_editor::theme::text()), text);
        }

        // The weather chips at the top left of the image, beside the compass (under it when the image is too narrow for both).
        let at = wce_tool_ui::pills::top_left(e, origin, size, self.chips_width);
        wce_tool_ui::pills::pill("##weatherchips", at, &mut self.chips_width, || self.weather.draw_chips(e));

        // The ground views' chip at the top right, left of the viewport's camera and snap chips, the placement chips (while placing) left of
        // it, beside the compass too (the viewport moves the whole row under it when it does not fit).
        let placing = self.placing.is_some() || self.grabbing();
        e.viewport.tool_chips_width = self.ground_chip_width
            + self.tech_chip_width
            + self.areas_chip_width
            + 8.0
            + if placing { 4.0 + self.place_chips_width } else { 0.0 };
        let top = e.viewport.chips_top;
        let size = gui::v2(size.x - e.viewport.chips_width - 4.0, size.y);
        self.draw_ground_chip(e, origin, size, top);
        self.draw_tech_chip(e, origin, size, top);
        self.sync_polygon_look(e);
        self.draw_areas_chip(e, origin, size, top);
        self.draw_placement_chips(
            e,
            origin,
            gui::v2(size.x - self.ground_chip_width - self.tech_chip_width - self.areas_chip_width - 12.0, size.y),
            top,
        );
        self.draw_measure_labels(e, origin);
        self.brushes.draw_turn_projected(origin, (1.0, 1.0), |p| on_screen(e, p));
        self.box_select.draw(origin);
        self.draw_context_menu(e);
        self.context.draw_minimap(e, origin, size);
    }

    fn inspect(&mut self, e: &mut Editor, ins: &mut dyn wce_editor_core::inspector::Inspector) -> bool {
        wce_foundation::wce_prof!("tile.inspect");
        if self.draw_flip_panel(e) {
            return true;
        }

        // The texture rules or a biome, until something else is selected (a biome's own area keeps its biome).
        if self.detail_shown() {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            e.selection.items().hash(&mut h);
            let now = h.finish();
            let seen = *self.detail_selection.get_or_insert(now);
            let area = self.biomes.open && self.selected_biome_area(e).is_some();
            if seen != now && !e.selection.is_empty() && !area {
                self.close_detail_panels();
            } else {
                self.detail_selection = Some(now);
                if self.rules_ui.open {
                    self.inspect_texture_rules(e);
                } else if self.generate.open {
                    self.inspect_generate(e);
                } else {
                    self.inspect_biomes(e);
                }

                return true;
            }
        }

        // The brush's settings at the top while it paints trees; then the new vegetation set (not saved), placing or not.
        if self.painting_trees(e) {
            self.inspect_veg_brush(e, ins);
        }

        self.inspect_new_set(e);

        self.inspect_making(e, ins) || self.inspect_brush(e, ins) || self.inspect_point(e)
    }

    fn inspector_subject(&mut self, e: &Editor) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        if self.detail_shown() {
            let mut h = std::hash::DefaultHasher::new();
            (self.rules_ui.open, self.biomes.open).hash(&mut h);
            return Some(h.finish());
        }

        let painting_trees = self.painting_trees(e);
        let set = self.scratch_set.as_ref().map(|s| s.entries.len());
        let brush = (self.mode != TileMode::Select).then(|| {
            let b = &self.brushes.brush;
            format!("{:?} {} {} {} {} {} {:?}", self.mode, b.radius_m, b.strength, b.falloff, b.flatten_height, b.opacity, b.paint_mode)
        });

        if self.flip.is_none() && !painting_trees && set.is_none() && self.placing.is_none() && !self.drawing && brush.is_none() {
            return None;
        }

        // What it places, not where (the draft's kind, not its points): the Inspector's sections, and the brush's numbers it shows.
        let mut h = std::hash::DefaultHasher::new();
        (self.flip.is_some(), painting_trees, set, format!("{:?}", self.placing), self.drawing, self.making.as_deref()).hash(&mut h);
        (self.draft.as_ref().map(|d| d.kind.as_str()), brush).hash(&mut h);
        Some(h.finish())
    }

    fn inspect_below(&mut self, e: &mut Editor) {
        wce_foundation::wce_prof!("tile.inspect_below");
        // A holder alone selected: the buttons that draw its shapes (made only there).
        self.inspect_holder(e);
        self.inspect_biome_area(e);
        self.inspect_area_reshape(e);
        self.inspect_lake_cliffs(e);
        if let Some(id) = document_id(e) {
            self.ref_units.draw(e, id);
            self.inspect_measure(e, id);
            self.inspect_angle(e, id);
            self.inspect_sight(e, id);
            self.inspect_building_spline(e, id);
            self.inspect_line(e, id);
            self.inspect_river(e, id);
            self.inspect_river_tail(e, id);
        }
    }

    fn viewport_modes(&mut self, e: &mut Editor) -> bool {
        self.draw_mode_chips(e)
    }

    fn leave_mode(&mut self, _: &mut Editor) {
        self.set_mode(TileMode::Select);
    }

    fn can_centre_drag(&self, e: &Editor) -> bool {
        self.mode == TileMode::Select
            && self.gesture.is_none()
            && !self.over_point
            && !self.drawing
            && self.placing.is_none()
            && self.flip.is_none()
            && primary(e).is_some()
    }

    fn duplicate_items(&mut self, e: &mut Editor, items: &[SourceRef]) -> Option<Vec<SourceRef>> {
        Some(self.copies_in_working_layer(e, items).unwrap_or_else(|err| {
            self.status = err;
            vec![]
        }))
    }

    fn begin_centre_drag(&mut self, e: &mut Editor) -> bool {
        // Shift held: copies of the selection are dragged, the originals stay (as the gizmo's axes do): Duplicate, by a drag.
        if gui::io().KeyShift {
            match self.duplicate_selection(e, true, true) {
                Ok(m) => {
                    self.status = m;
                    return self.grabbing();
                }

                Err(err) => self.status = err,
            }
        }

        let begun = self.begin_grab(e);
        if let Some(Gesture::Grab(g)) = &mut self.gesture {
            g.drag = true;
        }

        begun
    }

    fn camera_chip(&mut self, e: &mut Editor) {
        self.draw_camera_views(e);
    }

    fn snap_chip(&mut self, e: &mut Editor) {
        if document_id(e).is_some() {
            let u = crate::units::unit(e);
            self.draw_snap_settings(u);
        }
    }

    fn snapping(&mut self, e: &mut Editor) -> Option<String> {
        let u = crate::units::unit(e);
        document_id(e).and_then(|_| self.snapping_summary(u))
    }

    fn unsaved_work(&self) -> Vec<String> {
        self.scratch_set
            .iter()
            .filter(|s| !s.entries.is_empty())
            .map(|s| format!("the new vegetation set ({} kind(s) of tree; Tile tool, the Inspector)", s.entries.len()))
            .collect()
    }

    fn share_menu(&mut self, e: &mut Editor) -> bool {
        self.share_menu_items(e);
        true
    }

    fn reloads(&self, e: &Editor) -> bool {
        document_id(e).is_some()
    }

    /// The tile closed and opened again: by its database entry and variation when it has one (else its folder), the same copy (a kit's
    /// tile that has a project too opens as the kit's again).
    fn reload(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        let id = document_id(e)?;
        let p = e.docs.find_as::<TileDocument>(id)?.project();
        let dir = p.dir.clone();
        let (target, variation) = match (&p.entry, &p.raw_root) {
            (Some(entry), Some(root)) => {
                let v = (0..entry.variations().len())
                    .find(|&i| crate::kit_copy_prompt::same_folder(&entry.variation_folder(root, i), &dir))
                    .map(|i| i.to_string())
                    .unwrap_or_default();
                (entry.file().display().to_string(), v)
            }

            _ => (dir.display().to_string(), String::new()),
        };

        e.close_document(id);
        if !dir.starts_with(Self::workspace_dir(e)) {
            self.kit_choice = Some(dir);
        }

        Some(self.open_tile(e, &target, &variation).map(|m| format!("reloaded: {m}")))
    }

    fn export_menu(&mut self, e: &mut Editor) -> bool {
        let has = document(e).is_some();

        // A combined project's variations: the exports below write those ticked.
        let all = document(e).map(|d| d.tile().variations().to_vec()).unwrap_or_default();
        if !all.is_empty() {
            gui::text_disabled("Variations to export:");
            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "A combined project: For Assembly Kit, As exported tile and To mod pack write each ticked variation in its own folder. \
                     Launch in game asks which variation to launch.",
                );
            }

            for v in &all {
                let mut on = !self.export_skip.contains(v);
                if gui::checkbox(&format!("{v}##export_variation"), &mut on) {
                    self.export_skip.retain(|x| x != v);
                    if !on {
                        self.export_skip.push(v.clone());
                    }
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Ticked: the exports below write this variation.");
                }
            }

            gui::separator();
        }

        // A game without the tiles in its kit (Rome 2) exports into mod packs only.
        if e.game().features.kit_tiles {
            if gui::menu_item(&format!("{}  For Assembly Kit", icons::PACKAGE_CHECK), None, false, has) {
                let msg = self.save_for_kit_ask(e).unwrap_or_else(|m| format!("export for the Assembly Kit failed: {m}"));
                e.status(&msg, false);
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(
                    "Writes the tile as TEd reads it (tile.ted, the river files, the maps, its database entry) into an Assembly Kit; what TEd lacks is converted or dropped (see the log). Files it replaces keep a .bak.",
                );
            }
        }

        if gui::menu_item(&format!("{}  As exported tile...", icons::FOLDER), None, false, has) {
            let title = "Folder for the exported tile (its terrain/tiles/... and the tile database go under it)";
            e.pick_export_folder(EXPORTED_TILE_KEY, title, |e, out| {
                e.with_tool::<TileTool, _>(|t, e| {
                    if !t.terrain_blocked(e, crate::terrain_prompt::Then::Exported(out.clone())) {
                        let msg = t.save_exported(e, &out, None).unwrap_or_else(|m| format!("export failed: {m}"));
                        e.status(&msg, false);
                    }
                });
            });
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Saves the tile, then writes it as the game reads it (the exported tile's folder and the tile database) under a folder you choose.",
            );
        }

        if gui::menu_item(&format!("{}  To mod pack...", icons::PACKAGE_PLUS), None, false, has) {
            self.open_pack_dialog(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Writes the tile as the game reads it into a mod pack (the pack's files of the tile's folder are replaced): with the tile database, or, for a tile in no tile map, with a custom battle map of it.",
            );
        }

        true
    }

    fn edit_menu(&mut self, e: &mut Editor) {
        if document_id(e).is_some() {
            gui::separator();
            self.selection_items(e);
        }
    }

    fn snap_gizmo_move(&self, e: &Editor, item: wce_scene::render_scene::SourceRef, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        let (Some(d), Some(elem)) =
            (document_id(e).and_then(|id| e.docs.find_as::<TileDocument>(id)), wce_tile_editor::tile_document::elem_of(item.item))
        else {
            return to;
        };

        // Only the axes the handle moved: the other stays where it is, off the grid or not.
        let (snap_x, snap_z) = ((to[0] - from[0]).abs() > 1e-3, (to[2] - from[2]).abs() > 1e-3);
        let snap_y = (to[1] - from[1]).abs() > 1e-3;
        if !(snap_x || snap_z || snap_y) || !d.tile().is_instance(elem) {
            return to;
        }

        let p = self.snap_axes(d, Float3::new(to[0], to[1], to[2]), Some(elem), snap_x, snap_z);
        let y = if snap_y { self.snap_height(to[1]) } else { to[1] };
        [p.x, y, p.z]
    }

    fn snap_gizmo_rotate(&self, e: &Editor, item: wce_scene::render_scene::SourceRef, _frame: &Float4x4, moved: Float4x4) -> Float4x4 {
        if self.angle_tolerance <= 0.0
            || self.angle_step <= 0.0
            || wce_tile_editor::tile_document::elem_of(item.item).is_none()
            || document_id(e).is_none()
        {
            return moved;
        }

        snap_heading(moved, self.angle_step, self.angle_tolerance)
    }

    fn left_drag_selects(&self, _e: &Editor) -> bool {
        self.flip.is_none()
            && self.mode == TileMode::Select
            && !self.drawing
            && !matches!(
                self.gesture,
                Some(Gesture::Grab(_) | Gesture::LightRadius { .. } | Gesture::ShelterTarget { .. } | Gesture::RiverWidth { .. })
            )
            && self.placing.is_none()
            && !self.box_select.armed
    }

    fn box_drag(&mut self, e: &mut Editor, from: (i32, i32), to: (i32, i32), done: bool) {
        self.drag_box(e, from, to, done);
    }

    fn tool_gizmo(&self, e: &Editor, dragging: bool) -> Option<wce_foundation::math::Float4x4> {
        self.flip_gizmo(e, dragging)
    }

    fn tool_gizmo_moved(&mut self, _: &mut Editor, frame: &wce_foundation::math::Float4x4) {
        self.flip_gizmo_moved(frame);
    }

    fn writing(&self) -> Option<String> {
        self.launch.worker.as_ref().is_some_and(|w| !w.is_finished()).then(|| "the launch's pack".to_owned())
    }

    fn open_gesture(&self) -> Option<&'static str> {
        self.gesture.as_ref().map(Gesture::name)
    }

    fn claims_left_button(&self, e: &Editor) -> bool {
        self.flip.is_some()
            || self.area_painting(e)
            || self.mode != TileMode::Select
            || self.drawing
            || self.grabbing()
            || self.placing.is_some()
            || self.box_select.armed
            // On a point of the selected line or polygon (or dragging one): the press is the point's, not the gizmo's, whose centre
            // may be on it (a river's first point).
            || self.over_point
            || matches!(self.gesture, Some(Gesture::Point { .. } | Gesture::Ford { .. } | Gesture::RiverWidth { .. }))
            || (self.river_ui.drawing_ford && self.selected_river(e).is_some())
    }

    fn open(&mut self, e: &mut Editor, path: &str, from_packs: bool) -> Result<Box<dyn Document>, String> {
        if from_packs {
            return Err("tiles are opened from the assembly kit folders on disk".to_owned());
        }

        let dir = tile_dir_of(path);

        // Opened by its database entry: the entry file is the root, the folder is what it names.
        let mut project = match self.browse.pending_entry.take() {
            Some(entry) => TileProject::open_entry(&entry, self.browse.pending_variation.take()),
            None => TileProject::open(&dir),
        }
        .map_err(|err| err.to_string())?;

        // A kit's tile with a project (saved before) opens as the project, unless the kit's copy is asked for (Import from Assembly Kit).
        let projects = Self::workspace_dir(e);
        let chosen = self.kit_choice.take_if(|k| crate::kit_copy_prompt::same_folder(k, &project.dir)).is_some();
        let kit_copy = std::mem::take(&mut self.open_kit_copy) || chosen;
        if !kit_copy
            && !project.dir.starts_with(&projects)
            && let Some(folder) = wce_tile_editor::tile_document::kit::tile_folder(&project.dir)
        {
            let mirror = projects.join("raw_data").join(&folder);
            if wce_tile::tile_project::has_tile(&mirror) {
                project = TileProject::open(&mirror).map_err(|err| err.to_string())?;
                self.status = format!(
                    "opened the project of {folder} (its tile.wce); File > Revert > To the Assembly Kit's version takes the kit's copy again"
                );
                log::info(self.status.clone());
            }
        }

        if !project.warning.is_empty() {
            log::warn(project.warning.clone());
            self.status = project.warning.clone();
        }

        e.pending_focus = Some("Tile".to_owned());
        let mut doc = self.make_document(e, project)?;
        self.check_on_open(&mut doc);
        Ok(Box::new(doc))
    }

    /// The tile opened from its copy (in the kit's layout, with its entry), saving where the tile did: its first Save writes every file
    /// there.
    fn restore(
        &mut self,
        e: &mut Editor,
        copy: &std::path::Path,
        meta: &wce_editor_core::autosave::AutosaveMeta,
    ) -> Result<Option<Box<dyn Document>>, String> {
        let dir = copy.join(&meta.inner);
        let project = TileProject::open(&dir).map_err(|err| err.to_string())?;
        if !project.warning.is_empty() {
            log::warn(format!("{}: {}", meta.title, project.warning));
        }

        self.restoring = true;
        let doc = self.make_document(e, project);
        self.restoring = false;
        let mut doc = doc?;
        doc.set_restored(meta.target.clone());
        self.check_on_open(&mut doc);
        e.pending_focus = Some("Tile".to_owned());
        Ok(Some(Box::new(doc)))
    }

    fn pack_items(&mut self, e: &mut Editor) -> Vec<wce_editor::tool::PackItem> {
        self.project_tiles(e)
    }

    fn project_uses(&mut self, e: &mut Editor) -> Option<wce_editor::tool::ProjectUses> {
        let files = self.game_files(e)?;
        Some(crate::project_items::uses_of_scenes(e, files))
    }

    fn draw_pack_item(&mut self, e: &mut Editor, id: &str) -> Option<String> {
        self.draw_project_tile(e, id)
    }

    fn answer_pack_item(&mut self, e: &mut Editor, id: &str, answer: &str) -> Result<(), String> {
        Self::answer_project_tile(e, id, answer)
    }

    fn pack_item_job(&mut self, e: &mut Editor, id: &str) -> Result<wce_editor::tool::PackItemJob, String> {
        self.project_tile_job(e, id)
    }

    fn pack_item_done(&mut self, _e: &mut Editor, kept: Box<dyn Any + Send>) {
        if let Ok(game) = kept.downcast::<Arc<wce_tile_io::attila::workflow::Game>>() {
            self.exported_game = Some(*game);
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl TileTool {
    /// A tile's document, from its project: its prefab references filled in, the library's prefabs and buildings handed over, the tool's
    /// display settings (the Prefab tool's stage is made so too).
    ///
    /// # Errors
    ///
    /// A prefab reference does not read.
    pub(crate) fn make_document(&mut self, e: &mut Editor, mut project: TileProject) -> Result<TileDocument, String> {
        let projects = Self::workspace_dir(e);

        // The prefabs placed as references get their contents (and their overrides); a save keeps what they differ by.
        let lib = self.prefab_library(e);
        let missing = project.fill_prefab_references(&|k| lib.contents(k)).map_err(|err| err.to_string())?;
        if !missing.is_empty() {
            log::warn(format!("no prefab {}: their references are kept empty", missing.join(", ")));
        }

        project.prefab_base = Some(self.prefab_source());
        project.prefab_ground = Some(self.prefab_ground_source());

        project.game_kit = wce_tile::vegetation::params_kit(&wce_tile::sources::kit_raw_roots(e.settings_ref()));

        // From the Assembly Kit: the groups that are exact copies of a prefab become references to it (Tile > Prefabs does it again).
        if !project.dir.starts_with(&projects) && !self.restoring {
            let index = self.content_index(e);
            let found = wce_tile::prefab_refs::recognise(&project.scene, &index, &|n| lib.get(n).is_some());
            if !found.copies.is_empty() || found.named_but_different != 0 {
                project.make_references(&found.copies).map_err(|err| err.to_string())?;
                log::info(crate::prefab_panel::recognised_message(found.copies.len(), found.named_but_different));
            }
        }

        // A project decompiled before 2026-11-12: its whole-tile exclusion polygon (no generated trees) becomes polygons around the static
        // trees, before the document is made from it (it opens modified: saving keeps it).
        let converted = match wce_tile_editor::tile_document::convert_whole_tile_exclusion(&mut project) {
            Ok(Some(n)) => {
                log::info(format!(
                    "{}: the exclusion polygon over the whole tile became {n} around the static trees, so the trees are generated around them (save to keep it)",
                    project.dir.display()
                ));
                true
            }
            Ok(None) => false,
            Err(err) => {
                log::warn(format!("{}: the exclusion polygon over the whole tile was not converted: {err}", project.dir.display()));
                false
            }
        };

        let mut doc = TileDocument::new(project, e.live_files());
        if converted {
            doc.set_converted_on_open();
        }

        let mut tables = vec![projects.join("raw_data")];
        tables.extend(e.settings_ref().assembly_kit_raw_dirs());
        doc.set_building_tables(tables);
        if let Some([categories, models]) = self.pack_building_categories(e) {
            doc.set_pack_categories(categories);
            doc.set_pack_models(models);
        }

        doc.set_blend_encoder(wce_tile_io::three_kingdoms::dxt5::dds_dxt5_edited);
        doc.set_carried_heights(wce_tile_io::three_kingdoms::terrain_edit::carried_heights);
        doc.set_projects_root(Some(projects));
        doc.set_colour_kit(self.battle_database_roots(e));
        let look = TerrainLook { climate: e.game().map.tile_climate.to_owned(), ..Default::default() };
        doc.tile_mut().set_terrain_look(&mut e.scene, look);

        let settings = e.tool_settings::<TileSettings>(SETTINGS_ID);
        doc.tile_mut().display_mut().show_sea = settings.show_sea;
        if !settings.show_vfx_boxes {
            doc.tile_mut().display_mut().hidden_types.insert(VFX_TYPE.to_owned());
        }

        Ok(doc)
    }
}

/// The Assembly Kit with the tiles (its folder, with `raw_data/terrain/tiles`): the first of the settings' kits that has them (the exports'
/// vegetation parameters come from it).
pub(crate) fn kit_raws(e: &Editor) -> Vec<PathBuf> {
    wce_tile::sources::assembly_kit_roots(e.settings_ref())
}

impl TileTool {
    /// The buildings' categories and model folders in the mounted packs, read once for them (none without rpfm's schema: the Assembly Kits'
    /// tables alone).
    fn pack_building_categories(&mut self, e: &Editor) -> Option<[PackCategories; 2]> {
        let vfs = e.vfs()?.clone();
        if let Some((mounted, categories)) = &self.pack_categories
            && Arc::ptr_eq(mounted, &vfs)
        {
            return Some(categories.clone());
        }

        let schema = walls_schema(e).ok()?;
        let categories = wce_tile_io::attila::game_data::building_categories_in_packs(&vfs, &schema).map(Arc::new);
        self.pack_categories = Some((vfs, categories.clone()));
        Some(categories)
    }

    /// The game's mounted files with its buildings' model folders, for the checks of what the scenes place.
    pub(crate) fn game_files(&mut self, e: &Editor) -> Option<crate::share_prompt::GameFiles> {
        let models = self.pack_building_categories(e).map(|[_, models]| models).unwrap_or_default();
        Some(crate::share_prompt::GameFiles { files: e.files()?, models })
    }
}

/// rpfm's schema of the current game, for the procedural walls' database rows (`walls_schema_path`).
///
/// # Errors
///
/// None is found, or it doesn't read.
pub(crate) fn walls_schema(e: &Editor) -> Result<rpfm_lib::schema::Schema, String> {
    let path = walls_schema_path(e)?;
    rpfm_lib::schema::Schema::load(&path, None).map_err(|err| format!("{}: {err}", path.display()))
}

/// Where rpfm's schema of the current game for the walls' database rows is: `WCE_RPFM_SCHEMA`, else the DB schemas folder's, else rpfm's
/// own (`wce_foundation::settings::rpfm_schema_path`).
pub(crate) fn walls_schema_path(e: &Editor) -> Result<PathBuf, String> {
    let game = e.game();
    wce_foundation::settings::rpfm_schema_path(game)
        .ok_or_else(|| format!("the walls' database rows need rpfm's {} schema: {} in the DB schemas folder (Settings > General) or rpfm's; Help > Update Manager downloads it", game.display_name, game.rpfm_schema))
}

/// A wall's layout in one line: base, length, corners, runs, steps, attached ends (scene units).
pub fn wall_summary(l: &WallLayout) -> String {
    let ends = l.ends.iter().map(|a| a.as_ref().map_or("free".to_owned(), |a| format!("on {}", a.key))).collect::<Vec<_>>();
    format!(
        "{} wall on {}: {:.0} long, {} corner(s), {} run(s), {} step section(s); ends {} / {}",
        if l.profile.walkway > 10.0 { "15 m" } else { "8 m" },
        l.profile.key,
        l.plan.length,
        l.plan.corners.len(),
        l.plan.runs.len(),
        l.plan.steps.len(),
        ends[0],
        ends[1],
    )
}

/// How far from a light, across, a ray meets the light's horizontal plane (`None` when it does not, ahead).
/// Half the width of the line being drawn (`tool_overlay`): thinner than the finished edges (0.3).
const DRAWING_HALF: f32 = 0.2;

/// How far along the ray (`o`, the unit `dir`) a handle at `c` is when the ray passes over it: within 1.2 m of it, or 1.5 % of the
/// distance farther out (handles are drawn the same size on screen). `None` behind the camera or beside the handle.
fn handle_under_ray(c: Float3, o: Float3, dir: Float3) -> Option<f32> {
    let t = dot(c - o, dir);
    (t > 0.0 && length(c - (o + dir * t)) < 1.2f32.max(t * 0.015)).then_some(t)
}

/// The nearest of `handles` under the ray (`handle_under_ray`): its index (the first of equally near ones).
fn nearest_handle(handles: impl IntoIterator<Item = Float3>, o: Float3, dir: Float3) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, c) in handles.into_iter().enumerate() {
        if let Some(t) = handle_under_ray(c, o, dir)
            && best.is_none_or(|(_, b)| t < b)
        {
            best = Some((i, t));
        }
    }

    best.map(|(i, _)| i)
}

fn light_plane_distance(c: Float3, o: Float3, dir: Float3) -> Option<f32> {
    if dir.y.abs() < 1e-4 {
        return None;
    }

    let t = (c.y - o.y) / dir.y;
    (t > 0.0).then(|| {
        let p = o + dir * t;
        (p.x - c.x).hypot(p.z - c.z)
    })
}

/// The point of the outlines' edges nearest to `p` on the ground (x, z), within `reach`.
fn nearest_on_edges(outlines: &[(Vec<Float3>, bool)], p: Float3, reach: f32) -> Option<Float3> {
    let mut best = (reach * reach, None);
    for (pts, closed) in outlines {
        let n = pts.len();
        let edges = if *closed { n } else { n.saturating_sub(1) };
        for i in 0..edges {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (dx, dz) = (b.x - a.x, b.z - a.z);
            let len2 = dx * dx + dz * dz;
            let k = if len2 > 1e-9 { (((p.x - a.x) * dx + (p.z - a.z) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let q = Float3::new(a.x + dx * k, a.y + (b.y - a.y) * k, a.z + dz * k);
            let d2 = (q.x - p.x) * (q.x - p.x) + (q.z - p.z) * (q.z - p.z);
            if d2 < best.0 {
                best = (d2, Some(q));
            }
        }
    }

    best.1
}

/// A world matrix turned about the vertical through its position so that its heading (where its +z points, from north) is a whole number
/// of `step` degrees, when it is within `tolerance` degrees of one.
fn snap_heading(m: Float4x4, step: f32, tolerance: f32) -> Float4x4 {
    let heading = m.m[0][2].atan2(m.m[2][2]).to_degrees();
    let target = (heading / step).round() * step;
    let diff = target - heading;
    if diff.abs() > tolerance || diff.abs() < 1e-4 {
        return m;
    }

    let at = Float3::new(m.m[0][3], m.m[1][3], m.m[2][3]);
    translation(at) * wce_foundation::math::rotation_y(diff.to_radians()) * translation(Float3::new(-at.x, -at.y, -at.z)) * m
}

/// Reads the game's tables from their files in the app's `tables/<game key>` folder, each with the files over it of the mods loaded
/// (`wce_tile::user_files`): the wall and bridge bases, the road fences, the road types, the shores and the tile generator's
/// profiles and cliff sets.
pub(crate) fn load_tables(e: &Editor) {
    let (dir, game, mods) = (wce_tile::user_files::tables_dir(), e.settings_ref().game_profile().key, e.selected_mod_packs());
    wce_walls::profile::load(&dir, game, &mods);
    wce_walls::bridge::load(&dir, game, &mods);
    wce_tile::road_fences::load(&dir, game, &mods);
    wce_tile::road_dirt::load(&dir, game, &mods);
    wce_tile::shores::load(&dir, game, &mods);
    wce_tile::tile_gen::profile::load(&dir, game, &mods);
    wce_tile::tile_gen::cliff_sets::load(&dir, game, &mods);
}

#[cfg(test)]
mod snap_tests {
    use super::*;

    #[test]
    fn edges_and_headings_snap_within_reach() {
        let square = vec![(
            vec![Float3::new(0.0, 0.0, 0.0), Float3::new(10.0, 0.0, 0.0), Float3::new(10.0, 0.0, 10.0), Float3::new(0.0, 0.0, 10.0)],
            true,
        )];
        let q = nearest_on_edges(&square, Float3::new(4.0, 0.0, 1.0), 1.5).expect("near the bottom edge");
        assert!((q.x - 4.0).abs() < 1e-5 && q.z.abs() < 1e-5);
        assert!(nearest_on_edges(&square, Float3::new(5.0, 0.0, 5.0), 1.5).is_none(), "the middle is out of reach");
        let q = nearest_on_edges(&square, Float3::new(-0.5, 0.0, 5.0), 1.5).expect("the closing edge");
        assert!(q.x.abs() < 1e-5 && (q.z - 5.0).abs() < 1e-5);

        // 47 degrees snaps to 45 within 3, not within 1.
        let m = translation(Float3::new(3.0, 0.0, 4.0)) * wce_foundation::math::rotation_y(47f32.to_radians());
        let s = snap_heading(m, 15.0, 3.0);
        assert!((s.m[0][2].atan2(s.m[2][2]).to_degrees() - 45.0).abs() < 1e-3);
        assert!((s.m[0][3] - 3.0).abs() < 1e-5 && (s.m[2][3] - 4.0).abs() < 1e-5, "turned about its own position");
        let s = snap_heading(m, 15.0, 1.0);
        assert!((s.m[0][2].atan2(s.m[2][2]).to_degrees() - 47.0).abs() < 1e-3);
    }

    /// A handle is under the ray within 1.2 m up close and 1.5 % of the distance far out, never behind the camera; the nearest of several
    /// wins.
    #[test]
    fn handles_under_the_ray() {
        use super::{Float3, handle_under_ray, nearest_handle};
        let (o, dir) = (Float3::new(0.0, 0.0, 0.0), Float3::new(0.0, 0.0, 1.0));
        assert_eq!(handle_under_ray(Float3::new(1.0, 0.0, 10.0), o, dir), Some(10.0));
        assert_eq!(handle_under_ray(Float3::new(1.3, 0.0, 10.0), o, dir), None);
        assert_eq!(handle_under_ray(Float3::new(2.9, 0.0, 200.0), o, dir), Some(200.0));
        assert_eq!(handle_under_ray(Float3::new(0.0, 0.0, -5.0), o, dir), None);
        let handles = [Float3::new(5.0, 0.0, 10.0), Float3::new(0.5, 0.0, 30.0), Float3::new(0.0, 0.5, 20.0), Float3::new(0.0, 0.0, 20.0)];
        assert_eq!(nearest_handle(handles, o, dir), Some(2));
        assert_eq!(nearest_handle([], o, dir), None);
    }
}
