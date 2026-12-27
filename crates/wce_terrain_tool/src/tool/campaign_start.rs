//! A campaign map's start edited as its tables (`wce_terrain_io::attila::tables`): taken in from the kit or read out of the startpos,
//! and the startpos made of them again, which the view shows and the export writes.

use std::path::Path;
use std::sync::Arc;

use wce_terrain::campaign_start::CampaignTables;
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
}

/// Where the layouts read out of the game's startposes are kept.
pub(crate) fn layouts_dir(e: &Editor) -> PathBuf {
    e.settings_ref().paths().cache_dir().join("startpos_layouts")
}

/// A start read: its tables, the startpos made of them (or why it could not be) and the roads with it.
pub(super) struct StartRead {
    tables: CampaignTables,
    made: Result<Arc<CampaignStart>, String>,
    from: TablesFrom,
    roads: Option<Arc<CampaignRoads>>,
}

/// The startpos of `tables`, as `start`'s.
pub(crate) fn make_start(
    source: &CampaignSource,
    start: &CampaignStart,
    tables: &CampaignTables,
    cache: &Path,
) -> Result<CampaignStart, String> {
    let t = std::time::Instant::now();
    let startpos = Startpos::read(source, start, cache)?.generate(source, tables)?;
    log::info(format!("terrain: the start of {} made of its tables ({:.1} s)", tables.campaign, t.elapsed().as_secs_f64()));
    Ok(CampaignStart { campaign: start.campaign.clone(), startpos, modded: start.modded })
}

/// The start of a map whose tables the project has, or its autosave copy; none when it has none. `edit`: they are taken from the kit or
/// the startpos then.
///
/// # Errors
///
/// They can't be read.
pub(super) fn read_start(i: &OpenInputs, edit: bool) -> Result<Option<StartRead>, String> {
    let (MapKind::Campaign, name) = map_kind(&i.name) else { return Ok(None) };
    let source = CampaignSource::open(i.files.clone().ok_or("no game files")?, i.game, i.install.clone())?;
    let start = source.start(name)?;
    let copy = i.restored_from.as_ref().map(|c| c.join(wce_terrain_editor::start::AUTOSAVE_START)).filter(|c| c.is_dir());
    let folder = CampaignTables::folder(copy.as_ref().unwrap_or(&i.start.projects), &start.campaign);
    let (tables, from) = match read_folder(&source.schema, &folder, &start.campaign)? {
        Some(tables) if copy.is_some() => (tables, TablesFrom::Startpos),
        Some(tables) => (tables, TablesFrom::Project(folder)),
        None if edit => open_tables(&source, &start, &i.start.projects, &i.start.kits, &i.start.cache)?,
        None => return Ok(None),
    };
    let made = make_start(&source, &start, &tables, &i.start.cache).map(Arc::new);
    let roads = campaign_roads(i, made.as_ref().ok().cloned());
    Ok(Some(StartRead { tables, made, from, roads }))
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
        d.take_start(self.tables, self.made.ok(), matches!(self.from, TablesFrom::Project(_)));
        if self.roads.is_some() {
            d.view_roads = self.roads;
        }
        error.map_or(Ok(said), Err)
    }
}

impl TerrainTool {
    /// Takes in the shown campaign map's start as tables, on a worker: Save writes them in the project, Export makes the startpos of them.
    pub(super) fn edit_start(&mut self, e: &mut Editor) -> Result<String, String> {
        if self.worker.is_some() {
            return Err(format!("the Terrain tool is busy ({})", self.busy));
        }

        let id = self.shown;
        let d = e.docs.find_as::<MapDocument>(id).ok_or("no map shown")?;
        if map_kind(&d.name).0 != MapKind::Campaign || d.model().is_none() {
            return Err("only a campaign map that can be edited has a start".to_owned());
        }
        if let Some(t) = d.start_tables() {
            return Ok(format!("the start of {} is edited as tables already", t.campaign));
        }

        let name = d.name.clone();
        let i = self.inputs(e, &name)?;
        self.busy = "reading the campaign's start".to_owned();
        self.busy_since = Some(std::time::Instant::now());
        self.worker = Some(Worker::spawn("campaign start", move || Job::Start(id, read_start(&i, true).map(|r| r.map(Box::new)))));
        Ok("reading the campaign's start...".to_owned())
    }

    /// The start read for a document: into it, and the view's readers again.
    pub(super) fn take_start(&mut self, e: &mut Editor, id: DocumentId, read: Result<Option<Box<StartRead>>, String>) {
        let said = read.and_then(|r| {
            let read = r.ok_or("the campaign has no start")?;
            let d = e.docs.find_as_mut::<MapDocument>(id).ok_or("its map was closed")?;
            read.give(d)
        });
        if id == self.shown {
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
        if let Some(name) = e.docs.find_as::<MapDocument>(id).map(|d| map_kind(&d.name).1.to_owned()) {
            let faction = self.lines.faction.clone();
            self.lines.start(e, id, &name, faction);
        }
    }

    pub(super) fn draw_start(&mut self, e: &mut Editor) {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        if map_kind(&d.name).0 != MapKind::Campaign || !gui::collapsing_header("Campaign start", 0) {
            return;
        }

        if let Some(t) = d.start_tables() {
            gui::text_disabled(&format!("{}: edited as tables", t.campaign));
            for (table, what) in
                [("start_pos_factions", "factions"), ("start_pos_regions", "regions"), ("start_pos_characters", "characters")]
            {
                gui::text_disabled(&format!("{} {what}", t.tables.get(table).map_or(0, |t| t.len())));
            }
            return;
        }

        gui::begin_disabled(d.model().is_none() || self.worker.is_some());
        if gui::button("Edit the campaign's start")
            && let Err(err) = self.edit_start(e)
        {
            e.status(&format!("Terrain: {err}"), true);
        }
        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Take the campaign's armies, characters, regions and settlements in as tables (the kit's, or read out of the game's startpos). Save keeps them in the project; the export makes the campaign's startpos of them",
            );
        }
    }
}
