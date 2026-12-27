//! The cell images of the packs' own lists (`battle_map::placed_cells`): a shipped `terrain.tile_list`'s cells, repaired without an edit
//! and spliced back, is the shipped file byte for byte; painted at places spread over the map, only placements near the paint differ and
//! every other one keeps its bytes.
//!
//!   cargo run -p wce_terrain_io --example pack_cells_check -- <game folder> <battles/<map> | campaigns/<map>> <scratch folder> [places, 6]
//!
//! `WCE_MODS` (packs, comma separated) mounts mods; the scratch folder keeps the packs' tile database between runs. Exit 1 when one fails.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use wce_foundation::game::GameProfile;
use wce_tile::battle_map::fill::MapImages;
use wce_tile::battle_map::placed_cells::cells_of;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_list::TileList;
use wce_tile::battle_map::{built_lf_heights, repair_shipped};
use wce_tile_io::attila::workflow::{Game, neighbour_root};
use wce_vfs::{Config, Vfs};

type Key = (String, i16, i16, u16, u8, [u32; 2]);

fn count(l: &TileList) -> HashMap<Key, i32> {
    let mut out = HashMap::new();
    for p in &l.placements {
        *out.entry((l.names[p.name].clone(), p.x, p.y, p.flags, p.climate, p.lf.map(f32::to_bits))).or_default() += 1;
    }

    out
}

/// The placements of one list the other does not have (both ways).
fn differ(a: &TileList, b: &TileList) -> Vec<Key> {
    let mut n = count(a);
    for (k, v) in count(b) {
        *n.entry(k).or_default() -= v;
    }

    n.into_iter().filter(|(_, v)| *v != 0).map(|(k, _)| k).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (game_dir, map, scratch) = (Path::new(&a[0]), a[1].as_str(), Path::new(&a[2]));
    let places = a.get(3).and_then(|n| n.parse().ok()).unwrap_or(6usize);
    let mut cfg = Config::new(game_dir, GameProfile::from_env().clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let bytes = vfs.read(&format!("terrain/{map}/terrain.tile_list")).expect("the tile list");
    let lf = built_lf_heights("lf_height_map", |n| vfs.read(&format!("terrain/{map}/{n}")).ok());
    let game = Game::from_vfs(vfs, &[game_dir.join("assembly_kit/raw_data")]).expect("the game's tiles");
    let raw = neighbour_root(&game, scratch).expect("the packs' tile database");
    let campaign = map.starts_with("campaigns");
    let db = TileDatabase::load(&raw.join(format!("terrain/tiles/{}/_tile_database", if campaign { "campaign" } else { "battle" })))
        .expect("the tile database")
        .with_own_colours();

    let mut failed = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        failed += usize::from(!ok);
    };

    let shipped = TileList::parse(&bytes).expect("a tile list");
    let t = Instant::now();
    let mut cells = cells_of(&db, &shipped);
    let (w, h) = (cells.width, cells.height);
    println!(
        "{map}: version {}, {w} x {h}, {} placements, {} of unknown tiles, {} black cells, in {:.1?}",
        shipped.version,
        shipped.placements.len(),
        cells.unknown,
        cells.tiles.iter().filter(|c| **c == [0; 3]).count(),
        t.elapsed()
    );
    let repair = |tiles: &[[u8; 3]], climates: &[[u8; 3]], changed: &[usize]| {
        let images = MapImages {
            width: w,
            height: h,
            tile_map: tiles,
            climate_map: Some(climates),
            explicit_tiles: None,
            lf: None,
            lf_u16: None,
            campaign,
        };
        repair_shipped(&db, &images, lf.as_ref(), &shipped, changed)
    };

    let t = Instant::now();
    let (bare, messages) = repair(&cells.tiles, &cells.climates, &[]);
    let took = t.elapsed();
    check(
        bare.write() == bytes && cells.unknown == 0,
        format!(
            "unpainted, the shipped file byte for byte ({} placements differ), {} messages, in {took:.1?}",
            differ(&bare, &shipped).len(),
            messages.len()
        ),
    );

    let coloured: Vec<usize> = (0..cells.tiles.len()).filter(|&i| cells.tiles[i] != [0; 3]).collect();
    for k in 0..places {
        let at = coloured[(2 * k + 1) * coloured.len() / (2 * places)];
        let (x, y) = ((at % w as usize) as i32, (at / w as usize) as i32);
        let Some(colour) =
            (1..).map(|d| cells.tiles[coloured[(k * 7919 + d * 10_007) % coloured.len()]]).take(2000).find(|c| *c != cells.tiles[at])
        else {
            continue;
        };
        let block: Vec<usize> = (y - 2..=y + 2)
            .flat_map(|y| (x - 2..=x + 2).map(move |x| (x, y)))
            .filter(|&(x, y)| x >= 0 && y >= 0 && x < w as i32 && y < h as i32)
            .map(|(x, y)| y as usize * w as usize + x as usize)
            .collect();
        let old: Vec<[u8; 3]> = block.iter().map(|&c| cells.tiles[c]).collect();
        block.iter().for_each(|&c| cells.tiles[c] = colour);
        let (made, said) = repair(&cells.tiles, &cells.climates, &block);
        block.iter().zip(old).for_each(|(&c, o)| cells.tiles[c] = o);
        let d = differ(&made, &shipped);
        // A river's way may turn along all of it (flag 4).
        let turned = d.iter().filter(|p| d.iter().any(|q| (&q.0, q.1, q.2, q.3 ^ 4) == (&p.0, p.1, p.2, p.3))).count();
        let far = d
            .iter()
            .filter(|p| !d.iter().any(|q| (&q.0, q.1, q.2, q.3 ^ 4) == (&p.0, p.1, p.2, p.3)))
            .map(|p| (i32::from(p.1) - x).abs().max((i32::from(p.2) - y).abs()))
            .max()
            .unwrap_or(0);
        let read = TileList::parse(&made.write());
        check(
            !d.is_empty() && far <= 80 && read.as_ref() == Ok(&made),
            format!("{x}, {y} in {colour:?}: {} differ, {turned} turned, up to {far} cells away, {} messages", d.len(), said.len()),
        );
    }

    std::process::exit(i32::from(failed > 0));
}
