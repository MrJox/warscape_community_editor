//! The game's own placements as a kit map's (`TileMap::list_to_repair`): BOB's fill of the map as a tile map, read back as a list and
//! repaired, is the fill; the game's tile map, repaired against the kit's images, keeps the placements they allow, and a second repair
//! changes nothing. Prints how much of the game's the kit's images keep.
//!
//!   cargo run --release -p wce_tile --example tile_game_base_check -- <kit raw_data/terrain> <battles/<map>> <folder of the packs' tile_map.index and .tiles>
//!
//! Exit 1 when one fails.

use std::path::PathBuf;
use std::time::Instant;

use wce_formats::png_file::PngFile;
use wce_tile::battle_map::fill::MapImages;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_tile::battle_map::{build_images, repair_images};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (terrain, map, game) = (PathBuf::from(&args[0]), &args[1], PathBuf::from(&args[2]));
    let db = TileDatabase::load(&terrain.join("tiles/battle/_tile_database")).expect("the tile database");
    let folder = terrain.join(map);
    let image = |name: &str| -> Option<(u32, u32, Vec<[u8; 3]>)> {
        let p = PngFile::parse(&std::fs::read(folder.join(name)).ok()?).expect("a PNG");
        let n = p.bytes_per_pixel();
        Some((p.width, p.height, p.pixels.chunks_exact(n).map(|c| [c[0], c[1], c[2]]).collect()))
    };
    let (w, h, cells) = image("tile_map.png").expect("tile_map.png");
    let climate = image("climate_map.png").filter(|c| (c.0, c.1) == (w, h)).map(|c| c.2);
    let explicit = std::fs::read_to_string(folder.join("explicit_tiles.txt")).ok();
    let images = MapImages {
        width: w,
        height: h,
        tile_map: &cells,
        climate_map: climate.as_deref(),
        explicit_tiles: explicit.as_deref(),
        lf: None,
        lf_u16: None,
        campaign: false,
    };

    let mut failed = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        failed += usize::from(!ok);
    };
    let (full, list, said) = build_images(&db, &images);
    let back = repair_images(&db, &images, &full.list_to_repair().expect("a version 9 tile map"));
    check(
        back.1 == list,
        format!("BOB's fill ({} placements, {} bare cells) comes back from its tile map", list.placements.len(), said.len()),
    );

    let t = Instant::now();
    let read = |n: &str| std::fs::read(game.join(n)).expect("the game's tile map");
    let shipped = TileMap::parse(&read("tile_map.index"), &read("tile_map.tiles")).expect("the game's tile map");
    let base = shipped.list_to_repair().expect("a version 9 tile map");
    println!("     the game's read in {:.1?}: {} placements", t.elapsed(), base.placements.len());
    let t = Instant::now();
    let (made, made_list, bare) = repair_images(&db, &images, &base);
    println!("     repaired in {:.1?}, {} bare cells", t.elapsed(), bare.len());
    let same = |a: &TileMap, b: &TileMap| -> [usize; 5] {
        let mut n = [0; 5];
        for l in 0..2 {
            for (x, y) in a.layers[l].iter().zip(&b.layers[l]) {
                let name = |m: &TileMap, i: i32| if i > 0 { m.names[(i - 1) as usize].to_ascii_lowercase() } else { i.to_string() };
                let tile = name(a, x.index) == name(b, y.index) && x.origin == y.origin && x.flags == y.flags;
                n[0] += 1;
                n[1] += usize::from(!tile);
                n[2] += usize::from(tile && x.climate != y.climate);
                n[3] += usize::from(tile && x.flipped != y.flipped);
                n[4] += usize::from(tile && l == 1 && x.index != 0);
            }
        }
        n
    };
    let [n, tiles, climates, turned, _] = same(&made, &shipped);
    println!("     of {n} cells: {tiles} another tile than the game's, {climates} another climate only, {turned} flow the other way");
    let [_, tiles, ..] = same(&full, &shipped);
    println!("     BOB's fill: {tiles} another tile");
    let again = repair_images(&db, &images, &made_list);
    check(again.1 == made_list, "a second repair changes nothing".to_owned());
    std::process::exit(i32::from(failed > 0));
}
