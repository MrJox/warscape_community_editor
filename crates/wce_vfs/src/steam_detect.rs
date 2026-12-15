//! First-run helpers: find an installed game through Steam; where a file dialog starts (the dialogs themselves are the editor's,
//! `wce_editor::file_dialogs`, on SDL's). The C++ editor also looked for an RPFM folder: the packs are read in-process now.

use std::path::{Path, PathBuf};

use crate::GameProfile;

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The Steam install folders that exist: the native client, its ~/.steam link and the Flatpak one (Windows: the usual install folder).
pub fn steam_roots() -> Vec<PathBuf> {
    let candidates = if cfg!(windows) {
        let pf = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Program Files (x86)"));
        vec![pf.join("Steam")]
    } else {
        let Some(home) = home_dir() else { return vec![] };
        vec![home.join(".local/share/Steam"), home.join(".steam/steam"), home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam")]
    };

    let mut out = vec![];
    for p in candidates {
        if !p.join("steamapps").is_dir() {
            continue;
        }

        if let Ok(canon) = p.canonicalize()
            && !out.contains(&canon)
        {
            out.push(canon);
        }
    }

    out
}

/// Steam library folders: the Steam folders and the paths of their steamapps/libraryfolders.vdf.
pub fn steam_library_folders() -> Vec<PathBuf> {
    let mut out = vec![];
    for root in steam_roots() {
        if !out.contains(&root) {
            out.push(root.clone());
        }

        let text = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();

        // "path"   "<folder>" (vdf doubles its backslashes).
        let mut rest = text.as_str();
        while let Some(at) = rest.find("\"path\"") {
            rest = &rest[at + 6..];
            let trimmed = rest.trim_start();
            let Some(value) = trimmed.strip_prefix('"') else { continue };
            let Some(end) = value.find('"') else { break };
            let lib = PathBuf::from(value[..end].replace("\\\\", "\\"));
            if !out.contains(&lib) {
                out.push(lib);
            }

            rest = &value[end + 1..];
        }
    }

    out
}

/// The game's folder in a Steam library: <library>/steamapps/common/<the game's folder> with data/data.pack.
pub fn detect_game_folder(game: &GameProfile) -> Option<PathBuf> {
    steam_library_folders()
        .into_iter()
        .map(|lib| lib.join("steamapps").join("common").join(game.steam_folder))
        .find(|g| g.join(game.data_dir).join("data.pack").exists() && game.folder_problem(g).is_none())
}

/// Where a file dialog starts: `initial` is a folder (nothing pre-filled) or a file's path (its name pre-filled); the folder is the nearest
/// one of its ancestors that exists, so a folder not made yet starts in its parent. Empty: nowhere in particular.
pub fn dialog_start(initial: &Path) -> (Option<PathBuf>, String) {
    if initial.as_os_str().is_empty() {
        return (None, String::new());
    }

    if initial.is_dir() {
        return (Some(initial.to_path_buf()), String::new());
    }

    let name = initial.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = initial.ancestors().skip(1).find(|d| !d.as_os_str().is_empty() && d.is_dir()).map(Path::to_path_buf);
    (dir, name)
}

#[cfg(test)]
mod tests {
    use super::dialog_start;
    use std::path::Path;

    #[test]
    fn a_dialog_starts_in_the_nearest_existing_folder_with_the_name_apart() {
        let dir = std::env::temp_dir().join(format!("wce_dialog_start_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.as_path();
        assert_eq!(dialog_start(Path::new("")), (None, String::new()));
        assert_eq!(dialog_start(d), (Some(d.to_path_buf()), String::new()));
        assert_eq!(dialog_start(&d.join("Prefab Impaled man 2")), (Some(d.to_path_buf()), "Prefab Impaled man 2".to_owned()));
        assert_eq!(dialog_start(&d.join("not/made/yet/db.bin")), (Some(d.to_path_buf()), "db.bin".to_owned()));
        std::fs::remove_dir(&dir).unwrap();
    }
}
