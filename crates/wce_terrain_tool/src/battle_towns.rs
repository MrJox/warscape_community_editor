//! The campaign's settlements on its battle map: each where its battles are fought, on its tile, those the project made, moved or deleted
//! on the campaign map told apart (`attila::battle_checks`). Listed in the Export page, outlined on the ground, in the Map panel; read on a
//! worker when a battle map is shown (the project's start is made of its tables, which takes seconds). `town_place` puts their tiles.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use wce_editor::editor::Editor;
use wce_editor::{gui, theme};
use wce_foundation::game::GameProfile;
use wce_foundation::log;
use wce_foundation::worker::{Poll, Worker};
use wce_map_view::maps::game_map_folder;
use wce_scene::render_scene::DocumentId;
use wce_terrain::MapKind;
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::hexes::HexRead;
use wce_terrain_io::attila::battle_checks::{BESIDE, Battles, Change, Settlement};
use wce_terrain_io::attila::lands::Lands;
use wce_terrain_io::attila::start::{CampaignSource, CampaignStart};
use wce_terrain_io::attila::tables::read_folder;
use wce_terrain_io::attila::town_tiles::Pick;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_vfs::files::Files;

use super::open::map_kind;
use super::town_place::{After, Chosen};
use super::{TerrainTool, layouts_dir, make_start};
use crate::cell_marks::{CellMarks, Mark, Shape};
use crate::map_panel::MapPlace;

/// How far from the camera a settlement is outlined, and named, in cells.
const MARKED: i32 = 400;
const NAMED: i32 = 60;

/// The battles of a map, or why they can't be read; empty while they are.
pub(crate) type Reading = Arc<OnceLock<Result<Arc<Battles>, String>>>;

/// What the battles of a map are read from.
struct From {
    map: String,
    size: (u32, u32),
    files: Arc<dyn Files>,
    game: &'static GameProfile,
    install: Option<PathBuf>,

    /// The projects' `raw_data`, and where the startposes' layouts are kept.
    projects: PathBuf,
    cache: PathBuf,
}

impl From {
    fn read(&self) -> Result<Battles, String> {
        let source = CampaignSource::open(self.files.clone(), self.game, self.install.clone())?;
        let game = Battles::read(&source, &self.map, self.size)?;
        if game.campaign_map.is_empty() {
            return Ok(game);
        }

        let mut lands = Lands::read(&source);
        let own = self.project(&source, &game.campaign_map).unwrap_or_else(|err| {
            log::warn(format!("terrain: the project's settlements are not shown on the battle map: {err}"));
            None
        });
        let mut out = match own {
            Some((start, tables)) => {
                if let Some(t) = &tables {
                    lands = lands.with(t);
                }
                Battles::read(&source.with_start(Some(Arc::new(start))), &self.map, self.size)?.changed_from(&game)
            }
            None => game,
        };
        out.name(|region| lands.region(region));
        Ok(out)
    }

    /// The campaign's start as the project saved it, with its tables; none: the project has nothing of the campaign.
    fn project(&self, source: &CampaignSource, map: &str) -> Result<Option<(CampaignStart, Option<CampaignTables>)>, String> {
        let start = source.start(map)?;
        let tables = read_folder(&source.schema, &CampaignTables::folder(&self.projects, &start.campaign), &start.campaign)?;
        let files = if HexRead::in_project(&self.projects, map) {
            HexRead::new(source, map, &start.campaign, &self.projects, None)?.view_files()?
        } else {
            vec![]
        };
        Ok(match tables {
            Some(t) => Some((make_start(source, &start, &t, files, &self.cache)?, Some(t))),
            None if files.is_empty() => None,
            None => Some((CampaignStart { files: Arc::new(files), ..start }, None)),
        })
    }
}

/// A settlement as it is shown: the cells of its tile, its battle's.
#[derive(Clone)]
pub(super) struct Spot {
    pub(super) tile: Option<[i32; 4]>,
    pub(super) at: (i32, i32),

    /// Which tile it is.
    pub(super) pick: Option<Pick>,
}

