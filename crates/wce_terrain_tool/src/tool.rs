//! The Terrain tool: its panels (the Terrain panel's pages: `pages`), the map documents and the view of the active one.
//!
//! Opening a map reads it on a worker (a kit map is filled as BOB does: the kit's campaign battle map takes about a minute; its folder is
//! read into the model too), then makes its view's frame on another (the map's LF), then streams it around the camera
//! (`wce_map_view::MapView`) in the map's own frame: origin at the map's centre, x along the columns, z up the rows, heights from the sea.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::tool::Tool;
use wce_editor::{gui, icons, styled, theme};
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_foundation::log;
use wce_foundation::math::Float3;
use wce_foundation::worker::{Poll, Worker};
use wce_map_view::maps::{GAME_FAR_PLANE, PacksTree, game_map_folder, game_maps, load_map};
use wce_map_view::{MapView, Rings};
use wce_scene::lf_derive::LfDerive;
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain::LfRole;
use wce_terrain::MapKind;
use wce_terrain::lf_edit::{LfBrush, LfOp, LfStroke};
use wce_terrain::lf_patch;
use wce_terrain::pyramid::HeightPyramid;
use wce_terrain_editor::forest::item_tree;
use wce_terrain_editor::lf::{LfMirror, LfStrokeCommand};
use wce_terrain_editor::{MapDocument, MapSource};
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile::battle_map::context::{CELL, LfField, Spot};
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::{built_lf_heights, kit_maps};
use wce_tile_editor::terrain_bake::TerrainLook;
use wce_tile_editor::tile_document::context::{ContextRequest, Streamer, TileProvider, cache};
use wce_vfs::files::Files;

mod campaign;
mod campaign_map;
mod campaign_start;
mod commands;
mod open;
mod output;
mod pages;
mod paint;
mod view_chips;

use campaign::{CampaignCamera, campaign_camera_limits, campaign_roads, campaign_sea, campaign_snow};
use campaign_start::{StartPlaces, StartRead, read_start};
pub(crate) use campaign_start::{layouts_dir, make_start};
use commands::with_terrain;
use open::*;
pub(crate) use open::{kit_map_dir, kit_roots, map_kind};
use output::{EXPORT_KEY, EXPORT_TIP};
use pages::{Page, TilesBy};
pub(crate) use paint::TURN_STEP;
use paint::{LfPaint, LfPick, Painting};

#[path = "lf_region.rs"]
mod lf_region;

#[path = "areas.rs"]
mod areas;

#[path = "scene_panel.rs"]
pub(crate) mod scene_panel;

#[path = "create_panel.rs"]
mod create_panel;

#[cfg(test)]
#[path = "lf_region_tests.rs"]
mod lf_region_tests;

/// Scene units per metre (the tiles' editor units: the map context's frame is in them).
const UNIT: f64 = 2.0;

/// The Terrain tool's id: the owner of its documents.
pub const TERRAIN_TOOL_ID: &str = "terrain";

pub struct TerrainTool {
    maps: Vec<String>,

    /// How the map list shows each of `maps`: its name and where it is read from (`map_label`).
    map_labels: Vec<String>,
    map: i32,
    maps_for: Vec<PathBuf>,
    rings: Rings,

    /// The other kind's rings (a campaign map's while a battle map shows, and the other way), whether `rings` are a campaign map's, and
    /// whether the panel or a script changed each kind's (battle, campaign): unchanged, a campaign map takes its own defaults
    /// (`Rings::campaign`, by its cells a world unit).
    rings_other: Rings,
    rings_campaign: bool,
    rings_edited: [bool; 2],

    /// The shown campaign map's camera limits (`campaign_camera_limits`, read on a worker), by its document.
    camera_limits: Option<(DocumentId, Arc<std::sync::OnceLock<CampaignCamera>>)>,

    /// A campaign map's season in the view (`sp`, `su`, `au`, `wi`): the ground's textures of that season and its snow mask.
    season: String,

    /// A campaign map's weather (a lighting or environment file of its folder); none: the map's global lighting of the season.
    weather: Option<String>,

    /// A campaign map's climate stage in the view (none: the start's).
    climate_stage: Option<u32>,

    /// The view's chips: the widths of the pill at the top left and of those at the top right, and the faction picker's filter.
    look_chips_width: f32,
    view_chips_width: f32,
    view_filters: wce_editor::pickers::Filters,

    /// A campaign map's lighting spheres, blended at the camera every frame (none: one file lights the view).
    lighting: Option<crate::lighting::CampaignLighting>,

    /// A campaign map's skybox at the camera.
    skybox: Option<crate::skybox::CampaignSkybox>,

    /// A campaign map's borders and trade routes (read on a worker for the faction picked).
    lines: crate::lines::CampaignLinesView,

    /// The Map panel (the active map from above).
    map_panel: crate::map_panel::MapPanel,

    /// The brush on the heights, and each brush's settings.
    paint: LfPaint,
    brushes: wce_tool_ui::Brushes,
    lf_region: lf_region::Panel,

    /// The cell layers' painting; the fill run again after an edit of the layers it reads (and one wanted once the stroke ends).
    cells: crate::cell_paint::CellPaint,

    /// The tiles the cell brush would leave holes of, and what they were looked for with (`follow_big_tiles`).
    big_tiles: Vec<crate::big_tiles::Broken>,
    big_tiles_of: Option<paint::BigTilesKey>,
    cell_marks: crate::cell_marks::CellMarks,

    /// What the fill under the cursor takes, said there.
    fill_told: String,
    explicit: crate::explicit_tiles::ExplicitPanel,

    /// The `.terry` scene drawn and its creation modes.
    terry: crate::terry_view::TerryView,

    /// What the map has, as the Scene panel lists it, the panel, and the Create panel.
    outline: crate::outline::Outline,
    scene: scene_panel::ScenePanel,
    create: create_panel::CreateUi,

    /// What the picked ones were asked to do that needs the view: to stand on the ground; the camera at one.
    put_down: bool,
    look_at: Option<u64>,

    /// What was picked as of the last frame, of the scene and of the campaign's start (`follow_selection`).
    was_picked: (Option<SourceRef>, Option<u64>),

    /// The dock of the Map panel, where the Scene and Create panels go the first time.
    left_dock: gui::ImGuiID,
    trees: crate::trees::Trees,
    box_select: wce_editor::box_select::BoxSelect,
    layout: crate::layout_view::LayoutView,
    placements: crate::placements::PlacementsPanel,
    props: crate::prop_models::PropModels,

    /// The campaign start's armies, navies and agents: their figures, and their edits.
    figures: crate::start_figures::StartFigures,
    armies: crate::armies::Armies,
    settlements: crate::settlements::Settlements,
    factions: crate::factions::Factions,

    /// The startpos being made again of tables whose settlements changed, and when they last did (`follow_settlements`).
    remake: Option<Worker<Result<campaign_start::Remade, String>>>,
    remake_seen: (DocumentId, u64),
    remake_from: Option<std::time::Instant>,

    /// The campaign map's hexes being read, and the document they were last read for (`read_hexes`).
    hex_reading: Option<campaign_map::HexReading>,
    hexes_read: DocumentId,

    /// The last checks of the shown map.
    findings: Vec<crate::validate::Finding>,
    refill: crate::refill::Refill,

    /// The battle catchment areas' generator and its preview.
    areas: areas::Areas,
    refill_wanted: bool,
    painting: Option<Painting>,

    /// What the mouse is doing with Alt held, said beside it.
    said: Option<String>,

