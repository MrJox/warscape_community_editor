use super::super::fill::MapImages;
use super::super::repair_shipped;
use super::super::tile_db::{Climate, Tile, TileSet, Variation};
use super::*;

fn set(name: &str, colour: [f32; 3], shared_geometry: &str) -> TileSet {
    TileSet {
        name: name.to_owned(),
        colour,
        link_as_set: String::new(),
        linking_tile: String::new(),
        shared_geometry: shared_geometry.to_owned(),
        also_place_tile_set: String::new(),
        id: 0,
    }
}

fn tile(location: &str, set: usize, size: i32) -> Tile {
    Tile {
        location: location.to_owned(),
        set: Some(set),
        width: size,
        height: size,
        colour: [0.0; 3],
        mask: vec![],
        random_rotatable: false,
        encampable: false,
        variations: vec![Variation { location: "aa".to_owned(), colour: [0.0; 3], barbarian: false }],
        links: vec![],
        link_targets: vec![],
        id: 0,
    }
}

/// Two sets, the second without a colour (a mod's), and a climate without one.
fn db() -> TileDatabase {
    let climate = |name: &str, colour| Climate { name: name.to_owned(), colour };
    TileDatabase {
        sets: vec![set("grass", [10.0, 20.0, 30.0], ""), set("mod", [0.0; 3], "")],
        climates: vec![climate("a", [1.0, 1.0, 1.0]), climate("b", [0.0; 3])],
        tiles: vec![],
    }
    .with_tiles(vec![tile("grass", 0, 1), tile("grass_2", 0, 2), tile("mod", 1, 1)])
    .with_own_colours()
}

/// A 6 x 2 map: a 2 x 2 tile, grass on the rest but a mod's tile; `unknown` stands on nothing the database knows.
fn list() -> TileList {
    let mut l = TileList {
        version: 11,
        strings: ["kept".to_owned(), String::new()],
        battle_size: [6, 2],
        battle_centre: [3, 1],
        names: ["Grass_2\\aa", "grass\\aa", "mod\\aa", "gone\\aa"].map(str::to_owned).to_vec(),
        ..Default::default()
    };
    let mut put = |name, x, y, climate| {
        l.placements.push(TileListPlacement { name, x, y, flags: 0x710, climate, lf: [0.25, 0.5], old: [0; 3] });
    };
    put(0, 0, 0, 0);
    (2..5).for_each(|x| put(1, x, 0, 0));
    put(2, 5, 0, 1);
    put(3, 2, 1, 0);
    (3..6).for_each(|x| put(1, x, 1, 0));
    l
}

fn images(c: &PlacedCells) -> MapImages<'_> {
    MapImages {
        width: c.width,
        height: c.height,
        tile_map: &c.tiles,
        climate_map: Some(&c.climates),
        explicit_tiles: None,
        lf: None,
        lf_u16: None,
        campaign: true,
    }
}

#[test]
fn every_set_and_climate_has_a_colour_that_names_it() {
    let db = db();
    for s in &db.sets {
        assert_eq!(db.id_of_colour(rgb(s.colour)), s.id, "{}", s.name);
    }

    assert_eq!(db.sets[0].colour, [10.0, 20.0, 30.0], "one that has a colour keeps it");
    assert_ne!(db.climates[0].colour, db.climates[1].colour);
}

#[test]
fn an_unpainted_list_comes_back_and_paint_changes_its_cells_alone() {
    let (db, shipped) = (db(), list());
    let mut cells = cells_of(&db, &shipped);
    assert_eq!(cells.unknown, 1);
    assert_eq!(cells.tiles[0], [10, 20, 30]);
    assert_eq!(cells.tiles[5], rgb(db.sets[1].colour));
    assert_eq!(cells.climates[5], rgb(db.climates[1].colour));

    let (same, _) = repair_shipped(&db, &images(&cells), None, &shipped, &[]);
    assert_eq!(same.write(), shipped.write());

    cells.tiles[3] = rgb(db.sets[1].colour);
    let (made, _) = repair_shipped(&db, &images(&cells), None, &shipped, &[3]);
    let old: Vec<_> = shipped.placements.iter().filter(|p| (p.x, p.y) != (3, 0)).collect();
    let kept: Vec<_> = made.placements.iter().filter(|p| (p.x, p.y) != (3, 0)).collect();
    assert_eq!(kept, old, "in their order, the unknown tile's among them");
    let new = made.placements.iter().find(|p| (p.x, p.y) == (3, 0)).expect("the painted cell's");
    assert_eq!((made.names[new.name].as_str(), made.names.len()), ("mod\\aa", 4));
    assert_eq!((made.strings[0].as_str(), made.placements.len()), ("kept", shipped.placements.len()));
}

#[test]
fn an_lf_edit_moves_the_ranges_under_it() {
    let (db, shipped) = (db(), list());
    let (w, h) = (6 * 40, 2 * 40);
    let old = vec![20_000u16; w * h];
    let mut new = old.clone();
    new[0] = 30_000;
    let mut made = shipped.clone();
    move_lf_ranges(&db, &shipped, &mut made, &LfEdit { width: w as u32, height: h as u32, old: &old, new: &new });
    let raised = 0.5 + 30_000.0 / 65535.0 - 20_000.0 / 65535.0;
    assert_eq!(made.placements[0].lf[0], 0.25);
    assert!((made.placements[0].lf[1] - raised).abs() < 1e-6, "{:?}", made.placements[0].lf);
    assert_eq!(made.placements[2..], shipped.placements[2..], "away from it, as shipped");
}
