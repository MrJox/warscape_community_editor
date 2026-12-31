//! Three Kingdoms' prefabs (`prefabs/<key>.bmd` of the packs) as TEd's prefab files in the cache ([`library`]).

use std::path::{Path, PathBuf};

use crate::attila::carry::Fnv;

/// What the packs' prefabs are read from, as a folder name: another one when a prefab comes or goes, is read from another pack or its pack
/// was written since. Reading the 2,800 files on every start would say the same, much slower.
pub fn stamp(vfs: &wce_vfs::Vfs) -> String {
    let mut h = Fnv::new();
    h.u32(1); // the conversion's version
    let state = |path: &Path| {
        let meta = std::fs::metadata(path).ok();
        let time = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        format!("{} {:?} {:?}", path.display(), meta.map(|m| m.len()), time)
    };
    let packs: Vec<String> = vfs.packs().iter().map(|p| state(&p.path)).collect();
    for path in vfs.list("prefabs/", "") {
        let Some(pack) = vfs.owner(path) else { continue };
        // a folder's own time doesn't change with its files
        let from = if vfs.packs()[pack].loose { &state(&vfs.packs()[pack].path.join(path)) } else { &packs[pack] };
        h.str(path).str(from);
    }

    format!("{:016x}", h.0)
}

/// How long a library nobody read stays: another editor, or this one with other packs mounted, may be reading an older one.
const KEPT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// The file in a library's folder written at every use.
const USED: &str = "used";

/// The folder `<cache>/<stamp>/art/prefabs` with every prefab of `keys` as `three_kingdoms/<key>.xml` (`make`: a prefab's text), made
/// when `cache` has none of that stamp. It is written under another name and renamed when all are in it, so an interrupted run leaves none
/// that would pass for the whole. A prefab `make` fails for is left out, logged. What was not used for a week ([`KEPT`]) goes.
///
/// # Errors
///
/// A file can't be written, or no prefab could be made.
pub fn library(cache: &Path, stamp: &str, keys: &[&str], make: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<PathBuf, String> {
    let folder = cache.join(stamp);
    if !folder.is_dir() {
        make_library(&folder, keys, make)?;
        for other in std::fs::read_dir(cache).into_iter().flatten().flatten().map(|f| f.path()).filter(|f| *f != folder) {
            // an unfinished one has no such file
            let used = std::fs::metadata(other.join(USED)).or_else(|_| other.metadata()).and_then(|m| m.modified());
            if used.is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEPT)) {
                let _ = std::fs::remove_dir_all(other);
            }
        }
    }

    let _ = std::fs::write(folder.join(USED), b"");
    Ok(wce_tile::prefabs::prefab_root(&folder))
}

fn make_library(folder: &Path, keys: &[&str], make: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<(), String> {
    let unfinished = folder.with_added_extension(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&unfinished);
    let dir = wce_tile::prefabs::prefab_root(&unfinished).join("three_kingdoms");
    let mut failed = vec![];
    for key in keys {
        match make(key) {
            Ok(text) => wce_tile::prefabs::write(&dir.join(format!("{key}.xml")), &text, None)?,
            Err(e) => failed.push(e),
        }
    }

    wce_foundation::log::info(format!(
        "Three Kingdoms prefabs: {} of the packs' made into {} ({} left out{})",
        keys.len() - failed.len(),
        folder.display(),
        failed.len(),
        failed.first().map_or(String::new(), |f| format!(": {f} ..."))
    ));
    if failed.len() == keys.len() {
        return Err("none of the packs' prefabs could be converted".to_owned());
    }

    // Another editor may have made the same one meanwhile.
    if let Err(e) = std::fs::rename(&unfinished, folder) {
        let _ = std::fs::remove_dir_all(&unfinished);
        if !folder.is_dir() {
            return Err(format!("{}: {e}", folder.display()));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interrupted_or_older_library_is_made_again() {
        let cache = std::env::temp_dir().join(format!("wce_prefabs_3k_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let good = |_: &str| Ok(b"<UserInstanceGroup/>\n".to_vec());
        let has = |root: &Path, key: &str| root.join("three_kingdoms").join(format!("{key}.xml")).is_file();

        // stopped after the first of two: the run ends without its folder
        let stopped =
            std::panic::catch_unwind(|| library(&cache, "a", &["one", "two"], &|k| if k == "one" { good(k) } else { panic!("stopped") }));
        assert!(stopped.is_err() && !cache.join("a").exists());

        let root = library(&cache, "a", &["one", "two"], &good).unwrap();
        assert!(has(&root, "one") && has(&root, "two"));

        // one that can't be converted is left out; the library before stays for what is open from it, until nobody used it for a week
        let other = library(&cache, "b", &["one", "bad", "new"], &|k| if k == "bad" { Err("bad".into()) } else { good(k) }).unwrap();
        assert!(has(&other, "one") && has(&other, "new") && !has(&other, "bad"));
        assert!(has(&root, "one"));
        let used = std::fs::File::options().write(true).open(cache.join("a").join(USED)).unwrap();
        used.set_modified(std::time::SystemTime::now() - 2 * KEPT).unwrap();
        drop(used);
        library(&cache, "d", &["one"], &good).unwrap();
        assert!(!cache.join("a").exists() && has(&other, "one"));

        assert!(library(&cache, "c", &["bad"], &|_| Err("bad".into())).is_err());
        let _ = std::fs::remove_dir_all(&cache);
    }
}
