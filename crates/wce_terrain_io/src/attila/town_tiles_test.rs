use wce_tile::battle_map::tile_db::{Link, Tile, TileSet, Variation};

use super::*;

const LAND: Rgb = [1, 1, 1];
const WOOD: Rgb = [2, 2, 2];
const RIVER: Rgb = [3, 3, 3];
const SEA: Rgb = [0, 0, 102];
const SHORE: Rgb = [255, 255, 0];

fn set(name: &str, colour: Rgb) -> TileSet {
    TileSet { name: name.to_owned(), colour: colour.map(f32::from), ..Default::default() }
}

/// Two peoples' towns, the first's ports; each with two tiles, `minor` and `small`.
fn database() -> TileDatabase {
    let sets = vec![
        set("settlement_a_cities", [9, 0, 0]),
        set("settlement_a_ports", [9, 1, 0]),
        set("settlement_b_cities", [9, 2, 0]),
        set("settlement_b_ports", [9, 3, 0]),
        set("sea", SEA),
        set("sea_coast", SHORE),
        set("river", RIVER),
    ];
    let mut tiles = vec![];
    for (s, name) in ["a_city", "a_port", "b_city", "b_port"].iter().enumerate() {
        for (k, letter) in ["a", "b"].iter().enumerate() {
            let size =
                |n: &str, v: u8| Variation { location: n.to_owned(), colour: [s as f32 + 10.0, k as f32, f32::from(v)], barbarian: false };
            tiles.push(Tile {
                location: format!("terrain\\tiles\\battle\\{}\\{name}_{letter}", sets[s].name),
                set: Some(s),
                width: 8,
                height: 8,
                variations: vec![size("minor", 1), size("small", 2)],
                ..Default::default()
            });
        }
    }
    TileDatabase { sets, tiles, ..Default::default() }
}

fn town(people: &str, x: f64, port: bool, capital: bool) -> Settlement {
    let places = if port { vec![(x, 50.0), (x, 52.0)] } else { vec![(x, 50.0)] };
    Settlement { region: format!("{people}{x}"), people: people.to_owned(), places, capital, ..Default::default() }
}

#[test]
fn a_tile_is_what_the_owner_s_people_and_the_like_have() {
    let db = database();
    let p = |tile, variation| Some(Pick { tile, variation });
    let towns = [
        town("a", 10.0, false, true),
        town("a", 20.0, false, false),
        town("a", 30.0, false, false),
        town("a", 200.0, false, false),
        town("b", 40.0, false, false),
        // Asked for: the first's town, the second's port (it has none yet), one of nobody's, a capital.
        town("a", 31.0, false, false),
        town("b", 45.0, true, false),
        town("", 41.0, false, false),
        town("a", 199.0, false, true),
    ];
    let tiles = [p(0, 1), p(1, 0), p(0, 0), p(1, 0), p(4, 0), None, None, None, None];
    let name = |i: usize| suggest(&db, &towns, &tiles, i, false).map(|p| (p.tile_name(&db), p.size(&db)));
    // Its neighbour at 30 has the other.
    assert_eq!(name(5), Some(("a_city_b", "minor")));
    assert_eq!(name(6), Some(("b_port_a", "minor")));
    assert_eq!(name(7), Some(("b_city_b", "minor")));
    assert_eq!(name(8), Some(("a_city_a", "small")));
    // One of theirs with a river through it, where there is one.
    let mut db = db.clone();
    db.tiles[0].links = vec![Link { set: Some(6), x: 3, y: -1, test: LinkTest::Equals, is_entry: false }];
    let river = |on| suggest(&db, &towns, &tiles, 5, on).map(|p| p.tile_name(&db));
    assert_eq!((river(true), river(false)), (Some("a_city_a"), Some("a_city_b")));
    assert_eq!(suggest(&TileDatabase::default(), &towns, &[None; 9], 5, false), None);
}

/// A map of 200 by 200 cells: the coast runs west to east at y 100 (two cells of it), the sea in the north; a river at x 50.
fn cell(x: i32, y: i32) -> Rgb {
    match (x, y) {
        (_, ..100) => SEA,
        (_, 100..102) => SHORE,
        (50..52, _) => RIVER,
        (_, 150..) => WOOD,
        _ => LAND,
    }
}

fn check<T>(cell: &dyn Fn(i32, i32) -> Rgb, taken: &[Cell], f: impl FnOnce(&Ground) -> T) -> T {
    let (db, plain, taken) = (database(), HashSet::from([LAND, WOOD]), taken.iter().copied().collect());
    f(&Ground::new(&db, (200, 200), cell, &plain, &taken, 32).expect("a sea and a coast"))
}

#[test]
fn a_town_goes_by_its_place_off_rivers_and_other_towns() {
    check(&cell, &[], |g| {
        let site = |x, y| g.town((x, y), false).expect("room");
        assert_eq!(site(120.0, 130.0), Site { at: (116, 126), lie: Lie::Dry, covers: 0 });
        // A river's bank is not its place, by a cell.
        assert_eq!(site(53.0, 130.0), Site { at: (53, 126), lie: Lie::Dry, covers: 0 });
        assert!(g.on_river((52.0, 130.0)) && !g.on_river((57.0, 130.0)));
        assert_eq!(g.town((53.0, 130.0), true), Ok(Site { at: (47, 126), lie: Lie::River { south: true }, covers: 0 }));
        let told = g.town((70.0, 130.0), true).expect_err("no river");
        assert!(told.contains("cell 51, 130"), "{told}");
        // The generator's border.
        assert_eq!(site(120.0, 173.0).at, (116, 164));
        assert!(g.town((120.0, 185.0), false).is_err());
    });
    let other: Vec<Cell> = (126..134).flat_map(|y| (116..124).map(move |x| (x, y))).collect();
    check(&cell, &other, |g| {
        assert_eq!(g.town((121.0, 130.0), false).expect("room").at, (124, 126));
    });
}

