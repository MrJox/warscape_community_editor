//! A campaign map's hexes in its document (`MapModel::hexes`): its regions, towns and roads, the source its files in the game are made of
//! (`wce_terrain_io::attila::map_source`). They are read out of the game's files; edited, they are a `map.hex` in the projects' folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wce_editor_core::command::Command;
use wce_formats::bytes::crc32;
use wce_foundation::files::write_replacing;
use wce_terrain::MapModel;
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain::map_hex::{Cell, MapHex};
use wce_terrain_io::attila::map_source::game_files::GameMap;
use wce_terrain_io::attila::start::CampaignSource;

use crate::MapDocument;
use crate::start::TablesCommand;

/// The file's name in an autosave copy too.
const FILE: &str = "map.hex";

/// The hexes' state beside themselves, which are the model's.
#[derive(Default)]
pub struct HexState {
    /// The map as the game has it.
    game: Option<Arc<GameMap>>,

    /// The project's file, and what it was as last read or saved (its length and checksum); none: there was none.
    file: Option<PathBuf>,
    on_disk: Option<(usize, u32)>,

    /// Moves with every change of them, undo and redo included.
    revision: Arc<AtomicU64>,
}

/// A map's hexes read, on a worker.
pub struct HexRead {
    game: Arc<GameMap>,
    hexes: Arc<MapHex>,
    file: PathBuf,
    on_disk: Option<(usize, u32)>,
}

impl HexRead {
    /// The hexes of the campaign map `map`: the restored copy's (`copy`), else the project's (`raw`: its `raw_data`), else the game's.
    ///
    /// # Errors
    ///
    /// The game's files or the project's don't read, or are of maps of other sizes.
    pub fn new(source: &CampaignSource, map: &str, campaign: &str, raw: &Path, copy: Option<&Path>) -> Result<Self, String> {
        let game = Arc::new(GameMap::open(source, map, campaign)?);
        let file = raw.join("EmpireDesignData/campaign_maps").join(map).join(FILE);
        let own = read(&file)?;
        let on_disk = own.as_deref().map(sum);
        let hexes = match copy.map_or(Ok(None), |c| read(&c.join(FILE)))?.or(own) {
            Some(bytes) => Arc::new(MapHex::read(&bytes).map_err(|e| format!("{}: {e}", file.display()))?),
            None => game.hex.clone(),
        };
        if (hexes.width, hexes.height) != (game.hex.width, game.hex.height) {
            return Err(format!("{} is of a map of another size", file.display()));
        }
        Ok(Self { game, hexes, file, on_disk })
    }

    /// Whether a project (`raw`: its `raw_data`) has hexes of the campaign map `map`.
    pub fn in_project(raw: &Path, map: &str) -> bool {
        raw.join("EmpireDesignData/campaign_maps").join(map).join(FILE).is_file()
    }

    /// The files of the map that say where its settlements are, as `GameMap::view_files`; none when it is the game's.
    ///
    /// # Errors
    ///
    /// The map can't be built.
    pub fn view_files(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        self.game.view_files(&self.hexes)
    }
}

/// An edit of the hexes: the cells it changed, before and after, and the map without its cells where that changed.
pub(crate) struct HexCommand {
    cells: Vec<(u32, Cell, Cell)>,
    lists: Option<(MapHex, MapHex)>,
    revision: Arc<AtomicU64>,
}

impl HexCommand {
    fn new(before: &MapHex, after: &MapHex, revision: Arc<AtomicU64>) -> Self {
        let changed = |(i, (a, b)): (usize, (&Cell, &Cell))| (a != b).then_some((i as u32, *a, *b));
        let bare = |m: &MapHex| MapHex {
            major: m.major,
            minor: m.minor,
            game: m.game.clone(),
            map: m.map.clone(),
            land_regions: m.land_regions.clone(),
            sea_regions: m.sea_regions.clone(),
            land_grounds: m.land_grounds.clone(),
            sea_grounds: m.sea_grounds.clone(),
            climates: m.climates.clone(),
            attritions: m.attritions.clone(),
            land_colours: m.land_colours.clone(),
            sea_colours: m.sea_colours.clone(),
            width: m.width,
            height: m.height,
            cells: vec![],
        };
        let (a, b) = (bare(before), bare(after));
        let cells = before.cells.iter().zip(&after.cells).enumerate().filter_map(changed).collect();
        Self { cells, lists: (a != b).then_some((a, b)), revision }
    }

    fn put(&self, model: &mut Option<MapModel>, redo: bool) {
        let Some(hexes) = model.as_mut().and_then(|m| m.hexes.as_mut()) else { return };
        let hexes = Arc::make_mut(hexes);
        if let Some((before, after)) = &self.lists {
            let cells = std::mem::take(&mut hexes.cells);
            *hexes = MapHex { cells, ..if redo { after } else { before }.clone() };
        }
        for (i, before, after) in &self.cells {
            hexes.cells[*i as usize] = if redo { *after } else { *before };
        }
        self.revision.fetch_add(1, Ordering::Relaxed);
    }
}

/// An edit of the map and of its campaign's start together.
struct LandCommand {
    name: String,
    hexes: Option<HexCommand>,
    tables: Option<TablesCommand>,
}

