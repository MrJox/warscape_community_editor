//! Writing files into a mod pack of a game.

use std::path::Path;

use rpfm_lib::files::db::DB;
use rpfm_lib::files::pack::Pack;
use rpfm_lib::files::{Container, ContainerPath, EncodeableExtraData, FileType, RFile, RFileDecoded};
use rpfm_lib::games::pfh_file_type::PFHFileType;
use rpfm_lib::games::supported_games::SupportedGames;

use crate::GameProfile;

/// Refuses to write into a Steam Workshop folder: Steam puts its own copy back over it. Every writer here asks this itself; a long export
/// asks before it starts.
///
/// # Errors
///
/// The path is in a Steam Workshop folder.
pub fn refuse_workshop(pack_path: &Path) -> Result<(), String> {
    match wce_foundation::mod_packs::workshop_item(pack_path) {
        Some(item) => Err(format!(
            "{} belongs to the Steam Workshop item {item}, which Steam overwrites: copy it to the data folder first",
            pack_path.display()
        )),
        None => Ok(()),
    }
}

/// Puts a file into a mod pack of `game`, creating the pack if it does not exist.
///
/// # Errors
///
/// rpfm doesn't know the game, or the pack can't be read or written.
pub fn write_file(game: &GameProfile, pack_path: &Path, inside: &str, data: &[u8]) -> Result<(), String> {
    write_files(game, pack_path, &[], &[(inside.to_owned(), data.to_vec())])
}

/// The files of a mod pack of `game` (paths normalized), read without their contents.
///
/// # Errors
///
/// rpfm doesn't know the game, or the pack can't be read.
pub fn files_in(game: &GameProfile, pack_path: &Path) -> Result<Vec<String>, String> {
    let games = SupportedGames::default();
    let info = games.game(game.key).ok_or_else(|| format!("rpfm does not know {}", game.key))?;
    let pack = Pack::read_and_merge(std::slice::from_ref(&pack_path.to_path_buf()), info, true, false, false).map_err(|e| e.to_string())?;
    Ok(pack.files().keys().map(|p| crate::normalize(p)).collect())
}

/// Puts files into a mod pack of `game` (paths inside the pack, `/` separated), creating the pack if it does not exist; first the
/// pack's files below each of `replace` (folders) go, so that what the files replace leaves nothing behind.
///
/// # Errors
///
/// rpfm doesn't know the game, the pack is in a Steam Workshop folder, or it can't be read or written.
pub fn write_files(game: &GameProfile, pack_path: &Path, replace: &[&str], files: &[(String, Vec<u8>)]) -> Result<(), String> {
    write_files_removing(game, pack_path, replace, &|_| false, files)
}

/// [`write_files`], also taking out the pack's files for which `remove` (given the path, normalized) is true.
///
/// # Errors
///
/// As [`write_files`].
pub fn write_files_removing(
    game: &GameProfile,
    pack_path: &Path,
    replace: &[&str],
    remove: &dyn Fn(&str) -> bool,
    files: &[(String, Vec<u8>)],
) -> Result<(), String> {
    refuse_workshop(pack_path)?;
    let games = SupportedGames::default();
    let info = games.game(game.key).ok_or_else(|| format!("rpfm does not know {}", game.key))?;
    let mut pack = if pack_path.exists() {
        Pack::read_and_merge(std::slice::from_ref(&pack_path.to_path_buf()), info, false, false, false).map_err(|e| e.to_string())?
    } else {
        let name = pack_path.file_name().and_then(|n| n.to_str()).unwrap_or("mod.pack");
        let mut p = Pack::new_with_name_and_version(name, info.pfh_version_by_file_type(PFHFileType::Mod));
        p.set_pfh_file_type(PFHFileType::Mod);
        p
    };

    for folder in replace {
        let prefix = format!("{}/", crate::normalize(folder).trim_end_matches('/'));
        let gone = pack.files().keys().filter(|p| crate::normalize(p).starts_with(&prefix)).cloned().collect::<Vec<_>>();
        for path in gone {
            pack.remove(&ContainerPath::File(path));
        }
    }

    let gone = pack.files().keys().filter(|p| remove(&crate::normalize(p))).cloned().collect::<Vec<_>>();
    for path in gone {
        pack.remove(&ContainerPath::File(path));
    }

    for (inside, data) in files {
        pack.insert(RFile::new_from_vec(data, FileType::Unknown, 0, inside)).map_err(|e| e.to_string())?;
    }

    save_replacing(&mut pack, pack_path, info)
}

/// Writes a new mod pack of `game` (an existing file at `pack_path` is replaced) holding `files`: (path inside the pack, bytes).
///
/// # Errors
///
/// rpfm doesn't know the game, or the pack can't be written.
pub fn write_new(game: &GameProfile, pack_path: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    write_new_of_type(game, pack_path, files, PFHFileType::Mod)
}

/// [`write_new`] of a pack type: a movie pack (`PFHFileType::Movie`) loads whatever the mod list says, and before the graphics device is
/// made, which is the only way the game reads shaders or effects from a pack (docs/re/game_command_line.md).
///
/// # Errors
///
/// rpfm doesn't know the game, or the pack can't be written.
pub fn write_new_of_type(game: &GameProfile, pack_path: &Path, files: &[(String, Vec<u8>)], kind: PFHFileType) -> Result<(), String> {
    refuse_workshop(pack_path)?;
    let games = SupportedGames::default();
    let info = games.game(game.key).ok_or_else(|| format!("rpfm does not know {}", game.key))?;
    let name = pack_path.file_name().and_then(|n| n.to_str()).unwrap_or("mod.pack");
    let mut pack = Pack::new_with_name_and_version(name, info.pfh_version_by_file_type(kind));
    pack.set_pfh_file_type(kind);
    for (inside, data) in files {
        pack.insert(RFile::new_from_vec(data, FileType::Unknown, 0, inside)).map_err(|e| e.to_string())?;
    }

    save_replacing(&mut pack, pack_path, info)
}