    /// The shown map's fields mirrored into its view (a kit map's land and sea LF on the view's lattices), and the view's sea LF.
    mirror: Option<Arc<LfMirror>>,
    sea_mirror: Option<Arc<LfMirror>>,
    sea_lf: Option<Arc<wce_scene::render_scene::LfMap>>,
    ring: (wce_scene::render_scene::LayerId, wce_scene::render_scene::EntityId),

    /// The shown map's LF picking, and the cursor's point on it (frame, scene units) with its raw LF height.
    pick: Option<LfPick>,
    cursor: Option<(Float3, f32)>,

    /// The Terrain panel's page, how its Tiles page edits, and the document it was last opened for.
    page: Page,
    tiles_by: TilesBy,
    page_of: DocumentId,

    /// The document whose campaign's start was asked for (`read_game_start`), and whether it is to be the project's once read.
    start_read: DocumentId,
    start_kept: bool,

    /// The map on the scene and the document it shows, the one whose view is being made, the camera of each map last shown.
    view: MapView,
    shown: DocumentId,
    building: DocumentId,
    cameras: std::collections::HashMap<DocumentId, wce_scene::camera::Camera>,

    /// A job on its way (one at a time) and what it is doing.
    worker: Option<Worker<Job>>,
    busy: String,

    /// When the job on its way started (the panel shows how long it has taken).
    busy_since: Option<std::time::Instant>,
    status: String,

    /// The packs' tiles in the kit's layout (a placement no kit has; a map of the packs names the packs' tiles), and the kits' tile roots.
    packs: Option<Arc<PacksTree>>,
    provider: Option<TileProvider>,
    db: Option<(Vec<PathBuf>, u64, Arc<TileDatabase>)>,
    campaign_db: Option<(Vec<PathBuf>, u64, Arc<TileDatabase>)>,

    /// The export on its way, and the last one done (what Launch in game ships).
    export: Option<crate::export::ExportJob>,
    exported: Option<crate::export::Exported>,

    /// A launch waiting for its export (the BCA, dry run, ignore movie packs), and the game launched.
    launch_after_export: Option<(crate::launch::Spot, bool, bool)>,
    launched: Option<wce_launch::launch::Running>,

    /// The stray movie-type packs the launch question lists, while it is open.
    launch_question: Option<Vec<String>>,
}

impl Default for TerrainTool {
    fn default() -> Self {
        Self {
            maps: vec![],
            map_labels: vec![],
            map: 0,
            maps_for: vec![],
            rings: Rings::default(),
            rings_other: Rings::default(),
            rings_campaign: false,
            rings_edited: [false, false],
            camera_limits: None,
            season: "su".to_owned(),
            weather: None,
            climate_stage: None,
            look_chips_width: 0.0,
            view_chips_width: 0.0,
            view_filters: Default::default(),
            lighting: None,
            skybox: None,
            lines: crate::lines::CampaignLinesView::default(),
            map_panel: crate::map_panel::MapPanel::new(),
            paint: LfPaint::default(),
            brushes: wce_tool_ui::Brushes::new(paint::first_brush()),
            lf_region: Default::default(),
            cells: crate::cell_paint::CellPaint::default(),
            big_tiles: vec![],
            big_tiles_of: None,
            cell_marks: Default::default(),
            fill_told: String::new(),
            explicit: Default::default(),
            terry: Default::default(),
            outline: Default::default(),
            scene: Default::default(),
            create: Default::default(),
            put_down: false,
            look_at: None,
            was_picked: (None, None),
            left_dock: 0,
            trees: Default::default(),
            box_select: Default::default(),
            layout: Default::default(),
            placements: Default::default(),
            props: Default::default(),
            figures: Default::default(),
            armies: Default::default(),
            settlements: Default::default(),
            factions: Default::default(),
            remake: None,
            remake_seen: (0, 0),
            remake_from: None,
            hex_reading: None,
            hexes_read: 0,
            findings: vec![],
            refill: Default::default(),
            areas: Default::default(),
            refill_wanted: false,
            painting: None,
            said: None,
            mirror: None,
            sea_mirror: None,
            sea_lf: None,
            ring: (0, 0),
            pick: None,
            cursor: None,
            page: Page::default(),
            tiles_by: TilesBy::default(),
            page_of: 0,
            start_read: 0,
            start_kept: false,
            view: MapView::default(),
            shown: 0,
            building: 0,
            cameras: std::collections::HashMap::new(),
            worker: None,
            busy: String::new(),
            busy_since: None,
            status: String::new(),
            packs: None,
            provider: None,
            db: None,
            campaign_db: None,
            export: None,
            exported: None,
            launch_after_export: None,
            launch_question: None,
            launched: None,
        }
    }
}

/// How far from the camera's target a campaign map's settlements and props are drawn (world units): the props' 96 cells on Attila's map,
/// which on Thrones' and TDD's (3 cells a unit) would be half the distance.
const CAMPAIGN_PROP_REACH: f64 = 64.0;

impl TerrainTool {
    /// The view's request for a map document: the map's own frame (no open tile), the panel's rings.
    fn request(&self, e: &Editor, d: &MapDocument) -> Option<ContextRequest> {
        // The road tiles at the campaign's start (the view only).
        let m = &d.shown_placed();
        let roots = kit_roots(e);
        Some(ContextRequest {
            map: m.clone(),
            spot: Spot { x: (m.width / 2) as i32, y: (m.height / 2) as i32, rotation: 0x10 },
            cells: (0, 0),
            // A campaign map's heights: its database's `unit_scale` (`wce_tile::tile_project::height_unit`); its ground in the game's
            // world, the hex grid's (longer north to south), is the context's own (`Frame::z_stretch`).
            unit: if map_kind(&d.name).0 == MapKind::Campaign { 0.2 } else { UNIT },
            near: self.rings.near,
            mid: self.rings.mid,
            ground: self.rings.ground,
            far: self.view.far_ring(self.rings.far),
            bake_ground: true,
            raw_root: database_root(e).or_else(|| self.packs.as_ref().and_then(|p| p.raw().ok()))?,
            tile_roots: roots,
            game_kit: wce_tile::vegetation::params_kit(&wce_tile::sources::kit_raw_roots(e.settings_ref())),
            look: TerrainLook { season: self.season.clone(), ..TerrainLook::default() },
            trees: true,
            grass: false,
            plain: None,
            groups: None,
            cache: Some(cache::cache_dir()),
            provider: self.provider.clone(),
        })
    }

    /// Starts making the view's frame of a map document on a worker.
    fn start_view(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(rq) = e.docs.find_as::<MapDocument>(id).and_then(|d| self.request(e, d)) else { return };
        self.building = id;
        let files = e.files();
        self.busy = "reading the map's ground".to_owned();
        self.busy_since = Some(std::time::Instant::now());
        self.worker = Some(Worker::spawn("terrain view", move || Job::Built(id, Box::new(Streamer::new(rq, files)))));
    }

