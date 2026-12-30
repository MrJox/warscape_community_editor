//! The battle `tile_upgrades.xml` of the packs against the campaign's settlements on a battle map (`attila::town_upgrades`): what is wrong
//! with it, and which tiles the settlements are fought on, for the peoples that have one at the start. Exit 1 when the file has errors.
//!
//!   cargo run --release -p wce_terrain_io --example tile_upgrades_check -- <game dir> <map> [most a kind, 6]
//!
//! `WCE_MODS=<a.pack,b.pack>`: those mod packs over the game's. The tile database is the packs'.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use wce_terrain_io::attila::battle_checks::Battles;
use wce_terrain_io::attila::start::CampaignSource;
use wce_terrain_io::attila::town_upgrades::{Doubt, Kind, Upgrades, told};
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_tile_io::attila::workflow::{Game, neighbour_root};
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let most = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(6);
    let game = GameProfile::from_env().clone();
    let mut cfg = Config::new(&a[0], game.clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let mods = cfg.mod_packs.as_ref().is_some_and(|m| !m.is_empty());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let raw = Path::new(&a[0]).join("assembly_kit/raw_data");
    let packs = Game::from_vfs(vfs.clone(), &[raw]).expect("the packs' tiles");
    let root = std::env::temp_dir().join(if mods { "wce_tile_upgrades_check_mods" } else { "wce_tile_upgrades_check" });
    let tree = neighbour_root(&packs, &root).expect("the packs' tile database");
    let db = TileDatabase::load(&tree.join("terrain/tiles/battle/_tile_database")).expect("the tile database");

    let read = |f: &str| Files::read(vfs.as_ref(), f).unwrap_or_else(|e| panic!("{f}: {e}"));
    let of = |f: &str| read(&format!("terrain/battles/{}/{f}", a[1]));
    let tm = TileMap::parse(&of("tile_map.index"), &of("tile_map.tiles")).expect("the tile map");
    let placed = PlacedMap::from_tile_list(&a[1], &tm.list_to_repair().expect("version 9"), &db, None);
    let source = CampaignSource::open(vfs.clone(), &game, Some((&a[0]).into())).expect("source");
    let battles = Battles::read(&source, &a[1], (tm.width, tm.height)).expect("the campaign's battles");
    let xml = read(wce_game_lists::tile_upgrades::FILE);

    let t0 = Instant::now();
    let upgrades = Upgrades::new(&String::from_utf8_lossy(&xml), &db);
    let table = upgrades.table(&battles, &placed);
    let problems = upgrades.problems(&battles);
    let lines: usize = upgrades.groups.iter().map(|g| g.upgrades.len()).sum();
    println!("{} groups, {lines} lines, {} settlements with a tile, in {:.1?}", upgrades.groups.len(), table.towns.len(), t0.elapsed());
    let starts: Vec<&str> = table.owners(false).map(|o| table.peoples[o].people.name.as_str()).collect();
    println!("{} of {} peoples have a settlement at the start: {}", starts.len(), table.peoples.len(), starts.join(", "));
    for kind in Kind::ALL {
        let of: Vec<_> = problems.iter().filter(|p| p.kind == kind).collect();
        println!("{}: {}, of {} lines", kind.told(), of.len(), of.iter().map(|p| p.lines).sum::<usize>());
        of.iter().take(most).for_each(|p| println!("    line {}: {}", p.line, p.text));
    }

    let mut doubts: BTreeMap<Doubt, Vec<(usize, usize)>> = BTreeMap::new();
    let mut cases = 0;
    for (t, town) in table.towns.iter().enumerate() {
        for o in table.owners(false) {
            cases += town.cells[o].len();
            town.doubts(o).into_iter().for_each(|d| doubts.entry(d).or_default().push((t, o)));
        }
    }
    let capitals = table.towns.iter().filter(|t| t.settlement.capital).count();
    println!("{capitals} are capitals of their province");
    println!("{cases} cases end on {} tiles", table.tiles(false).len());
    for (d, of) in doubts {
        let towns: BTreeSet<usize> = of.iter().map(|c| c.0).collect();
        let own = of.iter().filter(|c| table.towns[c.0].settlement.people == table.peoples[c.1].people.key).count();
        println!("{}: {} settlements, {} with an owner, {own} with their first", d.told().0, towns.len(), of.len());
        for (t, o) in of.iter().take(most) {
            let levels: Vec<&str> = table.towns[*t].cells[*o].iter().map(|c| told(c.tile())).collect();
            println!("    {} of {}: {}", table.towns[*t].settlement.region, table.peoples[*o].people.key, levels.join(", "));
        }
    }

    std::process::exit(i32::from(problems.iter().any(|p| p.kind.is_error())));
}
