use super::*;
use crate::battle_map::tile_db::{LinkTest, Tile, TileSet, Variation};
use crate::battle_map::{fill_list, repair_list};

const PLAIN: [u8; 3] = [10, 200, 10];
const WOOD: [u8; 3] = [0, 90, 0];
const ROAD: [u8; 3] = [200, 200, 0];

fn set(name: &str, colour: [u8; 3], i: u32) -> TileSet {
    TileSet {
        name: name.to_owned(),
        colour: colour.map(f32::from),
        link_as_set: String::new(),
        linking_tile: String::new(),
        shared_geometry: String::new(),
        also_place_tile_set: String::new(),
        id: SET_BIT | i,
    }
}

fn tile(location: &str, set: usize, size: i32, variations: usize) -> Tile {
    Tile {
        location: location.to_owned(),
        set: Some(set),
        width: size,
        height: size,
        colour: [-1.0; 3],
        mask: vec![],
        random_rotatable: true,
        encampable: false,
        variations: (0..variations).map(|v| Variation { location: format!("v{v}"), colour: [-1.0; 3], barbarian: false }).collect(),
        links: vec![],
        link_targets: vec![],
        id: 0,
    }
}

/// Plains and woods of 1 x 1 and 2 x 2 tiles, and roads: a straight, for a road to its north and south, and a lone piece.
fn database() -> TileDatabase {
    let db = TileDatabase { sets: vec![set("plains", PLAIN, 1), set("woods", WOOD, 2), set("roads", ROAD, 3)], ..Default::default() };
    let mut straight = tile("road_a", 2, 1, 1);
    straight.links =
        [-1, 1].map(|y| crate::battle_map::tile_db::Link { set: Some(2), x: 0, y, test: LinkTest::Equals, is_entry: false }).to_vec();
    db.with_tiles(vec![tile("plains_1", 0, 1, 5), tile("plains_2", 0, 2, 5), tile("woods_1", 1, 1, 5), straight, tile("road_b", 2, 1, 1)])
}

const W: u32 = 40;
const H: u32 = 30;

fn images(cells: &[[u8; 3]]) -> MapImages<'_> {
    MapImages { width: W, height: H, tile_map: cells, climate_map: None, explicit_tiles: None, lf: None, lf_u16: None, campaign: false }
}

/// The names and places of a list's placements.
fn placed(l: &TileList) -> std::collections::BTreeSet<(i16, i16, String, u16)> {
    l.placements.iter().map(|p| (p.x, p.y, l.names[p.name].clone(), p.flags)).collect()
}

#[test]
fn placements_the_images_allow_come_back_the_same() {
    let (db, mut cells) = (database(), vec![PLAIN; (W * H) as usize]);
    for y in 5..20 {
        cells[(y * W + 12) as usize] = ROAD;
    }

    let (full, messages) = fill_list(&db, &images(&cells), None);
    assert!(messages.is_empty());
    assert_eq!(repair_list(&db, &images(&cells), None, &full, &[]), (full, vec![]));
}

#[test]
fn a_painted_cell_changes_the_tiles_at_it_alone() {
    let (db, mut cells) = (database(), vec![PLAIN; (W * H) as usize]);
    let (full, _) = fill_list(&db, &images(&cells), None);
    let at = (15 * W + 20) as usize;
    cells[at] = WOOD;
    let (made, messages) = repair_list(&db, &images(&cells), None, &full, &[at]);
    assert!(messages.is_empty());
    let (a, b) = (placed(&full), placed(&made));
    assert!(b.iter().any(|p| (p.0, p.1) == (20, 15) && p.2.starts_with("woods_1")));
    for p in a.symmetric_difference(&b) {
        assert!((18..=21).contains(&p.0) && (13..=16).contains(&p.1), "{p:?} is not at the painted cell");
    }

    // The full fill of the same images places many others.
    let (again, _) = fill_list(&db, &images(&cells), None);
    assert!(placed(&again).symmetric_difference(&a).count() > 100);
    // And a repair of the repaired one changes nothing.
    assert_eq!(repair_list(&db, &images(&cells), None, &made, &[]).0, made);
}

#[test]
fn a_black_cell_loses_its_tile_and_a_cell_nothing_fits_says_so() {
    let (db, mut cells) = (database(), vec![PLAIN; (W * H) as usize]);
    let (full, _) = fill_list(&db, &images(&cells), None);
    cells[(3 * W + 3) as usize] = [0; 3];
    let (made, messages) = repair_list(&db, &images(&cells), None, &full, &[]);
    assert!(messages.is_empty());
    let covers = |l: &TileList, x: i32, y: i32| {
        l.placements.iter().any(|p| {
            let size = if l.names[p.name].starts_with("plains_2") { 2 } else { 1 };
            (0..size).contains(&(x - i32::from(p.x))) && (0..size).contains(&(y - i32::from(p.y)))
        })
    };
    for y in 0..H as i32 {
        for x in 0..W as i32 {
            assert_eq!(covers(&made, x, y), (x, y) != (3, 3), "{x} {y}");
        }
    }
}