    /// A view's frame made: the view on the scene, the camera where it was on this map (else over the land nearest its centre).
    fn show(&mut self, e: &mut Editor, id: DocumentId, s: Box<Streamer>) {
        if self.shown != 0 {
            self.cameras.insert(self.shown, e.viewport.camera());
        }

        // The scene is the tile frame (128 units a cell). A battle map is drawn in its database's `unit_scale`, 2 game units a scene
        // unit. A campaign map's tiles in theirs (0.2: their texture repeats and detail distances), everything else in the campaign
        // world's, a cell its width over the map's cells (0.33391 / 128: the props, the skybox, the fog, the shadows; the engine's
        // campaign distances, `campaign_props_max_distance` 60, `campaign_sky_scale` 37.5, are in those).
        let frame = e.docs.find_as::<MapDocument>(id).filter(|d| map_kind(&d.name).0 == MapKind::Campaign).map(|d| d.terry_frame);
        e.scene.game_units = frame.map_or(UNIT as f32, |f| f.unit as f32);
        e.scene.terrain_units = if frame.is_some() { 0.2 } else { 0.0 };
        e.scene.z_stretch = if frame.is_some() { wce_scene::campaign_lighting::CAMPAIGN_Z_SCALE as f32 } else { 1.0 };
        e.scene.campaign = frame.is_some();
        let fog = self.lines.fog.clone();
        e.scene.campaign_shroud = frame.and(s.frame().lf.clone()).map(|lf| wce_scene::render_scene::CampaignShroud { lf, fog });
        if let Some(sky) = self.skybox.take() {
            sky.clear(e);
        }

        if frame.is_some()
            && let Some(name) = e.docs.find_as::<MapDocument>(id).map(|d| map_kind(&d.name).1.to_owned())
        {
            self.skybox = crate::skybox::CampaignSkybox::show(e, id, &name);
            // The borders and trade routes: read again for another map (its default faction).
            if self.lines.shown.as_ref().is_none_or(|s| s.0 != id) {
                self.lines.clear(e);
                self.lines.faction = None;
                self.lines.start(e, id, &name, None);
            }
        } else {
            self.lines.clear(e);
        }
        self.light(e, id);
        e.scene.campaign_sea = campaign_sea(e, id, &s);
        let start = e.docs.find_as::<MapDocument>(id).and_then(|d| d.view_roads.as_ref()?.climate_stage);
        let stage = self.climate_stage.or(start).unwrap_or(0);
        e.scene.campaign_snow = campaign_snow(e, id, &s.frame(), &self.season, stage);
        let lift = s.frame().lift(0.0, 0.0);
        let start = s.frame().lf.as_ref().and_then(|lf| land_near_centre(lf));
        // The fields on their own lattices are what is picked and painted (a campaign map draws views of them as the game reads them:
        // the frame's `lf_edit`, `sea_lf_edit`), and the mirrors make those views again over each edit.
        let frame = s.frame();
        self.pick = frame.lf_edit.clone().or_else(|| frame.lf.clone()).map(LfPick::new);
        self.cursor = None;
        self.painting = None;
        self.cells.steepness = None;
        self.sea_lf = frame.sea_lf_edit.clone().or_else(|| frame.sea_lf.clone());
        let doc = e.docs.find_as::<MapDocument>(id);
        let mirror = |role: LfRole,
                      lf: Option<&Arc<wce_scene::render_scene::LfMap>>,
                      drawn: Option<(&Arc<wce_scene::render_scene::LfMap>, LfDerive)>| {
            doc.and_then(|d| d.lf_field(role))
                .zip(lf)
                .and_then(|(field, lf)| LfMirror::of(field, lf.values.clone(), lf.nx, lf.nz))
                .map(|m| match drawn {
                    Some((d, derive)) => m.with_derived(d.values.clone(), derive),
                    None => m,
                })
                .map(Arc::new)
        };
        let land_box = frame.lf_edit.as_ref().zip(frame.lf.as_ref()).map(|(e, d)| (d, LfDerive::Box((e.nx / d.nx.max(1)).max(1) as u32)));
        let sea_drawn = frame.sea_lf_edit.as_ref().and(frame.sea_lf.as_ref()).map(|d| (d, LfDerive::GameSea));
        self.mirror = mirror(LfRole::Land, self.pick.as_ref().map(|p| &p.lf), land_box);
        self.sea_mirror = mirror(LfRole::Sea, self.sea_lf.as_ref(), sea_drawn);
        // The rings of the map's kind: a campaign map's by its own scale unless changed.
        if let Some(tf) = e.docs.find_as::<MapDocument>(id).map(|d| d.terry_frame) {
            let campaign = tf.y_from_lf;
            if campaign != self.rings_campaign {
                std::mem::swap(&mut self.rings, &mut self.rings_other);
                self.rings_campaign = campaign;
            }
            if campaign && tf.cell > 0.0 {
                let per_unit = 1.0 / tf.cell;
                if !self.rings_edited[1] {
                    let follow = self.rings.follow;
                    self.rings = Rings { follow, ..Rings::campaign(per_unit) };
                }
                // The settlements' and the props' models to 64 world units (96 cells on Attila's map, as before; 192 on Thrones').
                self.props.radius_cells = (CAMPAIGN_PROP_REACH * per_unit).ceil();
                if self.camera_limits.as_ref().is_none_or(|(d, _)| *d != id) {
                    self.camera_limits = Some((id, campaign_camera_limits(e)));
                }
            } else {
                self.camera_limits = None;
            }
        }
        self.view.begin(e, id, s, &self.rings, |_| vec![]);
        self.shown = id;
        self.building = 0;
        let cam = self.cameras.get(&id).copied().unwrap_or_else(|| {
            let target = start.unwrap_or(Float3::new(0.0, lift, 0.0));
            wce_scene::camera::Camera { eye: target + Float3::new(0.0, 1200.0, -900.0), target, ..e.viewport.camera() }
        });

        e.viewport.controller().set_camera(&cam);
        self.view.stream(e, &self.rings);
    }
}

impl TerrainTool {
    /// Where a viewport pixel's ray meets the shown map's LF.
    fn pick_at(&self, e: &Editor, x: i32, y: i32) -> Option<(Float3, f32)> {
        let (o, d) = e.viewport.ray(x, y)?;
        self.pick.as_ref()?.hit(o, d)
    }

    /// The map's summary and the view's streaming, as a table (each was one long line); what the tool last said, when it is something
    /// else (an error).
    fn draw_status(&self, e: &Editor) {
        let doc = e.docs.find_as::<MapDocument>(self.shown);
        let summary = doc.map(|d| (format!("{}: {}", d.name, d.summary()), d.summary_rows()));
        let said = summary.as_ref().is_none_or(|(line, _)| *line != self.status);
        let stats = self.view.stats.as_ref();
        if summary.is_none() && stats.is_none() {
            if !self.status.is_empty() {
                gui::text_wrapped(&self.status);
            }
            return;
        }

        if gui::begin_table("terrain_status", 2, gui::TABLE_SIZING_STRETCH_PROP, gui::v2(0.0, 0.0)) {
            // The labels as wide as the longest, the values the rest (wrapped).
            gui::table_setup_column("what", gui::COLUMN_WIDTH_FIXED, gui::calc_text_size("LF under the tile").x);
            gui::table_setup_column("value", gui::COLUMN_WIDTH_STRETCH, 0.0);
            let row = |label: &str, value: &str| {
                gui::table_next_row();
                gui::table_next_column();
                gui::text_disabled(label);
                gui::table_next_column();
                gui::text_wrapped(value);
            };
            if let Some((_, rows)) = &summary {
                for (k, v) in rows {
                    row(k, v);
                }
            }

            if let Some(s) = stats {
                let [near, mid, ground, far, blocks, merged, distant] = s.shown;
                row("chunks", &format!("{near} near, {mid} buildings, {ground} tile ground, {far} LF ground"));
                row("blocks", &format!("{merged} merged, {blocks} LF ground, {distant} distant"));
                if s.building > 0 {
                    gui::table_next_row();
                    gui::table_next_column();
                    gui::text_disabled("building");
                    gui::table_next_column();
                    gui::text_colored(theme::warning(), &s.building.to_string());
                }

                row("tiles", &format!("{} opened ({:.1} s), {} from the cache", s.opened, s.open_s, s.from_cache));
                if s.failed > 0 {
                    gui::table_next_row();
                    gui::table_next_column();
                    gui::text_disabled("not opened");
                    gui::table_next_column();
                    gui::text_colored(theme::error(), &format!("{} tiles", s.failed));
                }

                row("in memory", &format!("{} MB", s.mb));
                row("LF under the tile", s.lf_note.strip_prefix("LF under the tile ").unwrap_or(&s.lf_note));
                let first = s.first_s.map_or(String::new(), |t| format!(", first ring {t:.1} s"));
                row("loaded in", &format!("map {:.1} s{first}", s.map_s));
            }

            gui::end_table();
        }

        if said && !self.status.is_empty() {
            gui::text_wrapped(&self.status);
        }
    }

