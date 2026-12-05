//! A custom battle map (`attila::custom_map`) against TEd's for the same tile (a TEd custom battle map pack's `terrain/battles/<map>/`):
//! the files with nothing around the tile byte for byte, and in the others every cell of the tile as TEd's (but the LF floats of cells
//! that are not its origin, which BOB leaves uninitialised), every other cell empty (TEd's has its filler there). The tile list's bounds
//! are printed, not compared: they follow the placements (TEd's reach its filler). Exit 1 on any other difference. Without TEd's folder,
//! the map is only built. `WCE_OUT=<folder>`: our files written there.
//!
//!   cargo run --release -p wce_terrain_io --example custom_map_check -- <kit raw_data> <tile entry .xml> <variation> <climate> [TEd's map folder]

use std::path::Path;
use std::process::ExitCode;

use wce_formats::tile_entry::TileEntry;
use wce_terrain_io::attila::custom_map::{CustomMap, build};
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_list::TileList;
use wce_tile::battle_map::tile_map::TileMap;

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (raw, entry, variation, climate, teds) = match a.as_slice() {
        [r, e, v, c] => (r, e, v, c, None),
        [r, e, v, c, t] => (r, e, v, c, Some(t)),
        _ => {
            eprintln!("custom_map_check <kit raw_data> <tile entry .xml> <variation> <climate> [TEd's map folder]");
            return ExitCode::from(2);
        }
    };

    let raw = Path::new(raw);
    let db = TileDatabase::load(&raw.join("terrain/tiles/battle/_tile_database")).expect("tile database");
    let tile = db.tile_from_entry(&TileEntry::load(Path::new(entry)).expect("entry"));
    let env = std::fs::read(raw.join("warscape_asset_variation_db/environment_map.xml")).unwrap_or_default();
    // TEd's maps have the sea at 0 m.
    let m = CustomMap { db: &db, tile, variation, climate: Some(climate), environment_map: &env, sea: true };
    let (files, messages) = build(&m).unwrap_or_else(|e| panic!("{e}"));
    for msg in &messages {
        println!("fill: {msg}");
    }

    if let Some(out) = std::env::var_os("WCE_OUT") {
        let out = Path::new(&out);
        std::fs::create_dir_all(out).expect("WCE_OUT");
        for (name, bytes) in &files {
            std::fs::write(out.join(name), bytes).expect("WCE_OUT");
        }

        println!("{} files written to {}", files.len(), out.display());
    }

    let Some(teds) = teds.map(Path::new) else { return ExitCode::SUCCESS };
    let ours = |n: &str| files.iter().find(|(k, _)| k == n).map(|(_, b)| b.clone()).unwrap_or_else(|| panic!("ours: no {n}"));
    let theirs = |n: &str| std::fs::read(teds.join(n)).unwrap_or_else(|e| panic!("TEd's {n}: {e}"));
    let mut bad = 0;
    for n in ["lf_height_map.dds", "lf_height_map.data", "lf_sea_height_map.dds", "locations.blm", "locations.blm.mask1", "tile_map.index"]
    {
        let same = ours(n) == theirs(n);
        println!("{n}: {}", if same { "byte for byte" } else { "DIFFERENT" });
        bad += usize::from(!same);
    }

    // The tile maps: TEd's cells of the tile (their origin names it) as ours; every other cell of ours empty.
    let ted = TileMap::parse(&theirs("tile_map.index"), &theirs("tile_map.tiles")).expect("TEd's tile map");
    let our = TileMap::parse(&ours("tile_map.index"), &ours("tile_map.tiles")).expect("our tile map");
    let wanted = format!("{}\\{variation}", m.tile.location).to_lowercase();
    let name_of = |map: &TileMap, i: usize| {
        let c = map.layers[0][i];
        let o = if c.index < 0 { map.layers[0][(-c.index - 1) as usize] } else { c };
        (o.index > 0).then(|| map.names[o.index as usize - 1].to_lowercase())
    };
    let (mut tile_cells, mut cell_bad) = (0, 0);
    let mask0 = (ours("locations.blm.mask0"), theirs("locations.blm.mask0"));
    let m0 = |b: &[u8], i: usize| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
    for i in 0..(ted.width * ted.height) as usize {
        let (t, o) = (ted.layers[0][i], our.layers[0][i]);
        if name_of(&ted, i).as_deref() == Some(wanted.as_str()) {
            tile_cells += 1;
            // Same cell but the placed index (the name lists differ: TEd's has its filler's names first) and, but at the origin, the LF
            // floats (BOB leaves them uninitialised: docs/re/terry.md, "BOB_Terrain's outputs"; ours are 0).
            let lf_same = t.index <= 0 || t.lf == o.lf;
            let same = (t.index > 0) == (o.index > 0)
                && (t.index >= 0 || t.index == o.index)
                && (t.flags, t.origin, t.climate, t.flipped) == (o.flags, o.origin, o.climate, o.flipped)
                && lf_same
                && m0(&mask0.0, i) == m0(&mask0.1, i);
            cell_bad += usize::from(!same);
        } else {
            cell_bad += usize::from(o.index != 0 || m0(&mask0.0, i) != 0x100);
        }
    }
    println!("tile_map.tiles and mask0: {tile_cells} cells of the tile, {cell_bad} not as expected");
    bad += usize::from(cell_bad != 0 || tile_cells == 0);

    // terrain.tile_list: the header as TEd's, and the tile's placement as TEd's (names by text); ours places nothing else.
    let tl = TileList::parse(&theirs("terrain.tile_list")).expect("TEd's tile list");
    let ol = TileList::parse(&ours("terrain.tile_list")).expect("our tile list");
    let header = |l: &TileList| {
        (l.version, l.lf_position, l.lf_scale, l.unknown, l.strings.clone(), l.battle_size, l.battle_centre, l.origin_offset)
    };
    let placement = |l: &TileList| {
        l.placements
            .iter()
            .filter(|p| l.names[p.name].to_lowercase() == wanted)
            .map(|p| (p.x, p.y, p.flags, p.climate, p.lf))
            .collect::<Vec<_>>()
    };
    let list_ok = header(&tl) == header(&ol) && placement(&tl) == placement(&ol) && ol.placements.len() == placement(&ol).len();
    println!(
        "terrain.tile_list: header {}, the tile's placement {:?} {}, ours {} placement(s); bounds TEd {:?} ours {:?}",
        if header(&tl) == header(&ol) { "as TEd's" } else { "DIFFERENT" },
        placement(&ol),
        if placement(&tl) == placement(&ol) { "as TEd's" } else { "DIFFERENT" },
        ol.placements.len(),
        tl.bounds,
        ol.bounds
    );
    bad += usize::from(!list_ok);
    if bad == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
