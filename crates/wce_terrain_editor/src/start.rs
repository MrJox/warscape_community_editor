//! A campaign map's start in its document: the tables it is edited as (`MapModel::start`), their files beside the map's folder and the
//! startpos made of them, which the view shows.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use wce_editor_core::command::Command;
use wce_foundation::files::write_replacing;
use wce_terrain::MapModel;
use wce_terrain::campaign_factions::DIPLOMACY;
use wce_terrain::campaign_provinces::JUNCTIONS;
use wce_terrain::campaign_settlements::SETTLEMENT_TABLES;
use wce_terrain::campaign_start::{CampaignTables, OBJECTIVES};
use wce_terrain::map_hex::MapHex;
use wce_terrain::table_xml::TableXml;
use wce_terrain_io::attila::start::CampaignStart;

use crate::MapDocument;

/// The tables' folder in an autosave copy.
pub const AUTOSAVE_START: &str = "start";

/// The start's state beside its tables, which are the model's.
#[derive(Default)]
pub struct StartState {
    /// The `raw_data` folder the campaign's tables are saved in (the projects').
    pub raw: Option<PathBuf>,

    /// The startpos made of the tables, for the view's readers; none: the game's.
    pub made: Option<Arc<CampaignStart>>,

    /// The settlements' tables `made` is of, with the regions' provinces and the trade agreements (the game's own when it is none).
    made_of: Vec<Option<TableXml>>,

    /// The map's hexes `made` is of, the game's when it is none.
    pub(crate) made_hexes: Option<Arc<MapHex>>,

    /// The files as last read or saved: another program's changes to them are asked about.
    files: BTreeMap<String, Vec<u8>>,

    /// Taken in to be kept and not saved yet: no edit of the history says so.
    unsaved: bool,

    /// The game's own tables as they were read, to be looked at: while the document's are these, they are nobody's work. Neither saved nor
    /// exported.
    game: Option<CampaignTables>,

    /// Which state the tables are in.
    revision: Arc<StartRevision>,
}

/// Moves with every change of the start's tables, undo and redo included, and knows when each last changed: what is read of some of them
/// follows those alone.
#[derive(Default)]
pub struct StartRevision {
    now: AtomicU64,

    /// When all of them were taken in, and each changed since.
    changed: Mutex<(u64, HashMap<String, u64>)>,
}

impl StartRevision {
    /// `tables` changed; none: all of them.
    fn next<'a>(&self, tables: Option<impl Iterator<Item = &'a String>>) {
        let mut changed = self.changed.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.now.fetch_add(1, Ordering::Relaxed) + 1;
        match tables {
            Some(tables) => changed.1.extend(tables.map(|t| (t.clone(), now))),
            None => *changed = (now, HashMap::new()),
        }
    }

    fn of(&self, tables: &[&str]) -> u64 {
        let changed = self.changed.lock().unwrap_or_else(PoisonError::into_inner);
        tables.iter().filter_map(|t| changed.1.get(*t)).copied().max().unwrap_or(0).max(changed.0)
    }
}

/// Whose the tables taken in are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The ones in the project's folder.
    Project,

    /// The game's, to be saved in the project whether they are edited or not.
    Keep,

    /// The game's: the project's once they are edited.
    Game,
}

/// An edit of the start's tables: the ones it changed, before and after (their rows are shared, not copied).
pub(crate) struct TablesCommand {
    name: String,
    before: Vec<(String, Option<TableXml>)>,
    after: Vec<(String, Option<TableXml>)>,
    revision: Arc<StartRevision>,
}

impl TablesCommand {
    fn put(&self, model: &mut Option<MapModel>, tables: &[(String, Option<TableXml>)]) {
        let Some(start) = model.as_mut().and_then(|m| m.start.as_mut()) else { return };
        for (name, table) in tables {
            match table {
                Some(t) => start.tables.insert(name.clone(), t.clone()),
                None => start.tables.remove(name),
            };
        }
        self.revision.next(Some(tables.iter().map(|t| &t.0)));
    }
}

