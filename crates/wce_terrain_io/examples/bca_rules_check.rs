//! The rules of our own for battle catchment areas (`wce_terrain::bca::rules`) against the areas a packs' battle map ships with: what
//! they make of its tiles, by type, and how many of those the map has at the same cells. Then the Assembly Kit's rules, the same, and
//! completed with the map's settlement sets they don't name. Exit 1 when a set is left, or the kit's file loses a byte.
//!
//!   cargo run --release -p wce_terrain_io --example bca_rules_check -- <game dir> <map>        `WCE_MODS=<a.pack,b.pack>`: mod packs

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use wce_terrain::bca::one::placement;
use wce_terrain::bca::rules::{RulesFile, built_in, unnamed};
use wce_terrain::bca::{Spec, generate, load_masks};
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = Config::new(&a[0], GameProfile::from_env().clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let kit = PathBuf::from(&a[0]).join("assembly_kit");
    let raw = kit.join("raw_data");
    let mut folders = vec![raw.join("terrain/tiles/battle/_tile_database")];
    if cfg.mod_packs.as_ref().is_some_and(|m| !m.is_empty()) {
        let packs = wce_tile_io::attila::workflow::Game::from_vfs(vfs.clone(), std::slice::from_ref(&raw)).expect("the packs' tiles");
        let root = std::env::temp_dir().join("wce_bca_rules_check");
        let tree = wce_tile_io::attila::workflow::neighbour_root(&packs, &root).expect("the packs' tile database");
        folders.insert(0, tree.join("terrain/tiles/battle/_tile_database"));
    }
    let layers: Vec<&std::path::Path> = folders.iter().map(PathBuf::as_path).collect();
    let db = TileDatabase::load_layered(&layers).expect("the tile database");

    let read = |f: &str| Files::read(vfs.as_ref(), &format!("terrain/battles/{}/{f}", a[1])).expect("the battle map");
    let tm = TileMap::parse(&read("tile_map.index"), &read("tile_map.tiles")).expect("the tile map");
    let placed = PlacedMap::from_tile_list(&a[1], &tm.list_to_repair().expect("version 9"), &db, None);
    let shipped = BattleLocations::parse(&read("locations.blm")).expect("locations.blm");
    let there: HashSet<(String, (i32, i32))> =
        shipped.types.iter().flat_map(|(t, l)| l.iter().map(move |l| (t.clone(), (l.centre[0], l.centre[1])))).collect();
    let mut index = HashMap::new();
    for (t, tile) in db.tiles.iter().enumerate() {
        for v in 0..tile.variations.len() {
            index.insert(db.tile_location_of(t, v).replace('/', "\\").to_lowercase(), (t, v));
        }
    }
    let field: Vec<_> = placed
        .placements
        .iter()
        .filter_map(|p| {
            let key = format!("{}\\{}", p.location.replace('/', "\\").trim_matches('\\'), p.variation).to_lowercase();
            index.get(&key).map(|&(t, v)| placement(p, t, v))
        })
        .collect();
    let masks = load_masks(&db, &field, std::slice::from_ref(&raw));

    let compare = |what: &str, spec: &Spec| {
        let made = generate(spec, &db, placed.width, placed.height, &field, &masks);
        let made: HashSet<(String, (i32, i32))> = made.into_iter().filter(|b| b.errors.is_empty()).map(|b| (b.kind, b.cell)).collect();
        println!("{what}: {} areas; the map has {}", made.len(), there.len());
        let mut by: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
        for k in made.union(&there) {
            let n = by.entry(&k.0).or_default();
            n[match (made.contains(k), there.contains(k)) {
                (true, true) => 0,
                (true, false) => 1,
                _ => 2,
            }] += 1;
        }
        for (k, [both, ours, theirs]) in by {
            println!("  {k}: {both} in both, {ours} only made, {theirs} only in the map");
        }
    };

    let ambush = |v: &str| {
        let file = Files::read(vfs.as_ref(), &format!("terrain/tiles/battle/{v}/deployment_areas.xml"));
        file.is_ok_and(|b| b.windows(10).any(|w| w == b"DAC_AMBUSH"))
    };
    let ours = built_in(&db, &ambush);
    if let Some(out) = std::env::var_os("WCE_OUT") {
        std::fs::write(out, ours.save()).expect("written");
    }
    compare("rules of our own", &ours.spec());

    let bytes = std::fs::read(kit.join("editor_working_data/Terry/bca_generation_spec.xml")).expect("the kit's rules");
    let mut file = RulesFile::parse(bytes.clone()).expect("the kit's rules");
    let whole = file.save() == bytes;
    compare("the kit's", &file.spec());
    let sets = unnamed(&file.spec(), &db, &placed);
    let added = file.complete(&db, &ambush, &sets).expect("completed");
    println!("settlement sets it doesn't name: {sets:?}; {added} entries added, {} bytes to {}", bytes.len(), file.save().len());
    if added > 0 {
        compare("completed", &file.spec());
    }
    let left = [unnamed(&file.spec(), &db, &placed), unnamed(&ours.spec(), &db, &placed)].concat();
    std::process::exit(i32::from(!whole || !left.is_empty()));
}
