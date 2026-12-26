//! What the game's files refer to: the asset paths in their bytes, followed from file to file, and who has each of them.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use crate::{Vfs, normalize};

/// The extensions of files whose bytes are searched for more asset paths (models, technical files, definitions); textures are not.
const FOLLOWED: [&str; 7] = [".rigid_model_v2", ".cs2.parsed", ".variantmeshdefinition", ".xml", ".wsmodel", ".bmd", ".environment"];

/// If a file (its path normalized) may name others.
pub fn followed(path: &str) -> bool {
    // Of battle animations: the tables, their fragments, and what clips hold and are mixed with.
    let animation = path.starts_with("animations/") && (path.ends_with(".txt") || path.ends_with(".meta"));
    animation || FOLLOWED.iter().any(|x| path.ends_with(x))
}

/// The folder of the battle animation tables.
pub const ANIMATION_TABLES: &str = "animations/animation_tables/";

/// The words after each `key` of an animation table file: its tables' names (`animation_table`), their fragments (`fragment`).
pub fn table_words(text: &[u8], key: &str) -> Vec<String> {
    let text = String::from_utf8_lossy(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    words.windows(2).filter(|w| w[0] == key).map(|w| w[1].to_owned()).collect()
}

/// Asset paths in a file's bytes: runs of path characters (UTF-8, or UTF-16 LE) with a `/` or `\` and an extension, normalized; and those
/// an animation table names by their names alone.
pub fn asset_paths(path: &str, bytes: &[u8]) -> BTreeSet<String> {
    let path_char = |c: u8| c.is_ascii_alphanumeric() || b"_-./\\ ".contains(&c);
    let mut found = BTreeSet::new();
    if path.starts_with(ANIMATION_TABLES) {
        found.extend(table_words(bytes, "fragment").iter().map(|f| normalize(&format!("animations/animation_fragments/{f}.txt"))));
    }

    let mut take = |run: &[u8]| {
        let s = String::from_utf8_lossy(run);
        let s = s.trim().trim_start_matches(['/', '\\']);
        if s.len() >= 6 && (s.contains('/') || s.contains('\\')) && s.rsplit(['/', '\\']).next().is_some_and(|name| name.contains('.')) {
            found.insert(normalize(s));
        }
    };

    for run in bytes.split(|&c| !path_char(c)) {
        take(run);
    }

    // UTF-16 LE: every other byte zero.
    for start in 0..2.min(bytes.len()) {
        let narrow: Vec<u8> =
            bytes[start..].chunks(2).map(|c| if c.len() == 2 && c[1] == 0 && path_char(c[0]) { c[0] } else { 0 }).collect();
        for run in narrow.split(|&c| c == 0) {
            // The string's length stands before it, and may look like a letter.
            take(if run.first().is_some_and(|&n| usize::from(n) == run.len() - 1) { &run[1..] } else { run });
        }
    }

    found
}

/// If a path found in a file that nothing has is worth telling: an asset below one of the game's folders. Measured on the game's own files
/// (the example `uses_check`): the other paths nothing has are random bytes that look like one, and stand-ins of CA's exporter.
fn worth_telling(path: &str) -> bool {
    const NEEDED: [&str; 7] = [".dds", ".rigid_model_v2", ".wsmodel", ".variantmeshdefinition", ".cs2.parsed", ".anim", ".environment"];
    const FOLDERS: [&str; 7] = ["rigidmodels/", "variantmeshes/", "battleterrain/", "terrain/", "animations/", "weather/", "ui/"];
    NEEDED.iter().any(|x| path.ends_with(x)) && FOLDERS.iter().any(|f| path.starts_with(f)) && !stand_in(path)
}

/// If a texture is one that CA's exporter names where a material has none. The game's own models name them by the thousand, and no pack has
/// them.
pub fn stand_in(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    name.starts_with("test_") || name == "flatnormal.dds"
}

/// What a set of files uses beside itself. Each path with one of the files that name it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// In the loose folders: the user's own.
    pub own: BTreeMap<String, String>,

    /// Only in a mod pack, by the pack's name.
    pub mods: BTreeMap<String, BTreeMap<String, String>>,

    /// In no pack and no folder; only what the user's own files name, without what CA's exporter names that never was.
    pub missing: BTreeMap<String, String>,
}

