use super::*;
use wce_editor_core::document::Document;
use wce_terrain::terry::TerryProject;
use wce_terrain::{Item, MapKind};
use wce_tile::battle_map::context::PlacedMap;

/// A map of 8 x 4 cells in a world of 16 x 8, its land `raw` high all over, with four samples a cell.
fn model(raw: u16) -> MapModel {
    let land = Item::new("lf_height_map.dds", PagedU16::filled(32, 16, raw), nothing());
    MapModel { kind: MapKind::Campaign, built: true, lf: vec![(LfRole::Land, land)], ..MapModel::default() }
}

fn document(model: MapModel) -> MapDocument {
    let placed = PlacedMap { width: 8, height: 4, lf_height: 100.0, ..PlacedMap::default() };
    let source = crate::MapSource::Packs("terrain/campaigns/test".to_owned());
    let mut d = MapDocument::new("campaigns/test".to_owned(), source, Some(model), Arc::new(placed), None, Arc::default());
    d.terry_frame = crate::document::TerryFrame::campaign(8, 4, Some([0.0, 0.0, 16.0, 8.0]));
    d
}

/// Two oaks and a palm.
fn list() -> Vec<u8> {
    let mut f = Forest { bounds: [0.0, 0.0, 16.0, 8.0], kinds: vec![] };
    for (model, x, z) in [("a/oak.m", 2.0, 2.0), ("a/oak.m", 4.0, 2.0), ("a/palm.m", 8.0, 4.0)] {
        f.add(model, Tree { at: [x, 1.0, z], removable: 0, turn: 0, seasons: 15, gone: false }).unwrap();
    }
    f.write(|_, _| 0.0)
}