impl Command<Option<MapModel>> for LandCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, model: &mut Option<MapModel>) {
        if let Some(c) = &self.hexes {
            c.put(model, true);
        }
        if let Some(c) = &mut self.tables {
            c.apply(model);
        }
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        if let Some(c) = &self.hexes {
            c.put(model, false);
        }
        if let Some(c) = &mut self.tables {
            c.revert(model);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl MapDocument {
    pub fn take_hexes(&mut self, read: HexRead) {
        self.hexes = HexState { game: Some(read.game.clone()), file: Some(read.file), on_disk: read.on_disk, ..Default::default() };
        self.start.made_hexes = Some(read.game.hex.clone());
        if let Some(m) = self.model_mut() {
            m.hexes = Some(read.hexes);
        }
        self.hexes.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// The map's hexes, once they are read.
    pub fn hexes(&self) -> Option<&Arc<MapHex>> {
        self.model()?.hexes.as_ref()
    }

    /// The map as the game has it.
    pub fn game_map(&self) -> Option<&Arc<GameMap>> {
        self.hexes.game.as_ref()
    }

    /// The hexes when they are not the game's.
    pub fn own_hexes(&self) -> Option<&Arc<MapHex>> {
        let game = &self.game_map()?.hex;
        self.hexes().filter(|h| !Arc::ptr_eq(h, game) && *h != game)
    }

    /// Another number after any change of the hexes.
    pub fn hexes_revision(&self) -> u64 {
        self.hexes.revision.load(Ordering::Relaxed)
    }

    /// Edits the map's hexes and the campaign's start, as one step of the history named `name`. An error changes nothing.
    ///
    /// # Errors
    ///
    /// The hexes or the start are not read, or what `edit` says.
    pub fn edit_land<R>(
        &mut self,
        name: &str,
        edit: impl FnOnce(&mut MapHex, &mut CampaignTables) -> Result<R, String>,
    ) -> Result<R, String> {
        let before = self.hexes().ok_or("the map's hexes are still being read")?.clone();
        let mut tables = self.start_tables().ok_or("the campaign's start is not read")?.clone();
        let mut after = MapHex::clone(&before);
        let out = edit(&mut after, &mut tables)?;
        let hexes = (*before != after).then(|| HexCommand::new(&before, &after, self.hexes.revision.clone()));
        let tables = self.tables_command(name, &tables);
        if hexes.is_some() || tables.is_some() {
            self.push_command(Box::new(LandCommand { name: name.to_owned(), hexes, tables }));
        }
        Ok(out)
    }

    /// The project's file, and what it is to hold: none when it is the game's map and there is no file.
    fn hex_file(&self) -> Option<(&PathBuf, Vec<u8>)> {
        let hexes = if self.hexes.on_disk.is_some() { self.hexes() } else { self.own_hexes() };
        Some((self.hexes.file.as_ref()?, hexes?.write()))
    }

    /// Why saving the hexes would lose something: a file that is not as it was last read or saved.
    pub(crate) fn hexes_changed(&self) -> Result<Option<String>, String> {
        let Some(file) = self.hexes.file.as_ref().filter(|_| self.hexes.on_disk.is_some() || self.own_hexes().is_some()) else {
            return Ok(None);
        };
        let now = read(file)?.as_deref().map(sum);
        Ok((now != self.hexes.on_disk).then(|| format!("{} changed on disk. Overwrite it with this document's?", file.display())))
    }

    /// Whether the file was written: not when it is as it should be already.
    pub(crate) fn save_hexes(&mut self, overwrite: bool) -> Result<bool, String> {
        if !overwrite && let Some(why) = self.hexes_changed()? {
            return Err(why);
        }
        let Some((file, bytes)) = self.hex_file() else { return Ok(false) };
        let now = Some(sum(&bytes));
        let written = read(file)?.as_deref().map(sum) != now;
        if written {
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            }
            write_replacing(file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        self.hexes.on_disk = now;
        Ok(written)
    }

    pub(crate) fn autosave_hexes(&self, dir: &Path) -> Result<(), String> {
        let Some((_, bytes)) = self.hex_file() else { return Ok(()) };
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join(FILE), bytes).map_err(|e| format!("{FILE}: {e}"))
    }
}

fn sum(bytes: &[u8]) -> (usize, u32) {
    (bytes.len(), crc32(bytes))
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

    #[test]
    fn an_edit_of_the_hexes_goes_back_and_forth() {
        let mut before =
            MapHex { width: 3, height: 1, land_regions: vec!["a".into()], cells: vec![Cell::default(); 3], ..MapHex::default() };
        before.cells[1].set_region(Some(0));
        let mut after = before.clone();
        after.land_regions.push("b".into());
        after.cells[2].set_region(Some(1));
        let c = HexCommand::new(&before, &after, Arc::default());
        assert_eq!(c.cells.len(), 1);
        let mut m = Some(MapModel { hexes: Some(Arc::new(before.clone())), ..MapModel::default() });
        c.put(&mut m, true);
        assert_eq!(**m.as_ref().unwrap().hexes.as_ref().unwrap(), after);
        c.put(&mut m, false);
        assert_eq!(**m.unwrap().hexes.as_ref().unwrap(), before);
    }
}