#[test]
fn a_port_goes_on_a_straight_coast_facing_the_sea() {
    let site = Site { at: (116, 96), lie: Lie::Coast(Facing::North), covers: 0 };
    check(&cell, &[], |g| {
        assert_eq!(g.port((120.0, 102.0)), Ok(site));
        let told = g.port((120.0, 115.0)).expect_err("too far");
        assert!(told.contains("cell 120, 100"), "{told}");
    });

    // Every way round: the map turned.
    let ways: [(Facing, &dyn Fn(i32, i32) -> Rgb, (f64, f64), Cell); 3] = [
        (Facing::South, &|x, y| cell(x, 199 - y), (120.0, 98.0), (116, 96)),
        (Facing::West, &|x, y| cell(y, x), (102.0, 120.0), (96, 116)),
        (Facing::East, &|x, y| cell(y, 199 - x), (98.0, 120.0), (96, 116)),
    ];
    for (facing, map, place, at) in ways {
        check(map, &[], |g| assert_eq!(g.port(place), Ok(Site { at, lie: Lie::Coast(facing), covers: 0 })));
    }
}

#[test]
fn a_cut_ground_tile_is_painted_over_and_a_piece_is_left_whole() {
    const SWAMP: Rgb = [7, 7, 7];
    const CLIFF: Rgb = [8, 8, 8];
    let mut db = database();
    db.sets.extend([set("swamp", SWAMP), set("cliff", CLIFF)]);
    let of =
        |location: &str, set, side| Tile { location: location.to_owned(), set: Some(set), width: side, height: side, ..Default::default() };
    db.tiles.extend([of("swamp_4", 7, 4), of("cliff_20", 8, 20)]);
    // The cliff has but a corner of its box, by the swamp.
    let map = |x: i32, y: i32| match (x, y) {
        (122..126, 126..130) => SWAMP,
        (140..150, 110..120) => CLIFF,
        (60..68, 126..134) => [10, 0, 1],
        _ => cell(x, y),
    };
    let tile = |location: &str, x, y, side| MapPlacement { location: location.into(), x, y, w: side, h: side, ..Default::default() };
    let town = db.tiles[0].location.clone();
    let placements = vec![tile("swamp_4", 122, 126, 4), tile("cliff_20", 130, 110, 20), tile(&town, 60, 126, 8), tile("swamp_4", 0, 0, 1)];
    let pieces = Pieces::of(&db, &PlacedMap { width: 200, height: 200, placements, ..Default::default() }, &map);
    assert_eq!((pieces.kept.len(), pieces.small.len()), (100 + 64, 1));
    assert!(pieces.kept.contains(&(140, 110)) && !pieces.kept.contains(&(139, 110)) && pieces.kept.contains(&(60, 126)));

    let out = check(&map, &[], |g| g.trimmed(&pieces.small, (116, 126)));
    assert_eq!(out.len(), 8);
    assert!(out.iter().all(|(c, v)| (124..126).contains(&c.0) && (126..130).contains(&c.1) && *v == LAND));
    assert!(check(&map, &[], |g| g.trimmed(&pieces.small, (126, 126))).is_empty());
}

#[test]
fn a_tile_taken_away_leaves_its_surroundings_ground() {
    let with_port = |x: i32, y: i32| if (116..124).contains(&x) && (96..104).contains(&y) { [10, 0, 1] } else { cell(x, y) };
    let out = check(&with_port, &[], |g| g.cleared((116, 96)));
    assert_eq!(out.len(), 64);
    assert!(out.iter().all(|(c, v)| *v == cell(c.0, c.1)));

    let on_river = |x: i32, y: i32| if (47..55).contains(&x) && (120..128).contains(&y) { [10, 0, 1] } else { cell(x, y) };
    let out = check(&on_river, &[], |g| g.cleared((47, 120)));
    assert!(out.len() == 64 && out.iter().all(|(c, v)| *v == cell(c.0, c.1)));

    let with_town = |x: i32, y: i32| if (52..60).contains(&x) && (145..153).contains(&y) { [10, 0, 1] } else { cell(x, y) };
    let out = check(&with_town, &[], |g| g.cleared((52, 145)));
    // Not the river beside it.
    assert_eq!((out.len(), out[&(52, 146)], out[&(59, 152)]), (64, LAND, WOOD));
    assert!(out.values().all(|v| [LAND, WOOD].contains(v)));
}

#[test]
fn the_ground_is_level_under_a_tile_and_goes_back_in_two_cells() {
    assert_eq!(
        [(0.0, 0.0), (8.0, 8.0), (4.0, 9.0), (4.0, 10.0), (-2.0, 3.0)].map(|(x, y)| levelled(x, y, Lie::Dry)),
        [1.0, 1.0, 0.5, 0.0, 0.0]
    );
    // A port looking east: level at the sea, not at the land's edge behind.
    let port = |x, y| levelled(x, y, Lie::Coast(Facing::East));
    assert_eq!([port(8.0, 0.0), port(4.0, 8.0), port(1.0, 4.0), port(0.0, 4.0)], [1.0, 1.0, 1.0, 0.5]);
}
