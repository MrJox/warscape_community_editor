//! Replace an extracted tile only after all its inputs, including lazy blobs, have been read and the new project opens.
//! Another tile can live in a subfolder, and the database sits outside both projects. Move only this tile's own members.

use std::fs;
use std::path::{Path, PathBuf};

use wce_formats::tile_index::TileIndex;
use wce_tile::tile_project::{TileProject, project_members};

pub(crate) fn distinct(source: &Path, project: &Path) -> Result<(), String> {
    let key = |p: &Path| wce_foundation::save_path::key(p).map(PathBuf::from);
    let (from, to) = (key(source)?, key(project)?);
    if from.starts_with(&to) || to.starts_with(&from) {
        return Err(format!("the exported tile and its project overlap: {} and {}", source.display(), project.display()));
    }
    Ok(())
}

fn paths(dir: &Path) -> Result<Vec<PathBuf>, String> {
    fs::read_dir(dir).and_then(|entries| entries.map(|e| e.map(|e| e.path())).collect()).map_err(|e| format!("{}: {e}", dir.display()))
}

// A replacement drops stale project data (notably extra spline files), but not a user's .bak files or notes beside the tile.
fn project_file(path: &Path) -> bool {
    use wce_tile::{biomes, project_files, terrain_layers, texture_rules, tile_gen};
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    let name = name.to_ascii_lowercase();
    let numbered = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix)
            .and_then(|n| n.strip_suffix(suffix))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    matches!(
        name.as_str(),
        project_files::TED_FILE
            | project_files::WCE_FILE
            | biomes::FILE
            | terrain_layers::FILE
            | texture_rules::FILE
            | tile_gen::record::FILE
            | "blend_map.tif"
            | "ground_type_map.png"
            | "nogo.png"
            | "lf_influence_map.png"
            | "river_spline.xml"
    ) || numbered("river_spline", ".xml")
        || numbered("height_map_", ".png")
}

