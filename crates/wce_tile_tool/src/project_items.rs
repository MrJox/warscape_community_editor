//! The projects' tiles in a mod pack of the whole project (File > Export > Project to mod pack, `wce_editor::tool::PackItem`): each compiled
//! as To mod pack does it (`pack_export.rs`), with the values it keeps for the tile. A tile that is not open is compiled from a document made
//! for that alone.

use std::path::{Path, PathBuf};

use wce_editor::editor::Editor;
use wce_editor::tool::{PackItem, PackItemJob, PackedItem, ProjectUses};
use wce_editor::{gui, theme};
use wce_editor_core::document::Document;
use wce_tile::share::{asset_files, asset_references, is_scene};
use wce_tile::tile_project::{TileProject, find_tile_info, has_tile};

use crate::pack_export::{MAP_TYPES, PackExport, PackJob, key_part, map_type};
use crate::settings::{SETTINGS_ID, TileSettings};
use crate::tool::{ExportInputs, TileTool, document};

/// The choice of no custom battle map, beside the maps' types.
const NO_MAP: &str = "none";

/// The tiles below a folder: the topmost folders with one (what is in a tile's folder is the tile's).
fn tiles_below(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    for f in folders {
        if has_tile(&f) {
            out.push(f);
        } else {
            tiles_below(&f, out);
        }
    }
}

fn folder_of(e: &mut Editor, id: &str) -> PathBuf {
    TileTool::workspace_dir(e).join("raw_data").join(id)
}

/// To mod pack's settings key of a tile (its document's `source_key`).
fn key_of(dir: &Path) -> String {
    dir.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// The values To mod pack has for a tile that may not be open.
fn values_of(e: &mut Editor, dir: &Path) -> PackExport {
    let kept = e.tool_settings::<TileSettings>(SETTINGS_ID).pack_exports.get(&key_of(dir)).cloned();
    kept.unwrap_or_else(|| {
        let location = find_tile_info(dir).info.location.replace('\\', "/");
        let name = location.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
        PackExport { key: format!("wce_{}", key_part(&name.to_lowercase())), name, ..PackExport::default() }
    })
}

fn keep(e: &mut Editor, dir: &Path, values: &PackExport) {
    let mut values = values.clone();
    if values.pack.is_empty() {
        values.pack = TileTool::default_mod_pack(e).display().to_string();
    }

    e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
        s.pack_exports.insert(key_of(dir), values.clone());
    });
}

impl TileTool {
    pub(crate) fn project_tiles(&mut self, e: &mut Editor) -> Vec<PackItem> {
        let raw = Self::workspace_dir(e).join("raw_data");
        let mut found = vec![];
        for kind in ["battle", "campaign"] {
            tiles_below(&raw.join("terrain/tiles").join(kind), &mut found);
        }

        // Asked for here, so that it is there when the window needs it.
        let _ = self.tile_maps_for(e);
        let item = |dir: &PathBuf| {
            let id = dir.strip_prefix(&raw).ok()?.to_string_lossy().replace('\\', "/");
            let (location, variation) = id.rsplit_once('/')?;
            let name = format!("{} ({variation})", location.rsplit('/').next().unwrap_or(location));
            Some(PackItem { name, about: format!("{id}\nSaved and compiled into the pack, as To mod pack does it."), id })
        };
        found.iter().filter_map(item).collect()
    }

    /// If a tile gets a custom battle map; None: the packs are being looked through.
    fn gets_map(&mut self, e: &mut Editor, dir: &Path, values: &PackExport) -> Option<bool> {
        if !e.game().features.kit_tiles || wce_tile::tile_project::is_campaign_tile(dir) {
            return Some(false);
        }

        values.map.or_else(|| Some(self.tile_maps_for(e)?.maps_of(&find_tile_info(dir).info.location).is_empty()))
    }

    pub(crate) fn draw_project_tile(&mut self, e: &mut Editor, id: &str) -> Option<String> {
        let dir = folder_of(e, id);
        let mut values = values_of(e, &dir);
        let maps = match self.gets_map(e, &dir, &values) {
            None => {
                gui::text_colored(theme::dim(), "Looking for it in the maps...");
                return Some("the packs' maps are being looked through".to_owned());
            }

            // In a map of the game, where it is fought on; nothing to ask.
            Some(false) if values.map.is_none() => return None,
            Some(maps) => maps,
        };

        let shown = if maps { map_type(&values.map_type) } else { Some(NO_MAP) };
        let mut chosen = None;
        gui::set_next_item_width(gui::content_region_avail().x);
        let label = shown.map_or("Battle map: choose...".to_owned(), |t| format!("Battle map: {t}"));
        if gui::begin_combo(&format!("##tile_map_{id}"), &label) {
            for (t, what) in MAP_TYPES.into_iter().chain([(NO_MAP, "Only the tile: no map in the game's custom battle list.")]) {
                if gui::selectable(&format!("{t}##tile_map_{id}"), shown == Some(t), 0) {
                    chosen = Some(t);
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(what);
                }
            }

            gui::end_combo();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The tile is in no map of the game: it gets one in the custom battle list, for this kind of battle. Its name and its walls' \
                 height are in the tile's own To mod pack.",
            );
        }