impl Command<Option<MapModel>> for TablesCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, model: &mut Option<MapModel>) {
        self.put(model, &self.after);
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        self.put(model, &self.before);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl MapDocument {
    pub fn start_tables(&self) -> Option<&CampaignTables> {
        self.model()?.start.as_ref()
    }

    /// Takes in the start's tables and the startpos made of them (none: it could not be made, or the game's is theirs).
    pub fn take_start(&mut self, tables: CampaignTables, made: Option<Arc<CampaignStart>>, taken: Taken) {
        if taken == Taken::Project {
            self.start.files = tables.files().into_iter().collect();
        }

        self.start.unsaved = taken == Taken::Keep;
        self.start.game = (taken == Taken::Game).then(|| tables.clone());
        self.start.made = made;
        self.start.made_of = settlement_tables(&tables);
        if let Some(model) = self.model_mut() {
            model.start = Some(tables);
        }
        self.start.revision.next(None::<std::iter::Empty<&String>>);
    }

    /// Whether the settlements' tables or the map's hexes are not those the startpos the view reads was made of.
    pub fn view_is_behind(&self) -> bool {
        self.start_tables().is_some_and(|t| settlement_tables(t) != self.start.made_of || self.hexes_are_behind())
    }

    /// Whether the map's hexes are not those the view reads.
    pub fn hexes_are_behind(&self) -> bool {
        match (self.hexes(), &self.start.made_hexes) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b) && a != b,
            _ => false,
        }
    }

    /// Takes in the startpos made of `tables` and `hexes`, the document's as they were.
    pub fn put_made(&mut self, made: Arc<CampaignStart>, tables: &CampaignTables, hexes: Option<Arc<MapHex>>) {
        self.start.made = Some(made);
        self.start.made_hexes = hexes.or(self.start.made_hexes.take());
        self.start.made_of = settlement_tables(tables);
    }

    /// The start's tables when they are the project's: not while they are the game's, only looked at.
    pub fn own_start(&self) -> Option<&CampaignTables> {
        self.start_tables().filter(|t| self.start.game.as_ref() != Some(*t))
    }

    /// The game's tables become the project's, edited or not. Whether they were not yet.
    pub fn keep_start(&mut self) -> bool {
        let kept = self.start.game.take().is_some();
        self.start.unsaved |= kept;
        kept
    }

    /// Which state of the tables the document holds: another number after any change of them.
    pub fn start_revision(&self) -> u64 {
        self.start.revision.now.load(Ordering::Relaxed)
    }

    /// Which state some of the tables are in: another number after a change of one of those, and no other's.
    pub fn start_revision_of(&self, tables: &[&str]) -> u64 {
        self.start.revision.of(tables)
    }

    /// Edits the start's tables, as one step of the history named `name`. An error changes nothing.
    ///
    /// # Errors
    ///
    /// The start is not edited as tables, or what `edit` says.
    pub fn edit_start<R>(&mut self, name: &str, edit: impl FnOnce(&mut CampaignTables) -> Result<R, String>) -> Result<R, String> {
        let mut now = self.start_tables().ok_or("the campaign's start is not edited as tables")?.clone();
        wce_foundation::wce_prof!("start.edit");
        let out = edit(&mut now)?;
        if let Some(c) = self.tables_command(name, &now) {
            self.push_command(Box::new(c));
        }
        Ok(out)
    }

    /// What makes the start's tables `now`; none when they are.
    pub(crate) fn tables_command(&self, name: &str, now: &CampaignTables) -> Option<TablesCommand> {
        let was = self.start_tables()?;
        let names: std::collections::BTreeSet<&String> = was.tables.keys().chain(now.tables.keys()).collect();
        let changed: Vec<&String> = names.into_iter().filter(|n| was.tables.get(*n) != now.tables.get(*n)).collect();
        let of = |t: &CampaignTables| changed.iter().map(|n| ((*n).clone(), t.tables.get(*n).cloned())).collect();
        let revision = self.start.revision.clone();
        (!changed.is_empty()).then(|| TablesCommand { name: name.to_owned(), before: of(was), after: of(now), revision })
    }

    /// The tables are not in the project's folder yet.
    pub(crate) fn start_unsaved(&self) -> bool {
        self.start.unsaved
    }

    fn start_folder(&self) -> Option<(PathBuf, &CampaignTables)> {
        let tables = self.own_start().or_else(|| self.start_tables().filter(|_| !self.start.files.is_empty()))?;
        Some((CampaignTables::folder(self.start.raw.as_ref()?, &tables.campaign), tables))
    }

    /// Why saving the tables would lose something: a file of theirs that is not as it was last read or saved.
    pub(crate) fn start_changed(&self) -> Result<Option<String>, String> {
        let Some((folder, tables)) = self.start_folder() else { return Ok(None) };
        for (name, _) in tables.files() {
            if read(&folder.join(&name))?.as_ref() != self.start.files.get(&name) {
                return Ok(Some(format!("{} changed on disk. Overwrite it with this document's?", folder.join(name).display())));
            }
        }
        for (name, was) in self.gone_files(tables) {
            if read(&folder.join(name))?.is_some_and(|now| now != *was) {
                return Ok(Some(format!("{} changed on disk. Delete it, as this document has?", folder.join(name).display())));
            }
        }
        Ok(None)
    }

    /// The files read or saved of tables the campaign has no more (a province made and taken away again).
    fn gone_files(&self, tables: &CampaignTables) -> Vec<(&String, &Vec<u8>)> {
        let has = |file: &str| file == OBJECTIVES || file.strip_suffix(".xml").is_some_and(|n| tables.tables.contains_key(n));
        self.start.files.iter().filter(|(name, _)| !has(name)).collect()
    }

    /// Writes the files of the tables that differ from the folder's, and deletes those of the tables gone.
    pub(crate) fn save_start(&mut self, overwrite: bool) -> Result<usize, String> {
        if !overwrite && let Some(why) = self.start_changed()? {
            return Err(why);
        }

        let Some((folder, tables)) = self.start_folder() else { return Ok(0) };
        let files = tables.files();
        let gone: Vec<String> = self.gone_files(tables).into_iter().map(|(n, _)| n.clone()).collect();
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut written = 0;
        for (name, bytes) in files {
            let path = folder.join(&name);
            if read(&path)?.as_ref() != Some(&bytes) {
                write_replacing(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                written += 1;
            }
            self.start.files.insert(name, bytes);
        }

        for name in gone {
            let path = folder.join(&name);
            match std::fs::remove_file(&path) {
                Ok(()) => written += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
            self.start.files.remove(&name);
        }

        self.start.unsaved = false;
        Ok(written)
    }

    /// The tables into an autosave copy's folder.
    pub(crate) fn autosave_start(&self, dir: &Path) -> Result<(), String> {
        let Some(tables) = self.own_start() else { return Ok(()) };
        let folder = CampaignTables::folder(&dir.join(AUTOSAVE_START), &tables.campaign);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for (name, bytes) in tables.files() {
            std::fs::write(folder.join(&name), bytes).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }
}

fn settlement_tables(tables: &CampaignTables) -> Vec<Option<TableXml>> {
    SETTLEMENT_TABLES.iter().chain([&JUNCTIONS, &DIPLOMACY]).map(|n| tables.tables.get(*n).cloned()).collect()
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_editor_core::document::Document;
    use wce_tile::battle_map::context::PlacedMap;

    fn tables(owner: &str) -> CampaignTables {
        let mut regions = TableXml::new("start_pos_regions");
        regions.push(&[("id", "1".to_owned()), ("owning_faction", owner.to_owned())]);
        CampaignTables {
            campaign: "test".to_owned(),
            tables: [("start_pos_regions".to_owned(), regions)].into(),
            victory_objectives: b"objectives".to_vec(),
            ..Default::default()
        }
    }

    fn document(raw: &Path) -> MapDocument {
        let model = MapModel { kind: wce_terrain::MapKind::Campaign, ..MapModel::default() };
        let mut d = MapDocument::new(
            "campaigns/test".to_owned(),
            crate::MapSource::Kit(raw.join("terrain/campaigns/test")),
            Some(model),
            Arc::new(PlacedMap::default()),
            None,
            Arc::default(),
        );
        d.start.raw = Some(raw.to_path_buf());
        d
    }

    #[test]
    fn an_edit_is_undone_and_an_error_changes_nothing() {
        use wce_editor_core::document::Document;
        let mut d = document(&std::env::temp_dir());
        d.take_start(tables("7"), None, Taken::Project);
        let first = d.start_revision();
        assert!(
            d.edit_start::<()>("no", |t| {
                t.tables.clear();
                Err("no".to_owned())
            })
            .is_err()
        );
        assert_eq!((d.start_tables(), d.start_revision(), d.modified()), (Some(&tables("7")), first, false));

        d.edit_start("owner", |t| {
            t.tables.get_mut("start_pos_regions").unwrap().set(0, "owning_faction", "8");
            t.tables.insert("start_pos_new".to_owned(), TableXml::new("start_pos_new"));
            Ok(())
        })
        .unwrap();
        assert!(d.start_revision() > first && d.modified());
        let regions = d.start_revision_of(&["start_pos_regions", "start_pos_units"]);
        assert_eq!((regions, d.start_revision_of(&["start_pos_units"])), (d.start_revision(), first));
        d.history_mut().undo();
        assert_eq!((d.start_tables(), d.modified()), (Some(&tables("7")), false));
        d.history_mut().redo();
        assert_eq!(d.start_tables().unwrap().tables.len(), 2);
    }

    #[test]
    fn a_start_is_saved_once_and_another_programs_change_is_asked_about() {
        let raw = std::env::temp_dir().join(format!("wce_start_save_{}", std::process::id()));
        let made = Arc::new(CampaignStart { campaign: "test".to_owned(), startpos: vec![], ..Default::default() });
        let mut d = document(&raw);
        assert!(!d.modified());
        d.take_start(tables("7"), Some(made), Taken::Keep);
        assert!(d.modified());
        assert_eq!((d.save_start(false), d.modified(), d.save_start(false)), (Ok(2), false, Ok(0)));

        let file = raw.join("EmpireDesignData/campaigns/test/start_pos_regions.xml");
        assert_eq!(std::fs::read(&file).unwrap(), tables("7").tables["start_pos_regions"].save());
        std::fs::write(&file, tables("8").tables["start_pos_regions"].save()).unwrap();
        assert!(d.start_changed().unwrap().is_some());
        assert!(d.save_start(false).is_err());
        assert_eq!((d.save_start(true), d.start_changed()), (Ok(1), Ok(None)));
        let _ = std::fs::remove_dir_all(&raw);
    }

    #[test]
    fn the_games_start_is_nobodys_until_it_is_edited() {
        let raw = std::env::temp_dir().join(format!("wce_start_game_{}", std::process::id()));
        let mut d = document(&raw);
        d.take_start(tables("7"), None, Taken::Game);
        assert_eq!((d.modified(), d.own_start()), (false, None));
        assert_eq!(d.save_start(false), Ok(0));
        assert!(!raw.exists());

        let own = |t: &mut CampaignTables| {
            t.tables.get_mut("start_pos_regions").unwrap().set(0, "owning_faction", "8");
            Ok(())
        };
        d.edit_start("owner", own).unwrap();
        assert!(d.modified() && d.own_start().is_some());
        assert_eq!(d.save_start(false), Ok(2));

        // Undone after it was saved, the files go back with it, and those of a table it has no more go.
        d.edit_start("rename", |t| Ok(t.rename("regions_onscreen_a", Some("A")))).unwrap();
        assert_eq!(d.save_start(false), Ok(1));
        d.history_mut().undo();
        assert_eq!((d.save_start(false), d.save_start(false)), (Ok(1), Ok(0)));
        assert!(!raw.join("EmpireDesignData/campaigns/test/wce_texts.xml").exists());
        d.history_mut().undo();
        assert_eq!(d.save_start(false), Ok(1));
        let _ = std::fs::remove_dir_all(&raw);

        let mut d = document(&raw);
        d.take_start(tables("7"), None, Taken::Game);
        assert!(d.keep_start() && !d.keep_start() && d.modified());
        assert_eq!(d.own_start(), Some(&tables("7")));
    }
}
