//! Whether a tile is in a tile map of the mounted packs: To mod pack gives a tile a custom battle map of its own only when it is in none
//! (docs/re/custom_battle_maps.md; a tile in one is fought on where the map has it).
//!
//! Every battle map folder of the packs (`terrain/battles/<map>/` with a `terrain.tile_list`, a `tile_map.tiles` or Three Kingdoms'
//! `tile_list.bin`) but custom battle maps (a folder with `map_info.xml`: the game's own test, `FUN_10fbba20`; a tile exported with its
//! custom battle map would otherwise count as in a tile map, its own), by the tile names it places: its list's when the folder has one,
//! else `tile_map.tiles`' (`main_attila_map`, 117 MB). The whole scan took 0.9 s on Attila with TDD's packs (2026-12-05: 12 maps, 2817
//! names): made on a thread, kept for the mount.

use std::collections::{BTreeMap, BTreeSet};

use wce_tile::battle_map::tile_list::TileList;
use wce_tile::battle_map::tile_map::TileMap;
use wce_vfs::files::Files;

/// The tile maps of a mount, by the tiles they place.
#[derive(Clone, Debug, Default)]
pub struct TileMaps {
    /// `Files::mount_id` of the packs scanned.
    pub mount: u64,

    /// Each placed tile's name (`location\variation`, lower case, `\`) and the map folders placing it.
    by_tile: BTreeMap<String, BTreeSet<String>>,

    /// The map folders scanned, and those that could not be read (a tile in one of them may be in a tile map unseen).
    pub maps: Vec<String>,
    pub unreadable: Vec<(String, String)>,
}

