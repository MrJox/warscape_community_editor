//! The checks of the battles fought on the packs' battle map (`wce_terrain_io::attila::battle_checks`): every campaign settlement's place
//! against the map's settlement tiles and areas, and what the checks find in the map as the game has it, by kind.
//!
//!   cargo run --release -p wce_terrain_io --example settlement_battles_check -- <game dir> <map> [most a kind, 6]
//!
//! `WCE_MODS=<a.pack,b.pack>`: those mod packs over the game's. The tile database is the kit's with the packs' over it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use wce_terrain::bca::Spec;
use wce_terrain::bca::one::Rules;
use wce_terrain_io::attila::battle_checks::{Area, Battles, Field};
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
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
    let found = Field { db: &db, placed: &placed, areas: &areas, rules: Some(&rules), files: vfs.as_ref() }.check(&battles);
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
}
