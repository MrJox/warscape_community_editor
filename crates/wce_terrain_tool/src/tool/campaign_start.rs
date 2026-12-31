//! A campaign map's start edited as its tables (`wce_terrain_io::attila::tables`): taken in from the kit or read out of the startpos,
//! and the startpos made of them again, which the view shows and the export writes.

use std::path::Path;
use std::sync::Arc;

use wce_terrain::campaign_start::CampaignTables;
use wce_terrain_editor::hexes::HexRead;
use wce_terrain_editor::start::Taken;
use wce_terrain_io::attila::roads::CampaignRoads;
use wce_terrain_io::attila::start::CampaignStart;
use wce_terrain_io::attila::tables::{Startpos, TablesFrom, open_tables, read_folder};

use super::*;

/// Where a campaign's tables and the game's startpos layouts are.
#[derive(Clone, Default)]
pub(super) struct StartPlaces {
    /// The projects' `raw_data`, where they are saved.
    pub(super) projects: PathBuf,
    kits: Vec<PathBuf>,
    cache: PathBuf,
}

impl StartPlaces {
    pub(super) fn of(e: &Editor) -> Self {
        let settings = e.settings_ref();
        Self {
            projects: settings.kit_projects_dir().join("raw_data"),
            kits: wce_tile::sources::assembly_kit_roots(settings),
            cache: layouts_dir(e),
        }
    }

    /// The projects' `working_data`, where what a project has of the game's built files is.
    pub(super) fn working(&self) -> PathBuf {
        self.projects.with_file_name("working_data")
    }
}

/// Where the layouts read out of the game's startposes are kept.
pub(crate) fn layouts_dir(e: &Editor) -> PathBuf {
    e.settings_ref().paths().cache_dir().join("startpos_layouts")
}

/// A start read: its tables, the startpos made of them (or why it could not be) and the roads with it.
pub(super) struct StartRead {
    tables: CampaignTables,
    made: Result<Option<Arc<CampaignStart>>, String>,
    from: TablesFrom,
    taken: Taken,
    roads: Option<Arc<CampaignRoads>>,
}

/// The startpos made again of a document's tables, and those.
pub(super) struct Remade {
    id: DocumentId,
    start: CampaignStart,
    tables: CampaignTables,
    hexes: Option<Arc<wce_terrain::map_hex::MapHex>>,

    /// The settlements and the hexes of the map, when it is another than what was drawn.
    map: Option<(wce_terrain_io::attila::cities::Cities, Arc<wce_terrain_io::attila::movement::Movement>)>,
}

/// The startpos of `tables`, as `start`'s, over the map's files made again (`files`; none: the game's).
pub(crate) fn make_start(
    source: &CampaignSource,
    start: &CampaignStart,
    tables: &CampaignTables,
    files: Vec<(String, Vec<u8>)>,
    cache: &Path,
) -> Result<CampaignStart, String> {
    let t = std::time::Instant::now();
    let files = Arc::new(files);
    let source = &source.clone().with_start(Some(Arc::new(CampaignStart { files: files.clone(), ..start.clone() })));
    let startpos = Startpos::read(source, start, cache)?.generate(source, tables)?;
    log::info(format!("terrain: the start of {} made of its tables ({:.1} s)", tables.campaign, t.elapsed().as_secs_f64()));
    Ok(CampaignStart { campaign: start.campaign.clone(), startpos, modded: start.modded, moved: tables.moved_regions(), files })
}

