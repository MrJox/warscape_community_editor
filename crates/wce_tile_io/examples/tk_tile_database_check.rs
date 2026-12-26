//! The gate of Three Kingdoms' tile database (`three_kingdoms::tile_database`): `_settings.bin` and every tile file of a database
//! folder (`<folder>/_settings.bin`, `<folder>/tiles/*.bin`, extracted) read and write back byte for byte, and the database reads; an
//! unedited tile exported from the form the project's entry holds (`with_tile`) is its file.
//!
//!   cargo run --release -p wce_tile_io --example tk_tile_database_check -- <_tile_database folder>
//!
//! Exit code 1 on any failure.

use std::collections::BTreeMap;
use std::path::Path;

use wce_tile_io::three_kingdoms::tile_database::{Settings, ThreeKingdomsTileDatabase, TileRecord};

fn main() {
    let dir = std::env::args().nth(1).expect("a _tile_database folder");
    let dir = Path::new(&dir);
    let mut failures = vec![];
    let settings = std::fs::read(dir.join("_settings.bin")).expect("_settings.bin");
    match Settings::parse(&settings) {
        Ok(s) if s.write() == settings => {
            println!("_settings.bin: {} climates, {} tile sets, written back byte for byte", s.climates.len(), s.tile_sets.len())
        }
        Ok(_) => failures.push("_settings.bin: written back differently".to_owned()),
        Err(e) => failures.push(format!("_settings.bin: {e}")),
    }

    let mut tiles = BTreeMap::new();
    let (mut identical, mut versions) = (0, BTreeMap::new());
    for e in std::fs::read_dir(dir.join("tiles")).expect("tiles/").flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(bytes) = std::fs::read(e.path()) else { continue };
        match TileRecord::parse(&bytes) {
            Ok(t) => {
                *versions.entry((t.version, t.variations.first().map(|v| v.version))).or_insert(0) += 1;
                if t.write() == bytes { identical += 1 } else { failures.push(format!("{name}: written back differently")) }
            }

            Err(e) => failures.push(format!("{name}: {e}")),
        }

        tiles.insert(name, bytes);
    }

    println!("{} tiles, {identical} written back byte for byte; (tile, variation) versions {versions:?}", tiles.len());
    match ThreeKingdomsTileDatabase::read(&settings, &tiles) {
        Ok(db) => {
            println!(
                "database: {} tiles, {} climates, {} tile sets",
                db.database.tiles().len(),
                db.database.climates().len(),
                db.database.tile_sets().len()
            );
            let (mut links, mut quads) = (0, 0);
            for (name, record) in &db.tiles {
                links += record.links.len();
                quads += record.links.iter().filter(|l| !l.blend_quads.is_empty()).count();
                let mut tile = record.to_rpfm();
                // The entry's XML has no place for them.
                tile.links_mut().iter_mut().for_each(|l| _ = l.set_blend_quads(vec![]));
                let folder = record.variations.first().map_or("", |v| v.location.as_str());
                if !db.with_tile(folder, &tile).is_ok_and(|(n, bytes)| n == *name && bytes == tiles[name]) {
                    failures.push(format!("{name}: exported unedited, not its file"));
                }
            }

            println!("exported unedited: {} tiles, {links} links ({quads} with blend quads)", db.tiles.len());
        }
        Err(e) => failures.push(format!("database: {e}")),
    }

    for f in failures.iter().take(20) {
        println!("FAIL {f}");
    }

    if !failures.is_empty() {
        std::process::exit(1);
    }
}
