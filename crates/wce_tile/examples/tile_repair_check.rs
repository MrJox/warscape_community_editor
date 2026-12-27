//! The local fill of a kit map (`battle_map::repair_list`) over BOB's: the map's fill repaired without an edit is itself; after a block
//! of 3 x 3 cells painted with another of the map's colours, at places spread over it, only the tiles near the block change (a river's way may turn along all of it), no more
//! cells stay bare than the block's neighbours explain, and a second repair changes nothing.
//!
//!   cargo run --release -p wce_tile --example tile_repair_check -- <kit raw_data/terrain> <battles/<map> | campaigns/<map>> [places, 12]
//!
//! Exit 1 when one fails.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use wce_formats::png_file::PngFile;
use wce_tile::battle_map::fill::MapImages;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_list::TileList;
use wce_tile::battle_map::{fill_list, repair_list};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (terrain, map) = (PathBuf::from(&args[0]), &args[1]);
    let places = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(12usize);
    let kind = if map.starts_with("campaigns") { "campaign" } else { "battle" };
    let db = TileDatabase::load(&terrain.join(format!("tiles/{kind}/_tile_database"))).expect("the tile database");
    let folder = terrain.join(map);
    let image = |name: &str| -> Option<(u32, u32, Vec<[u8; 3]>)> {
        let p = PngFile::parse(&std::fs::read(folder.join(name)).ok()?).expect("a PNG");
        let n = p.bytes_per_pixel();
        Some((p.width, p.height, p.pixels.chunks_exact(n).map(|c| [c[0], c[1], c[2]]).collect()))
    };
    let (w, h, mut cells) = image("tile_map.png").expect("tile_map.png");
    let climate = image("climate_map.png").filter(|c| (c.0, c.1) == (w, h)).map(|c| c.2);
    let explicit = std::fs::read_to_string(folder.join("explicit_tiles.txt")).ok();
    let images = |cells: &[[u8; 3]], run: &mut dyn FnMut(&MapImages) -> (TileList, Vec<String>)| {
        run(&MapImages {
            width: w,
            height: h,
            tile_map: cells,
            climate_map: climate.as_deref(),
            explicit_tiles: explicit.as_deref(),
            lf: None,
            lf_u16: None,
            campaign: kind == "campaign",
        })
    };

    let mut failed = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        failed += usize::from(!ok);
    };
    let t = Instant::now();
    let (full, messages) = images(&cells, &mut |i| fill_list(&db, i, None));
    println!("{map}: {w} x {h}, {} placements, {} bare cells, BOB's fill in {:.1?}", full.placements.len(), messages.len(), t.elapsed());
    let t = Instant::now();
    let (same, said) = images(&cells, &mut |i| repair_list(&db, i, None, &full, &[]));
    let differ = placed(&same).symmetric_difference(&placed(&full)).count();
    check(same == full && said == messages, format!("the fill repaired is itself ({differ} placements differ), in {:.1?}", t.elapsed()));

    let coloured: Vec<usize> = (0..cells.len()).filter(|&i| cells[i] != [0; 3]).collect();
    for k in 0..places {
        let at = coloured[(2 * k + 1) * coloured.len() / (2 * places)];
        let (x, y) = (at as i32 % w as i32, at as i32 / w as i32);
        // Another colour of the map: the one of a cell further on.
        let Some(colour) = (1..coloured.len()).map(|d| cells[coloured[(k * 7919 + d * 101) % coloured.len()]]).find(|c| *c != cells[at])
        else {
            continue;
        };
        let block: Vec<usize> = (y - 1..=y + 1)
            .flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)))
            .filter(|&(x, y)| x >= 0 && y >= 0 && x < w as i32 && y < h as i32)
            .map(|(x, y)| y as usize * w as usize + x as usize)
            .collect();
        let old: Vec<[u8; 3]> = block.iter().map(|&c| cells[c]).collect();
        block.iter().for_each(|&c| cells[c] = colour);
        let t = Instant::now();
        let (made, said) = images(&cells, &mut |i| repair_list(&db, i, None, &full, &block));
        let took = t.elapsed();
        let (a, b) = (placed(&full), placed(&made));
        let still =
            |s: &BTreeSet<(i16, i16, &str, u16, u8)>| s.iter().map(|p| (p.0, p.1, p.2.to_owned(), p.3 & !4, p.4)).collect::<BTreeSet<_>>();
        let turned = a.symmetric_difference(&b).count();
        let (a, b) = (still(&a), still(&b));
        let changed: Vec<_> = a.symmetric_difference(&b).collect();
        let turned = turned - changed.len();
        let far = changed.iter().map(|p| (i32::from(p.0) - x).abs().max((i32::from(p.1) - y).abs())).max().unwrap_or(0);
        let again = images(&cells, &mut |i| repair_list(&db, i, None, &made, &[])).0;
        let bare = said.len().saturating_sub(messages.len());
        check(
            far <= 40 && again == made && bare <= 9 && !changed.is_empty(),
            format!(
                "{x}, {y} in {colour:?}: {} placements change, up to {far} cells away, {turned} turn, {bare} more bare, in {took:.1?}",
                changed.len()
            ),
        );
        block.iter().zip(old).for_each(|(&c, o)| cells[c] = o);
    }

    std::process::exit(i32::from(failed > 0));
}

fn placed(l: &TileList) -> BTreeSet<(i16, i16, &str, u16, u8)> {
    l.placements.iter().map(|p| (p.x, p.y, l.names[p.name].as_str(), p.flags, p.climate)).collect()
}