/// The start of a map whose tables the project has, or its autosave copy; none when it has none. `game`: they are the
/// game's then, the kit's or read out of the startpos, which is theirs already.
///
/// # Errors
///
/// They can't be read.
pub(super) fn read_start(i: &OpenInputs, game: bool) -> Result<Option<StartRead>, String> {
    let (MapKind::Campaign, name) = map_kind(&i.name) else { return Ok(None) };
    let source = CampaignSource::open(i.files.clone().ok_or("no game files")?, i.game, i.install.clone())?;
    let start = source.start(name)?;
    let copy = i.restored_from.as_ref().map(|c| c.join(wce_terrain_editor::start::AUTOSAVE_START)).filter(|c| c.is_dir());
    let folder = CampaignTables::folder(copy.as_ref().unwrap_or(&i.start.projects), &start.campaign);
    let (tables, from) = match read_folder(&source.schema, &folder, &start.campaign)? {
        Some(tables) if copy.is_some() => (tables, TablesFrom::Startpos),
        Some(tables) => (tables, TablesFrom::Project(folder)),
        None if game => open_tables(&source, &start, &i.start.projects, &i.start.kits, &i.start.cache)?,
        None => return Ok(None),
    };
    if !matches!(from, TablesFrom::Project(_)) && copy.is_none() {
        return Ok(Some(StartRead { tables, made: Ok(None), from, taken: Taken::Game, roads: None }));
    }
    let taken = if copy.is_some() { Taken::Keep } else { Taken::Project };
    let made = make_start(&source, &start, &tables, vec![], &i.start.cache).map(|m| Some(Arc::new(m)));
    // Towns the project's map has and the game's hasn't: the start is made again over the project's once its hexes are read.
    let made = made.or_else(|e| if HexRead::in_project(&i.start.projects, name) { Ok(None) } else { Err(e) });
    let roads = campaign_roads(i, made.as_ref().ok().cloned().flatten());
    Ok(Some(StartRead { tables, made, from, taken, roads }))
}

impl StartRead {
    /// Into the document. Returns what to tell of it.
    pub(super) fn give(self, d: &mut MapDocument) -> Result<String, String> {
        let from = match &self.from {
            TablesFrom::Project(_) => "the project's tables".to_owned(),
            TablesFrom::Kit(raw) => format!("the tables of the kit in {}", raw.display()),
            TablesFrom::Startpos => "its startpos".to_owned(),
        };
        let said = format!("the start of {} from {from}", self.tables.campaign);
        let error = self.made.as_ref().err().map(|e| format!("{said}: no startpos can be made of it: {e}"));
        d.take_start(self.tables, self.made.ok().flatten(), self.taken);
        if self.roads.is_some() {
            d.view_roads = self.roads;
        }
        error.map_or(Ok(said), Err)
    }
}

impl TerrainTool {
    /// Reads the game's start of the campaign map just shown, once, to be looked at and edited. It is the project's once something in it is
    /// edited.
    pub(super) fn read_game_start(&mut self, e: &mut Editor) {
        if self.worker.is_some() || self.shown == 0 || self.start_read == self.shown {
            return;
        }
        self.start_read = self.shown;
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        if map_kind(&d.name).0 == MapKind::Campaign && d.model().is_some() && d.start_tables().is_none() {
            self.start_worker(e);
        }
    }

    fn start_worker(&mut self, e: &mut Editor) {
        let id = self.shown;
        let Some(name) = e.docs.find_as::<MapDocument>(id).map(|d| d.name.clone()) else { return };
        let Ok(i) = self.inputs(e, &name) else { return };
        self.busy = "reading the campaign's start".to_owned();
        self.busy_since = Some(std::time::Instant::now());
        self.worker = Some(Worker::spawn("campaign start", move || Job::Start(id, read_start(&i, true).map(|r| r.map(Box::new)))));
    }

    /// Makes the shown campaign map's start the project's as it is: Save writes its tables there, Export makes the startpos of them.
    pub(super) fn edit_start(&mut self, e: &mut Editor) -> Result<String, String> {
        let id = self.shown;
        let d = e.docs.find_as_mut::<MapDocument>(id).ok_or("no map shown")?;
        if map_kind(&d.name).0 != MapKind::Campaign || d.model().is_none() {
            return Err("only a campaign map that can be edited has a start".to_owned());
        }
        let Some(campaign) = d.start_tables().map(|t| t.campaign.clone()) else {
            self.start_kept = true;
            return Ok("the start is being read; it is the project's once it is".to_owned());
        };
        Ok(if d.keep_start() {
            format!("the start of {campaign} is the project's now")
        } else {
            format!("the start of {campaign} is edited as tables already")
        })
    }

