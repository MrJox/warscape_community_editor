//! The checks of the battles fought on the packs' battle map (`wce_terrain_io::attila::battle_checks`): every campaign settlement's place
//! against the map's settlement tiles and areas, and what the checks find in the map as the game has it, by kind.
//!
//!   cargo run --release -p wce_terrain_io --example settlement_battles_check -- <game dir> <map> [most a kind, 6]
//!
//! Then the tile the editor would give each settlement and where it would put it, had it none, against the map's own.
//!
//! `WCE_MODS=<a.pack,b.pack>`: those mod packs over the game's. The tile database is the kit's with the packs' over it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use wce_terrain::bca::Spec;
use wce_terrain::bca::one::Rules;
use wce_terrain::{LayerRole, MapKind};
use wce_terrain_io::MapFiles;
use wce_terrain_io::attila::battle_checks::{Area, Battles, Field};
use wce_terrain_io::attila::start::CampaignSource;
use wce_terrain_io::attila::town_tiles::{Ground, Pick, Pieces, suggest};
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_tile_model::Blob;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let most = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(6);
    let game = GameProfile::from_env().clone();
    let mut cfg = Config::new(&a[0], game.clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let map = &a[1];
    let kit = PathBuf::from(&a[0]).join("assembly_kit");
    let raw = kit.join("raw_data");
    let mut folders = vec![raw.join("terrain/tiles/battle/_tile_database")];
    if cfg.mod_packs.as_ref().is_some_and(|m| !m.is_empty()) {
        let packs = wce_tile_io::attila::workflow::Game::from_vfs(vfs.clone(), std::slice::from_ref(&raw)).expect("the packs' tiles");
        let root = std::env::temp_dir().join("wce_settlement_battles_check");
        let tree = wce_tile_io::attila::workflow::neighbour_root(&packs, &root).expect("the packs' tile database");
        folders.insert(0, tree.join("terrain/tiles/battle/_tile_database"));
    }
    let layers: Vec<&std::path::Path> = folders.iter().map(PathBuf::as_path).collect();
    let db = TileDatabase::load_layered(&layers).expect("the tile database");
    let spec = Spec::parse(&std::fs::read(kit.join("editor_working_data/Terry/bca_generation_spec.xml")).expect("the spec"));
    let rules = Rules { spec, roots: vec![raw] };

    let read = |f: &str| wce_vfs::files::Files::read(vfs.as_ref(), &format!("terrain/battles/{map}/{f}")).expect("the battle map");
    let tm = TileMap::parse(&read("tile_map.index"), &read("tile_map.tiles")).expect("the tile map");
    let placed = PlacedMap::from_tile_list(map, &tm.list_to_repair().expect("version 9"), &db, None);
    let locations = BattleLocations::parse(&read("locations.blm")).expect("locations.blm");
    let areas: Vec<Area> = locations
        .types
        .iter()
        .flat_map(|(t, l)| l.iter().map(move |l| Area { name: format!("#{}", l.id), kind: t.clone(), cell: (l.centre[0], l.centre[1]) }))
        .collect();
    println!("{map}: {} x {}, {} placements, {} areas", tm.width, tm.height, placed.placements.len(), areas.len());

    let t = Instant::now();
    let source = CampaignSource::open(vfs.clone(), &game, Some((&a[0]).into())).expect("source");
    let battles = Battles::read(&source, map, (tm.width, tm.height)).expect("the campaign's battles");
    println!("{} settlements, {} custom battles, read in {:.1?}", battles.settlements.len(), battles.presets.len(), t.elapsed());
    let t = Instant::now();
    let found = Field { db: &db, placed: &placed, areas: &areas, rules: Some(&rules), nogo: None, files: vfs.as_ref(), upgrades: None }
        .check(&battles);
    println!("checked in {:.1?}: {} findings", t.elapsed(), found.len());
    let mut kinds: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for f in found {
        kinds.entry(f.key.split(' ').take(2).collect::<Vec<_>>().join(" ")).or_default().push(f);
    }
    for (k, v) in kinds {
        println!("{k}: {}", v.len());
        for f in v.iter().take(most) {
            println!("    {}{}", if f.error { "error: " } else { "" }, f.text);
        }
    }

    town_tiles(&db, &battles, &placed, &kit.join("raw_data/terrain/battles").join(map));
}