    /// The cursor's point on the LF for the panel: its map cell and metres above the sea.
    fn cursor_line(&self) -> Option<String> {
        let (p, raw) = self.cursor?;
        let f = self.view.frame()?;
        let (cx, cy) = f.cell_of(f64::from(p.x), f64::from(p.z));
        let metres = f64::from(raw) / 65535.0 * f.map.lf_height - f.map.vertical_offset;
        Some(format!("{cx:.1}, {cy:.1}  height {metres:.1} m"))
    }
}

impl TerrainTool {
    /// The checks of the shown map, again.
    fn validate(&mut self, e: &Editor) -> String {
        let roots = kit_roots(e);
        let packs = e.files().map(|f| crate::game_tiles::GameTiles::read(f.as_ref()));
        let shown = e.docs.find_as::<MapDocument>(self.shown);
        self.findings = shown.map(|d| crate::validate::check(d, &roots, packs.as_ref())).unwrap_or_default();
        let places = self.figures.places();
        let shown = self.armies.shown(e, self.shown);
        let found = [
            self.armies.check(e, self.shown, places.as_deref()),
            self.settlements.check(e, self.shown, shown.as_deref(), places.as_deref()),
            self.factions.check(e, self.shown, shown.as_deref(), &self.armies.lists.clone()),
        ];
        for (error, text, hex) in found.into_iter().flatten() {
            let cell = hex.zip(self.view.frame()).zip(places.as_ref()).map(|((hex, f), p)| {
                let (grid, at) = (p.grid(), p.grid().centre(hex));
                let (w, h) = (f64::from(f.map.width), f64::from(f.map.height));
                ((at.0 / grid.world.0 * w) as i32, ((1.0 - at.1 / grid.world.1) * h) as i32)
            });
            let severity = if error { crate::validate::Severity::Error } else { crate::validate::Severity::Warning };
            self.findings.push(crate::validate::Finding { severity, text, cell });
        }
        let errors = self.findings.iter().filter(|f| f.severity == crate::validate::Severity::Error).count();
        format!("{errors} errors, {} warnings", self.findings.len() - errors)
    }

    /// The camera over a map cell.
    fn look_at_cell(&self, e: &mut Editor, at: (i32, i32)) {
        let Some(f) = self.view.frame() else { return };
        let (fx, fz) = f.from_map.apply(f64::from(at.0) + 0.5, f64::from(at.1) + 0.5);
        let cam = e.viewport.camera();
        let target = Float3::new(fx as f32, f.lift(fx, fz), fz as f32);
        e.viewport.controller().set_camera(&wce_scene::camera::Camera { eye: target + Float3::new(0.0, 400.0, -300.0), target, ..cam });
    }

    /// The left button selects: no page's brush has it.
    fn selects(&self) -> bool {
        self.page != Page::Tiles && !self.paint.on
    }

    /// One thing of the scene or one of the start's is selected, never both: the one picked last.
    fn follow_selection(&mut self, e: &mut Editor) {
        let now = (e.selection.items().first().copied(), self.start_picked());
        if now.1.is_some() && now.1 != self.was_picked.1 {
            e.selection.clear();
        } else if now.0.is_some() && now.0 != self.was_picked.0 {
            (self.armies.selected, self.settlements.selected, self.factions.selected) = (None, None, None);
        }
        self.was_picked = (e.selection.items().first().copied(), self.start_picked());
    }

    /// The army, agent, settlement or faction selected, as a number.
    fn start_picked(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let id = self.armies.selected.as_ref().or(self.settlements.selected.as_ref()).or(self.factions.selected.as_ref())?;
        let mut h = std::hash::DefaultHasher::new();
        id.hash(&mut h);
        Some(h.finish())
    }

