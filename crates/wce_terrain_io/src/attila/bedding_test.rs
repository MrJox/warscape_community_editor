use std::sync::Arc;

use wce_tile::battle_map::tile_db::{Link, LinkTest, Tile, TileSet};

use super::*;

/// The sets, each with a tile of its size; the river's goes west to east.
const SETS: [(&str, i32); 9] = [
    ("settlement_a_cities", 8),
    ("settlement_a_ports", 8),
    ("sea", 1),
    ("sea_coast", 2),
    ("river_ford", 2),
    ("a_swamp", 1),
    ("river", 2),
    ("river_mouth", 2),
    ("land", 1),
];
const SIZE: i32 = 40;
const STEP: i32 = 4;

fn database() -> TileDatabase {
    let sets = SETS.iter().map(|(n, _)| TileSet { name: (*n).to_owned(), ..Default::default() }).collect();
    let river = SETS.iter().position(|s| s.0 == "river");
    let link = |x: i32| Link { set: river, x, y: 0, test: LinkTest::Equals, is_entry: false };
    let tiles = SETS.iter().enumerate().map(|(i, &(n, size))| Tile {
        location: location(n),
        set: Some(i),
        width: size,
        height: size,
        links: if n.starts_with("river") { vec![link(-1), link(2)] } else { vec![] },
        ..Default::default()
    });
    TileDatabase { tiles: tiles.collect(), sets, ..Default::default() }
}

fn location(set: &str) -> String {
    format!("terrain\\tiles\\battle\\{set}\\one")
}

fn map(tiles: &[(&str, i32, i32)]) -> PlacedMap {
    let placements = tiles.iter().map(|&(set, x, y)| {
        let size = SETS.iter().find(|s| s.0 == set).unwrap().1;
        MapPlacement { location: Arc::from(location(set)), x, y, w: size, h: size, rotation: 0x10, ..Default::default() }
    });
    PlacedMap { width: SIZE as u32, height: SIZE as u32, placements: placements.collect(), ..Default::default() }
}

fn raw(metres: f64) -> u16 {
    ((metres + 20.0) * 65535.0 / 3000.0).round() as u16
}

fn field(metres: impl Fn(i32, i32) -> f64) -> PagedU16 {
    let n = SIZE * STEP;
    let rows: Vec<u8> = (0..n * n).flat_map(|i| raw(metres(i % n, i / n)).to_le_bytes()).collect();
    PagedU16::from_le_rows(n as u32, n as u32, &rows)
}

fn metres(f: &PagedU16, x: i32, y: i32) -> f64 {
    f64::from(f.at(x as u32, y as u32)) * 3000.0 / 65535.0 - 20.0
}

/// What is found, by kind and place; after it is put right, nothing that can be is.
fn bed(tiles: &[(&str, i32, i32)], f: &mut PagedU16) -> Vec<Bed> {
    let (db, placed) = (database(), map(tiles));
    let found = Beds::find(&db, &placed, f, &[]);
    found.apply(|_| true, f, &mut LfStroke::default());
    let again = Beds::find(&db, &placed, f, &[]).list;
    assert!(again.iter().all(|b| !b.left.is_empty()), "{again:?}");
    found.list
}

#[test]
fn a_settlement_is_level_to_its_edge_and_the_land_about_it_goes_back() {
    let mut f = field(|x, _| f64::from(x));
    let found = bed(&[("settlement_a_cities", 10, 10)], &mut f);
    assert_eq!((found.len(), found[0].kind, found[0].cells), (1, Kind::Settlement, [10, 10, 18, 18]));
    assert!((found[0].to - 56.0).abs() < 0.1 && (found[0].off - 16.0).abs() < 0.1, "{found:?}");
    for (x, y) in [(40, 40), (72, 72), (56, 50)] {
        assert!((metres(&f, x, y) - 56.0).abs() < 0.1);
    }
    let beside = metres(&f, 76, 56);
    assert!(beside > 57.0 && beside < 75.0, "{beside}");
    assert!((metres(&f, 80, 56) - 80.0).abs() < 0.1 && (metres(&f, 31, 56) - 31.0).abs() < 0.1);
    // Level already: nothing.
    assert_eq!(bed(&[("settlement_a_cities", 10, 10)], &mut field(|_, _| 30.0)), []);
}

/// Sea over the first ten rows of cells.
fn sea() -> Vec<(&'static str, i32, i32)> {
    (0..10).flat_map(|y| (0..SIZE).map(move |x| ("sea", x, y))).collect()
}

#[test]
fn shores_and_ports_go_to_the_game_s_heights() {
    let mut tiles = sea();
    tiles.extend([("sea_coast", 4, 10), ("settlement_a_ports", 16, 10)]);
    let ground = |_, y| if y < 40 { -20.0 } else { 12.0 };
    let mut f = field(ground);
    let found = bed(&tiles, &mut f);
    assert_eq!(found.iter().map(|b| b.kind).collect::<Vec<_>>(), [Kind::Port, Kind::Beach]);
    assert!((metres(&f, 20, 42) - BEACH).abs() < 0.05);
    assert!((metres(&f, 80, 56) - PORT).abs() < 0.05);
    // The sea's floor isn't touched.
    assert!((metres(&f, 80, 38) + 20.0).abs() < 0.05);
    // A lake painted with the sea's tiles, high up: its shore is its own.
    assert_eq!(bed(&tiles, &mut field(move |x, y| ground(x, y) + 600.0)), []);
}

#[test]
fn a_ford_is_level_about_its_middle() {
    let mut f = field(|x, _| f64::from(x) * 2.0);
    let found = bed(&[("river_ford", 10, 10)], &mut f);
    assert_eq!((found.len(), found[0].kind), (1, Kind::Ford));
    assert!((metres(&f, 42, 44) - found[0].to).abs() < 0.1 && (metres(&f, 46, 44) - found[0].to).abs() < 0.1);
}

#[test]
fn a_swamp_is_level_unless_it_goes_up_a_hill() {
    let swamp: Vec<_> = (10..16).flat_map(|y| (10..16).map(move |x| ("a_swamp", x, y))).collect();
    let found = bed(&swamp, &mut field(|x, _| f64::from(x) * 0.3));
    assert_eq!((found.len(), found[0].cells, found[0].left), (1, [10, 10, 16, 16], ""));
    let mut f = field(|x, _| f64::from(x) * 3.0);
    assert_eq!(bed(&swamp, &mut f)[0].left, UNEVEN);
    assert!((metres(&f, 45, 50) - 135.0).abs() < 0.1);
}

#[test]
fn a_river_is_told_of_where_it_climbs_to_its_mouth() {
    // It ends in the west; between x 14 and 20 its bed goes up on the way there.
    let mut tiles = vec![("river_mouth", 4, 20)];
    tiles.extend((3..15).map(|k| ("river", k * 2, 20)));
    let ground = |x: i32, _| f64::from(x) * 0.5 + if x < 64 { 30.0 } else { 0.0 };
    let climbs: Vec<_> = bed(&tiles, &mut field(ground)).into_iter().filter(|b| b.kind == Kind::River).collect();
    assert_eq!(climbs.len(), 1, "{climbs:?}");
    assert!(climbs[0].cells[0] <= 16 && climbs[0].cells[2] >= 16 && (climbs[0].off - 26.0).abs() < 1.0, "{climbs:?}");
    assert_eq!(bed(&tiles, &mut field(|x, _| f64::from(x) * 0.5)).iter().filter(|b| b.kind == Kind::River).count(), 0);
}