/// Each settlement's tile suggested and placed as if it had none (`attila::town_tiles`), against the one the map gives it.
fn town_tiles(db: &TileDatabase, battles: &Battles, placed: &PlacedMap, kit_map: &std::path::Path) {
    let tiles = battles.tiles(placed);
    let has: Vec<Option<Pick>> = tiles.iter().map(|t| t.and_then(|t| Pick::of(db, t))).take(battles.settlements.len()).collect();
    let (mut of, mut set, mut size) = (0, 0, 0);
    for (i, p) in has.iter().enumerate().filter_map(|(i, p)| Some((i, (*p)?))) {
        let Some(s) = suggest(db, &battles.settlements, &has, i, p.has_river(db)) else { continue };
        of += 1;
        set += usize::from(db.tiles[s.tile].set == db.tiles[p.tile].set);
        size += usize::from(s.size(db) == p.size(db));
    }
    println!("suggested tiles: {of}, of them {set} of the map's set and {size} of its size");

    let Ok(png) = std::fs::read(kit_map.join("tile_map.png")) else { return };
    let files = MapFiles { folder: [("tile_map.png".to_owned(), Blob::Bytes(png.into()))].into(), ..Default::default() };
    let model = wce_terrain_io::attila::read("", MapKind::Battle, &files).expect("the kit's tile map");
    let l = model.layer(&LayerRole::TileMap).expect("the tile map").get();
    let size = (l.width() as i32, l.height() as i32);
    let there = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= size.0 || y >= size.1 { [0; 3] } else { l.colour(x as u32, y as u32)[..3].try_into().unwrap() }
    };
    let plain = db.plain_ground();
    let kept = Pieces::of(db, placed, &there).kept;
    let ground = Ground::new(db, size, &there, &plain, &kept, 32).expect("a sea and a coast");
    let coast: Vec<(i32, i32)> = (40..size.1 - 40)
        .flat_map(|y| (40..size.0 - 40).map(move |x| (x, y)))
        .filter(|&(x, y)| ground.coast.contains(&there(x, y)))
        .step_by(37)
        .collect();
    let takes = coast.iter().filter(|c| ground.port((f64::from(c.0), f64::from(c.1))).is_ok()).count();
    println!("the coast: a port can be put by {takes} of {} cells of it", coast.len());
    for port in [false, true] {
        let (mut off, mut turned, mut none, mut cleared, mut wet) = (vec![], 0, 0, 0, 0);
        for (i, t) in tiles.iter().enumerate().take(has.len()).filter_map(|(i, t)| Some((i, (*t)?))) {
            let s = &battles.settlements[i];
            if (s.places.len() > 1) != port {
                continue;
            }

            let own = t.rect();
            let taken = kept.iter().copied().filter(|c| c.0 < own[0] || c.1 < own[1] || c.0 >= own[2] || c.1 >= own[3]).collect();
            let ground = Ground::new(db, size, &there, &plain, &taken, 32).expect("a sea and a coast");
            let (gone, faced) = (ground.cleared((t.x, t.y)), ground.lie((t.x, t.y)));
            cleared += usize::from(gone.len() == 64);
            let without = |x: i32, y: i32| gone.get(&(x, y)).copied().unwrap_or_else(|| there(x, y));
            let ground = Ground::new(db, size, &without, &plain, &taken, 32).expect("a sea and a coast");
            // By the middle of its tile: what the map's painter had in mind is not known.
            let place = if port { (f64::from(t.x + 4), f64::from(t.y + 4)) } else { s.place().unwrap() };
            let river = has[i].is_some_and(|p| p.has_river(db));
            wet += usize::from(!port && ground.on_river(place) == river);
            match if port { ground.port(place) } else { ground.town(place, river) } {
                Ok(site) => {
                    off.push((site.at.0 - t.x).abs().max((site.at.1 - t.y).abs()));
                    turned += usize::from(site.lie != faced);
                }
                Err(_) => none += 1,
            }
        }
        off.sort_unstable();
        let at = |q: usize| off.get((off.len().max(1) - 1) * q / 100).copied().unwrap_or_default();
        println!(
            "{}: {} placed again ({cleared} taken away whole), {none} not, {turned} on other ground, {wet} told right to be on a river or not; cells from the map's: {} half, {} nine in ten, {} at most",
            if port { "ports" } else { "towns" },
            off.len(),
            at(50),
            at(90),
            at(100)
        );
    }
}
