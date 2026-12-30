//! The proposals for the lines a battle `tile_upgrades.xml` lacks (`attila::upgrades_fill`) against the packs' own: a layout's lines, or a
//! culture's for some layouts, are taken out of the file, and what is offered in their place must be what they said, or nothing. Exit 1
//! when an offer says otherwise, or the lines written for it don't give the tiles there were.
//!
//!   cargo run --release -p wce_terrain_io --example tile_upgrades_fill_check -- <game dir> <map> [most, 6]
//!
//! `WCE_MODS=<a.pack,b.pack>`: those mod packs over the game's.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use wce_game_lists::tile_upgrades::Group;
use wce_terrain_io::attila::battle_checks::Battles;
use wce_terrain_io::attila::start::CampaignSource;
use wce_terrain_io::attila::town_upgrades::{Doubt, Upgrades, split, told};
use wce_terrain_io::attila::upgrades_file::UpgradesFile;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;
use wce_tile_io::attila::workflow::{Game, neighbour_root};
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

/// The file without the lines `out` tells.
fn without(groups: &[Group], out: &dyn Fn(&str, &str) -> bool) -> String {
    let mut text = "<TILE_UPGRADES>\n".to_owned();
    for g in groups {
        text += &format!("\t<UPGRADE_GROUP name='{}'>\n", g.name);
        for u in g.upgrades.iter().filter(|u| !out(&g.name, &u.src)) {
            text += &format!("\t\t<UPGRADE src='{}' dst='{}' />\n", u.src, u.dst);
        }
        text += "\t</UPGRADE_GROUP>\n";
    }
    text + "</TILE_UPGRADES>\n"
}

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
    let whole = Upgrades::new(&String::from_utf8_lossy(&read(wce_game_lists::tile_upgrades::FILE)), &db);
    let table = whole.table(&battles, &placed);

    let mut wrong: Vec<String> = vec![];
    let mut swapped = BTreeSet::new();
    let gaps = whole.gaps(&table);
    let mut of: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for g in &gaps {
        let n = of.entry(&table.peoples[g.owners[0]].people.culture).or_default();
        (n.0, n.1) = (n.0 + 1, n.1 + usize::from(g.offer.is_some()));
    }
    println!("the file as it is lacks {} layouts of a people or culture (offered): {of:?}", gaps.len());

    // What is taken out: a layout's lines of every people; of one culture; all of a culture's but its first layouts'.
    let layouts: BTreeSet<&str> = table.towns.iter().map(|t| split(&t.painted).0).collect();
    let cultures: BTreeSet<&str> = table.owners(false).map(|o| table.peoples[o].people.culture.as_str()).collect();
    let names = |c: &str| -> Vec<&str> {
        table
            .peoples
            .iter()
            .filter(|p| p.people.culture == c)
            .map(|p| p.people.key.as_str())
            .chain([c])
            .map(|n| &*n.to_owned().leak())
            .collect()
    };
    let is_of =
        |group: &str, names: &[&str]| names.iter().any(|n| group == *n || group.starts_with("level") && group.ends_with(&format!("_{n}")));
    let is = |src: &str, layout: &str| split(&src.to_lowercase()).0 == layout;
    let mut trials: Vec<(&str, String)> = vec![];
    for l in &layouts {
        trials.push(("a new tile", without(&whole.groups, &|_, s| is(s, l))));
        for c in &cultures {
            let n = names(c);
            trials.push(("a tile new to a culture", without(&whole.groups, &|g, s| is(s, l) && is_of(g, &n))));
        }
    }
    for c in &cultures {
        let n = names(c);
        trials.push(("a new culture", without(&whole.groups, &|g, _| is_of(g, &n))));
        trials.push(("a culture without its second level", without(&whole.groups, &|g, _| g.starts_with("level2") && is_of(g, &n))));
    }

    let mut counts: BTreeMap<&str, (usize, usize, usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for (what, xml) in &trials {
        let less = whole.with(xml);
        let less_table = less.table(&battles, &placed);
        let gaps = less.gaps(&less_table);
        let c = counts.entry(what).or_default();
        c.0 += 1;
        let mut fill = vec![];
        for g in gaps.iter().filter(|g| g.owners.iter().any(|&o| table.peoples[o].starts)) {
            let Some(offer) = &g.offer else {
                c.2 += 1;
                continue;
            };
            c.1 += 1;
            *c.3.entry(format!("{:?}", offer.why)).or_default() += 1;
            fill.push((g, offer.layout.as_str()));
        }

        let file = UpgradesFile::parse(xml.as_bytes().to_vec()).expect("the file");
        let made = match less.filled(&file, &less_table, &fill) {
            Ok(f) => less.with(&f.text()).table(&battles, &placed),
            Err(e) => {
                wrong.push(format!("{what}: {e}"));
                continue;
            }
        };
        // Where a gap was filled, the tiles are the file's own again; nothing else changed.
        let filled: BTreeSet<(usize, usize)> =
            fill.iter().flat_map(|(g, _)| g.towns.iter().flat_map(|&t| g.owners.iter().map(move |&o| (t, o)))).collect();
        for (t, o, l) in made.changes(&table) {
            let (now, was) = (&made.towns[t].cells[o][l as usize - 1], &table.towns[t].cells[o][l as usize - 1]);
            // (Its first level's layout is offered for the others: where the file's changes with the level, it can't be told from it.)
            if table.towns[t].doubts(o).contains(&Doubt::Layout) && split(now.tile()).0 == split(table.towns[t].cells[o][0].tile()).0 {
                swapped.insert((t, o));
                continue;
            }
            if filled.contains(&(t, o)) && table.peoples[o].starts {
                wrong.push(format!(
                    "{what}: {} of {} at {l}, painted {}: {}, and the file had {}",
                    table.towns[t].settlement.region,
                    table.peoples[o].people.key,
                    told(&table.towns[t].painted),
                    told(now.tile()),
                    told(was.tile())
                ));
            }
        }
        // A people with groups of its own goes by its culture's new line until its own gap is filled: it is told as one.
        let told_of: BTreeSet<(usize, usize)> =
            gaps.iter().flat_map(|g| g.towns.iter().flat_map(|&t| g.owners.iter().map(move |&o| (t, o)))).collect();
        for (t, o, _) in made.changes(&less_table) {
            if !told_of.contains(&(t, o)) {
                wrong.push(format!("{what}: {} changes too", table.towns[t].settlement.region));
            }
        }
    }

    for (what, (n, offered, left, why)) in counts {
        println!("{what}: {n} times, {offered} offered {why:?}, {left} left to choose");
    }
    println!("{} settlements and peoples whose layout changes with the level in the file are offered the first level's", swapped.len());
    println!("{} wrong", wrong.len());
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for w in &wrong {
        *kinds.entry(w.clone()).or_default() += 1;
    }
    kinds.iter().take(most).for_each(|(w, n)| println!("    {n} x {w}"));
    std::process::exit(i32::from(!wrong.is_empty()));
}
