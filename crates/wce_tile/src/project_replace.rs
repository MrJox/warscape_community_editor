//! Replace a tile's files on the same volume. Finish each read and copy first, then keep the originals until the caller succeeds.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::tile_project::Result;

#[derive(Default)]
pub struct ProjectFiles {
    /// Existing files and carried folders to set aside, including those with no replacement.
    pub old: Vec<PathBuf>,
    /// A staged file or folder and where it goes.
    pub new: Vec<(PathBuf, PathBuf)>,
}

/// Same volume as the workspace. A directory left by a failed recovery is never reused.
fn staging(workspace: &Path) -> Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let dir = workspace.join(format!(".tile-{}-{}.wce_tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
    }
}

// Never replace an item we didn't move aside, including an unrelated directory in the tile or a file created during rollback.
fn move_to(from: &Path, to: &Path) -> Result<()> {
    match fs::symlink_metadata(to) {
        Ok(_) => return Err(format!("{} already exists", to.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", to.display())),
    }
    fs::rename(from, to).map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
}

/// Prepare under `workspace`, install the staged files, then finish (for example, by opening the new project).
/// On error undo the renames in reverse order. A failed rollback leaves the recovery folder in place.
///
/// # Errors
///
/// The caller failed to prepare or finish, or a file or folder could not be moved.
pub fn replace<T, U>(
    workspace: &Path,
    prepare: impl FnOnce(&Path, &mut ProjectFiles) -> Result<T>,
    finish: impl FnOnce(T) -> Result<U>,
) -> Result<U> {
    let stage = staging(workspace)?;
    let mut moved = Vec::new();
    let result = (|| {
        let mut files = ProjectFiles::default();
        let value = prepare(&stage, &mut files)?;
        for (n, path) in files.old.into_iter().enumerate() {
            let saved = stage.join(format!("old-{n}"));
            move_to(&path, &saved)?;
            moved.push((path, saved));
        }
        for (path, to) in files.new {
            move_to(&path, &to)?;
            moved.push((path, to));
        }
        finish(value)
    })();

    if let Err(error) = &result {
        let mut failures = Vec::new();
        for (from, to) in moved.into_iter().rev() {
            if let Err(e) = move_to(&to, &from) {
                failures.push(format!("{} back to {}: {e}", to.display(), from.display()));
            }
        }
        if !failures.is_empty() {
            return Err(format!("{error}. Could not restore every file. Kept {} for recovery: {}", stage.display(), failures.join(", ")));
        }
    }
    if let Err(e) = fs::remove_dir_all(&stage) {
        wce_foundation::log::warn(format!("could not clear the temporary tile folder {}: {e}", stage.display()));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_rollback_keeps_both_the_original_and_the_unexpected_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tile.wce");
        fs::write(&path, "original").unwrap();
        let result: Result<()> = replace(
            tmp.path(),
            |stage, files| {
                files.old.push(path.clone());
                Ok(stage.to_owned())
            },
            |stage| {
                assert_eq!(fs::read(stage.join("old-0")).unwrap(), b"original");
                fs::write(&path, "intervening edit").unwrap();
                Err("cannot open".into())
            },
        );
        let error = result.unwrap_err();
        let recovery = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().path()).find(|p| p.is_dir()).unwrap();
        assert!(error.contains(&recovery.display().to_string()), "{error}");
        assert_eq!(fs::read(recovery.join("old-0")).unwrap(), b"original");
        assert_eq!(fs::read(path).unwrap(), b"intervening edit");
    }
}
