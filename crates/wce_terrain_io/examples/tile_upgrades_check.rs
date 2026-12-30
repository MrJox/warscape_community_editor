//! The battle `tile_upgrades.xml` of the packs against the campaign's settlements on a battle map (`attila::town_upgrades`): what is wrong
//! with it, and which tiles the settlements are fought on, for the peoples that have one at the start; then every kind of case is changed
//! to another tile (`attila::upgrades_file`): it must end on it, and the lines of the file it isn't about stay byte for byte. Exit 1 when
//! the file has errors or an edit goes wrong.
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
use wce_terrain_io::attila::town_upgrades::{Doubt, Kind, Table, Upgrades, group_level, told};
use wce_terrain_io::attila::upgrades_file::{Case, UpgradesFile, Whom};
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

    let wrong = edits(&upgrades, &table, &battles, &placed, &xml);
    wrong.iter().take(most).for_each(|w| println!("    {w}"));
    std::process::exit(i32::from(!wrong.is_empty() || problems.iter().any(|p| p.kind.is_error())));
}

/// Changes a case of each painted tile, people and group to another tile, for the people and for the culture; what went wrong.
fn edits(upgrades: &Upgrades, table: &Table, battles: &Battles, placed: &PlacedMap, xml: &[u8]) -> Vec<String> {
    let file = UpgradesFile::parse(xml.to_vec()).expect("the file, to edit");
    assert!(file.save() == xml, "the file isn't written as it was read");
    let mut wrong = vec![];
    let mut done = BTreeSet::new();
    let (mut set, mut added, mut refused) = (0, 0, 0);
    let t0 = Instant::now();
    let lines = |b: &[u8]| b.split_inclusive(|c| *c == b'\n').map(<[u8]>::to_vec).collect::<Vec<_>>();
    let before = lines(xml);
    for town in &table.towns {
        for (owner, whom) in table.owners(false).flat_map(|o| [(o, Whom::People), (o, Whom::Culture)]) {
            for level in 1..=town.settlement.top {
                let people = &table.peoples[owner].people;
                let case = Case { painted: &town.painted, people, level, capital: town.settlement.capital, top: town.settlement.top };
                if !done.insert((town.painted.clone(), owner, upgrades.place(case, whom))) {
                    continue;
                }

                let now = town.cells[owner][level as usize - 1].tile();
                let Some(to) = upgrades.fitting(&town.painted, now).into_iter().find(|t| t != told(now)) else { continue };
                let what = format!("{} of {} at {level}, {whom:?}", town.settlement.region, people.key);
                let out = match upgrades.changed(&file, case, whom, &to) {
                    Ok(f) => {
                        // For these people alone, or this culture, at this level: no other case changes.
                        let now = upgrades.with(&f.text());
                        for (o, l) in table.owners(true).flat_map(|o| (1..=town.settlement.top).map(move |l| (o, l))) {
                            let p = &table.peoples[o].people;
                            let meant = group_level(l, case.capital) == group_level(level, case.capital)
                                && (o == owner || whom == Whom::Culture && p.culture == people.culture);
                            let asked = Upgrades::asked(p, l, case.capital);
                            if !meant && now.resolve(&town.painted, &asked).tile() != town.cells[o][l as usize - 1].tile() {
                                wrong.push(format!("{what}: {} at {l} changes too", p.key));
                            }
                        }
                        f.save()
                    }
                    Err(e) => {
                        refused += 1;
                        wrong.push(format!("{what}: {e}"));
                        continue;
                    }
                };
                // What differs is a run of a few lines (a line set or added, a group made).
                let after = lines(&out);
                let same = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
                let end = before[same..].iter().rev().zip(after[same..].iter().rev()).take_while(|(a, b)| a == b).count();
                let (gone, new) = (before.len() - same - end, after.len() - same - end);
                match (gone, new) {
                    (1, 1) => set += 1,
                    (0, 1..=3) => added += 1,
                    _ if whom == Whom::Culture => added += 1,
                    // (Written more than once there: one is left.)
                    _ if upgrades.lines_of(&upgrades.place(case, whom), upgrades.exact(&town.painted).unwrap_or_default()).len() > 1 => {
                        set += 1
                    }
                    _ => wrong.push(format!("{what}: {gone} lines became {new}")),
                }
            }
        }
    }

    println!("{} edits: {set} of a line, {added} of lines added, {refused} refused, in {:.1?}", done.len(), t0.elapsed());
    let t0 = Instant::now();
    let again = upgrades.with(&file.text());
    let (table, _) = (again.table(battles, placed), again.problems(battles));
    println!("read again with {} settlements in {:.1?}", table.towns.len(), t0.elapsed());
    wrong
}