#[test]
fn a_road_painted_on_joins_the_one_beside_it() {
    let (db, mut cells) = (database(), vec![PLAIN; (W * H) as usize]);
    for y in 5..10 {
        cells[(y * W + 12) as usize] = ROAD;
    }

    let (full, _) = fill_list(&db, &images(&cells), None);
    let at = (10 * W + 12) as usize;
    cells[at] = ROAD;
    let (made, messages) = repair_list(&db, &images(&cells), None, &full, &[at]);
    assert!(messages.is_empty());
    let name = |l: &TileList, y: i16| l.placements.iter().find(|p| (p.x, p.y) == (12, y)).map(|p| l.names[p.name].clone());
    // The road's old end, a lone piece, links on both sides now.
    assert_eq!((name(&full, 9), name(&made, 9)), (Some("road_b\\v0".to_owned()), Some("road_a\\v0".to_owned())));
}

#[test]
fn an_explicit_line_is_placed_and_kept() {
    let (db, cells) = (database(), vec![PLAIN; (W * H) as usize]);
    let (full, _) = fill_list(&db, &images(&cells), None);
    let mut with = images(&cells);
    with.explicit_tiles = Some("7,8,woods_1\\v3,90\n");
    let (made, messages) = repair_list(&db, &with, None, &full, &[]);
    assert!(messages.is_empty());
    let there = |l: &TileList| l.placements.iter().find(|p| (p.x, p.y) == (7, 8)).map(|p| (l.names[p.name].clone(), p.flags & 0xf0));
    assert_eq!(there(&made), Some(("woods_1\\v3".to_owned(), 0x20)));
    assert_eq!(repair_list(&db, &with, None, &made, &[]).0, made);
    // Without its line the map's image no longer allows it.
    let (back, _) = repair_list(&db, &images(&cells), None, &made, &[]);
    assert!(there(&back).is_none_or(|t| t.0.starts_with("plains")));
}

#[test]
fn a_repair_at_the_edit_is_the_whole_maps() {
    use crate::battle_map::placed_cells::change_between;
    use crate::battle_map::{bare_cells, repair_at, repair_shipped};

    const W: u32 = 200;
    const H: u32 = 150;
    let db = database();
    let mut cells = vec![PLAIN; (W * H) as usize];
    for y in 20..90 {
        cells[(y * W + 60) as usize] = ROAD;
    }
    let of = |cells: &[[u8; 3]], f: &mut dyn FnMut(&MapImages)| {
        f(&MapImages {
            width: W,
            height: H,
            tile_map: cells,
            climate_map: None,
            explicit_tiles: Some("150,100,woods_1\\v3,90\n"),
            lf: None,
            lf_u16: None,
            campaign: false,
        });
    };
    let mut list = TileList::default();
    of(&cells, &mut |i| list = fill_list(&db, i, None).0);

    // The middle, the map's corners and edges, and beside the road and the explicit tile.
    for (k, (x, y, side)) in
        [(100, 70, 3), (0, 0, 2), (199, 149, 1), (61, 40, 4), (149, 99, 1), (60, 90, 1), (120, 0, 6)].into_iter().enumerate()
    {
        let colour = [WOOD, ROAD, [0; 3], [7, 7, 7]][k % 4];
        let mut changed = vec![];
        for c in (y..(y + side).min(H)).flat_map(|y| (x..(x + side).min(W)).map(move |x| (y * W + x) as usize)) {
            if cells[c] != colour {
                cells[c] = colour;
                changed.push(c);
            }
        }

        of(&cells, &mut |i| {
            let (whole, messages) = repair_shipped(&db, i, None, &list, &changed);
            let at = repair_at(&db, i, None, &list, &changed, &[], true).expect("a small edit");
            assert_eq!(at.list, whole, "edit {k}");
            assert_eq!(change_between(&list, &whole).as_ref(), Some(&at.change), "edit {k}");
            assert_eq!(messages.len(), bare_cells(&db, i, &whole).len());
            // A kit map's: the same tiles, in the list's order.
            let kit = repair_at(&db, i, None, &list, &changed, &[], false).expect("a small edit");
            assert_eq!(placed(&kit.list), placed(&repair_list(&db, i, None, &list, &changed).0), "edit {k}");
            assert!(!at.change.added.is_empty() || !at.change.gone.is_empty());
            // Undone: the change the other way round.
            let back = change_between(&at.list, &list).expect("the same but for the change");
            assert_eq!((back.gone, back.added), (at.change.added, at.change.gone));
            list = whole;
        });
    }
}
