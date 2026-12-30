//! A battle map's sources made from the packs' files (`attila::from_packs`), read as a kit map and built again unedited, against the
//! packs' files: which come back byte for byte, and how the others differ. Exit 1 when one does.
//!
//!   cargo run --release -p wce_terrain_io --example from_packs_check -- <game folder> <map> <scratch folder> [folder to write the sources to]
//!
//! `WCE_MODS` (packs, comma separated) mounts mods; the scratch folder keeps the packs' tile database between runs.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use wce_formats::png_file::PngFile;
use wce_foundation::game::GameProfile;
use wce_terrain::MapKind;
use wce_terrain_io::attila::build::{BuildInputs, build};
use wce_terrain_io::attila::from_packs::sources;
use wce_terrain_io::{MapFiles, attila};
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_tile_io::attila::workflow::{Game, neighbour_root};
use wce_tile_model::Blob;
use wce_vfs::{Config, Vfs};

fn tile_maps(a: &TileMap, b: &TileMap) {
    println!("      names {} / {}, the same: {}", a.names.len(), b.names.len(), a.names == b.names);
    let name =
        |m: &TileMap, i: i32| if i > 0 { m.names.get(i as usize - 1).map_or(String::new(), |n| n.to_lowercase()) } else { i.to_string() };
    for (k, (x, y)) in a.layers.iter().zip(&b.layers).enumerate() {
        let mut n = [0usize; 7];
        let mut first = vec![];
        for (c, (p, q)) in x.iter().zip(y).enumerate() {
            let tile = name(a, p.index) != name(b, q.index);
            if tile && first.len() < 6 {
                let at = |m: &TileMap, i: i32| name(m, i);
                first.push(format!("{},{}: {} / {}", c % a.width as usize, c / a.width as usize, at(a, p.index), at(b, q.index)));
            }

            n[0] += usize::from(tile);
            n[1] += usize::from(p.origin != q.origin);
            n[2] += usize::from(p.flags != q.flags);
            n[3] += usize::from(p.climate != q.climate);
            n[4] += usize::from(p.flipped != q.flipped);
            n[5] += usize::from(q.index > 0 && p.lf.map(f32::to_bits) != q.lf.map(f32::to_bits));
            n[6] += usize::from(q.index <= 0 && p.lf.map(f32::to_bits) != q.lf.map(f32::to_bits));
        }
        println!(
            "      layer {k}: tile {}, origin {}, flags {}, climate {}, flipped {}, LF at origins {}, elsewhere {}",
            n[0], n[1], n[2], n[3], n[4], n[5], n[6]
        );
        first.iter().for_each(|f| println!("        {f}"));
    }
}

fn locations(a: &BattleLocations, b: &BattleLocations) {
    let names = |l: &BattleLocations| l.types.iter().map(|t| format!("{} {}", t.0, t.1.len())).collect::<Vec<_>>();
    println!("      types {:?}\n         vs {:?}", names(a), names(b));
    for (t, x) in &a.types {
        if let Some((_, y)) = b.types.iter().find(|k| &k.0 == t) {
            let bad: Vec<_> = x.iter().zip(y).filter(|(p, q)| p != q).collect();
            if let Some(first) = bad.first() {
                println!("      {t}: {} differ, {first:?}", bad.len());
            }
        }
    }
    println!("      tail the same: {} ({} / {} bytes)", a.tail == b.tail, a.tail.len(), b.tail.len());
}