        if let Some(t) = chosen {
            choose(&mut values, t);
            keep(e, &dir, &values);
        }

        (maps && map_type(&values.map_type).is_none()).then(|| "choose the kind of battle its map is for".to_owned())
    }

    pub(crate) fn answer_project_tile(e: &mut Editor, id: &str, answer: &str) -> Result<(), String> {
        if answer != NO_MAP && map_type(answer).is_none() {
            return Err(format!("{answer}: a tile's map is land, siege, naval or none"));
        }

        let dir = folder_of(e, id);
        let mut values = values_of(e, &dir);
        choose(&mut values, answer);
        keep(e, &dir, &values);
        Ok(())
    }

    pub(crate) fn project_tile_job(&mut self, e: &mut Editor, id: &str) -> Result<PackItemJob, String> {
        let dir = folder_of(e, id);
        let mut export = values_of(e, &dir);
        // The window waits for the scan; a command that comes first gets it here (a second).
        let started = std::time::Instant::now();
        let map = loop {
            match self.gets_map(e, &dir, &export) {
                Some(map) => break map,
                None if started.elapsed().as_secs() > 60 => return Err("the packs' tile maps could not be looked through".to_owned()),
                None => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };
        export.map = Some(map);
        if map && map_type(&export.map_type).is_none() {
            return Err("choose the kind of battle its map is for (project_pack answer <tile> land, siege, naval or none)".to_owned());
        }

        let open = document(e).is_some_and(|d| d.source_key() == key_of(&dir));
        let job = if open {
            // All of its variations, whatever the tile's own export leaves out.
            self.pack_job(e, &export, &[], Some(&[]))?
        } else {
            let project = TileProject::open(&dir).map_err(|err| err.to_string())?;
            let mut d = self.make_document(e, project)?;
            let inputs = self.export_inputs_of(e, &mut d)?;
            let map_inputs = if map { Some(self.map_inputs_of(e, &d)?) } else { None };
            PackJob { inputs, export, gone: vec![], map_inputs, uses: vec![], along: None }
        };

        let uses = used_by(e, &job.inputs)?;
        Ok(Box::new(move |pack, step| {
            let mut job = job;

            // The window follows what all of the project uses.
            job.along = None;
            job.export.pack = pack.display().to_string();
            let (_, game) = job.run(&|what, _, _| step(what))?;
            Ok(PackedItem { uses, kept: Box::new(game) })
        }))
    }
}

/// Finds what the projects' tiles and prefabs place, on a thread.
pub(crate) fn uses_of_scenes(e: &mut Editor) -> Option<ProjectUses> {
    let files = crate::share_prompt::GameFiles(e.files()?);
    let raw = TileTool::workspace_dir(e).join("raw_data");
    Some(Box::new(move || {
        let mut out = vec![];
        let mut folders = vec![raw.join("terrain/tiles"), raw.join("art/prefabs")];
        while let Some(folder) = folders.pop() {
            for path in std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|entry| entry.path()) {
                let rel = path.strip_prefix(&raw).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    folders.push(path);
                } else if is_scene(&rel)
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    // A tile by its folder, a prefab by its file.
                    let scene = rel.rsplit_once('/').filter(|_| !rel.ends_with(".xml")).map_or(rel.as_str(), |(folder, _)| folder);
                    let shown = scene.trim_start_matches("terrain/tiles/").trim_start_matches("art/").trim_end_matches(".xml");
                    out.extend(asset_files(&asset_references(bytes), &files).into_iter().map(|p| (p, shown.to_owned())));
                }
            }
        }

        out
    }))
}

/// The files of what a tile places.
pub(crate) fn used_by(e: &Editor, inputs: &ExportInputs) -> Result<Vec<String>, String> {
    let files = e.files().ok_or("the game's packs are not mounted")?;
    let refs = inputs.scenes().flat_map(|text| asset_references(text.to_vec())).collect();
    Ok(asset_files(&refs, &crate::share_prompt::GameFiles(files)))
}

/// Sets a map's type, or that there is no map.
fn choose(values: &mut PackExport, answer: &str) {
    match map_type(answer) {
        Some(t) => {
            values.map_type = t.to_owned();
            values.map = values.map.filter(|m| *m);
        }

        None => values.map = Some(false),
    }
}