fn nothing() -> wce_tile_model::Blob {
    wce_tile_model::Blob::Bytes(Arc::from([]))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wce-forest-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn read_into(d: &mut MapDocument, working: &Path) {
    restore_into(d, working, None);
}

fn restore_into(d: &mut MapDocument, working: &Path, copy: Option<&Path>) {
    let game = |path: &str| match path {
        p if p == tree_list("test") => Some(list()),
        "terrain/campaigns/test/lf_height_map.dds" => {
            Some(wce_terrain_io::attila::heights::lf_height_dds(&PagedU16::filled(32, 16, 10_000)))
        }
        _ => None,
    };
    let read = ForestRead::new("test", d.model().unwrap(), (working, &working.with_file_name("raw_data"), &[]), copy, None, &game)
        .unwrap()
        .unwrap();
    d.take_forest(read);
}

const OAK: TreeId = TreeId { kind: 0, tree: 0 };
const OTHER: TreeId = TreeId { kind: 0, tree: 1 };

fn at(d: &MapDocument, id: TreeId) -> [f32; 3] {
    d.forest().unwrap().tree(id).unwrap().at
}

fn moved_by(x: f32) -> Float4x4 {
    let mut m = Float4x4::IDENTITY;
    m.m[0][3] = x;
    m
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
}

#[test]
fn an_item_is_a_tree_or_not() {
    let id = TreeId { kind: 54, tree: 130_000 };
    assert_eq!(item_tree(tree_item(id)), Some(id));
    for item in [0, 7, u64::MAX, 0x0146_f6d3_2f74_a788] {
        assert_eq!(item_tree(item), None);
    }
}

#[test]
fn a_drag_of_trees_is_one_step() {
    let dir = scratch("drag");
    let mut d = document(model(10_000));
    read_into(&mut d, &dir);
    let items: Vec<SourceRef> = [OAK, OTHER].iter().map(|&t| SourceRef { doc: 1, item: tree_item(t) }).collect();
    let (_, z) = d.tree_in_view(&d.forest().unwrap().clone(), [2.0, 1.0, 2.0]);
    assert!((d.item_transform(items[0]).unwrap().m[2][3] - z as f32).abs() < 1e-3);

    // A cell is 128 units of the view and 2 of the world.
    for _ in 0..4 {
        d.transform_items(&items, &moved_by(32.0), 5);
    }
    assert!(near(at(&d, OAK), [4.0, 1.0, 2.0]) && near(at(&d, OTHER), [6.0, 1.0, 2.0]), "{:?}", at(&d, OAK));
    d.end_forest_stroke();
    d.history_mut().undo();
    assert_eq!((at(&d, OAK), at(&d, OTHER)), ([2.0, 1.0, 2.0], [4.0, 1.0, 2.0]));
    assert!(d.own_forest().is_none(), "all undone, the trees are the game's again");

    // Not off the map.
    d.transform_items(&items[..1], &moved_by(-1000.0), 6);
    assert_eq!(at(&d, OAK), [2.0, 1.0, 2.0]);
}

#[test]
fn trees_are_copied_deleted_and_made_others() {
    let dir = scratch("edit");
    let mut d = document(model(10_000));
    read_into(&mut d, &dir);
    let copies = d.copy_trees(&[OAK], 2.0).unwrap();
    assert_eq!((copies.len(), at(&d, copies[0])), (1, [4.0, 1.0, 2.0]));
    assert_eq!(d.delete_trees(&[OAK, OAK, copies[0]]).unwrap(), 2);
    let new = d.set_tree_models(&[OTHER], "a/palm.m").unwrap();
    assert_eq!((new[0].kind, d.moved_trees.clone()), (1, vec![tree_item(new[0])]));
    assert_eq!(d.forest().unwrap().standing(), 2);
    for _ in 0..3 {
        d.history_mut().undo();
    }
    assert_eq!(d.forest().unwrap().write(|_, _| 0.0), list());
}

#[test]
fn trees_are_saved_on_the_land_as_it_is() {
    let dir = scratch("save");
    // The project's land is 1000 higher than the game's, which the game's trees stand on.
    let mut d = document(model(11_000));
    read_into(&mut d, &dir);
    assert!(!d.save_forest(false).unwrap(), "not edited: nothing to save");
    d.delete_trees(&[OAK]).unwrap();
    assert!(d.save_forest(false).unwrap());

    // 5 / 128 of a cell for a metre, a cell being 2 of the world.
    let up = (1000.0 / 65535.0 * 100.0 * 5.0 / 128.0 * 2.0) as f32;
    let file = dir.join(tree_list("test"));
    let saved = Forest::parse(&std::fs::read(&file).unwrap()).unwrap();
    assert!(saved.standing() == 2 && saved.kinds.iter().flat_map(|k| k.trees.iter()).all(|t| (t.at[1] - 1.0 - up).abs() < 1e-3));

    // Opened again, the trees are where the land is: saving moves them no further.
    let mut again = document(model(11_000));
    read_into(&mut again, &dir);
    assert!(again.own_forest().is_some());
    assert!(!again.save_forest(false).unwrap());

    std::fs::write(&file, list()).unwrap();
    assert!(again.forest_changed().unwrap().is_some());
    assert!(again.save_forest(false).is_err() && again.save_forest(true).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn trees_come_back_from_an_autosave() {
    let (dir, copy) = (scratch("autosave"), scratch("autosave-copy"));
    let mut d = document(model(11_000));
    read_into(&mut d, &dir);
    d.autosave_forest(&copy).unwrap();
    assert!(!copy.exists(), "not edited: nothing to keep");
    d.delete_trees(&[OAK]).unwrap();
    d.autosave_forest(&copy).unwrap();

    let mut back = document(model(11_000));
    restore_into(&mut back, &dir, Some(&copy));
    assert_eq!((back.forest().unwrap().standing(), at(&back, OAK)[0]), (2, 4.0));
    assert!(back.save_forest(false).unwrap() && dir.join(tree_list("test")).is_file(), "restored: still to be saved");
    for d in [dir, copy] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn a_drag_of_props_is_one_step_and_a_turn_leaves_them_in_place() {
    let prop = |id: u32, x: &str| {
        format!(
            "<entity id=\"{id}\" name=\"p\">\n<components>\n<ECMesh model_path=\"a.rigid_model_v2\"/>\n<ECTransform rotation=\"0 30.50 0\" scale=\"1 1 1\" position=\"{x} 1.0 2\"/>\n</components>\n<children/>\n</entity>\n"
        )
    };
    let xml = format!("<project version=\"3\">\n<scene version=\"10\">\n{}{}</scene>\n</project>\n", prop(1, "2.0"), prop(2, "6.0"));
    let mut m = model(10_000);
    m.project = Some(Item::new("test.terry", TerryProject::parse(xml.into_bytes()).unwrap(), nothing()));
    let mut d = document(m);
    let items: Vec<SourceRef> = [1, 2].map(|item| SourceRef { doc: 1, item }).into();
    let get = |d: &MapDocument, id: u64, attr: &str| {
        let p = d.project().unwrap();
        p.component(p.entity(id).unwrap(), "ECTransform").and_then(|c| p.doc.get(c, attr)).unwrap()
    };

    let from = d.item_transform(items[0]).unwrap();
    let place = |s: f32| {
        let mut m = Float4x4::IDENTITY;
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (from.m[0][3] * s, from.m[1][3] * s, from.m[2][3] * s);
        m
    };
    let mut turn = Float4x4::IDENTITY;
    let (s, c) = 15f32.to_radians().sin_cos();
    (turn.m[0][0], turn.m[0][2], turn.m[2][0], turn.m[2][2]) = (c, s, -s, c);
    let about = place(1.0) * turn * place(-1.0);
    for _ in 0..3 {
        d.transform_items(&items[..1], &about, 5);
    }
    d.history_mut().break_merge();
    assert_eq!((get(&d, 1, "position").as_str(), get(&d, 1, "rotation").as_str()), ("2.0 1.0 2", "0 75.5 0"));

    for _ in 0..2 {
        d.transform_items(&items, &moved_by(64.0), 6);
    }
    d.history_mut().break_merge();
    assert_eq!((get(&d, 1, "position").as_str(), get(&d, 2, "position").as_str()), ("4 1 2", "8 1 2"));
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!((get(&d, 1, "position").as_str(), get(&d, 1, "rotation").as_str()), ("2.0 1.0 2", "0 30.50 0"));
    assert_eq!((get(&d, 2, "position").as_str(), d.history_mut().undo()), ("6.0 1.0 2", false));
}

#[test]
fn a_prop_and_a_tree_are_copied_in_one_step() {
    let prop = "<entity id=\"1\" name=\"p\">\n<components>\n<ECTransform position=\"2 1 2\"/>\n</components>\n<children/>\n</entity>\n";
    let xml = format!("<project version=\"3\">\n<scene version=\"10\">\n{prop}</scene>\n</project>\n");
    let mut m = model(10_000);
    m.project = Some(Item::new("test.terry", TerryProject::parse(xml.into_bytes()).unwrap(), nothing()));
    let dir = scratch("copies");
    let mut d = document(m);
    read_into(&mut d, &dir);
    let trees = d.forest().unwrap().standing();
    let entities = |d: &MapDocument| d.project().unwrap().entities.len();

    let copies = d.copy_items(&[1, tree_item(OAK)], 2.0).unwrap();
    assert_eq!(copies.iter().filter(|&&i| item_tree(i).is_some()).count(), 1);
    assert_eq!((copies.len(), entities(&d), d.forest().unwrap().standing()), (2, 2, trees + 1));
    d.history_mut().undo();
    assert_eq!((entities(&d), d.forest().unwrap().standing(), d.history_mut().undo()), (1, trees, false));
}

/// `trees.png` of 4 x 2 hexes, bare but for one cell that is no hex's, and the kinds of its colours.
fn put_image(raw: &Path) -> (PathBuf, Vec<u8>) {
    use wce_formats::png_file::PngFile;
    let dir = raw.join("EmpireDesignData/campaign_maps/test");
    std::fs::create_dir_all(&dir).unwrap();
    let mut pixels = [9, 9, 9, 255].repeat(8 * 5);
    pixels[..4].copy_from_slice(&[1, 2, 3, 255]);
    let png = PngFile { width: 8, height: 5, bit_depth: 8, color_type: 6, pixels, ..Default::default() }.encode().unwrap();
    std::fs::write(dir.join("trees.png"), &png).unwrap();
    let kind = |folder: &str, red: u8, more: &str| {
        let folders: String = ["spring", "summer", "autumn", "winter"].iter().map(|s| format!(" {s}_folder='{folder}'")).collect();
        format!("<TREE_TYPE{folders} red='{red}' green='0' blue='0' {more}/>")
    };
    let kinds = kind("A/Oaks", 100, "can_be_removed = 'true'") + &kind("a/none", 200, "");
    std::fs::write(dir.join("tree_database.xml"), format!("<TREE_DATABASE>{kinds}</TREE_DATABASE>")).unwrap();
    (dir.join("trees.png"), png)
}

fn image_model() -> MapModel {
    let mut m = model(10_000);
    let tiles = wce_terrain::cells::CellLayer::filled(8, 5, false, [0, 0, 0, 255]);
    m.layers.push((wce_terrain::LayerRole::TileMap, Item::new("tile_map.png", tiles, nothing())));
    m
}

/// Paints cells of the image (a rectangle, end exclusive) and plants its trees.
fn paint_image(d: &mut MapDocument, rect: [i64; 4], red: u8) -> crate::trees_image::Planted {
    use wce_terrain::cell_edit::CellStroke;
    let layer = d.model().unwrap().layers.len() - 1;
    let mut stroke = CellStroke::default();
    stroke.paint_where(d.cell_layer_mut(layer).unwrap(), rect, [red, 0, 0, 255], |_, _| true);
    let record = Arc::new(stroke.finish(d.cell_layer(layer).unwrap()).unwrap());
    let command = crate::cells::CellStrokeCommand { layer, name: "paint trees".to_owned(), record, watch: d.cells.clone() };
    let mut by = crate::trees_image::Planting {
        ground: &|x, _| (32.0, x < 1.0e9),
        models: &|f| if f == "a/oaks" { vec!["a/oaks/oak.m".to_owned()] } else { vec![] },
        chance: &mut || 0.5,
    };
    d.plant_cells(command, &mut by).unwrap()
}

#[test]
fn a_painted_image_plants_its_trees() {
    let dir = scratch("image");
    let (file, png) = put_image(&dir.join("raw_data"));
    let working = dir.join("working_data");
    let mut d = document(image_model());
    read_into(&mut d, &working);
    assert_eq!(d.tree_colours().unwrap().len(), 2);
    assert_eq!(d.model().unwrap().layers.last().unwrap().0, wce_terrain::LayerRole::Trees);

    // Hex (0, 0) is the cells 0..2 x 3..5 (its south west one decides); the world's columns are 16 / 3 apart, its rows 8 / 2.5.
    let one = paint_image(&mut d, [0, 3, 2, 5], 100);
    assert_eq!((one.planted, one.removed, one.guessed, one.without_models), (1, 0, 0, 0));
    let forest = d.forest().unwrap().clone();
    let new = *forest.kinds.iter().find(|k| k.model() == "a/oaks/oak.m").unwrap().trees.last().unwrap();
    assert!((new.at[0], new.at[2], new.removable, new.turn, new.seasons) == (0.0, 0.0, 1, 3, 15), "{new:?}");
    // 32 units of the view on a map where 128 are a cell, 2 of the world.
    assert!((new.at[1] - 0.5).abs() < 1e-3, "{new:?}");

    // Cells that decide no hex's colour change no trees; a hex painted again has its new kind's in place of what stands on it.
    assert_eq!(paint_image(&mut d, [3, 2, 4, 3], 100), Default::default());
    let gone = paint_image(&mut d, [0, 0, 8, 5], 200);
    assert_eq!((gone.planted, gone.removed, gone.without_models), (0, 4, 8), "the oak, and the three trees there were");
    assert_eq!(d.forest().unwrap().standing(), 0);

    // The cells and the trees are one step; all undone, nothing is the project's but the file it had.
    for _ in 0..3 {
        d.history_mut().undo();
    }
    assert_eq!(d.forest().unwrap().write(|_, _| 0.0), list());
    assert!(d.own_forest().is_none() && !d.save_image(false).unwrap());
    assert_eq!(std::fs::read(&file).unwrap(), png);

    // Autosaved and restored, saved and opened again.
    paint_image(&mut d, [0, 3, 2, 5], 100);
    let copy = dir.join("copy");
    d.autosave_forest(&copy).unwrap();
    let mut restored = document(image_model());
    restore_into(&mut restored, &working, Some(&copy));
    assert!(restored.forest().unwrap().standing() == 4 && restored.image_changed().unwrap().is_none());
    assert!(restored.save_image(false).unwrap() && restored.save_forest(false).unwrap());
    let mut again = document(image_model());
    read_into(&mut again, &working);
    assert_eq!(again.cell_layer(1).unwrap().colour(0, 4), [100, 0, 0, 255]);
    assert_eq!((again.cell_layer(1).unwrap().colour(0, 0), again.forest().unwrap().standing()), ([1, 2, 3, 255], 4));
    assert!(!again.save_image(false).unwrap());

    // The document that did not write it sees that it changed.
    assert!(d.image_changed().unwrap().is_some() && d.save_image(false).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_map_without_an_image_gets_one_that_follows_its_trees() {
    let dir = scratch("made");
    let working = dir.join("working_data");
    let mut d = document(image_model());
    read_into(&mut d, &working);
    // 4 x 2 hexes, 16 / 3 by 8 / 2.5 of the world: the oaks at (2, 2) and (4, 2) and the palm at (8, 4).
    let image = |d: &MapDocument| {
        let l = d.cell_layer(1).unwrap();
        (0..5).map(|y| (0..8).map(|x| l.colour(x, y)).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let bare = wce_terrain::trees_image::BARE;
    let trees = |d: &MapDocument| image(d).iter().flatten().filter(|c| **c != bare).count();
    let made = image(&d);
    assert!(trees(&d) >= 4 && trees(&d) % 4 == 0);
    let known = d.tree_colours().unwrap().len();

    // Nothing edited, it is written: the project has it. So is what its colours are.
    assert!(d.save_image(false).unwrap() && !d.save_image(false).unwrap());
    let raw = dir.join("raw_data/EmpireDesignData/campaign_maps/test");
    assert!(raw.join("trees.png").is_file() && raw.join("tree_database.xml").is_file());

    // A gesture that deletes every tree and plants another kind: one step, of the image too.
    let all: Vec<TreeId> = [OAK, OTHER, TreeId { kind: 1, tree: 0 }].into();
    d.edit_forest("stroke", 7, |f| Ok(all.iter().filter(|&&t| f.delete(t)).count())).unwrap();
    assert_eq!(trees(&d), 0);
    let new = Tree { at: [16.0, 0.0, 0.5], removable: 0, turn: 0, seasons: 15, gone: false };
    d.edit_forest("stroke", 7, |f| f.add("b/ash.m", new)).unwrap();
    d.end_forest_stroke();
    let edited = image(&d);
    assert_eq!((trees(&d), d.tree_colours().unwrap().len()), (4, known + 1));
    assert!(!d.cells.take().is_empty(), "the views are told");
    d.history_mut().undo();
    assert_eq!(image(&d), made);
    d.history_mut().redo();
    assert_eq!(image(&d), edited);

    assert!(d.save_image(false).unwrap() && d.save_forest(false).unwrap());
    let mut again = document(image_model());
    read_into(&mut again, &working);
    let kinds = |d: &MapDocument| d.tree_colours().unwrap().iter().map(|k| (k.name(), k.colour)).collect::<Vec<_>>();
    assert!(image(&again) == edited && kinds(&again) == kinds(&d));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_kind_is_edited_with_its_trees_and_saved() {
    use wce_terrain::trees_image::KindEdit;
    let dir = scratch("kinds");
    let (file, _) = put_image(&dir.join("raw_data"));
    let database = file.with_file_name("tree_database.xml");
    let was = std::fs::read(&database).unwrap();
    let working = dir.join("working_data");
    let mut d = document(image_model());
    read_into(&mut d, &working);
    paint_image(&mut d, [0, 0, 8, 5], 100);
    assert_eq!(d.tree_kind_use(0), (8, 8));

    let mut pick = |f: &str| Some(format!("{f}/new.m"));
    let mut kind = d.tree_colours().unwrap()[0].clone();
    (kind.colour, kind.folders[0].0, kind.removable) = ([1, 200, 1], "a/elms".to_owned(), false);
    assert_eq!(d.edit_tree_kind(0, KindEdit::To(kind), &mut pick).unwrap(), 8);
    assert_eq!((d.tree_kind_use(0), d.cell_layer(1).unwrap().colour(0, 4)), ((8, 8), [1, 200, 1, 255]));
    let new = d.add_tree_kind("a/ashes", false).unwrap();
    assert_eq!((new, d.tree_kind_use(new)), (2, (0, 0)));
    assert!(d.save_image(false).unwrap() && d.save_forest(false).unwrap());
    let mut again = document(image_model());
    read_into(&mut again, &working);
    assert!(again.tree_colours().unwrap().len() == 3 && again.tree_kind_use(0) == (8, 8) && !again.save_image(false).unwrap());

    // Undone after the save, the files are what they were.
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(d.tree_kind_use(0), (8, 8));
    assert!(d.save_image(false).unwrap());
    assert_eq!(std::fs::read(&database).unwrap(), was);
    d.edit_tree_kind(0, KindEdit::Remove, &mut pick).unwrap();
    assert_eq!((d.forest().unwrap().standing(), d.tree_colours().unwrap().len()), (0, 1));
    std::fs::remove_dir_all(dir).unwrap();
}
