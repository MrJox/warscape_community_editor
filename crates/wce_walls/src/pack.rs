//! The pack the generated buildings go into: a mod pack of the game with their folders and database rows.

use std::path::Path;

use rpfm_lib::files::db::DB;
use rpfm_lib::games::pfh_file_type::PFHFileType;
use wce_vfs::mod_pack::{read_pack_files, write_pack_as};

/// The editor's pack of generated buildings for TEd, in the game's `data` (a movie pack: the game and TEd always load it). Every tile saved
/// for the Assembly Kit with procedural walls has its pieces in it: their folders and its own file of each table (`db/<table>/<prefix>`).
pub const PROC_PACK: &str = "@wce_proc_data.pack";

/// Whether a file of [`PROC_PACK`] is a tile's (its walls' keys are `<prefix>_<wall>_<piece>`): its table files, its pieces' folders.
pub fn is_tiles_file(path: &str, prefix: &str) -> bool {
    let p = path.to_lowercase();
    let prefix = prefix.to_lowercase();
    if let Some(rest) = p.strip_prefix("db/") {
        return rest.split_once('/').is_some_and(|(_, file)| file == prefix);
    }

    let Some(key) = p.strip_prefix("rigidmodels/buildings/").and_then(|r| r.split('/').next()) else { return false };
    let Some(numbers) = key.strip_prefix(&prefix).and_then(|r| r.strip_prefix('_')) else { return false };
    numbers.split_once('_').is_some_and(|(w, i)| !w.is_empty() && !i.is_empty() && w.bytes().chain(i.bytes()).all(|b| b.is_ascii_digit()))
}

/// Puts a tile's pieces (`files`, `tables`) into [`PROC_PACK`] at `path`, in place of what it had of the tile's (`prefix`); the other
/// tiles' stay. A tile without walls takes its pieces out. Returns how many files of the other tiles were kept.
///
/// # Errors
///
/// The pack exists and doesn't read, or it can't be written.
pub fn replace_in_proc_pack(
    path: &Path,
    game: &str,
    prefix: &str,
    files: Vec<(String, Vec<u8>)>,
    tables: Vec<(String, DB)>,
) -> Result<usize, String> {
    let existing = if path.is_file() { read_pack_files(path, game)? } else { vec![] };
    let mut kept = existing.into_iter().filter(|(p, _)| !is_tiles_file(p, prefix)).collect::<Vec<_>>();
    let others = kept.len();
    if kept.is_empty() && files.is_empty() && tables.is_empty() {
        if path.is_file() {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        }

        return Ok(0);
    }

    kept.extend(files);
    write_pack_as(path, game, PFHFileType::Movie, kept, tables, &prefix.to_lowercase())?;
    Ok(others)
}

/// Puts a tile into a mod pack at `path` (created if missing): its files (`folder`'s, the tile database's, its walls' pieces) and its
/// walls' rows (`db/<table>/<prefix>`), in place of what the pack had of the tile (`folder`'s files, [`is_tiles_file`] of `prefix`, the
/// files written again); the rest stays. Returns how many files were kept.
///
/// # Errors
///
/// The pack exists and doesn't read, or it can't be written.
pub fn replace_in_pack(
    path: &Path,
    game: &str,
    prefix: &str,
    folder: &str,
    files: Vec<(String, Vec<u8>)>,
    tables: Vec<(String, DB)>,
) -> Result<usize, String> {
    let existing = if path.is_file() { read_pack_files(path, game)? } else { vec![] };
    let below = format!("{}/", folder.trim_end_matches('/').to_lowercase());
    let written = files.iter().map(|(p, _)| p.to_lowercase()).collect::<std::collections::HashSet<_>>();
    let mut kept = existing
        .into_iter()
        .filter(|(p, _)| {
            let l = p.replace('\\', "/").to_lowercase();
            !is_tiles_file(&l, prefix) && !l.starts_with(&below) && !written.contains(&l)
        })
        .collect::<Vec<_>>();
    let others = kept.len();
    kept.extend(files);
    write_pack_as(path, game, PFHFileType::Mod, kept, tables, &prefix.to_lowercase())?;
    Ok(others)
}

#[cfg(test)]
mod tests {
    use super::is_tiles_file;

    #[test]
    fn a_tiles_files() {
        let p = "wce_farm_western_1x1_aa";
        assert!(is_tiles_file("db/battlefield_buildings_tables/wce_farm_western_1x1_aa", p));
        assert!(is_tiles_file("rigidmodels/buildings/wce_farm_western_1x1_aa_0_03/x_tech.cs2.parsed", p));
        assert!(!is_tiles_file("db/battlefield_buildings_tables/wce_farm_western_1x1_ab", p));
        assert!(!is_tiles_file("rigidmodels/buildings/wce_farm_western_1x1_aa_b_0_03/x.rigid_model_v2", p));
        assert!(!is_tiles_file("rigidmodels/buildings/wce_farm_western_1x1_aa_0/x.rigid_model_v2", p));
    }
}
