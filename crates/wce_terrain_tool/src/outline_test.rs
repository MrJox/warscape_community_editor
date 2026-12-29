use super::*;
use wce_editor_core::document::Document;
use wce_terrain::forest::Tree;
use wce_terrain::{Item, MapModel};
use wce_terrain_editor::MapSource;

fn entity(id: u64, parts: &str, children: &[u64]) -> String {
    let kids: String = children.iter().map(|c| format!("<child id=\"{c:x}\"/>")).collect();
    let parts = format!("{parts}<ECTransform position=\"1 2 3\" rotation=\"0 0 0\" scale=\"1 1 1\"/>");
    format!("<entity id=\"{id:x}\" name=\"e{id}\"><components>{parts}</components><children>{kids}</children></entity>")
}

fn prop(id: u64, model: &str) -> String {
    entity(id, &format!("<ECMesh model_path=\"RigidModels/campaign/{model}.rigid_model_v2\"/><ECPropMesh/>"), &[])
}

fn document() -> MapDocument {
    let models = ["rocks/a", "rocks/b", "ports/pier", "rocks/a", "ports/old/pier"];
    let mut all: String = models.iter().zip(10..).map(|(m, id)| prop(id, m)).collect();
    all += &entity(20, "<ECVFX vfx=\"smoke\"/>", &[]);
    all += &entity(30, "<ECBattleCatchmentArea catchment_type=\"land_normal\"/>", &[31]);
    all += &entity(31, "", &[]);
    let xml = format!("<project version=\"3\"><scene version=\"10\">{all}</scene></project>");
    let project = TerryProject::parse(xml.into_bytes()).unwrap();

    let mut forest = Forest { bounds: [0.0, 0.0, 16.0, 8.0], kinds: vec![] };
    for (model, x) in [("woods/oak.m", 2.0), ("woods/oak.m", 4.0), ("sands/palm.m", 8.0)] {
        forest.add(model, tree(x)).unwrap();
    }
    let blob = wce_tile_model::Blob::Bytes(Arc::from([]));
    let model = MapModel { project: Some(Item::new("test.terry", project, blob)), forest: Some(Arc::new(forest)), ..MapModel::default() };
    let source = MapSource::Packs("terrain/campaigns/test".to_owned());
    MapDocument::new("campaigns/test".to_owned(), source, Some(model), Arc::default(), None, Arc::default())
}

fn tree(x: f32) -> Tree {
    Tree { at: [x, 1.0, 2.0], removable: 0, turn: 0, seasons: 15, gone: false }
}

/// The rows as text, each found again where it is.
fn rows(o: &Outline, d: &MapDocument) -> Vec<String> {
    (0..o.len())
        .map(|i| {
            let (at, depth) = o.at(i).unwrap();
            let (key, name) = match at {
                At::Head(h) => (heading_key(h), o.head_name(h).to_owned()),
                At::Item(id) => (id, o.label(d, id).into_owned()),
            };
            assert_eq!(o.find(key), Some(i), "{name} is found where it is");
            format!("{}{name} {}", "  ".repeat(depth), o.holds(d, at))
        })
        .collect()
}

fn fresh(d: &MapDocument, like: &Outline) -> Outline {
    let mut o = Outline::default();
    o.follow(1, d);
    o.filter.clone_from(&like.filter);
    open_all(&mut o);
    o.arrange(d);
    o
}

fn open_all(o: &mut Outline) {
    (0..o.heads.len()).for_each(|h| o.open(heading_key(h), true));
    [30, 31].into_iter().for_each(|id| o.open(id, true));
}

/// What was followed is what a fresh read makes.
fn follows(o: &mut Outline, d: &MapDocument, what: &str) {
    o.follow(1, d);
    for filter in ["", "e1", "pier", "oak", "e31", "nothing has this"] {
        o.filter = filter.to_owned();
        open_all(o);
        o.arrange(d);
        let new = fresh(d, o);
        assert_eq!(rows(o, d), rows(&new, d), "{what}, '{filter}'");
        assert_eq!(o.types(), new.types(), "{what}");
    }
    o.filter.clear();
    o.arrange(d);
    let new = fresh(d, o);
    let of = |o: &Outline| (0..KINDS.len()).map(|k| o.values(k).map(str::to_owned).collect::<HashSet<_>>()).collect::<Vec<_>>();
    assert_eq!(of(o), of(&new), "{what}");
}

fn remove(d: &mut MapDocument, ids: &[u64]) {
    d.edit_scene("delete", |p| p.remove_entities(ids).map_err(|e| e.to_string())).unwrap();
}

#[test]
fn the_rows_are_by_type_and_folder() {
    let (d, mut o) = (document(), Outline::default());
    follows(&mut o, &d, "as read");
    let want = [
        "test 11",
        "  Models 5",
        "    ports 2",
        "      old 1",
        "        e14 0",
        "      e12 0",
        "    rocks 3",
        "      e10 0",
        "      e11 0",
        "      e13 0",
        "  Effects 1",
        "    e20 0",
        "  Vegetation 3",
        "    sands 1",
        "      palm.m 1",
        "        palm.m 1 0",
        "    woods 2",
        "      oak.m 2",
        "        oak.m 1 0",
        "        oak.m 2 0",
        "  Battle areas 1",
        "    land_normal 1",
        "      e30 1",
        "        e31 0",
    ];
    // (A test tree's model has no real extension.)
    assert_eq!(rows(&o, &d)[1..], want[1..]);

    o.filter = "e13".to_owned();
    o.arrange(&d);
    assert_eq!(rows(&o, &d)[1..], ["  Models 5", "    rocks 3", "      e13 0"]);
}

