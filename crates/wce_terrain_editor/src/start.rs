//! A campaign map's start in its document: the tables it is edited as (`MapModel::start`), their files beside the map's folder and the
//! startpos made of them, which the view shows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_foundation::files::write_replacing;
use wce_terrain::campaign_start::CampaignTables;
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

    /// The files as last read or saved: another program's changes to them are asked about.
    files: BTreeMap<String, Vec<u8>>,

    /// Taken in and not saved yet: no edit of the history says so.
    unsaved: bool,
}

impl MapDocument {
    pub fn start_tables(&self) -> Option<&CampaignTables> {
        self.model()?.start.as_ref()
    }

    /// Takes in the start's tables and the startpos made of them (none: it could not be made). `saved`: they are the ones of the project's folder.
    pub fn take_start(&mut self, tables: CampaignTables, made: Option<Arc<CampaignStart>>, saved: bool) {
        if saved {
            self.start.files = tables.files().into_iter().collect();
        }

        self.start.unsaved = !saved;
        self.start.made = made;
        if let Some(model) = self.model_mut() {
            model.start = Some(tables);
        }
    }

    /// The tables are not in the project's folder yet.
    pub(crate) fn start_unsaved(&self) -> bool {
        self.start.unsaved
    }

    fn start_folder(&self) -> Option<(PathBuf, &CampaignTables)> {
        let tables = self.start_tables()?;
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
        Ok(None)
    }

    /// Writes the files of the tables that differ from the folder's.
    pub(crate) fn save_start(&mut self, overwrite: bool) -> Result<usize, String> {
        if !overwrite && let Some(why) = self.start_changed()? {
            return Err(why);
        }

        let Some((folder, tables)) = self.start_folder() else { return Ok(0) };
        let files = tables.files();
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

        self.start.unsaved = false;
        Ok(written)
    }

    /// The tables into an autosave copy's folder.
    pub(crate) fn autosave_start(&self, dir: &Path) -> Result<(), String> {
        let Some(tables) = self.start_tables() else { return Ok(()) };
        let folder = CampaignTables::folder(&dir.join(AUTOSAVE_START), &tables.campaign);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for (name, bytes) in tables.files() {
            std::fs::write(folder.join(&name), bytes).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }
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
    use wce_terrain::MapModel;
    use wce_terrain::table_xml::TableXml;
    use wce_tile::battle_map::context::PlacedMap;

    fn tables(owner: &str) -> CampaignTables {
        let mut regions = TableXml::new("start_pos_regions");
        regions.push(&[("id", "1".to_owned()), ("owning_faction", owner.to_owned())]);
        CampaignTables {
            campaign: "test".to_owned(),
            tables: [("start_pos_regions".to_owned(), regions)].into(),
            victory_objectives: b"objectives".to_vec(),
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
    fn a_start_is_saved_once_and_another_programs_change_is_asked_about() {
        let raw = std::env::temp_dir().join(format!("wce_start_save_{}", std::process::id()));
        let made = Arc::new(CampaignStart { campaign: "test".to_owned(), startpos: vec![], modded: false });
        let mut d = document(&raw);
        assert!(!d.modified());
        d.take_start(tables("7"), Some(made), false);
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
}