    /// Selects what a box took in: trees, props, effects and the rest.
    fn select_boxed(&mut self, e: &mut Editor, area: wce_editor::box_select::Area) {
        let doc = self.shown;
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return };
        // An entity may have several things in the scene.
        let mut seen = std::collections::HashSet::new();
        let inside: Vec<SourceRef> = (e.scene.entities().iter())
            .filter(|x| x.source.doc == doc && ![0, u64::MAX].contains(&x.source.item) && e.scene.pickable(x))
            .filter(|x| seen.insert(x.source.item))
            .filter(|x| {
                let m = if item_tree(x.source.item).is_some() {
                    Some(x.world)
                } else {
                    wce_editor_core::document::Document::item_transform(d, x.source)
                };
                let at = m.and_then(|m| e.viewport.project(Float3::new(m.m[0][3], m.m[1][3], m.m[2][3])));
                at.is_some_and(|at| area.contains(at))
            })
            .map(|x| x.source)
            .collect();
        let io = gui::io();
        let now = wce_editor::box_select::boxed(e.selection.items().to_vec(), inside, io.KeyShift, io.KeyCtrl);
        e.status(&format!("{} selected", now.len()), false);
        e.selection.replace(now);
    }

    /// The `.terry` height of the ground drawn at a point of a campaign map's scene.
    fn scene_height(&self, d: &MapDocument, x: f64, z: f64) -> Option<f64> {
        let t = d.terry_frame;
        let (fx, fz) = t.to_frame(x, z);
        t.y_from_lf.then(|| f64::from(self.view.ground_at(fx, fz)) * t.unit)
    }

    /// What was asked for that needs the view: the picked ones on its ground, the camera at one.
    fn follow_scene(&mut self, e: &mut Editor) {
        let view = &self.view;
        if std::mem::take(&mut self.put_down) {
            let items: Vec<u64> = e.selection.items().iter().filter(|s| s.doc == self.shown).map(|s| s.item).collect();
            let done = e.docs.find_as_mut::<MapDocument>(self.shown).map(|d| d.put_down(&items, &|x, z| view.ground_at(x, z)));
            if let Some(done) = done {
                crate::armies::Armies::say(e, done.map(|n| format!("{n} put on the ground")));
            }
        }
        // Trees of another model are other trees.
        if let Some(moved) =
            e.docs.find_as_mut::<MapDocument>(self.shown).map(|d| std::mem::take(&mut d.moved_trees)).filter(|m| !m.is_empty())
        {
            crate::picked::select(e, self.shown, &moved);
        }
        let Some(item) = self.look_at.take() else { return };
        let item = wce_scene::render_scene::SourceRef { doc: self.shown, item };
        let Some(m) = e.docs.find(self.shown).and_then(|d| d.item_transform(item)) else { return };
        let target = Float3::new(m.m[0][3], m.m[1][3], m.m[2][3]);
        let cell = 128.0;
        let cam = e.viewport.camera();
        let eye = target + Float3::new(0.0, 16.0 * cell, -20.0 * cell);
        e.viewport.controller().set_camera(&wce_scene::camera::Camera { eye, target, ..cam });
    }

    /// The left button while trees are planted or painted.
    fn trees_input(&mut self, e: &mut Editor, ev: &wce_editor::tool::ViewportEvent) -> bool {
        let at = self.spot().map(|s| (f64::from(s.at.x), f64::from(s.at.z)));
        let (frame, view) = (self.view.frame(), &self.view);
        let ground = |x: f64, z: f64| view.ground_at(x, z);
        let land = frame.as_deref().zip(self.props.trees(self.shown));
        let land = land.map(|(frame, trees)| crate::trees::Land { frame, trees, ground: &ground });
        let (taken, said) = self.trees.input(e, self.shown, ev, at, land);
        if let Some(said) = said {
            crate::armies::Armies::say(e, said);
        }
        taken
    }

    /// The left button while something of the `.terry`'s is made, or a line's points are edited.
    fn terry_input(&mut self, e: &mut Editor, ev: &wce_editor::tool::ViewportEvent) -> bool {
        use crate::terry_view::Drag;
        use wce_editor::tool::ViewportEventKind as K;
        let step = match ev.kind {
            K::Press => Some(Drag::Begins),
            K::Drag => Some(Drag::Goes),
            K::Release => Some(Drag::Ends),
            _ => None,
        };
        if let Some(step) = step {
            let at = self.cursor.map(|c| c.0).zip(e.docs.find_as::<MapDocument>(self.shown).map(|d| d.terry_frame));
            let at = at.map(|(p, t)| t.from_frame(f64::from(p.x), f64::from(p.z)).into());
            if let Some(said) = self.terry.drag_point(e, self.shown, step, at) {
                crate::armies::Armies::say(e, said);
                return true;
            }
        }
        if ev.kind != K::Press {
            return matches!(ev.kind, K::Drag | K::Release);
        }
        // A line's points are the ground's.
        let spot = if self.terry.mode == crate::terry_view::Mode::EditPoints { None } else { self.spot() };
        let p = spot.map(|s| s.at).or(self.cursor.map(|c| c.0));
        let rotation = spot.map_or([0.0; 3], |s| self.standing_rotation(&s));
        if let Some(p) = p
            && let Some(d) = e.docs.find_as::<MapDocument>(self.shown)
        {
            let t = d.terry_frame;
            let (x, z) = t.from_frame(f64::from(p.x), f64::from(p.z));
            let y = t.y_from_lf.then(|| f64::from(p.y) * t.unit);
            if let Some(m) = self.terry.click(e, self.shown, [x, z], y, rotation) {
                e.status(&m, false);
            }
        }
        true
    }

    /// The next window goes beside the Map panel the first time it is shown.
    pub(crate) fn dock_left(&self) {
        if self.left_dock != 0 {
            gui::set_next_window_dock_id(self.left_dock, gui::COND_FIRST_USE_EVER);
        }
    }

    /// The hex of the campaign map under the cursor.
    fn cursor_hex(&self) -> Option<(u32, u32)> {
        let (p, _) = self.cursor?;
        self.hex_at(p.x, p.z)
    }

    /// The hex of the campaign map at a point of the view.
    fn hex_at(&self, x: f32, z: f32) -> Option<(u32, u32)> {
        let (frame, places) = (self.view.frame()?, self.figures.places()?);
        let (x, y) = frame.cell_of(f64::from(x), f64::from(z));
        let (grid, w, h) = (places.grid(), f64::from(frame.map.width), f64::from(frame.map.height));
        grid.cell_at(x / w * grid.world.0, (1.0 - y / h) * grid.world.1)
    }

    /// The gizmo's drag is over: the figure or the town is where it was left. What was done, when one was dragged.
    fn gizmo_let_go(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        if self.settlements.towns.dragging() {
            let (shown, places) = (self.armies.shown(e, self.shown)?, self.figures.places()?);
            return self.settlements.gizmo_let_go(e, self.shown, &shown, &places);
        }
        self.armies.gizmo_let_go(e, self.shown, &mut self.figures)
    }

    /// Brings the camera to the character the armies' panels asked for.
    fn look_at_character(&mut self, e: &mut Editor) {
        let (id, region) = (self.armies.look_at_character.take(), self.settlements.look_at.take());
        if id.is_none() && region.is_none() {
            return;
        }
        // One of the two is selected, not both.
        if id.is_some() {
            self.settlements.selected = None;
        } else {
            self.armies.selected = None;
        }
        e.pending_focus = Some("Inspector".to_owned());
        let (Some(shown), Some(places), Some(f)) = (self.armies.shown(e, self.shown), self.figures.places(), self.view.frame()) else {
            return;
        };
        let cell = match (&id, &region) {
            (Some(id), _) => shown.character(id).and_then(|c| shown.cell(c, &places)),
            (None, region) => region.as_ref().and_then(|r| places.settlement_cell(r)),
        };
        let Some(cell) = cell else { return };
        let (world, at) = (places.grid().world, places.grid().centre(cell));
        let (x, z) = crate::armies::frame_point(&f, world, at);
        let target = Float3::new(x as f32, self.view.ground_at(x, z), z as f32);
        let cam = e.viewport.camera();
        // Ten world units off, whatever the view's units are: a figure is about two tall.
        let far = crate::armies::frame_point(&f, world, (at.0 + 10.0, at.1));
        let off = (far.0 - x).hypot(far.1 - z) as f32;
        e.viewport.controller().set_camera(&wce_scene::camera::Camera { eye: target + Float3::new(0.0, off, -off), target, ..cam });
    }

    fn draw_validation(&mut self, e: &mut Editor) {
        gui::separator_text("Check");
        let tip =
            "Colours in no database, cells no tile fits, explicit tiles, tiles in no kit, a campaign's land, sea, roads, armies and navies";
        if styled::wide_button("Check the map", gui::content_region_avail().x, true, tip) {
            let m = self.validate(e);
            e.status(&format!("Terrain: {m}"), false);
        }

        let mut go = None;
        for (i, f) in self.findings.iter().enumerate() {
            let col = if f.severity == crate::validate::Severity::Error { theme::error() } else { theme::warning() };
            gui::push_id_int(i as i32);
            gui::push_style_color(gui::COL_TEXT, gui::v4(col[0], col[1], col[2], col[3]));
            if gui::selectable(&f.text, false, 0) {
                go = f.cell;
            }

            gui::pop_style_color(1);
            gui::pop_id();
        }

        if let Some(at) = go {
            self.look_at_cell(e, at);
        }
    }
}

impl Tool for TerrainTool {
    fn id(&self) -> &str {
        TERRAIN_TOOL_ID
    }

