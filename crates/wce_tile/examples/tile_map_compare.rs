//! Two built maps' tile maps, cell by cell and by the tiles' names (their numbers differ with the order of the names): how many cells
//! have another tile, origin, turn or layer, the box around them, and how many another climate or river flow alone.
//!
//!   cargo run --release -p wce_tile --example tile_map_compare -- <map folder> <map folder>

use std::path::Path;

use wce_tile::battle_map::tile_map::TileMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let read = |dir: &str| {
        let file = |n: &str| std::fs::read(Path::new(dir).join(n)).expect("tile_map.index and tile_map.tiles");
        TileMap::parse(&file("tile_map.index"), &file("tile_map.tiles")).expect("a tile map")
    };
    let (a, b) = (read(&args[0]), read(&args[1]));
    assert_eq!((a.width, a.height), (b.width, b.height), "the maps' sizes");
    let name = |m: &TileMap, i: i32| usize::try_from(i - 1).ok().map(|i| m.names[i].to_ascii_lowercase());
    let (mut tiles, mut climates, mut flows) = (0, 0, 0);
    let mut around: Option<[u32; 4]> = None;
    for (la, lb) in a.layers.iter().zip(&b.layers) {
        for (i, (x, y)) in la.iter().zip(lb).enumerate() {
            let covered = x.index > 0 || y.index > 0 || x.index == y.index;
            if !covered || name(&a, x.index) != name(&b, y.index) || x.origin != y.origin || x.flags != y.flags {
                let (cx, cy) = (i as u32 % a.width, i as u32 / a.width);
                around = Some(around.map_or([cx, cy, cx, cy], |r| [r[0].min(cx), r[1].min(cy), r[2].max(cx), r[3].max(cy)]));
                tiles += 1;
            } else {
                climates += usize::from(x.climate != y.climate);
                flows += usize::from(x.flipped != y.flipped);
            }
        }
    }

    let place = around.map_or(String::new(), |r| format!(" in {}..{} x {}..{}", r[0], r[2], r[1], r[3]));
    println!("{tiles} cells with another tile{place}, {climates} with another climate alone, {flows} with another flow alone");
}
