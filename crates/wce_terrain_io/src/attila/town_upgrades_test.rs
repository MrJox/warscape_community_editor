use wce_tile::battle_map::context::MapPlacement;
use wce_tile::battle_map::tile_db::{Tile, TileSet, Variation};

use super::*;

pub(crate) const XML: &str = r"<TILE_UPGRADES>
<UPGRADE_GROUP name='men'>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_a\minor' dst='terrain\tiles\battle\settlement_men\city_a\minor'/>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_b\minor' dst='terrain\tiles\battle\settlement_men\city_b\minor'/>
</UPGRADE_GROUP>
<UPGRADE_GROUP name='level2_men'>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_a\minor' dst='terrain/tiles/battle/Settlement_Men/city_b/small'/>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_b\minor' dst='terrain\tiles\battle\settlement_men\city_b\smal'/>
<UPGRADE src='terrain\tiles\battle\settlement_men\City_b\small' dst='terrain\tiles\battle\settlement_men\city_b\medium'/>
</UPGRADE_GROUP>
<UPGRADE_GROUP name='level2_men'>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_b\minor' dst='terrain\tiles\battle\settlement_men\city_b\small'/>
</UPGRADE_GROUP>
<UPGRADE_GROUP name='level1_elves'>
<UPGRADE src='settlement_men' dst='settlement_elves'/>
</UPGRADE_GROUP>
<UPGRADE_GROUP name='farm_elves'>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_a\gone' dst='terrain\tiles\battle\settlement_men\hall\small'/>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_a\minor' dst='terrain\tiles\battle\settlement_men\hall\small'/>
<UPGRADE src='terrain\tiles\battle\settlement_men\city_a\minor' dst='terrain\tiles\battle\settlement_men\city_b\small'/>
</UPGRADE_GROUP>
</TILE_UPGRADES>";

pub(crate) fn db() -> TileDatabase {
    let tile = |set: usize, location: &str, size: i32, variations: &[&str]| Tile {
        location: format!("terrain\\tiles\\battle\\{location}"),
        set: Some(set),
        width: size,
        height: size,
        colour: [0.0; 3],
        mask: vec![],
        random_rotatable: false,
        encampable: false,
        variations: variations.iter().map(|v| Variation { location: (*v).to_owned(), colour: [0.0; 3], barbarian: false }).collect(),
        links: vec![],
        link_targets: vec![],
        id: 0,
    };
    let set = |name: &str| TileSet { name: name.to_owned(), ..Default::default() };
    TileDatabase {
        sets: vec![set("settlement_men"), set("settlement_elves")],
        tiles: vec![
            tile(0, "settlement_men\\city_a", 8, &["minor", "small"]),
            tile(0, "settlement_men\\city_b", 8, &["minor", "small", "medium"]),
            tile(0, "settlement_men\\hall", 4, &["small"]),
            tile(1, "settlement_elves\\city_a", 8, &["minor"]),
        ],
        ..Default::default()
    }
}

pub(crate) fn people(key: &str) -> People {
    People { key: key.to_owned(), culture: format!("{key}_culture"), name: key.to_owned() }
}

pub(crate) const A: &str = "terrain\\tiles\\battle\\settlement_men\\city_a\\minor";
pub(crate) const B: &str = "terrain\\tiles\\battle\\settlement_men\\city_b\\minor";

#[test]
fn a_groups_level_is_a_share_rounded_up() {
    assert_eq!([1, 2, 3, 4, 5].map(|l| group_level(l, true)), [1, 1, 2, 2, 3]);
    assert_eq!([1, 2, 3, 4, 5].map(|l| group_level(l, false)), [1, 1, 1, 2, 2]);
}

#[test]
fn the_first_group_with_a_tile_wins() {
    let u = Upgrades::new(XML, &db());
    let of = |tile: &str, who: &str, level| u.resolve(tile, &Upgrades::asked(&people(who), level, false));
    let line = |o: &Outcome| o.hits[0].by.map(|at| u.group(at).upgrades[at.upgrade].line);

    // Its own group's; the target's case and slashes don't matter.
    assert_eq!((told(of(A, "men", 1).tile()), line(&of(A, "men", 1))), ("settlement_men\\city_a\\minor", Some(3)));
    assert_eq!((told(of(A, "men", 4).tile()), line(&of(A, "men", 4))), ("settlement_men\\city_b\\small", Some(7)));

    // A target that is no tile: the next group's, not that of a second group of the name.
    let o = of(B, "men", 4);
    assert_eq!((told(o.tile()), line(&o), o.passed.len()), ("settlement_men\\city_b\\minor", Some(4), 1));

    // By the set's name, where the other set has the tile; else it stays.
    assert_eq!(told(of(A, "elves", 1).tile()), "settlement_elves\\city_a\\minor");
    assert!(of(B, "elves", 1).stays() && of(B, "elves", 1).passed.is_empty());
    assert!(of(A, "orcs", 1).stays());

    // Two targets: the place chooses.
    assert_eq!(u.resolve(A, &["farm_elves".to_owned()]).hits.len(), 2);
}

#[test]
fn what_is_wrong_is_told_with_its_line() {
    let u = Upgrades::new(XML, &db());
    let battles = Battles { peoples: vec![people("men"), people("elves")], ..Default::default() };
    let found: Vec<(Kind, usize)> = u.problems(&battles).iter().map(|p| (p.kind, p.line)).collect();
    let want =
        [(Kind::NoTarget, 8), (Kind::Spelling, 9), (Kind::Footprint, 19), (Kind::NoSource, 18), (Kind::Again, 11), (Kind::Unasked, 17)];
    assert_eq!(found, want);
}

#[test]
fn a_town_that_changes_its_layout_is_doubted() {
    let u = Upgrades::new(XML, &db());
    let placement = |v: &str| MapPlacement {
        location: "terrain\\tiles\\battle\\settlement_men\\city_a".into(),
        variation: v.into(),
        w: 8,
        h: 8,
        x: 10,
        y: 10,
        ..Default::default()
    };
    let placed = PlacedMap { width: 100, height: 100, placements: vec![placement("minor")], ..Default::default() };
    let town = Settlement { region: "r".to_owned(), places: vec![(14.0, 14.0)], people: "men".to_owned(), top: 4, ..Default::default() };
    let battles = Battles { settlements: vec![town], peoples: vec![people("elves"), people("men")], ..Default::default() };
    let t = u.table(&battles, &placed);
    assert_eq!((t.peoples[0].people.key.as_str(), t.owners(false).count(), t.owners(true).count()), ("men", 1, 2));
    assert_eq!(t.towns[0].doubts(0), [Doubt::Layout]);
    assert_eq!(t.towns[0].doubts(1), [Doubt::Stays, Doubt::Layout]);
    let tiles = t.tiles(false);
    assert_eq!((told(&tiles[0].0), tiles[0].1.len()), ("settlement_men\\city_a\\minor", 3));
}
