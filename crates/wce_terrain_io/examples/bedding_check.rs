//! What the ground under the tiles of a battle map of the packs is off by (`wce_terrain_io::attila::bedding`), by kind; then it is put
//! right in memory and looked at again: nothing that can be put right may be left. Exit 1 if something is.
//!
//!   cargo run --release -p wce_terrain_io --example bedding_check -- <game dir> <map> [most a kind, 4]
//!
//! `WCE_MODS=<a.pack,b.pack>`: those mod packs over the game's. The tile database is the kit's with the packs' over it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use wce_terrain::lf_edit::LfStroke;
use wce_terrain::paged::PagedU16;
use wce_terrain_io::attila::bedding::{Beds, Kind};
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let most = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(4);
    let mut cfg = Config::new(&a[0], GameProfile::from_env().clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let raw = PathBuf::from(&a[0]).join("assembly_kit/raw_data");
    let mut folders = vec![raw.join("terrain/tiles/battle/_tile_database")];
    if cfg.mod_packs.as_ref().is_some_and(|m| !m.is_empty()) {
        let packs = wce_tile_io::attila::workflow::Game::from_vfs(vfs.clone(), std::slice::from_ref(&raw)).expect("the packs' tiles");
        let root = std::env::temp_dir().join("wce_bedding_check");
        let tree = wce_tile_io::attila::workflow::neighbour_root(&packs, &root).expect("the packs' tile database");
        folders.insert(0, tree.join("terrain/tiles/battle/_tile_database"));
    }
    let layers: Vec<&std::path::Path> = folders.iter().map(PathBuf::as_path).collect();
    let db = TileDatabase::load_layered(&layers).expect("the tile database");

    let read = |f: &str| wce_vfs::files::Files::read(vfs.as_ref(), &format!("terrain/battles/{}/{f}", a[1])).expect("the battle map");
    let tm = TileMap::parse(&read("tile_map.index"), &read("tile_map.tiles")).expect("the tile map");
    let placed = PlacedMap::from_tile_list(&a[1], &tm.list_to_repair().expect("version 9"), &db, None);
    let dds = read("lf_height_map.dds");
    let u32_at = |p: usize| u32::from_le_bytes([dds[p], dds[p + 1], dds[p + 2], dds[p + 3]]);
    let (h, w) = (u32_at(12), u32_at(16));
    let mut field = PagedU16::from_le_rows(w, h, &dds[128..128 + (w * h * 2) as usize]);

    let roots = vec![raw];
    let t = Instant::now();
    let beds = Beds::find(&db, &placed, &field, &roots);
    println!("{}: {} found in {:.1?}", a[1], beds.list.len(), t.elapsed());
    for kind in Kind::ALL {
        let of: Vec<_> = beds.list.iter().filter(|b| b.kind == kind).collect();
        let over = |m: f64| of.iter().filter(|b| b.off > m).count();
        let left = of.iter().filter(|b| !b.left.is_empty()).count();
        println!("{kind:?}: {} ({} over 5 m, {} over 20 m; {left} can't be put right)", of.len(), over(5.0), over(20.0));
        for b in of.iter().take(most) {
            println!("   {} at {:?}: {:.1} m off, to {:.1} m", b.name, b.centre(), b.off, b.to);
        }
    }

    let mut stroke = LfStroke::default();
    let t = Instant::now();
    let n = beds.apply(|_| true, &mut field, &mut stroke);
    println!("{n} samples of {} moved in {:.1?}", w * h, t.elapsed());
    let again = Beds::find(&db, &placed, &field, &roots);
    let still: Vec<_> = again.list.iter().filter(|b| b.left.is_empty()).collect();
    println!("then: {} still off, {} river climbs", still.len(), again.list.iter().filter(|b| b.kind == Kind::River).count());
    for b in still.iter().take(10) {
        println!("   {:?} {} at {:?}: {:.1} m off, to {:.1} m", b.kind, b.name, b.centre(), b.off, b.to);
    }
    std::process::exit(i32::from(!still.is_empty()));
}