/// A tile name as the maps compare them: lower case, `\` between folders, none at the end (Three Kingdoms' names have one).
fn key(name: &str) -> String {
    name.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// The names a map folder places.
fn names_of(files: &dyn Files, folder: &str) -> Result<Vec<String>, String> {
    for name in ["terrain.tile_list", "tile_list.bin"] {
        let list = format!("{folder}/{name}");
        if files.exists(&list) {
            return TileList::parse(&files.read(&list)?).map(|l| l.names);
        }
    }

    let index = files.read(&format!("{folder}/tile_map.index"))?;
    let tiles = files.read(&format!("{folder}/tile_map.tiles"))?;
    TileMap::parse(&index, &tiles).map(|m| m.names)
}

/// Scans the battle maps of `files` (module doc).
pub fn scan(files: &dyn Files) -> TileMaps {
    let mut folders: Vec<String> = ["/terrain.tile_list", "/tile_map.tiles", "/tile_list.bin"]
        .iter()
        .flat_map(|ext| files.list("terrain/battles/", ext))
        .filter_map(|p| p.rsplit_once('/').map(|(f, _)| f.to_owned()))
        .collect();
    folders.sort();
    folders.dedup();

    let mut out = TileMaps { mount: files.mount_id(), ..TileMaps::default() };
    for folder in folders {
        if files.exists(&format!("{folder}/map_info.xml")) {
            continue;
        }

        match names_of(files, &folder) {
            Ok(names) => {
                for n in names {
                    out.by_tile.entry(key(&n)).or_default().insert(folder.clone());
                }

                out.maps.push(folder);
            }

            Err(why) => out.unreadable.push((folder, why)),
        }
    }

    out
}

impl TileMaps {
    /// The map folders placing any variation of a tile (`location`: `terrain\tiles\battle\<set>\<tile>`, either slash), each with the
    /// variations it places. Any variation, not the one exported: `main_attila_map` places `western_city_a`'s `minor` and `small`, not
    /// its `medium` (2026-12-05), yet the tile is the campaign's.
    pub fn maps_of(&self, location: &str) -> BTreeMap<String, Vec<String>> {
        let tile = key(location);
        // A tile without variations is placed by its own name.
        let mut out: BTreeMap<String, Vec<String>> =
            self.by_tile.get(&tile).into_iter().flatten().map(|m| (m.clone(), Vec::new())).collect();
        let prefix = format!("{tile}\\");
        for (name, maps) in self.by_tile.range(prefix.clone()..).take_while(|(n, _)| n.starts_with(&prefix)) {
            let variation = &name[prefix.len()..];
            // A deeper name (another tile under this one's folder) is not a variation of it.
            if variation.contains('\\') {
                continue;
            }

            for m in maps {
                out.entry(m.clone()).or_default().push(variation.to_owned());
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use wce_tile::battle_map::tile_map::TileMapCell;

    use super::*;

    /// Files in memory.
    struct Mem(HashMap<String, Vec<u8>>);

    impl Files for Mem {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            self.0.get(path).cloned().ok_or_else(|| format!("no {path}"))
        }

        fn exists(&self, path: &str) -> bool {
            self.0.contains_key(path)
        }

        fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
            self.0.keys().filter(|k| k.starts_with(prefix) && k.ends_with(extension)).cloned().collect()
        }
    }

    fn tile_list(names: &[&str]) -> Vec<u8> {
        TileList { version: 11, names: names.iter().map(|n| (*n).to_owned()).collect(), ..TileList::default() }.write()
    }

    #[test]
    fn a_tile_in_a_map_but_not_in_a_custom_battle_map() {
        let mut files = HashMap::new();
        files.insert("terrain/battles/hist/terrain.tile_list".to_owned(), tile_list(&["terrain\\tiles\\battle\\plains\\hill\\aa"]));
        // One cell a layer, as a written map has them.
        let cells = [vec![TileMapCell::default()], vec![TileMapCell::default()]];
        let names = vec!["terrain\\tiles\\battle\\sea\\1x1\\bb".to_owned()];
        let (index, tiles) = TileMap { version: 9, width: 1, height: 1, layers: cells, names, ..TileMap::default() }.write();
        files.insert("terrain/battles/campaign/tile_map.index".to_owned(), index);
        files.insert("terrain/battles/campaign/tile_map.tiles".to_owned(), tiles);
        // A custom battle map (map_info.xml): its tile is not in a tile map for this.
        files.insert("terrain/battles/custom/terrain.tile_list".to_owned(), tile_list(&["terrain\\tiles\\battle\\assembly_kit\\mine\\cc"]));
        files.insert("terrain/battles/custom/map_info.xml".to_owned(), b"<map_info/>".to_vec());
        files.insert("terrain/battles/broken/terrain.tile_list".to_owned(), b"nonsense".to_vec());
        // As Three Kingdoms names them.
        let names = ["terrain\\tiles\\battle\\city\\han_a\\small\\", "terrain\\tiles\\battle\\city\\gate\\"];
        files.insert("terrain/battles/siege/tile_list.bin".to_owned(), tile_list(&names));
        let maps = scan(&Mem(files));

        let of = |location: &str| maps.maps_of(location).into_iter().collect::<Vec<_>>();
        let hist = vec![("terrain/battles/hist".to_owned(), vec!["aa".to_owned()])];
        assert_eq!(of("terrain/tiles/battle/plains/hill"), hist, "either slash, any case: any variation of the tile counts");
        assert_eq!(of("TERRAIN\\tiles\\battle\\Plains\\hill\\"), hist);
        assert_eq!(
            of("terrain\\tiles\\battle\\sea\\1x1"),
            [("terrain/battles/campaign".to_owned(), vec!["bb".to_owned()])],
            "a tile_map.tiles' names"
        );
        assert_eq!(
            of("terrain\\tiles\\battle\\city\\han_a\\"),
            [("terrain/battles/siege".to_owned(), vec!["small".to_owned()])],
            "a name with a separator at its end"
        );
        assert_eq!(of("terrain\\tiles\\battle\\city\\gate"), [("terrain/battles/siege".to_owned(), vec![])], "a tile without variations");
        assert!(of("terrain\\tiles\\battle\\plains\\hil").is_empty(), "a prefix of the name is another tile");
        assert!(of("terrain\\tiles\\battle\\plains").is_empty(), "a folder above the tile is not it");
        assert!(of("terrain\\tiles\\battle\\assembly_kit\\mine").is_empty(), "only in a custom battle map");
        assert_eq!(maps.maps, ["terrain/battles/campaign", "terrain/battles/hist", "terrain/battles/siege"]);
        assert_eq!(maps.unreadable.len(), 1, "{:?}", maps.unreadable);
        assert_eq!(maps.unreadable[0].0, "terrain/battles/broken");
    }
}