/// `prepare` writes the decompiled project into its own workspace. If the final open fails, restore the originals as well.
pub(crate) fn replace<T>(
    workspace: &Path,
    folder: &str,
    prepare: impl FnOnce(&Path) -> Result<usize, String>,
    open: impl FnOnce(usize) -> Result<T, String>,
) -> Result<T, String> {
    let result = wce_tile::project_replace::replace(
        workspace,
        |stage, files| {
            let raw = workspace.join("raw_data");
            let dir = raw.join(folder);
            let temp_raw = stage.join("raw_data");
            let temp_dir = temp_raw.join(folder);
            let count = prepare(stage)?;
            // Check both scene and height map before closing the existing document or touching any of its files.
            TileProject::open(&temp_dir)?;
            let mut old: Vec<_> = project_members(&dir)?.into_iter().filter(|p| p.is_dir() || project_file(p)).collect();
            let mut fresh = paths(&temp_dir)?;
            let kind = folder.split('/').nth(2).ok_or("the tile folder has no kind")?.to_lowercase();
            let db = temp_raw.join("terrain/tiles").join(kind).join("_tile_database");
            let mut shared = Vec::new();
            if db.join("TILES").is_dir() {
                shared.extend(paths(&db.join("TILES"))?);
            }
            if db.join("_settings.xml").is_file() {
                shared.push(db.join("_settings.xml"));
            }
            let destination = |p: &Path| p.strip_prefix(&temp_raw).map(|rel| raw.join(rel)).map_err(|e| e.to_string());
            for file in shared {
                let to = destination(&file)?;
                if to.try_exists().map_err(|e| e.to_string())? {
                    if !fs::symlink_metadata(&to).map_err(|e| e.to_string())?.is_file() {
                        return Err(format!("{} is not a regular database file", to.display()));
                    }
                    let previous = fs::read(&to).map_err(|e| e.to_string())?;
                    let next = fs::read(&file).map_err(|e| e.to_string())?;
                    if previous == next {
                        continue;
                    }
                    if file.starts_with(db.join("TILES")) {
                        use wce_formats::tile_entry::{TileEntry, normalize_location};
                        let location = normalize_location(folder.rsplit_once('/').ok_or("missing variation")?.0);
                        for entry in [previous, next] {
                            let parsed = TileEntry::parse(entry).map_err(|e| format!("{}: {e}", to.display()))?;
                            if normalize_location(&parsed.location()) != location {
                                return Err(format!("{} belongs to a different tile", to.display()));
                            }
                        }
                    }
                    old.push(to);
                } else if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                fresh.push(file);
            }
            files.old = old;
            for path in fresh {
                let to = destination(&path)?;
                files.new.push((path, to));
            }
            Ok(count)
        },
        |count| {
            TileIndex::forget_shared();
            open(count)
        },
    );
    if result.is_err() {
        TileIndex::forget_shared();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = "terrain/tiles/battle/set/name/aa";
    const ENTRY: &str = "raw_data/terrain/tiles/battle/_tile_database/TILES/name.xml";
    const ORIGINAL: &[u8] = br#"<TILE location="terrain/tiles/battle/set/name" width="1"/>"#;
    const UPDATED: &[u8] = br#"<TILE location="terrain/tiles/battle/set/name" width="2"/>"#;
    const SETTINGS: &str = "raw_data/terrain/tiles/battle/_tile_database/_settings.xml";
    const NEW: &[u8] = br#"<project version="16"><scene/></project>"#;

    fn project(workspace: &Path) -> PathBuf {
        workspace.join("raw_data").join(FOLDER)
    }

    fn write(p: &Path, bytes: &[u8]) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let dir = project(root.path());
        write(&dir.join("tile.wce"), b"saved edits");
        write(&dir.join("tile.wce.bak"), b"old backup");
        write(&dir.join("notes.txt"), b"notes");
        write(&dir.join("river_spline3.xml"), b"old river");
        write(&dir.join("decompiled_terrain/original"), b"saved terrain");
        write(&dir.join("nested/tile.wce"), b"other tile");
        write(&root.path().join(ENTRY), ORIGINAL);
        write(&root.path().join(SETTINGS), b"original settings");
        root
    }

    fn unchanged(workspace: &Path) {
        let dir = project(workspace);
        assert_eq!(fs::read(dir.join("tile.wce")).unwrap(), b"saved edits");
        assert_eq!(fs::read(dir.join("tile.wce.bak")).unwrap(), b"old backup");
        assert_eq!(fs::read(dir.join("notes.txt")).unwrap(), b"notes");
        assert_eq!(fs::read(dir.join("river_spline3.xml")).unwrap(), b"old river");
        assert_eq!(fs::read(dir.join("decompiled_terrain/original")).unwrap(), b"saved terrain");
        assert_eq!(fs::read(dir.join("nested/tile.wce")).unwrap(), b"other tile");
        assert!(!dir.join("decompiled_terrain/fresh").exists());
        assert_eq!(fs::read(workspace.join(ENTRY)).unwrap(), ORIGINAL);
        assert_eq!(fs::read(workspace.join(SETTINGS)).unwrap(), b"original settings");
        assert_eq!(paths(workspace).unwrap().len(), 1);
    }

    fn prepare(workspace: &Path) -> Result<usize, String> {
        let dir = project(workspace);
        write(&dir.join("tile.wce"), NEW);
        write(&dir.join("decompiled_terrain/fresh"), b"new terrain");
        write(&workspace.join(ENTRY), UPDATED);
        write(&workspace.join(SETTINGS), b"new settings");
        Ok(3)
    }

    #[test]
    fn an_unreadable_export_or_invalid_scene_keeps_the_open_project() {
        let root = fixture();
        for incomplete in [true, false] {
            let make = |stage: &Path| {
                prepare(stage)?;
                if incomplete {
                    fs::read(stage.join("missing_height_map")).map_err(|e| e.to_string())?;
                }
                write(&project(stage).join("tile.wce"), b"<invalid/>");
                Ok(0)
            };
            let result: Result<(), String> = replace(root.path(), FOLDER, make, |_| panic!("must not close the old document"));
            assert!(result.is_err());
            unchanged(root.path());
        }
    }

    #[test]
    fn a_new_file_cannot_replace_a_nested_project_even_partway_through_a_swap() {
        let root = fixture();
        let make = |stage: &Path| {
            let count = prepare(stage)?;
            write(&project(stage).join("nested"), b"conflict");
            Ok(count)
        };
        let result: Result<(), String> = replace(root.path(), FOLDER, make, |_| panic!("must not open an incomplete project"));
        assert!(result.unwrap_err().contains("already exists"));
        unchanged(root.path());
    }

    #[test]
    fn a_database_file_for_another_tile_cannot_be_overwritten() {
        let root = fixture();
        let make = |stage: &Path| {
            let count = prepare(stage)?;
            write(&stage.join(ENTRY), br#"<TILE location="terrain/tiles/battle/set/other"/>"#);
            Ok(count)
        };
        let result: Result<(), String> = replace(root.path(), FOLDER, make, |_| panic!("must not open the wrong tile"));
        assert!(result.unwrap_err().contains("different tile"));
        unchanged(root.path());
    }

    #[test]
    fn failed_open_restores_the_project_and_shared_database() {
        let root = fixture();
        let old = root.path();
        let result: Result<(), String> = replace(old, FOLDER, prepare, |count| {
            assert_eq!(count, 3);
            assert_eq!(fs::read(project(old).join("tile.wce")).unwrap(), NEW);
            assert_eq!(fs::read(old.join(ENTRY)).unwrap(), UPDATED);
            Err("open failed".into())
        });
        assert_eq!(result.unwrap_err(), "open failed");
        unchanged(old);
    }

    #[test]
    fn replacing_a_project_keeps_nested_tiles_and_rejects_an_overlapping_source() {
        let root = fixture();
        let dir = project(root.path());
        assert!(distinct(&dir.join("nested/.."), &dir).is_err());
        assert!(distinct(&dir, &dir.join("nested")).is_err());
        assert!(distinct(&dir.join("nested"), &dir).is_err());
        distinct(&dir.with_file_name("ab"), &dir).unwrap();
        assert_eq!(replace(root.path(), FOLDER, prepare, Ok).unwrap(), 3);
        assert_eq!(fs::read(dir.join("tile.wce")).unwrap(), NEW);
        assert_eq!(fs::read(dir.join("tile.wce.bak")).unwrap(), b"old backup");
        assert_eq!(fs::read(dir.join("notes.txt")).unwrap(), b"notes");
        assert!(!dir.join("river_spline3.xml").exists());
        assert_eq!(fs::read(dir.join("nested/tile.wce")).unwrap(), b"other tile");
        assert_eq!(fs::read(dir.join("decompiled_terrain/fresh")).unwrap(), b"new terrain");
        assert!(!dir.join("decompiled_terrain/original").exists());
        assert_eq!(paths(root.path()).unwrap().len(), 1);
    }
}