fn words(a: &[u8], b: &[u8]) {
    let mut bits = [0usize; 16];
    let mut n = 0;
    let mut most = 0;
    for (p, q) in a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0) {
        let (p, q) = (u16::from_le_bytes(*p), u16::from_le_bytes(*q));
        n += usize::from(p != q);
        most = most.max(p.abs_diff(q));
        (0..16).for_each(|k| bits[k] += usize::from((p ^ q) >> k & 1 == 1));
    }
    println!("      {n} words differ by up to {most}; by bit {bits:?}");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (game_dir, map, scratch) = (Path::new(&a[0]), a[1].as_str(), Path::new(&a[2]));
    let mut cfg = Config::new(game_dir, GameProfile::from_env().clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let prefix = format!("terrain/battles/{map}/");
    let mut theirs: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
    for p in vfs.list(&prefix, "") {
        theirs.insert(p[prefix.len()..].to_owned(), Arc::from(&vfs.read(&p).expect("a file of the map")[..]));
    }

    let packs = MapFiles { folder: theirs.iter().map(|(k, v)| (k.clone(), Blob::Bytes(v.clone()))).collect(), ..Default::default() };
    let upgrades = vfs.read("terrain/tiles/battle/tile_upgrades.xml").map(|b| b.to_vec()).unwrap_or_default();
    let kit = game_dir.join("assembly_kit/raw_data");
    let env = std::fs::read(kit.join("warscape_asset_variation_db/environment_map.xml")).unwrap_or_default();
    let game = Game::from_vfs(vfs, &[kit]).expect("the game's tiles");
    let raw = neighbour_root(&game, scratch).expect("the packs' tile database");
    let db = TileDatabase::load(&raw.join("terrain/tiles/battle/_tile_database")).expect("the tile database").with_own_colours();

    let t = Instant::now();
    let made = sources(map, &packs, &db, &wce_terrain::locations::culture_colours(&upgrades)).expect("the sources");
    println!("{map}: {} files of the packs, {} sources in {:.1?}", theirs.len(), made.files.folder.len(), t.elapsed());
    made.notes.iter().for_each(|n| println!("  note: {n}"));
    if let Some(dir) = a.get(3) {
        std::fs::create_dir_all(dir).expect("the folder");
        for (k, b) in &made.files.folder {
            std::fs::write(Path::new(dir).join(k), b.bytes().expect("bytes")).expect("written");
        }
    }

    let t = Instant::now();
    let m = attila::read(map, MapKind::Battle, &made.files).expect("the map");
    let inputs = BuildInputs { db: &db, environment_map: &env, tile_upgrades: &upgrades, original_lf: None };
    let built = build(&m, &inputs).expect("the build");
    println!("built again in {:.1?}, {} messages", t.elapsed(), built.messages.len());
    built.messages.iter().take(5).for_each(|m| println!("  {m}"));
    let ours: BTreeMap<&str, &[u8]> = built.files.iter().map(|(k, v)| (k.as_str(), &v[..])).collect();
    let (mut same, mut missing, mut bad_xml) = (0, vec![], vec![]);
    let (mut bad, mut endings) = (0, 0);
    for (k, want) in &theirs {
        let Some(mine) = ours.get(k.as_str()) else {
            missing.push(k.as_str());
            continue;
        };
        if *mine == &want[..] {
            same += 1;
            if !k.starts_with("deployment/") {
                println!("  same    {k}");
            }
            continue;
        }

        let lf_only = || String::from_utf8_lossy(want).replace("\r\n", "\n");
        if k.starts_with("deployment/") && lf_only().as_bytes() == *mine {
            endings += 1;
            continue;
        }

        bad += 1;
        if k.starts_with("deployment/") {
            bad_xml.push(k.as_str());
            if bad_xml.len() == 1 {
                let (x, y) = (String::from_utf8_lossy(mine), String::from_utf8_lossy(want));
                let line = x.lines().zip(y.lines()).position(|(p, q)| p != q);
                println!("  {k}: {} / {} bytes, line {line:?}", mine.len(), want.len());
                if let Some(l) = line {
                    println!("      {:?}\n      {:?}", x.lines().nth(l), y.lines().nth(l));
                }
            }
            continue;
        }

        println!(
            "  DIFFERS {k}: {} / {} bytes, first at {:?}",
            mine.len(),
            want.len(),
            mine.iter().zip(&want[..]).position(|(x, y)| x != y)
        );
        if k == "tile_map.tiles" {
            let index = &theirs["tile_map.index"];
            tile_maps(&TileMap::parse(ours["tile_map.index"], mine).expect("ours"), &TileMap::parse(index, want).expect("theirs"));
        } else if k == "locations.blm" {
            locations(&BattleLocations::parse(mine).expect("ours"), &BattleLocations::parse(want).expect("theirs"));
        } else if k.contains("mask") || k.ends_with(".dds") {
            words(mine, want);
        }
    }

    let orphans = missing.iter().filter(|k| k.starts_with("deployment/")).count();
    println!("deployment files: {endings} the same but for their CRLF line endings, {orphans} of no location");
    missing.retain(|k| !k.starts_with("deployment/"));
    let normals = missing.iter().filter(|k| k.starts_with("normals/")).count();
    missing.retain(|k| !k.starts_with("normals/"));
    let extra: Vec<&&str> = ours.keys().filter(|k| !theirs.contains_key(**k)).collect();
    println!(
        "{same} of {} the same, {bad} differ ({} deployment files); {normals} normal chunks and {missing:?} not built; built besides: {extra:?}",
        theirs.len(),
        bad_xml.len()
    );
    if let (Some(tiles), Some(index)) = (theirs.get("tile_map.tiles"), theirs.get("tile_map.index")) {
        let shipped = TileMap::parse(index, tiles).expect("theirs");
        for k in 0..3 {
            let (far, cells) = painted(map, &made.files, &inputs, &shipped, (2 * k + 1, 6));
            println!("painted at place {k}: {cells} cells of the tile map differ, up to {far} cells away");
            bad += usize::from(cells == 0 || far > 80);
        }
    }

    std::process::exit(i32::from(bad > 0));
}