/// A settlement's line in the list.
struct Row {
    text: String,
    region: String,
    colour: [f32; 4],
    at: (i32, i32),
    changed: bool,
}

impl Row {
    /// Whether it has all these words (lower case).
    fn has(&self, words: &str) -> bool {
        let text = format!("{} {}", self.text, self.region).to_lowercase();
        words.split_whitespace().all(|w| text.contains(w))
    }
}

#[derive(Default)]
pub(crate) struct BattleTowns {
    /// The document read for and the packs then.
    of: Option<(DocumentId, u64)>,
    reading: Reading,
    worker: Option<Worker<()>>,

    /// Where each settlement and each deleted one is, on these tiles.
    spots: Option<(Arc<PlacedMap>, Vec<Spot>)>,

    /// Not outlined on the ground.
    pub(crate) hidden: bool,
    filter: String,
    marks: CellMarks,

    /// The one whose tile is being chosen, and the one put last, while its battle areas are made.
    pub(super) chosen: Option<Chosen>,
    pub(super) after: Option<After>,
    pub(super) filters: wce_editor::pickers::Filters,
}

/// "2 made, 1 moved" of the settlements; none when the project changed none.
fn changes(b: &Battles) -> Option<String> {
    let of = |c| b.settlements.iter().chain(&b.gone).filter(|s| s.change == c).count();
    let said: Vec<String> = [(Change::Made, "made"), (Change::Moved, "moved"), (Change::Gone, "deleted")]
        .into_iter()
        .filter_map(|(c, name)| Some(of(c)).filter(|n| *n > 0).map(|n| format!("{n} {name}")))
        .collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// A settlement's colour: what is wrong with it first, then what the project did to it.
fn colour(s: &Settlement, spot: &Spot) -> [f32; 4] {
    match s.change {
        Change::Gone => theme::warning(),
        _ if spot.tile.is_none() => theme::error(),
        Change::Made => theme::success(),
        Change::Moved => theme::modified(),
        Change::None => theme::text(),
    }
}

/// What there is to say of it; empty: nothing.
fn state(s: &Settlement, spot: &Spot) -> String {
    let away = spot.tile.map(|t| s.off(t));
    match (s.change, away) {
        (Change::Gone, None) => "deleted in the project".to_owned(),
        (Change::Gone, Some(_)) => "deleted in the project, its tile still there".to_owned(),
        (Change::Made, Some(_)) => "made in the project".to_owned(),
        (Change::Made, None) => "made in the project, no tile of its own".to_owned(),
        (Change::Moved, Some(d)) if d > BESIDE => format!("moved in the project, {d:.0} cells from its tile"),
        (Change::Moved, Some(_)) => "moved in the project, still at its tile".to_owned(),
        (Change::Moved, None) => "moved in the project, no tile of its own".to_owned(),
        (Change::None, Some(_)) => String::new(),
        (Change::None, None) => "no tile of its own".to_owned(),
    }
}

impl BattleTowns {
    pub(crate) fn battles(&self) -> Option<&Arc<Battles>> {
        self.reading.get()?.as_ref().ok()
    }

    /// The battles being read, or read, for a document.
    pub(crate) fn reading(&self, doc: DocumentId) -> Option<Reading> {
        self.of.filter(|o| o.0 == doc).map(|_| self.reading.clone())
    }

    /// Each settlement with where it is, the deleted ones last.
    pub(super) fn shown(&self) -> impl Iterator<Item = (&Settlement, &Spot)> {
        let all = self.battles().into_iter().flat_map(|b| b.settlements.iter().chain(&b.gone));
        all.zip(self.spots.iter().flat_map(|s| &s.1))
    }

    fn follow_tiles(&mut self, placed: &Arc<PlacedMap>, db: &TileDatabase) {
        if self.spots.as_ref().is_some_and(|s| Arc::ptr_eq(&s.0, placed)) {
            return;
        }

        let Some(b) = self.battles() else { return };
        let tiles = b.tiles(placed);
        let spots = b.settlements.iter().chain(&b.gone).enumerate().map(|(i, s)| {
            let found = tiles.get(i).copied().flatten();
            let (tile, pick) = (found.map(|t| t.rect()), found.and_then(|t| Pick::of(db, t)));
            let (x, y) = s.place().unwrap_or_default();
            Spot { tile, at: tile.map_or((x as i32, y as i32), |r| ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2)), pick }
        });
        self.spots = Some((placed.clone(), spots.collect()));
        if let Some(c) = &mut self.chosen {
            c.look_again();
        }
    }

    /// The cells to outline: a settlement's tile, or where one is missing or was.
    fn cells(spot: &Spot) -> [i64; 4] {
        spot.tile.unwrap_or([spot.at.0 - 2, spot.at.1 - 2, spot.at.0 + 2, spot.at.1 + 2]).map(i64::from)
    }
}

