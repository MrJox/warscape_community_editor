//! Gate of the game lists on a game's data (docs/plans/launch_in_game_rework.md, phase 2): the units and factions are named, the
//! launch preset's factions have a general, the assault equipment and wall artillery of the in-game gates are listed, and a settlement
//! tile's walls are its upgrade groups and escalations. The import dialog's lists for a building have what the game's buildings use.
//!
//!   game_lists_check <game folder> [mod pack...]   (Attila; WCE_GAME picks another profile)

use std::path::PathBuf;

use wce_game_lists::{BuildingLists, GameLists, tile_upgrades};

use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(game) = args.next() else {
        eprintln!("game_lists_check <game folder> [mod pack...]");
        std::process::exit(2);
    };
    let profile = GameProfile::from_env().clone();
    let mut config = Config::new(PathBuf::from(game), profile.clone());
    config.mod_packs = Some(args.collect());
    let vfs = Vfs::mount(&config).expect("the game's packs");
    let t = std::time::Instant::now();
    let g = GameLists::load(&vfs);
    println!(
        "{} units ({} named), {} factions ({} named), {} with generals, {} equipment, {} wall artillery ({} factions) in {:.1} s",
        g.units.len(),
        g.units.iter().filter(|u| u.name != u.key).count(),
        g.factions.len(),
        g.factions.iter().filter(|f| f.name != f.key).count(),
        g.generals.len(),
        g.equipment.len(),
        g.wall_artillery.len(),
        g.wall_artillery_of_faction.len(),
        t.elapsed().as_secs_f64()
    );

    let mut failures = vec![];
    let mut check = |ok: bool, what: String| {
        println!("  {} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failures.push(what);
        }
    };

    let l = &profile.launch;
    for (faction, unit) in [(l.defender_faction, l.defender_unit), (l.attacker_faction, l.attacker_unit)] {
        check(g.units.iter().any(|u| u.key == unit), format!("{unit} is a unit, named {:?}", g.unit_name(unit)));
        check(
            g.general_of(faction).is_some(),
            format!("{faction} ({}) has a general: {:?} of {:?}", g.faction_name(faction), g.general_of(faction), g.generals.get(faction)),
        );
    }

    if profile.key == GameProfile::ATTILA.key {
        let b = BuildingLists::load(&vfs);
        check(b.sounds.iter().any(|s| s == "wood") && b.sounds.len() > 1, format!("a building's sounds: {:?}", b.sounds));
        check(!b.guns.is_empty(), format!("a building's guns: {:?}", b.guns));
        for key in ["battering_ram_heavy", "siege_tower_8m_medium", "siege_ladder_8m"] {
            let e = g.equipment.iter().find(|e| e.key == key);
            check(e.is_some(), format!("equipment {key} (gate G5e): {e:?}"));
        }

        let order: Vec<&str> = g.equipment.iter().map(|e| e.key.as_str()).collect();
        println!("  equipment in order: {order:?}");
        check(
            g.wall_artillery.iter().any(|a| a.key == "att_rom_onager_bastion"),
            "wall artillery att_rom_onager_bastion (gate G6)".to_owned(),
        );
        println!(
            "  {} wall artillery of {}: {:?}",
            l.defender_faction,
            l.defender_faction,
            g.wall_artillery_of_faction.get(l.defender_faction)
        );

        let xml = vfs.read(tile_upgrades::FILE).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let groups = tile_upgrades::parse(&xml);
        let location = "terrain/tiles/battle/settlement_western_cities/western_city_a";
        let of = tile_upgrades::groups_of(&groups, location);
        println!("  {} groups; western_city_a's: {of:?}", groups.len());
        check(
            of.iter().any(|g| g == "level1") && of.iter().any(|g| g == "level2"),
            "western_city_a has level1 and level2 (gates G0, G4b)".to_owned(),
        );
        let esc = tile_upgrades::escalations(&vfs, &format!("{location}/small"));
        check(esc == ["escalation1", "escalation2", "escalation3"], format!("western_city_a/small's escalations: {esc:?} (gate G3x)"));
    }

    if !failures.is_empty() {
        eprintln!("{} check(s) failed", failures.len());
        std::process::exit(1);
    }
}