    /// The view follows the settlements' tables: a second after their last edit, the startpos is made of them again on a worker, and its
    /// settlements and borders are read from it. The figures follow every edit by themselves.
    pub(super) fn follow_settlements(&mut self, e: &mut Editor) {
        const QUIET: std::time::Duration = std::time::Duration::from_secs(1);
        if let Some(w) = &self.remake {
            let made = match w.poll() {
                Poll::Running => return,
                Poll::Done(made) => made,
                Poll::Failed => Err("its making stopped".to_owned()),
            };
            self.remake = None;
            match made {
                Ok(r) => {
                    let Some(d) = e.docs.find_as_mut::<MapDocument>(r.id) else { return };
                    d.put_made(Arc::new(r.start), &r.tables, r.hexes);
                    if let Some((cities, movement)) = r.map {
                        d.movement = Some(movement.clone());
                        self.figures.follow_map(r.id, cities, movement);
                    }
                    if r.id == self.shown {
                        self.props.follow_start();
                        let name = e.docs.find_as::<MapDocument>(r.id).map(|d| map_kind(&d.name).1.to_owned()).unwrap_or_default();
                        let faction = self.lines.faction.clone();
                        self.lines.start(e, r.id, &name, faction);
                    }
                }
                Err(err) => e.status(&format!("Terrain: no startpos can be made of the start: {err}"), true),
            }
        }

        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        let now = (self.shown, d.start_revision() + d.hexes_revision());
        if self.remake_seen != now {
            self.remake_seen = now;
            self.remake_from = d.view_is_behind().then(std::time::Instant::now);
        }
        if self.remake_from.is_none_or(|t| t.elapsed() < QUIET) || self.worker.is_some() {
            return;
        }
        self.remake_from = None;
        let (Some(tables), Some(files)) = (d.start_tables().cloned(), e.files()) else { return };
        let (id, name) = (self.shown, map_kind(&d.name).1.to_owned());
        let (map, hexes, other_map) = (d.game_map().cloned(), d.hexes().cloned(), d.hexes_are_behind());
        let (game, dir, cache) = (e.game(), e.settings_ref().game_dir(), layouts_dir(e));
        self.remake = Some(Worker::spawn("campaign start again", move || {
            let source = CampaignSource::open(files, game, dir)?;
            let files = map.as_ref().zip(hexes.as_ref()).map_or(Ok(vec![]), |(m, h)| m.view_files(h))?;
            let start = make_start(&source, &source.start(&name)?, &tables, files, &cache)?;
            let map = if other_map {
                let source = source.with_start(Some(Arc::new(start.clone())));
                let data = source.map_file(&name, "map_data.esf")?;
                let cities = wce_terrain_io::attila::cities::read(&data, &start.startpos, &Default::default())?;
                Some((cities, Arc::new(wce_terrain_io::attila::movement::Movement::read(&source, &name)?)))
            } else {
                None
            };
            Ok(Remade { id, start, tables, hexes, map })
        }));
    }

    /// Waits until the view follows the settlements' last edits (scripts).
    pub(super) fn settle_settlements(&mut self, e: &mut Editor, max: std::time::Duration) -> Result<String, String> {
        let t0 = std::time::Instant::now();
        loop {
            self.follow_settlements(e);
            let behind = e.docs.find_as::<MapDocument>(self.shown).is_some_and(MapDocument::view_is_behind);
            if self.remake.is_none() && !(behind && self.remake_from.is_some()) {
                return if behind { Err("the view does not follow the settlements".to_owned()) } else { Ok(String::new()) };
            }
            if t0.elapsed() > max {
                return Err("the startpos is still being made".to_owned());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// The start read for a document: into it, and the view's readers again.
    pub(super) fn take_start(&mut self, e: &mut Editor, id: DocumentId, read: Result<Option<Box<StartRead>>, String>) {
        // The game's start changes nothing of what is shown.
        let shows = !matches!(&read, Ok(Some(r)) if r.taken == Taken::Game);
        let said = read.and_then(|r| {
            let read = r.ok_or("the campaign has no start")?;
            let d = e.docs.find_as_mut::<MapDocument>(id).ok_or("its map was closed")?;
            let said = read.give(d);
            if std::mem::take(&mut self.start_kept) {
                d.keep_start();
            }
            said
        });
        if shows && id == self.shown {
            self.show_start(e, id);
        }
        match said {
            Ok(m) => e.status(&format!("Terrain: {m}"), false),
            Err(err) => e.status(&format!("Terrain: {err}"), true),
        }
    }

    /// What is drawn of the start, read again from the document's.
    fn show_start(&mut self, e: &mut Editor, id: DocumentId) {
        self.props.forget_start();
        self.figures.forget_start();
        self.armies.stop();
        (self.settlements.selected, self.factions.selected) = (None, None);
        if let Some(name) = e.docs.find_as::<MapDocument>(id).map(|d| map_kind(&d.name).1.to_owned()) {
            let faction = self.lines.faction.clone();
            self.lines.start(e, id, &name, faction);
        }
    }
}