/// The sources with 5 x 5 cells painted at a part of the way through the coloured cells, built: how far from the paint the tile map's cells
/// have another tile than the shipped, and how many.
fn painted(map: &str, files: &MapFiles, inputs: &BuildInputs, shipped: &TileMap, part: (usize, usize)) -> (i32, usize) {
    let mut p = PngFile::parse(&files.folder["tile_map.png"].bytes().expect("bytes")).expect("a PNG");
    let (n, w) = (p.bytes_per_pixel(), p.width as usize);
    let cell = |p: &PngFile, c: usize| p.pixels[c * n..c * n + 3].to_vec();
    let coloured: Vec<usize> = (0..w * p.height as usize).filter(|&c| cell(&p, c) != [0; 3]).collect();
    let at = coloured[part.0 * coloured.len() / part.1];
    // The commonest other colour: plain ground, that fits anywhere.
    let mut count: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
    coloured.iter().step_by(97).for_each(|&c| *count.entry(cell(&p, c)).or_default() += 1);
    count.remove(&cell(&p, at));
    let colour = count.into_iter().max_by_key(|c| c.1).expect("another colour").0;
    let (x, y) = ((at % w) as i32, (at / w) as i32);
    for (px, py) in (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (x + dx, y + dy))) {
        if px >= 0 && py >= 0 && px < w as i32 && py < p.height as i32 {
            let c = (py as usize * w + px as usize) * n;
            p.pixels[c..c + 3].copy_from_slice(&colour);
        }
    }

    p.pixels_edited = true;
    let mut files = files.clone();
    files.folder.insert("tile_map.png".to_owned(), Blob::Bytes(Arc::from(p.encode().expect("a PNG"))));
    let m = attila::read(map, MapKind::Battle, &files).expect("the map");
    let built = build(&m, inputs).expect("the build");
    let file = |k: &str| &built.files.iter().find(|f| f.0 == k).expect("a tile map").1[..];
    let made = TileMap::parse(file("tile_map.index"), file("tile_map.tiles")).expect("ours");
    let name = |m: &TileMap, i: i32| if i > 0 { m.names[i as usize - 1].to_lowercase() } else { i.to_string() };
    let (mut far, mut cells) = (0, 0);
    for (a, b) in made.layers.iter().zip(&shipped.layers) {
        for (c, (p, q)) in a.iter().zip(b).enumerate() {
            if (p.index != q.index && name(&made, p.index) != name(shipped, q.index)) || (p.origin, p.flags) != (q.origin, q.flags) {
                far = far.max(((c % w) as i32 - x).abs().max(((c / w) as i32 - y).abs()));
                cells += 1;
            }
        }
    }

    (far, cells)
}