impl TerrainTool {
    /// Has the shown battle map's settlements read, and shows them.
    pub(crate) fn follow_battle_towns(&mut self, e: &mut Editor) {
        if let Some(w) = &self.battle_towns.worker {
            match w.poll() {
                Poll::Running => {}
                Poll::Done(()) => self.battle_towns.worker = None,
                Poll::Failed => {
                    let _ = self.battle_towns.reading.set(Err("their reading stopped (see the log)".to_owned()));
                    self.battle_towns.worker = None;
                }
            }
        }

        let shown =
            e.docs.find_as::<MapDocument>(self.shown).filter(|d| map_kind(&d.name).0 == MapKind::Battle && !d.terry_frame.y_from_lf);
        let files = e.files().filter(|_| e.game().features.kit_tiles);
        let (Some(d), Some(files)) = (shown, files) else {
            if self.battle_towns.of.is_some() {
                let (hidden, mut marks) = (self.battle_towns.hidden, std::mem::take(&mut self.battle_towns.marks));
                marks.show(e, self.shown, vec![], None, &|_, _| 0.0);
                self.battle_towns = BattleTowns { hidden, marks, ..Default::default() };
            }
            return;
        };

        let of = Some((self.shown, files.mount_id()));
        if self.battle_towns.of != of {
            let folder = game_map_folder(&d.name, e.game().campaign_battle_map);
            let from = From {
                map: folder.as_deref().and_then(|f| f.rsplit('/').next()).unwrap_or(&d.name).to_owned(),
                size: (d.placed.width, d.placed.height),
                files,
                game: e.game(),
                install: e.settings_ref().game_dir(),
                projects: e.settings_ref().kit_projects_dir().join("raw_data"),
                cache: layouts_dir(e),
            };
            let reading = Reading::default();
            let into = reading.clone();
            let worker = Worker::spawn("battle settlements", move || {
                let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| from.read()));
                let _ = into.set(read.unwrap_or_else(|_| Err("their reading stopped (see the log)".to_owned())).map(Arc::new));
            });
            let t = &mut self.battle_towns;
            (t.of, t.reading, t.worker, t.spots) = (of, reading, Some(worker), None);
        }

        self.battle_towns.follow_tiles(&d.placed, &d.db);
        let mut marks: Vec<Mark> = vec![];
        let frame = self.view.frame();
        if let Some(f) = frame.as_ref().filter(|_| !self.battle_towns.hidden) {
            let eye = e.viewport.camera().target;
            let (cx, cy) = f.cell_of(f64::from(eye.x), f64::from(eye.z));
            let near = |s: &Spot| (s.at.0 - cx as i32).abs() < MARKED && (s.at.1 - cy as i32).abs() < MARKED;
            marks = self
                .battle_towns
                .shown()
                .filter(|(_, spot)| near(spot))
                .map(|(s, spot)| (Shape::Rect(BattleTowns::cells(spot)), theme::u32(colour(s, spot))))
                .collect();
        }

        self.battle_towns.marks.show(e, self.shown, marks, frame.as_deref(), &|x, z| self.view.ground_at(x, z));
    }

    /// The settlements' places for the Map panel: the cell, the colour, what is said of it.
    pub(crate) fn battle_town_dots(&self) -> Vec<MapPlace> {
        if self.battle_towns.hidden {
            return vec![];
        }

        let dot = |(s, spot): (&Settlement, &Spot)| {
            let state = state(s, spot);
            let said = if state.is_empty() { s.told() } else { format!("{}: {state}", s.told()) };
            MapPlace { cell: spot.at, colour: theme::u32(colour(s, spot)), marked: !state.is_empty(), said }
        };
        self.battle_towns.shown().map(dot).collect()
    }

    /// The names of those near the camera, over the viewport.
    pub(crate) fn draw_battle_town_names(&self, e: &Editor, origin: gui::Vec2, size: gui::Vec2) {
        let Some(f) = self.view.frame().filter(|_| !self.battle_towns.hidden) else { return };
        let density = (e.viewport.width() as f32 / size.x.max(1.0)).max(0.01);
        let eye = e.viewport.camera().target;
        let (cx, cy) = f.cell_of(f64::from(eye.x), f64::from(eye.z));
        let dl = gui::window_draw_list();
        dl.push_clip_rect(origin, gui::v2(origin.x + size.x, origin.y + size.y));
        for (s, spot) in self.battle_towns.shown() {
            if (spot.at.0 - cx as i32).abs() >= NAMED || (spot.at.1 - cy as i32).abs() >= NAMED {
                continue;
            }

            let (x, z) = f.from_map.apply(f64::from(spot.at.0), f64::from(spot.at.1));
            let at = wce_foundation::math::Float3::new(x as f32, self.view.ground_at(x, z), z as f32);
            let Some((px, py)) = e.viewport.project(at) else { continue };
            let text = if s.name.is_empty() { &s.region } else { &s.name };
            let w = gui::calc_text_size(text);
            let at = gui::v2(origin.x + px / density - w.x * 0.5, origin.y + py / density - w.y * 0.5);
            let (lo, hi) = (gui::v2(at.x - 4.0, at.y - 2.0), gui::v2(at.x + w.x + 4.0, at.y + w.y + 2.0));
            dl.rect_filled(lo, hi, theme::u32(theme::pill_background()), 3.0);
            dl.text(at, theme::u32(colour(s, spot)), text);
        }
        dl.pop_clip_rect();
    }

    /// The Export page's settlements.
    pub(crate) fn draw_battle_towns(&mut self, e: &mut Editor) {
        if self.battle_towns.of.is_none() {
            return;
        }

        let b = match self.battle_towns.reading.get() {
            Some(Ok(b)) if b.campaign_map.is_empty() => return,
            Some(Ok(b)) => b.clone(),
            Some(Err(err)) => {
                gui::separator_text("Settlements");
                gui::text_wrapped(&format!("The campaign's settlements can't be read: {err}"));
                return;
            }
            None => {
                gui::separator_text("Settlements");
                gui::spinner(gui::text_line_height() * 0.4, 2.0, theme::dim());
                gui::same_line();
                gui::text_disabled("Reading the campaign's settlements...");
                return;
            }
        };

        gui::separator_text("Settlements");
        let said = changes(&b).map_or_else(|| "none changed in the project".to_owned(), |c| format!("in the project: {c}"));
        gui::text_wrapped(&format!("{} of the campaign {}; {said}.", b.settlements.len(), b.campaign_map));
        let rows: Vec<Row> = self
            .battle_towns
            .shown()
            .map(|(s, spot)| {
                let state = state(s, spot);
                let name = if s.name.is_empty() { &s.region } else { &s.name };
                let text = if state.is_empty() { name.clone() } else { format!("{name}: {state}") };
                Row { text, region: s.region.clone(), colour: colour(s, spot), at: spot.at, changed: !state.is_empty() }
            })
            .collect();
        let tip = |r: &Row| format!("{}\nCell {}, {}. Click to go there, and to choose its tile", r.region, r.at.0, r.at.1);
        let chosen = self.battle_towns.chosen.as_ref().map(|c| c.region.clone());
        let mut go = None;
        for r in rows.iter().filter(|r| r.changed) {
            gui::push_id(&r.region);
            if super::checks::wrapped_row(&r.text, r.colour, Some(&tip(r))) {
                go = Some((r.at, r.region.clone()));
            }

            gui::pop_id();
        }

        self.draw_town_tile(e);
        self.draw_upgrades_button(e);

        if gui::collapsing_header("All of them###battle_towns", 0) {
            gui::set_next_item_width(-1.0);
            gui::input_text("##battle_towns_filter", Some("filter: a name or a region"), &mut self.battle_towns.filter, 128, 0);
            let words = self.battle_towns.filter.to_lowercase();
            let listed: Vec<_> = rows.iter().filter(|r| r.has(&words)).collect();
            let height = gui::text_line_height_with_spacing() * (listed.len().clamp(1, 12) as f32 + 0.5);
            if gui::begin_child("##battle_towns", gui::v2(0.0, height), 0, 0) {
                gui::clipped(listed.len(), |i| {
                    let r = listed[i];
                    gui::push_style_color(gui::COL_TEXT, theme::v4(r.colour));
                    if gui::selectable(&format!("{}##{}", r.text, r.region), chosen.as_deref() == Some(&*r.region), 0) {
                        go = Some((r.at, r.region.clone()));
                    }

                    gui::pop_style_color(1);
                    if gui::is_item_hovered() {
                        gui::set_tooltip(&tip(r));
                    }
                });
            }

            gui::end_child();
        }

        if let Some((at, region)) = go {
            self.look_at_cell(e, at);
            self.battle_towns.chosen = Some(Chosen::new(region));
        }
    }

    /// The settlements as a script asks for them, waited for: `words` all in a line's text, none for the changed ones and those without
    /// a tile.
    pub(crate) fn battle_towns_told(&mut self, e: &mut Editor, words: &[String], look: bool) -> Result<String, String> {
        let t0 = Instant::now();
        loop {
            self.follow_battle_towns(e);
            if self.battle_towns.worker.is_none() {
                break;
            }
            if t0.elapsed() > Duration::from_secs(60) {
                return Err("the settlements are still being read".to_owned());
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let b = self.battle_towns.reading.get().ok_or("not a battle map of a game with a kit")?.as_ref().map_err(Clone::clone)?.clone();
        let line = |(s, spot): (&Settlement, &Spot)| {
            let (x, y) = s.place().unwrap_or_default();
            let tile = spot.tile.map_or("no tile".to_owned(), |r| format!("tile {}, {} to {}, {}", r[0], r[1], r[2], r[3]));
            (format!("{} at {x:.1}, {y:.1}: {tile}; {}", s.told(), state(s, spot)), spot.at, !state(s, spot).is_empty())
        };
        let has = |t: &str| words.iter().all(|w| t.to_lowercase().contains(&w.to_lowercase()));
        let lines: Vec<_> = self.battle_towns.shown().map(line).filter(|l| if words.is_empty() { l.2 } else { has(&l.0) }).collect();
        if look {
            let at = lines.first().ok_or("no such settlement")?.1;
            self.look_at_cell(e, at);
        }

        let mut out =
            format!("{} settlements of {}, {}", b.settlements.len(), b.campaign_map, changes(&b).unwrap_or("none changed".into()));
        for l in lines {
            out.push('\n');
            out.push_str(&l.0);
        }
        Ok(out)
    }

    /// Whether the shown map is a campaign's battle map, its settlements read.
    pub(crate) fn has_battle_towns(&self) -> bool {
        self.battle_towns.battles().is_some_and(|b| !b.campaign_map.is_empty())
    }

    /// The Marks chip's row.
    pub(crate) fn draw_battle_town_switch(&mut self) {
        if !self.has_battle_towns() {
            return;
        }

        let mut on = !self.battle_towns.hidden;
        if crate::rows::switch(
            "Settlements",
            "The campaign's settlements: their tiles outlined and named, and their places in the Map panel",
            &mut on,
        ) {
            self.battle_towns.hidden = !on;
        }
    }
}