/// Writes a mod pack for `game` (rpfm's key: the game profile's) with the files (path, bytes) and the tables (`<name>_tables` -> rows), each table
/// as `db/<name>_tables/<file stem of the pack>`.
///
/// # Errors
///
/// The game is unknown, a file can't be added or the pack can't be written.
pub fn write_pack(path: &Path, game: &str, files: Vec<(String, Vec<u8>)>, tables: Vec<(String, DB)>) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("no pack name")?;
    let stem = name.trim_end_matches(".pack").to_owned();
    write_pack_as(path, game, PFHFileType::Mod, files, tables, &stem)
}

/// [`write_pack`] of a type, each table as `db/<name>_tables/<table_file>`.
///
/// # Errors
///
/// As [`write_pack`].
pub fn write_pack_as(
    path: &Path,
    game: &str,
    kind: PFHFileType,
    files: Vec<(String, Vec<u8>)>,
    tables: Vec<(String, DB)>,
    table_file: &str,
) -> Result<(), String> {
    refuse_workshop(path)?;
    let games = SupportedGames::default();
    let info = games.game(game).ok_or_else(|| format!("rpfm knows no {game}"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("no pack name")?;

    let mut pack = Pack::new_with_name_and_version(&name, info.pfh_version_by_file_type(kind));
    pack.set_pfh_file_type(kind);
    for (p, bytes) in files {
        // Raw bytes: written as they are, not decoded again.
        pack.insert(RFile::new_from_vec(&bytes, FileType::Unknown, 0, &p)).map_err(|e| format!("{p}: {e}"))?;
    }

    for (table, db) in tables {
        let p = format!("db/{table}/{table_file}");
        pack.insert(RFile::new_from_decoded(&RFileDecoded::DB(db), 0, &p)).map_err(|e| format!("{p}: {e}"))?;
    }

    let mut extra = EncodeableExtraData::default();
    extra.set_nullify_dates(true);
    extra.set_game_info(Some(info));
    pack.save(Some(path), info, &Some(extra)).map_err(|e| format!("{}: {e}", path.display()))
}

/// The files of a pack (its tables too), as they are, sorted by path.
///
/// # Errors
///
/// The game is unknown, or the pack or a file in it doesn't read.
pub fn read_pack_files(path: &Path, game: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let games = SupportedGames::default();
    let info = games.game(game).ok_or_else(|| format!("rpfm knows no {game}"))?;
    let mut pack = Pack::read_and_merge(&[path.to_path_buf()], info, true, false, false).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut names = pack.files().keys().cloned().collect::<Vec<_>>();
    names.sort();
    let mut out = vec![];
    for n in names {
        let Some(Ok(Some(bytes))) = pack.files_mut().get_mut(&n).map(|f| f.encode(&None, false, false, true)) else {
            return Err(format!("{}: {n}: no bytes", path.display()));
        };
        out.push((n, bytes));
    }

    Ok(out)
}

/// The files of a pack whose path (normalized) `wanted` says, with their bytes; none when there is no pack.
///
/// # Errors
///
/// rpfm doesn't know the game, or the pack or a file in it can't be read.
pub fn read_files(game: &GameProfile, pack_path: &Path, wanted: &dyn Fn(&str) -> bool) -> Result<Vec<(String, Vec<u8>)>, String> {
    if !pack_path.is_file() {
        return Ok(vec![]);
    }

    let games = SupportedGames::default();
    let info = games.game(game.key).ok_or_else(|| format!("rpfm does not know {}", game.key))?;
    let failed = |e: String| format!("{}: {e}", pack_path.display());
    let mut pack = Pack::read_and_merge(std::slice::from_ref(&pack_path.to_path_buf()), info, true, false, false)
        .map_err(|e| failed(e.to_string()))?;
    let mut out = vec![];
    for (path, file) in pack.files_mut().iter_mut().filter(|(p, _)| wanted(&crate::normalize(p))) {
        match file.encode(&None, false, false, true) {
            Ok(Some(bytes)) => out.push((path.clone(), bytes)),
            Ok(None) => return Err(failed(format!("{path}: no bytes"))),
            Err(e) => return Err(failed(format!("{path}: {e}"))),
        }
    }

    out.sort();
    Ok(out)
}

/// Saves the pack beside `pack_path` and puts it in its place once written whole: a pack in the game's data folder cut short (a crash, a
/// full disk) would break the game's start, the old one is kept until then.
fn save_replacing(pack: &mut Pack, pack_path: &Path, info: &rpfm_lib::games::GameInfo) -> Result<(), String> {
    if let Some(parent) = pack_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }

    let name = pack_path.file_name().and_then(|n| n.to_str()).unwrap_or("mod.pack");
    let tmp = pack_path.with_file_name(format!(".{name}.{}.wce-saving", std::process::id()));
    let saved = pack.save(Some(&tmp), info, &None).map_err(|e| e.to_string()).and_then(|()| {
        std::fs::OpenOptions::new().write(true).open(&tmp).and_then(|f| f.sync_all()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, pack_path).map_err(|e| format!("{}: {e}", pack_path.display()))
    });
    if saved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }

    saved
}
