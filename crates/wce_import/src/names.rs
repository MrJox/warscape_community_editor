//! The names and paths of the game's files.

use std::path::{Component, Path};

/// A file's name (without its extension) as an imported file gets it: lower case, without spaces around it, and `_` for a space or a
/// character the game's own files never have. The mesh that names the file goes through here too, so the two still match.
pub fn game_name(stem: &str) -> String {
    stem.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "_-.()+'&".contains(c) { c.to_ascii_lowercase() } else { '_' }).collect()
}

/// `folder/name`, or the name when there is no folder.
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

/// A folder as the game's paths have it: lower case, `/` between, none at the ends.
pub fn folder(path: &str) -> String {
    wce_vfs::normalize(path).trim_matches('/').to_owned()
}

/// The names of a path's folders and file, without a drive or root.
pub fn parts(path: &Path) -> Vec<String> {
    let normal = |c: Component<'_>| matches!(c, Component::Normal(_)).then(|| c.as_os_str().to_string_lossy().into_owned());
    path.components().filter_map(normal).collect()
}

/// The folders between the last folder called `root` (`raw_data`) and the file; none when there is no such folder.
pub fn below(path: &Path, root: &str) -> Option<String> {
    let parts = parts(path);
    let folders = &parts[..parts.len().saturating_sub(1)];
    let at = folders.iter().rposition(|p| p.eq_ignore_ascii_case(root))?;
    Some(folders[at + 1..].join("/"))
}

/// A file's name without its extension, and the extension in lower case (`cs2.parsed` is one).
pub fn split(name: &str) -> (&str, String) {
    let lower = name.to_ascii_lowercase();
    let at = if lower.ends_with(".cs2.parsed") { name.len() - ".cs2.parsed".len() } else { name.rfind('.').unwrap_or(name.len()) };
    (&name[..at], lower.get(at + 1..).unwrap_or_default().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_the_games() {
        assert_eq!(game_name("Arnor Ruin_diffuse "), "arnor_ruin_diffuse");
        assert_eq!(game_name("tür?"), "t_r_");
        assert_eq!(split("a_tech.CS2.parsed"), ("a_tech", "cs2.parsed".to_owned()));
        assert_eq!(split("a.b.TGA"), ("a.b", "tga".to_owned()));
        assert_eq!(split("none"), ("none", String::new()));
        assert_eq!(folder("RigidModels\\Buildings\\Textures\\"), "rigidmodels/buildings/textures");
    }

    #[test]
    fn the_folders_below_the_last_raw_data() {
        assert_eq!(below(Path::new("x/raw_data/y/Raw_Data/art/a.tga"), "raw_data").as_deref(), Some("art"));
        assert_eq!(below(Path::new("raw_data/a.tga"), "raw_data").as_deref(), Some(""));
        assert_eq!(below(Path::new("work/raw_data"), "raw_data"), None, "a file of that name");
    }
}
