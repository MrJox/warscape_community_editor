use std::sync::Arc;

use wce_tile::battle_map::context::MapPlacement;
use wce_tile::battle_map::tile_db::{TileSet, Variation};

use super::*;

fn database() -> TileDatabase {
    let of = [
        ("mod_settlement_elven_cities", "city_a", 8, &["minor", "small", "custom"][..]),
        ("mod_settlement_elven_ports", "port_a", 8, &["minor"][..]),
        ("sea_coast_landing", "one", 2, &["aa"][..]),
        ("river_ford", "one", 2, &["aa"][..]),
        ("terrain_plains", "8x8", 8, &["aa", "ab"][..]),
        ("terrain_rugged_hills", "4x4", 4, &["aa", "ab"][..]),
        ("terrain_marsh", "8x8", 8, &["aa"][..]),
        ("atlantic_mountains", "big", 16, &["aa"][..]),
    ];
    let sets = of.iter().map(|s| TileSet { name: s.0.to_owned(), ..Default::default() }).collect();
    let tiles = of.iter().enumerate().map(|(i, &(set, tile, size, variations))| Tile {
        location: format!("terrain\\tiles\\battle\\{set}\\{tile}"),
        set: Some(i),
        width: size,
        height: size,
        variations: variations.iter().map(|v| Variation { location: (*v).to_owned(), colour: [0.0; 3], barbarian: false }).collect(),
        ..Default::default()
    });
    TileDatabase { tiles: tiles.collect(), sets, ..Default::default() }
}

/// All but one of the hills' variations.
fn ambush(v: &str) -> bool {
    v != "terrain_rugged_hills/4x4/ab"
}

#[test]
fn rules_of_our_own_come_from_the_database() {
    let f = built_in(&database(), &ambush);
    let s = f.spec();
    assert_eq!((s.types.len(), s.map_border_for_outfield, s.delete_invalid), (TYPES.len(), 32, true));
    let (city, port) = ("mod_settlement_elven_cities/city_a", "mod_settlement_elven_ports/port_a/minor");
    let minor = format!("{city}/minor");
    assert_eq!(f.words("settlement_standard", List::Infield), [minor.clone(), format!("{city}/small"), port.to_owned()]);
    assert_eq!(f.words("settlement_unfortified", List::Infield), [minor, port.to_owned()]);
    assert_eq!(f.words("port_assault", List::Infield), [port]);
    assert_eq!(f.words("unfortified_port", List::Infield), [port]);
    // Not on a marsh, nor where a variation has no ambush zones.
    assert_eq!(f.words("land_ambush", List::Infield), ["terrain_plains/8x8"]);
    assert_eq!(f.words("land_bridge", List::Deployment), ["river_ford"]);
    assert!(f.words("coastal_battle", List::Restriction).contains(&"atlantic_mountains".to_owned()));
    let coast = s.types.iter().find(|t| t.name == "coastal_battle").and_then(|t| t.deployment.clone()).unwrap();
    assert!(coast.split && coast.category == "Coast");
}

const FILE: &str = "\u{feff}<?xml version=\"1.0\"?>\r\n<root>\r\n  <global \r\n    delete_invalid=\"true\"\r\n  />\r\n  <bca type=\"land_bridge\" \
                    boundary=\"1\">\r\n    <infield>\r\n\triver_ford\r\n\t<!-- of stone -->\r\n\triver_crossing  \r\n\r\n    </infield>\r\n  </bca>\r\n  \
                    <bca type=\"settlement_standard\" boundary=\"1\">\r\n  </bca>\r\n</root>\r\n";

#[test]
fn an_edit_touches_nothing_else_and_undone_by_hand_is_the_file_as_it_was() {
    let mut f = RulesFile::parse(FILE.as_bytes().to_vec()).unwrap();
    assert_eq!(f.save(), FILE.as_bytes());
    assert_eq!(f.words("land_bridge", List::Infield), ["river_ford", "river_crossing"]);
    let new = vec!["a_bridge/2x2".to_owned(), "river_ford".to_owned()];
    assert_eq!(f.add("land_bridge", List::Infield, &new), Ok(1));
    let text = String::from_utf8(f.save()).unwrap();
    assert_eq!(text, FILE.replace("\triver_crossing  \r\n", "\triver_crossing\r\n\ta_bridge/2x2  \r\n"));
    assert_eq!(f.remove("land_bridge", List::Infield, &["river_crossing".to_owned()]), Ok(1));
    assert_eq!(f.words("land_bridge", List::Infield), ["river_ford", "a_bridge/2x2"]);
    assert_eq!(String::from_utf8(f.save()).unwrap(), FILE.replace("\triver_crossing  \r\n", "\ta_bridge/2x2  \r\n"));
    assert!(f.add("land_bridge", List::Infield, &["two words".to_owned()]).is_err());

    f.set("land_bridge", false, "boundary", "3").unwrap();
    f.set_global("map_border_for_outfield", "16").unwrap();
    f.set_zones("land_bridge", Some("River")).unwrap();
    f.add("land_bridge", List::Deployment, &["river".to_owned()]).unwrap();
    f.add_type("land_ambush", 2).unwrap();
    f.add("land_ambush", List::Infield, &["dunes/4x4".to_owned()]).unwrap();
    let s = f.spec();
    let t = &s.types[0];
    assert_eq!((t.boundary, s.map_border_for_outfield), (3, 16));
    assert!(t.deployment.as_ref().is_some_and(|d| d.category == "River" && d.restriction.contains("river")));
    assert!(s.types[2].infield.contains("dunes/4x4"));
    f.set_zones("land_bridge", None).unwrap();
    assert!(f.spec().types[0].deployment.is_none());
    assert!(String::from_utf8(f.save()).unwrap().contains("<!-- of stone -->"));
}

#[test]
fn a_mod_s_settlements_are_told_of_and_added() {
    let db = database();
    let at = |set: &str, tile: &str, v: &str, x: i32| MapPlacement {
        location: Arc::from(format!("terrain\\tiles\\battle\\{set}\\{tile}")),
        variation: Arc::from(v),
        x,
        w: 8,
        h: 8,
        ..Default::default()
    };
    let placements = vec![at("mod_settlement_elven_cities", "city_a", "small", 0), at("terrain_plains", "8x8", "aa", 8)];
    let placed = PlacedMap { width: 40, height: 40, placements, ..Default::default() };
    let mut f = RulesFile::parse(FILE.as_bytes().to_vec()).unwrap();
    let sets = unnamed(&f.spec(), &db, &placed);
    assert_eq!(sets, ["mod_settlement_elven_cities"]);
    // Its two tiles made on, and kept from the bridges.
    assert_eq!(f.complete(&db, &ambush, &sets), Ok(3));
    assert_eq!(f.words("land_bridge", List::Restriction), sets);
    assert_eq!(unnamed(&f.spec(), &db, &placed), Vec::<String>::new());
    assert_eq!(f.complete(&db, &ambush, &sets), Ok(0));
    assert_eq!(unnamed(&built_in(&db, &ambush).spec(), &db, &placed), Vec::<String>::new());
}
