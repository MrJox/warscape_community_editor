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
    let read = ForestRead::new("test", d.model().unwrap(), working, copy, &game).unwrap().unwrap();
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