#[test]
fn a_filtered_container_opens_to_all_it_holds() {
    let (d, mut o) = (document(), Outline::default());
    o.follow(1, &d);
    let mut filtered = |filter: &str, open: bool| {
        o.filter = filter.to_owned();
        o.open(30, open);
        o.arrange(&d);
        rows(&o, &d)[1..].to_vec()
    };
    let closed = ["  Battle areas 1", "    land_normal 1", "      e30 1"];
    let opened = [&closed[..], &["        e31 0"]].concat();
    assert_eq!(filtered("e30", false), closed);
    assert_eq!(filtered("e30", true), opened);

    // What is under it matches: the filter opens it, until it is closed by hand.
    assert_eq!(filtered("e31", true), opened);
    assert_eq!(filtered("e31", false), closed);
}

#[test]
fn the_headings_a_filter_opened_close_and_open() {
    let (d, mut o) = (document(), Outline::default());
    o.follow(1, &d);
    o.filter = "e1".to_owned();
    o.arrange(&d);
    let all = rows(&o, &d);
    for i in 0..all.len() {
        let At::Head(h) = o.at(i).unwrap().0 else { continue };
        assert!(o.is_open(&d, i) && o.can_open(&d, At::Head(h)), "{}", all[i]);
        o.open(heading_key(h), false);
        o.arrange(&d);
        assert!(o.len() < all.len() && !o.is_open(&d, i) && o.can_open(&d, At::Head(h)), "{} closes", all[i]);
        assert_eq!(rows(&o, &d)[..=i], all[..=i]);
        o.open(heading_key(h), true);
        o.arrange(&d);
        assert_eq!(rows(&o, &d), all, "{} opens again", all[i]);
    }

    // Nothing found: nothing to open.
    o.filter = "nothing has this".to_owned();
    o.arrange(&d);
    assert!(!o.can_open(&d, At::Head(0)));
}

#[test]
fn an_area_opens_with_its_types_alone_shown() {
    let (d, mut o) = (document(), Outline::default());
    o.follow(1, &d);
    open_all(&mut o);
    (0..KINDS.len()).filter(|&k| k != BATTLE_AREAS).for_each(|k| o.show_type(k, false));
    o.arrange(&d);
    assert_eq!(rows(&o, &d)[1..], ["  Battle areas 1", "    land_normal 1", "      e30 1", "        e31 0"]);
    assert!(!o.shows(31) && o.shows(30));
}

#[test]
fn the_rows_follow_every_edit() {
    let (mut d, mut o) = (document(), Outline::default());
    follows(&mut o, &d, "as read");
    let steps: [(&str, fn(&mut MapDocument)); 7] = [
        ("an area of another type", |d| {
            d.push_terry(Box::new(wce_terrain_editor::terry::TerryAttrCommand {
                id: 30,
                component: "ECBattleCatchmentArea".to_owned(),
                attr: "catchment_type".to_owned(),
                before: "land_normal".to_owned(),
                after: "land_ambush".to_owned(),
                key: 0,
                revision: d.terry_revision.clone(),
            }));
        }),
        ("props deleted", |d| remove(d, &[10, 12])),
        ("the last effect deleted", |d| remove(d, &[20])),
        ("an area deleted with its region", |d| remove(d, &[30])),
        ("renamed", |d| d.rename_entity(13, "the e31 rock")),
        ("a tree planted", |d| {
            d.edit_forest("plant", 0, |f| f.add("woods/ash.m", tree(9.0))).unwrap();
        }),
        ("added", |d| {
            let xml = format!("{}{}", prop(100, "new/z"), prop(101, "rocks/a"));
            d.edit_scene("add", |p| p.insert_entities(&xml).map_err(|e| e.to_string())).unwrap();
        }),
    ];
    for (what, step) in steps {
        step(&mut d);
        follows(&mut o, &d, what);
        assert!(d.history_mut().undo(), "{what}");
        follows(&mut o, &d, &format!("{what}, undone"));
        assert!(d.history_mut().redo(), "{what}");
        follows(&mut o, &d, &format!("{what}, redone"));
    }
}

#[test]
fn what_is_over_an_item_hides_and_locks_it() {
    let (d, mut o) = (document(), Outline::default());
    o.follow(1, &d);
    o.arrange(&d);
    let oak = tree_item(TreeId { kind: 0, tree: 1 });
    let rocks = heading_key(o.named[&(o.named[&(0, "Models".to_owned())], "rocks".to_owned())]);
    o.show(&d, &[rocks], false);
    assert_eq!([10, 11, 12, 13, oak].map(|i| o.shows(i)), [false, false, true, false, true]);
    assert_eq!(o.touched, [10, 11, 13]);
    o.show(&d, &[rocks], true);
    assert!(o.shows(10));

    o.unlock(&d, &[30], false);
    assert_eq!([30, 31, 10].map(|i| o.locks(i)), [true, true, false]);

    o.show_type(TREES, false);
    assert!(!o.shows(oak) && o.shows(10));
    assert_eq!(o.touched_trees.len(), 3);
    o.arrange(&d);
    assert!(!rows(&o, &d).iter().any(|r| r.contains("Vegetation")));

    // Shut, until something in it is picked in the viewport.
    assert_eq!(o.find(13), None);
    o.reveal(13);
    o.arrange(&d);
    assert!(o.find(13).is_some());
}
