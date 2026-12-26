//! Writing several files so that either all of them are the new ones or all are the old ones.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_foundation::files::write_replacing;
use wce_foundation::publication::{Output, Source, Staged};

use crate::settings::Project;

/// What files held before they were written: None, there was none.
#[derive(Clone, Debug, Default)]
pub struct Undo(pub Vec<(PathBuf, Option<Arc<[u8]>>)>);

impl Undo {
    fn of(outputs: &[Output]) -> Result<Self, String> {
        let before = |path: &PathBuf| match std::fs::read(path) {
            Ok(b) => Ok((path.clone(), Some(b.into()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((path.clone(), None)),
            Err(e) => Err(format!("{}: {e}", path.display())),
        };
        outputs.iter().map(|o| before(&o.path)).collect::<Result<_, _>>().map(Self)
    }

    /// Puts back those that were written; what can't be is in the message.
    fn undo(self, written: &[PathBuf]) -> Vec<String> {
        let mut failed = vec![];
        for (path, before) in self.0.into_iter().filter(|(p, _)| written.contains(p)) {
            let done = match before {
                Some(bytes) => write_replacing(&path, bytes),
                None => std::fs::remove_file(&path),
            };
            if let Err(e) = done {
                failed.push(format!("{}: {e}", path.display()));
            }
        }

        failed
    }
}

/// Writes (or deletes) all of the files or none. Returns what they held before.
///
/// # Errors
///
/// A file can't be written: the others are as they were (or the message says which are not).
pub fn all_or_none(outputs: Vec<Output>, project: &Project) -> Result<Undo, String> {
    checked(outputs, &[project.raw_dir(), project.ready_dir(), project.loose_dir()], |_| Ok(()))
}

fn checked(outputs: Vec<Output>, roots: &[PathBuf], before: impl FnMut(&Path) -> Result<(), String>) -> Result<Undo, String> {
    let undo = Undo::of(&outputs)?;
    let paths: Vec<PathBuf> = outputs.iter().map(|o| o.path.clone()).collect();
    let result = Staged::prepare(outputs).and_then(|s| s.publish_checked(before, |_| Ok(())));
    let done = match result {
        Ok(_) => Ok(undo),
        Err(failure) => {
            let stuck = undo.undo(&failure.published);
            Err(if stuck.is_empty() {
                failure.message
            } else {
                format!("{}; these files could not be put back: {}", failure.message, stuck.join(", "))
            })
        }
    };

    // Folders made for nothing, or left without a file.
    paths.iter().filter(|p| !p.exists()).for_each(|p| remove_empty(p, roots));
    done
}

/// Deletes the folders above a file that have nothing in them, up to the one of `roots` it is in.
fn remove_empty(file: &Path, roots: &[PathBuf]) {
    let Some(root) = roots.iter().find(|r| file.starts_with(r)) else { return };
    for dir in file.ancestors().skip(1).take_while(|d| d.starts_with(root) && d != root) {
        if dir.exists() && std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

/// An output of [`all_or_none`]: bytes, or None to delete the file. The files of a lower `order` are written first.
pub fn output(path: PathBuf, bytes: Option<Arc<[u8]>>, order: u8) -> Output {
    let mut out = Output::new(path, bytes.map_or(Source::Remove, Source::Bytes));
    out.priority = order;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_in_the_middle_leaves_every_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        std::fs::write(at("old"), b"old").unwrap();
        std::fs::write(at("gone"), b"gone").unwrap();
        let outputs = || {
            let bytes = |b: &[u8]| Some(Arc::<[u8]>::from(b));
            vec![
                output(at("old"), bytes(b"new"), 0),
                output(at("sub/made"), bytes(b"made"), 1),
                output(at("gone"), None, 2),
                output(at("last"), bytes(b"last"), 3),
            ]
        };
        let message =
            checked(outputs(), &[dir.path().to_path_buf()], |p| if p.ends_with("last") { Err("no room".to_owned()) } else { Ok(()) })
                .unwrap_err();
        assert_eq!(message, "no room");
        assert_eq!((std::fs::read(at("old")).unwrap(), std::fs::read(at("gone")).unwrap()), (b"old".to_vec(), b"gone".to_vec()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "nothing else is left, folders included");

        checked(outputs(), &[], |_| Ok(())).unwrap();
        assert_eq!((std::fs::read(at("old")).unwrap(), std::fs::read(at("sub/made")).unwrap()), (b"new".to_vec(), b"made".to_vec()));
        assert!(!at("gone").exists());
    }
}
