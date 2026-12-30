//! A kit battle map's no-go map (`wce_terrain_io::attila::nogo`): read and written the same, a painted cell changes only its bytes, how far
//! the one made from the tiles agrees with it, and the ambush areas it leaves unused. Exit 1 if the first two fail.
//!
//!   cargo run --release -p wce_terrain_io --example nogo_check -- <raw_data> <map> [the packs' folder of the map]

use std::path::Path;

use wce_terrain::nogo::{Allowed, fits, from_tiles};
use wce_terrain::terry::{EntityKind, TerryEntity};
use wce_terrain::{LayerRole, MapKind};
use wce_terrain_io::{MapFiles, attila};
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(&a[0]).join("terrain/battles").join(&a[1]);
    let mut files = MapFiles::from_dir(&dir).expect("the map's folder");
    // (The heights are not needed.)
    files.folder.retain(|k, _| !k.starts_with("lf_"));
    let mut m = attila::read(&a[1], MapKind::Battle, &files).expect("the map");
    let was = files.folder["nogo.dds"].bytes().expect("nogo.dds").to_vec();
    let item = m.layer_mut(&LayerRole::NoGo).expect("a no-go map that reads");
    item.edit();
    let same = attila::nogo::bytes(item).expect("written") == was;
    let l = item.get().clone();
    let (w, h) = (l.width(), l.height());
    println!("{w} x {h}, {} bytes, written the same: {same}", was.len());
    for (i, n) in l.histogram() {
        let c = l.palette()[usize::from(i)];
        println!("   {c:?} ({}): {n}", Allowed::of(c).told());
    }

    let (x, y) = (w / 3, h / 3);
    let other = if Allowed::of(l.colour(x, y)) == Allowed::Nothing { Allowed::Land } else { Allowed::Nothing };
    item.edit().paint(x, y, other.colour());
    let now = attila::nogo::bytes(item).expect("written");
    let changed: std::collections::BTreeSet<usize> = (0..was.len()).filter(|&i| was[i] != now[i]).map(|i| (i - 128) / 4).collect();
    let mips = u32::from_le_bytes([was[28], was[29], was[30], was[31]]).max(1) as usize;
    let one = now.len() == was.len() && changed.contains(&((y * w + x) as usize)) && changed.len() <= mips;
    println!("one cell painted: {} pixels of {mips} levels changed: {one}", changed.len());

    if let Some(packs) = a.get(2).map(Path::new) {
        let read = |f: &str| std::fs::read(packs.join(f)).expect("the packs' tile map");
        let tm = TileMap::parse(&read("tile_map.index"), &read("tile_map.tiles")).expect("the tile map");
        let db = TileDatabase::load(&Path::new(&a[0]).join("terrain/tiles/battle/_tile_database")).expect("the tile database");
        if let Some(list) = tm.list_to_repair() {
            let placed = PlacedMap::from_tile_list(&a[1], &list, &db, None);
            let mut sets: std::collections::BTreeMap<String, [usize; 3]> = std::collections::BTreeMap::new();
            for p in &placed.placements {
                let set = p.location.split('\\').nth(3).unwrap_or_default().to_owned();
                let n = sets.entry(set).or_default();
                let r = p.rect();
                for (x, y) in (r[1]..r[3]).flat_map(|y| (r[0]..r[2]).map(move |x| (x, y))) {
                    if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                        n[Allowed::of(l.colour(x as u32, y as u32)) as usize] += 1;
                    }
                }
            }
            for (set, n) in sets {
                println!("   {set}: land {}, sea {}, none {}", n[0], n[1], n[2]);
            }
            let made = from_tiles(&placed);
            let mut n = [[0usize; 3]; 3];
            for y in 0..h.min(made.height()) {
                for x in 0..w.min(made.width()) {
                    n[Allowed::of(l.colour(x, y)) as usize][Allowed::of(made.colour(x, y)) as usize] += 1;
                }
            }
            for (k, r) in n.iter().enumerate() {
                println!("{}: from the tiles land {}, sea {}, none {}", Allowed::ALL[k].told(), r[0], r[1], r[2]);
            }
        }
    }

    if let Some(p) = m.project.as_ref().map(|p| p.get()) {
        let ambush = |e: &&TerryEntity| matches!(p.kind(e), EntityKind::Bca(k) if k == "land_ambush");
        let areas: Vec<_> = p.with_component("ECBattleCatchmentArea").filter(ambush).collect();
        let unused = areas.iter().filter(|e| {
            let c = wce_terrain::bca::plan::centre(p, e.id, w, h);
            !fits(&l, Allowed::Land, (c.0.round() as i32, c.1.round() as i32))
        });
        println!("ambush areas: {}, never used: {}", areas.len(), unused.count());
    }

    std::process::exit(i32::from(!(same && one)));
}