/// Follows `files` (path, bytes) and `named` (path, who names it) to everything they use, in `vfs`: the user's own files and the mods'
/// further on, the game's not, as it has what they name. Textures are not looked into. `without`: a pack that doesn't count (the one being replaced), by its file name.
pub fn uses(vfs: &Vfs, files: &[(&str, &[u8])], named: &[(String, String)], without: Option<&str>) -> Uses {
    let packs = vfs.packs();
    let mut out = Uses::default();
    let have: HashSet<String> = files.iter().map(|(p, _)| normalize(p)).collect();
    let mut seen: HashSet<String> = HashSet::new();

    // What is named for sure is told of whatever it is.
    let named: Vec<(String, String)> = named.iter().map(|(p, by)| (normalize(p), by.clone())).collect();
    let sure: HashSet<&String> = named.iter().map(|(p, _)| p).collect();

    // Path, who names it, if that is the user's.
    let mut queue: VecDeque<(String, String, bool)> = named.iter().map(|(p, by)| (p.clone(), by.clone(), true)).collect();
    for (path, bytes) in files {
        if !path.ends_with(".dds") {
            queue.extend(asset_paths(path, bytes).into_iter().map(|p| (p, (*path).to_owned(), true)));
        }
    }

    while let Some((path, by, mine)) = queue.pop_front() {
        if have.contains(&path) || !seen.insert(path.clone()) {
            continue;
        }

        let owners = vfs.owners(&path).iter().map(|&i| (i, &packs[i])).filter(|(_, p)| p.loose || without != Some(p.name.as_str()));
        let owners: Vec<_> = owners.collect();
        let release = owners.iter().any(|(_, p)| !p.loose && !p.is_mod);
        let Some(&(from, first)) = owners.first() else {
            if mine && (sure.contains(&path) || worth_telling(&path)) {
                out.missing.insert(path, by);
            }

            continue;
        };

        if first.loose {
            out.own.insert(path.clone(), by);
        } else if release {
            continue;
        } else {
            out.mods.entry(first.name.clone()).or_default().insert(path.clone(), by);
        }

        if followed(&path)
            && let Ok(bytes) = vfs.read_from(from, &path)
        {
            queue.extend(asset_paths(&path, &bytes).into_iter().map(|p| (p, path.clone(), first.loose)));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_paths_in_bytes() {
        let mut b = b"\x05\x00rigidmodels/buildings/rock_flat/rock_flat_piece01.rigid_model_v2\x00junk/noext\x00".to_vec();
        // A UTF-16 string as CA's formats store it: its length first.
        b.extend([22, 0]);
        b.extend("Terrain\\Textures\\a.dds".encode_utf16().flat_map(u16::to_le_bytes));
        let found = asset_paths("", &b);
        assert!(found.contains("rigidmodels/buildings/rock_flat/rock_flat_piece01.rigid_model_v2"));
        assert!(found.contains("terrain/textures/a.dds"));
        assert!(!found.iter().any(|p| p.contains("noext")));
    }

    #[test]
    fn an_animation_table_names_its_fragments() {
        let text =
            b"version 1\r\nanimation_table own\r\n{\r\n\t\tskeleton_type\t\ts\r\n\t\tfragment\t\tOwn_a\r\n\t\tfragment\t\tb\r\n}\r\n";
        let table = "animations/animation_tables/own_animation_tables.txt";
        let found: Vec<String> = asset_paths(table, text).into_iter().collect();
        assert_eq!(found, ["animations/animation_fragments/b.txt", "animations/animation_fragments/own_a.txt"]);
        assert_eq!(table_words(text, "animation_table"), ["own"]);
        assert!(followed(table) && followed("animations/a/b.meta") && !followed("animations/a/b.anim") && !followed("text/a.txt"));
        let line = b"STAND\t\tfilename = \"animations/a/b.anim\"\t\tmetadata = \"\"\t\tx = on, ";
        assert_eq!(asset_paths("animations/animation_fragments/b.txt", line).into_iter().collect::<Vec<_>>(), ["animations/a/b.anim"]);
    }

    #[test]
    fn a_length_that_looks_like_a_letter_is_no_part_of_the_path() {
        let path = "rigidmodels/buildings/a_building_of_a_rather_long_name/a_piece.rigid_model_v2";
        assert!((65..=90).contains(&path.len()));
        let mut b = vec![path.len() as u8, 0];
        b.extend(path.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(asset_paths("", &b).into_iter().collect::<Vec<_>>(), [path]);
    }
}