    fn project_folder(&self) -> &'static str {
        "assembly_kit/raw_data/terrain/battles"
    }

    fn reloads(&self, e: &Editor) -> bool {
        self.worker.is_none() && e.docs.of_tool(TERRAIN_TOOL_ID).is_some_and(|id| e.docs.find_as::<MapDocument>(id).is_some())
    }

    /// File > Reload: the map closed and read again by its name, on a worker as its Open does (the editor asked about unsaved changes first).
    fn reload(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        if self.worker.is_some() {
            return Some(Err("the Terrain tool is reading a map: wait for it".to_owned()));
        }

        let id = e.docs.of_tool(TERRAIN_TOOL_ID)?;
        let name = e.docs.find_as::<MapDocument>(id)?.name.clone();
        e.close_document(id);
        self.refresh_maps(e);
        self.start_open(e, &name);
        Some(Ok(format!("reloading {name}")))
    }

    fn draw_menus(&mut self, e: &mut Editor) {
        self.draw_map_menu(e);
    }

    fn export_menu(&mut self, e: &mut Editor) -> bool {
        let can = e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| d.model().is_some());
        if gui::menu_item("Built files...", None, false, can && self.export.is_none()) {
            self.export_asked(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(EXPORT_TIP);
        }

        true
    }

    fn title(&self) -> &str {
        "Terrain"
    }

    fn game_settings_fields(&self) -> &'static [&'static str] {
        create_panel::GAME_FIELDS
    }

    fn icon(&self) -> &str {
        icons::MOUNTAIN
    }

    fn draw_panels(&mut self, e: &mut Editor) {
        self.handle_keys(e);
        self.draw_map_panel(e);
        self.dock_left();
        self.draw_scene_panel(e);
        self.draw_create_panel(e);
        self.draw_quick_add(e);
        self.brushes.draw_falloff_window::<create_panel::TerrainSettings>(e);
        self.draw_lf_region_window(e);
        self.map_panel.paint = self.cells.on || self.explicit.placing || self.terry.claims_left_button() || self.placements.claims();
        self.map_panel.outline = self.cells.dragging.or_else(|| {
            let at = self.map_panel.input.filter(|_| self.cells.on)?.cell;
            self.cells.reach(at).map(|[x0, y0, x1, y1]| [x0, y0, x1 - 1, y1 - 1])
        });
        self.map_panel.marks = e
            .docs
            .find_as::<MapDocument>(self.shown)
            .map(|d| [self.explicit.marks(d), self.placements.marks(d)].concat())
            .unwrap_or_default();
        // The tiles are seen as they are painted; the other layers (the climates, the cultures) only as a picture over the ground.
        let painted = e.docs.find_as::<MapDocument>(self.shown).filter(|_| self.cells.on).and_then(|d| d.model()).and_then(|m| {
            m.layers.get(self.cells.layer).is_some_and(|(r, _)| *r != wce_terrain::LayerRole::TileMap).then_some(self.cells.layer)
        });
        self.map_panel.follow_paint(painted);
        self.left_dock = self.map_panel.draw(e, self.shown, &self.view);

        // A `.terry` creation click in the Map panel (the cell's centre).
        if self.terry.claims_left_button()
            && let Some(i) = self.map_panel.input.filter(|i| i.pressed)
            && let Some(d) = e.docs.find_as::<MapDocument>(self.shown)
        {
            let (x, z) = d.terry_frame.of_cell(i.cell.0 as f64 + 0.5, i.cell.1 as f64 + 0.5, d.placed.width, d.placed.height);
            let (at, y) = ([x, z], self.scene_height(d, x, z));
            let turn = self.terry.turn_and_size().map_or(0.0, |t| *t.0);
            if let Some(m) = self.terry.click(e, self.shown, at, y, [0.0, turn, 0.0]) {
                e.status(&m, false);
            }
        }

        // A built map's placements in the Map panel.
        if self.placements.claims()
            && let Some(i) = self.map_panel.input
        {
            if let Some(d) = e.docs.find_as::<MapDocument>(self.shown) {
                self.placements.hover(d, i.cell);
            }

            if i.pressed {
                match self.placements.click(e, self.shown, i.cell) {
                    Ok(m) => e.status(&m, false),
                    Err(err) => e.status(&err, true),
                }
            }
        }

        // Placing an explicit tile in the Map panel.
        if self.explicit.placing
            && let Some(i) = self.map_panel.input
        {
            self.explicit.preview = e.docs.find_as::<MapDocument>(self.shown).and_then(|d| self.explicit.fits(d, i.cell));
            if i.pressed {
                match self.explicit.place(e, self.shown, i.cell) {
                    Ok(m) => e.status(&m, false),
                    Err(err) => e.status(&err, true),
                }
            }
        }

        // The cell paint in the Map panel.
        if self.cells.on
            && let Some(i) = self.map_panel.input
        {
            if i.pressed {
                self.cells.press(e, self.shown, i.cell);
            } else if i.down && self.cells.painting() {
                self.cells.drag(e, i.cell);
            } else if i.released
                && let Some(m) = self.cells.release(e)
            {
                e.status(&m, false);
            }
        }
    }

    fn default_layout(&self, dockspace: gui::ImGuiID) {
        let (left, center) = gui::dock_builder_split(dockspace, gui::DIR_LEFT, 0.24);
        let (right, center) = gui::dock_builder_split(center, gui::DIR_RIGHT, 0.25);
        let (bottom, center) = gui::dock_builder_split(center, gui::DIR_DOWN, 0.22);
        gui::dock_builder_dock_window("Viewport", center);
        let (map, left) = gui::dock_builder_split(left, gui::DIR_DOWN, 0.35);
        gui::dock_builder_dock_window("Map", map);
        gui::dock_builder_dock_window("Create", left);
        gui::dock_builder_dock_window("Scene", left);
        // One over the other: a figure is picked with its page's list in sight.
        let (below, right) = gui::dock_builder_split(right, gui::DIR_DOWN, 0.5);
        gui::dock_builder_dock_window("Terrain", right);
        gui::dock_builder_dock_window("Inspector", below);
        gui::dock_builder_dock_window("Assets", bottom);
        gui::dock_builder_dock_window("Log", bottom);
        gui::dock_builder_dock_window("History", bottom);
    }

    fn viewport_input(&mut self, e: &mut Editor, ev: &wce_editor::tool::ViewportEvent) -> bool {
        use wce_editor::box_select::Step;
        use wce_editor::tool::ViewportEventKind as K;
        match self.box_select.input(ev.kind, ev.x, ev.y) {
            Step::Passed => {}
            Step::Taken => return true,
            Step::Done(area) => {
                self.select_boxed(e, area);
                return true;
            }
        }
        self.cursor = self.pick_at(e, ev.x, ev.y);
        self.hover_surface(e, ev);
        // What is being made has the button first.
        if self.trees.claims() || self.trees.painting() {
            return self.trees_input(e, ev);
        }
        if self.terry.claims_left_button() && ev.button == 0 {
            return self.terry_input(e, ev);
        }
        if self.cells.on && ev.button == 0 {
            return self.cell_input(e, ev.kind);
        }
        if self.paint.on && ev.button == 0 && ev.kind != K::ContextMenu {
            return self.sculpt_input(e, ev);
        }

        if self.armies.on && self.settlements.borders.on && ev.button == 0 && ev.kind != K::ContextMenu {
            let (hex, region, lands) = (self.cursor_hex(), self.settlements.selected.clone(), self.settlements.lands(e, self.shown));
            if let Some(said) = self.settlements.borders.input(e, self.shown, ev, hex, region.as_deref(), &lands) {
                crate::armies::Armies::say(e, said);
            }
            return true;
        }

        if self.armies.on && self.settlements.making.placing && ev.kind != K::ContextMenu {
            let (hex, shown, places) = (self.cursor_hex(), self.armies.shown(e, self.shown), self.figures.places());
            if let Some((shown, places)) = shown.zip(places)
                && let Some(said) = self.settlements.placing_input(e, self.shown, &shown, &places, ev, hex)
            {
                if said.is_ok() {
                    self.armies.selected = None;
                    e.pending_focus = Some("Inspector".to_owned());
                }
                crate::armies::Armies::say(e, said);
            }
            return ev.button == 0;
        }

        let thing = Some(ev.hit_source).filter(|s| self.selects() && s.doc == self.shown && ![0, u64::MAX].contains(&s.item));
        if ev.kind == K::ContextMenu {
            let figure = || e.viewport.ray(ev.x, ev.y).is_some_and(|r| self.figures.pick(r).is_some());
            if let Some(thing) = thing.filter(|_| !figure()) {
                if !e.selection.contains(thing) {
                    e.selection.set(thing);
                }
                self.scene.menu_opens = true;
                return true;
            }
        }

        if self.armies.on {
            let hex = self.cursor_hex();
            let was = self.armies.selected.clone();
            let (taken, said) = self.armies.input(e, self.shown, &mut self.figures, ev, hex);
            if self.armies.selected.is_some() && self.armies.selected != was {
                self.settlements.selected = None;
                e.pending_focus = Some("Inspector".to_owned());
            }
            // A thing of the scene stands there: the editor selects it.
            if thing.is_some() && ev.kind == K::Click && ev.button == 0 && !taken {
                return false;
            }
            let there = || hex.zip(self.figures.places()).and_then(|(hex, p)| crate::settlements::at(&p, hex));
            match ev.kind {
                // No figure was there.
                K::Click if ev.button == 0 && !taken => {
                    self.settlements.selected = there();
                    self.settlements.towns.clicked = hex;
                    if self.settlements.selected.is_some() {
                        e.pending_focus = Some("Inspector".to_owned());
                    } else if !ev.ctrl && !ev.shift {
                        e.selection.clear();
                    }
                    return true;
                }
                K::ContextMenu if taken => {
                    let region = there();
                    let table = self.settlements.table(e, self.shown);
                    if let Some(menu) = self.armies.menu.as_mut().filter(|m| m.figure.is_none()) {
                        menu.capital = table.is_some_and(|t| region.as_ref().and_then(|r| t.of(r)).is_some_and(|s| s.capital));
                        menu.settlement.clone_from(&region);
                        if region.is_some() {
                            (self.settlements.selected, self.armies.selected) = (region, None);
                            self.settlements.towns.clicked = hex;
                        }
                    }
                }
                _ => {}
            }
            match said {
                Some(Ok(m)) => e.status(&m, false),
                Some(Err(err)) => e.status(&err, true),
                None => {}
            }
            return taken;
        }

        if self.placements.claims() {
            let cell = self.cursor_cell();

            if let Some(c) = cell
                && let Some(d) = e.docs.find_as::<MapDocument>(self.shown)
            {
                self.placements.hover(d, c);
            }

            if ev.button == 0 && ev.kind == wce_editor::tool::ViewportEventKind::Press {
                if let Some(c) = cell {
                    match self.placements.click(e, self.shown, c) {
                        Ok(m) => e.status(&m, false),
                        Err(err) => e.status(&err, true),
                    }
                }

                return true;
            }

            return false;
        }

        if self.explicit.placing {
            let cell = self.cursor_cell();

            self.explicit.preview = cell.and_then(|c| e.docs.find_as::<MapDocument>(self.shown).and_then(|d| self.explicit.fits(d, c)));
            if ev.button == 0 && ev.kind == wce_editor::tool::ViewportEventKind::Press {
                if let Some(c) = cell {
                    match self.explicit.place(e, self.shown, c) {
                        Ok(m) => e.status(&m, false),
                        Err(err) => e.status(&err, true),
                    }
                }

                return true;
            }

            return false;
        }

        false
    }

    fn writing(&self) -> Option<String> {
        self.export.as_ref().map(|j| format!("the export of {}", j.map))
    }

    fn open_gesture(&self) -> Option<&'static str> {
        if self.armies.dragging() {
            return Some("the figure's move");
        }
        if self.settlements.towns.dragging() {
            return Some("the town's move");
        }
        if self.settlements.borders.painting() {
            return Some("the brush stroke");
        }
        (self.painting.is_some() || self.cells.stroke_open() || self.trees.painting()).then_some("the brush stroke")
    }

    /// The gizmo's buttons: back to what they work on.
    fn leave_mode(&mut self, e: &mut Editor) {
        if self.in_mode() {
            self.leave_brush(e);
        }
    }

    fn viewport_modes(&mut self, e: &mut Editor) -> bool {
        self.draw_page_chips(e)
    }

    fn viewport_overlay(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        self.draw_view_chips(e, origin, size);
        self.draw_placement_chips(e, origin, gui::v2(size.x - self.view_chips_width - 4.0, size.y));
        // What the mouse does to a brush or a thing placed, beside it.
        if let Some(said) = self.said.take() {
            gui::set_tooltip(&said);
        }
        self.box_select.draw(origin);
        self.draw_sculpt_turn(e, origin);
        self.draw_selection_menu(e);
        if self.armies.on {
            let places = self.figures.places();
            self.armies.draw_context_menu(e, self.shown, places.as_deref());
            if let Some((asked, places)) = self.armies.asked.take().zip(places) {
                let said = self.settlement_asked(e, asked, &places);
                crate::armies::Armies::say(e, said);
            }
        }
    }

    fn shortcuts(&self) -> &'static [wce_editor::shortcuts::Action] {
        pages::SHORTCUTS
    }

    /// The selected figure's or town's: it moves from hex to hex, and does not turn.
    fn tool_gizmo(&self, e: &Editor, _: bool) -> Option<wce_foundation::math::Float4x4> {
        if !self.armies.on || self.armies.placing || e.viewport.gizmo != wce_editor::viewport::GizmoMode::Translate {
            return None;
        }
        if self.settlements.borders.on || self.settlements.making.placing {
            return None;
        }
        self.armies.gizmo(&self.figures).or_else(|| self.settlements.towns.gizmo())
    }

    fn tool_gizmo_turns(&self) -> bool {
        false
    }

    fn tool_gizmo_moved(&mut self, e: &mut Editor, frame: &wce_foundation::math::Float4x4) {
        let hex = self.hex_at(frame.m[0][3], frame.m[2][3]);
        match self.settlements.selected.clone().filter(|_| self.armies.selected.is_none()) {
            Some(region) => self.settlements.towns.gizmo_moved(e, self.shown, &region, frame, hex),
            None => self.armies.gizmo_moved(e, self.shown, &mut self.figures, frame, hex),
        }
    }

    fn inspect(&mut self, e: &mut Editor, _: &mut dyn wce_editor_core::inspector::Inspector) -> bool {
        if self.inspect_making(e) || self.inspect_sculpt(e) {
            return true;
        }
        let places = self.figures.places();
        if self.armies.inspect(e, self.shown, places.as_deref()) {
            return true;
        }
        let Some(shown) = self.armies.shown(e, self.shown).filter(|_| self.armies.on) else { return false };
        self.armies.poll_lists(e, false);
        if self.settlements.inspect(e, self.shown, &shown, &self.armies.lists.clone(), places.as_deref()) {
            return true;
        }
        // The religions are among the settlements' lists.
        self.settlements.poll_estates(e, false);
        let estates = self.settlements.estates.clone();
        match self.factions.inspect(e, self.shown, &shown, &self.armies, &estates) {
            Some(person) => {
                self.armies.selected = person;
                true
            }
            None => false,
        }
    }

    fn inspector_subject(&mut self, _: &Editor) -> Option<u64> {
        // Whatever the page: going back to the figures' is no new selection, which would bring the Inspector over the page.
        self.start_picked()
    }

    /// The camera has the right button.
    fn left_drag_selects(&self, _: &Editor) -> bool {
        true
    }

    fn box_drag(&mut self, e: &mut Editor, from: (i32, i32), to: (i32, i32), done: bool) {
        if !self.selects() {
            return;
        }
        if let Some(area) = self.box_select.drag(from, to, done) {
            self.select_boxed(e, area);
        }
    }

    fn claims_left_button(&self, _: &Editor) -> bool {
        self.paint.on
            || self.box_select.armed
            || self.cells.on
            || self.explicit.placing
            || self.terry.claims_left_button()
            || self.trees.claims()
            || self.placements.claims()
            || self.armies.on && (self.armies.claims() || self.settlements.borders.on || self.settlements.making.placing)
    }

    fn update(&mut self, e: &mut Editor) {
        self.poll(e);
        self.follow_page(e);
        self.follow_sculpt(e);
        self.follow_selection(e);
        // The start's figures are placed instead.
        if self.armies.placing && self.making().is_some() {
            self.stop_making(e);
        }
        self.read_game_start(e);
        self.read_hexes(e);
        if !e.viewport.dragging()
            && let Some(said) = self.gizmo_let_go(e)
        {
            crate::armies::Armies::say(e, said);
        }

        // A campaign map's lighting spheres and skybox, at the camera.
        if let Some(l) = self.lighting.as_mut() {
            l.update(e);
        }

        if let Some(s) = &self.skybox {
            s.update(e);
        }

        if self.shown != 0
            && let Some(name) = e.docs.find_as::<MapDocument>(self.shown).map(|d| map_kind(&d.name).1.to_owned())
        {
            self.lines.poll(e, self.shown, &name);
        }

        // The campaign camera's limits while its map shows (the battle's otherwise).
        let camera = self.camera_limits.as_ref().filter(|(d, _)| *d == self.shown).and_then(|(_, c)| c.get().copied()).unwrap_or_default();
        e.viewport.set_campaign_limits(camera.limits, e.game().map.campaign_camera_coupled, camera.lens);

        // The map closed: its view goes with it.
        if self.shown != 0 && e.docs.find(self.shown).is_none() {
            self.view.clear(e);
            e.scene.campaign = false;
            e.scene.terrain_units = 0.0;
            e.scene.z_stretch = 1.0;
            e.scene.vegetation_season.clear();
            e.scene.campaign_far = None;
            e.scene.campaign_shroud = None;
            self.lighting = None;
            if let Some(sky) = self.skybox.take() {
                sky.clear(e);
            }

            self.lines.clear(e);

            e.scene.campaign_sea = None;
            e.scene.campaign_snow = None;
            self.cameras.remove(&self.shown);
            self.shown = 0;
        }

        // The view follows the tool's map document.
        let active = e.docs.of_tool(TERRAIN_TOOL_ID).unwrap_or(0);
        if active != self.shown && active != self.building && self.worker.is_none() && e.docs.find_as::<MapDocument>(active).is_some() {
            self.start_view(e, active);
        }

        if self.shown != 0 {
            self.view.stream(e, &self.rings);
        }

        self.map_panel.apply_drape(e, self.shown, &self.view);
        self.follow_big_tiles(e);
        self.follow_cell_marks(e);
        self.update_ring(e);
        self.follow_lf_edits(e);
        self.follow_cell_edits(e);
        self.follow_refill(e);
        self.follow_areas(e);
        self.follow_export(e);
        if let Some(m) = self.launched.as_mut().and_then(wce_launch::launch::Running::poll) {
            self.launched = None;
            e.status(&format!("Launch in game: {m}"), false);
        }

        let frame = self.view.frame().filter(|_| self.shown != 0);
        {
            wce_foundation::wce_prof!("terrain_tool.terry");
            if let Some(d) = e.docs.find_as::<MapDocument>(self.shown) {
                self.outline.follow(self.shown, d);
            }
            self.follow_making(e);
            self.terry.update(e, self.shown, frame.clone(), &self.outline);
        }

        {
            wce_foundation::wce_prof!("terrain_tool.layout");
            self.layout.update(e, self.shown, frame.clone());
        }

        wce_foundation::wce_prof!("terrain_tool.props");
        self.props.season_bit = 1 << ["sp", "su", "au", "wi"].iter().position(|s| *s == self.season).unwrap_or(1);
        // A campaign map's far material, once the streamer has made it (every tile read: a while after the map opens), and each time it
        // bakes it again over an edit's cells.
        let mut far_ready = false;
        if e.scene.campaign
            && let Some(far) = self.view.streamer.as_ref().and_then(|s| s.far_map())
            && e.scene.campaign_far.as_ref().is_none_or(|f| f.id != Arc::as_ptr(&far) as u64)
            && let Some(frame) = self.view.frame()
        {
            let (sw, ne) = frame.corners();
            e.scene.campaign_far = Some(Arc::new(wce_scene::render_scene::CampaignFar {
                id: Arc::as_ptr(&far) as u64,
                size: far.size,
                diffuse: far.diffuse.clone(),
                normal: far.normal.clone(),
                corner: [sw.0 as f32, sw.1 as f32],
                extent: [(ne.0 - sw.0) as f32, (ne.1 - sw.1) as f32],
            }));
            e.scene.touch();
            far_ready = true;
        }
        // The blocks again, with the tiles' relief it carries: all of them the first time, those over the cells baked again after an edit.
        if far_ready && let Some(s) = self.view.streamer.as_mut() {
            match s.far_region() {
                Some(cells) => s.rebuild_blocks_over(cells),
                None => s.rebuild_far(),
            }
        }

        // A campaign map's vegetation takes the view's season (its forests' `<base>_<season>_diffuse.dds`: spring's `_sp` in the game's
        // turn-1 frame); a battle map's tiles set theirs.
        if e.scene.campaign && e.scene.vegetation_season != self.season {
            e.scene.vegetation_season.clone_from(&self.season);
        }
        // The tiles' models where the faction has not explored: none, as its trees (`MapView::set_hidden_models`).
        let sight = self.lines.sight.clone();
        let tf = e.docs.find_as::<MapDocument>(self.shown).map(|d| d.terry_frame);
        self.view.set_hidden_models(e, sight.as_ref().map(|s| Arc::as_ptr(s) as usize), || {
            let (s, tf) = (sight?, tf?);
            Some(Arc::new(move |x: f32, z: f32| {
                let (gx, gz) = tf.from_frame(f64::from(x), f64::from(z));
                !s.explored(gx, gz * tf.z_stretch)
            }))
        });
        let view = &self.view;
        self.props.sight = self.lines.sight.clone();
        self.props.follow_land(e, self.shown, false);
        self.props.update(e, self.shown, frame.clone(), &|x, z| view.ground_so_far(x, z), view.tiles_loaded(), &self.outline);
        self.props.pose_animated(e, self.shown, &self.outline);
        self.outline.touched.clear();
        self.outline.touched_trees.clear();
        wce_foundation::wce_prof!("terrain_tool.figures");
        // The player: the faction the lines are for (the panel's pick, else the map's default).
        self.figures.player = self.lines.shown.as_ref().filter(|(d, f)| *d == self.shown && !f.is_empty()).map(|(_, f)| f.clone());
        self.figures.sight = self.lines.sight.clone();
        self.figures.update(e, self.shown, frame.clone(), &|x, z| view.ground_at(x, z), self.season == "wi");
        let (places, region) = (self.figures.places(), self.settlements.selected.clone());
        let region = region.as_deref().filter(|_| self.armies.on);
        self.settlements.towns.follow(e, self.shown, region, places.as_deref(), frame.as_deref(), &|x, z| view.ground_at(x, z));
        let hover = self.cursor_hex().filter(|_| e.viewport.hovered);
        let borders = &mut self.settlements.borders;
        borders.update(e, self.shown, region, hover, places.as_deref(), frame.as_deref(), &|x, z| view.ground_at(x, z));
        let mut town = self.settlements.towns.marks();
        if self.settlements.making.placing {
            (town.planned, town.refused) = self.settlements.making.marks();
        }
        self.armies.update(e, self.shown, &self.figures, frame.as_deref(), &|x, z| view.ground_at(x, z), &town);
        self.look_at_character(e);
        self.follow_scene(e);
        self.follow_settlements(e);
    }

    fn register_commands(&self, c: &mut CommandRegistry<Editor>) {
        lf_region::register(c);
        commands::register(c);
    }

    /// The map read from its copy on a worker (`restore_map`); its document comes in when the read is done.
    fn restore(
        &mut self,
        e: &mut Editor,
        copy: &Path,
        meta: &wce_editor_core::autosave::AutosaveMeta,
    ) -> Result<Option<Box<dyn wce_editor_core::document::Document>>, String> {
        self.restore_map(e, copy, &meta.open).map(|()| None)
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
