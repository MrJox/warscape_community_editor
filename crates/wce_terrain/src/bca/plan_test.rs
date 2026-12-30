use super::plan::{Fate, Made, Plan, Scope};
use super::{Bca, BcaType, Dz, Dzr, Spec, is_generated, terry_xml};
use crate::terry::TerryProject;

const EMPTY: &str = "<project version=\"3\">\r\n    <scene version=\"10\">\r\n    </scene>\r\n</project>\r\n";

fn bca(name: &str, kind: &str, cell: (i32, i32), instance: usize) -> Bca {
    let points = vec![(-2.0, -2.0), (-2.0, 2.0), (-1.0, 2.0)];
    let points = points.into_iter().map(|(x, y): (f32, f32)| (cell.0 as f32 + x, cell.1 as f32 + y)).collect();
    let region = Dzr { name: "DZR 0".to_owned(), subtractive: false, points };
    let zone = Dz { name: "DZ 0/0".to_owned(), configuration: 0, alliance: 0, category: "river".to_owned(), regions: vec![region] };
    let type_index = usize::from(kind == "land_ambush");
    Bca { name: name.to_owned(), kind: kind.to_owned(), cell, type_index, instance, errors: vec![], zones: vec![zone] }
}

/// A 64 x 64 map of 4 x 4 tiles, and three BCAs of two types on it.
fn made() -> Made {
    let kind = |name: &str, boundary| BcaType { name: name.to_owned(), boundary, ..Default::default() };
    let spec = Spec { delete_invalid: true, types: vec![kind("land_bridge", 1), kind("land_ambush", 2)], ..Default::default() };
    let cells = (0..64 * 64).map(|i| (i / 64) / 4 * 16 + (i % 64) / 4).collect();
    let bcas = vec![
        bca("BCA 00000", "land_bridge", (10, 10), 34),
        bca("BCA 00001", "land_ambush", (10, 10), 34),
        bca("BCA 00002", "land_bridge", (30, 30), 119),
    ];
    Made { spec, w: 64, h: 64, bcas, cells }
}

fn counts(p: &TerryProject, m: &Made, scope: &Scope) -> [usize; 6] {
    let plan = Plan::new(p, m, scope);
    [Fate::New, Fate::Changed, Fate::Gone, Fate::LeftOut, Fate::Protected, Fate::Same].map(|f| plan.count(f))
}

fn apply(p: &mut TerryProject, m: &Made) {
    Plan::new(p, m, &Scope::All).apply(p, m, &|_, _| 1.0).expect("applied");
    assert!(p.check());
}

fn id_of(p: &TerryProject, name: &str) -> u64 {
    p.entities.iter().find(|e| e.name == name).expect("the entity").id
}

fn project(m: &Made) -> TerryProject {
    let mut p = TerryProject::parse(EMPTY.as_bytes().to_vec()).expect("xml");
    apply(&mut p, m);
    p
}

fn text(p: &TerryProject, id: u64) -> Vec<(u64, String)> {
    p.entity_text(id)
}

#[test]
fn into_an_empty_scene_as_terry_writes_them() {
    let m = made();
    let mut terry = TerryProject::parse(EMPTY.as_bytes().to_vec()).expect("xml");
    let (xml, _) = terry_xml(&m.spec, &m.bcas.iter().collect::<Vec<_>>(), 64, 64, terry.next_id(), &|_, _| 1.0);
    terry.insert_entities(&xml).expect("inserted");
    assert_eq!(project(&m).save(), terry.save());
}

#[test]
fn twice_changes_nothing() {
    let m = made();
    let mut p = project(&m);
    let before = p.save();
    assert_eq!(counts(&p, &m, &Scope::All), [0, 0, 0, 0, 0, 3]);
    assert!(!Plan::new(&p, &m, &Scope::All).changes());
    apply(&mut p, &m);
    assert_eq!(p.save(), before);
    let mut again = TerryProject::parse(before).expect("xml");
    assert_eq!(counts(&again, &m, &Scope::All), [0, 0, 0, 0, 0, 3], "read from its file");
    apply(&mut again, &m);
}

#[test]
fn only_what_differs_is_written() {
    let m = made();
    let mut p = project(&m);
    let (keep, change) = (id_of(&p, "BCA 00001"), id_of(&p, "BCA 00000"));
    let kept = text(&p, keep);
    let mut other = made();
    other.bcas[0].zones[0].regions[0].points[0].0 -= 0.5;
    other.bcas.remove(2);
    other.bcas.push(bca("BCA 00002", "land_ambush", (40, 40), 170));
    assert_eq!(counts(&p, &other, &Scope::All), [1, 1, 1, 0, 0, 1]);
    let before = p.save();
    p.take_touched();
    let splices = Plan::new(&p, &other, &Scope::All).apply(&mut p, &other, &|_, _| 1.0).expect("applied");
    let touched = p.take_touched();
    assert!(p.check());
    assert_eq!(text(&p, keep), kept);
    assert!(p.entity(change).is_none());
    assert_eq!(p.entities.iter().filter(|e| e.name == "BCA 00000").count(), 1, "a changed one keeps its name");
    assert_eq!(counts(&p, &other, &Scope::All), [0, 0, 0, 0, 0, 3]);
    let after = p.save();
    p.undo(&splices, &touched);
    assert!(p.check());
    assert_eq!(p.save(), before);
    p.redo(&splices, &touched);
    assert_eq!(p.save(), after);
}

#[test]
fn a_protected_one_stays_and_none_is_made_on_its_tile() {
    let m = made();
    let mut p = project(&m);
    let id = id_of(&p, "BCA 00000");
    p.set_generated(&[id], false).expect("protected");
    assert!(p.check());
    // Moved a cell, on the same tile, and to a place between the cells.
    p.set_attr(id, "ECTransform", "position", "-5400 7 5500");
    let kept = text(&p, id);
    assert!(kept[0].1.contains("<ECProcedural active=\"false\"/>"));
    assert_eq!(counts(&p, &m, &Scope::All), [0, 0, 0, 0, 1, 2], "the ambush on its tile is another type");
    apply(&mut p, &m);
    assert_eq!(text(&p, id), kept);

    // On another tile, the generator's is made again beside it, with a name of its own.
    p.set_attr(id, "ECTransform", "position", "0 7 0");
    let kept = text(&p, id);
    assert_eq!(counts(&p, &m, &Scope::All), [1, 0, 0, 0, 1, 2]);
    apply(&mut p, &m);
    assert_eq!(text(&p, id), kept);
    let mut names: Vec<&str> = p.with_component("ECBattleCatchmentArea").map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["BCA 00000", "BCA 00001", "BCA 00002", "BCA 00003"]);

    // Everything gone from under them: only it is left.
    let none = Made { bcas: vec![], ..made() };
    apply(&mut p, &none);
    assert_eq!(p.with_component("ECBattleCatchmentArea").map(|e| e.id).collect::<Vec<_>>(), [id]);
    assert_eq!(text(&p, id), kept);
}

#[test]
fn protected_and_given_back() {
    let m = made();
    let mut p = project(&m);
    let before = p.save();
    let id = id_of(&p, "BCA 00002");
    p.set_generated(&[id], false).expect("off");
    p.set_generated(&[id], true).expect("on");
    assert_eq!(p.save(), before);

    // A hand-made one has no component: it gets one.
    let bare = String::from_utf8(before).expect("utf-8").replace("                <ECProcedural active=\"true\"/>\r\n", "");
    let mut p = TerryProject::parse(bare.clone().into_bytes()).expect("xml");
    let ids: Vec<u64> = p.with_component("ECBattleCatchmentArea").map(|e| e.id).collect();
    assert!(ids.iter().all(|&i| !is_generated(&p, p.entity(i).expect("it"))));
    p.take_touched();
    let splices = p.set_generated(&ids, true).expect("given");
    let touched = p.take_touched();
    assert!(p.check());
    assert!(ids.iter().all(|&i| is_generated(&p, p.entity(i).expect("it"))));
    let text = String::from_utf8(p.save()).expect("utf-8");
    assert_eq!(text.matches("/>\r\n                <ECProcedural active=\"true\"/>\r\n            </components>").count(), 3);
    p.undo(&splices, &touched);
    assert!(p.check());
    assert_eq!(p.save(), bare.into_bytes());
}

#[test]
fn a_part_of_the_map() {
    let m = made();
    let mut p = project(&m);
    let mut other = made();
    for b in &mut other.bcas {
        b.zones[0].regions[0].points[0].0 -= 0.5;
    }
    let near = Scope::Cells(vec![[0.0, 0.0, 20.0, 20.0]]);
    assert_eq!(counts(&p, &other, &near), [0, 2, 0, 0, 0, 0]);
    let one = Scope::These([id_of(&p, "BCA 00001")].into());
    assert_eq!(counts(&p, &other, &one), [0, 1, 0, 0, 0, 0]);
    let far = id_of(&p, "BCA 00002");
    let kept = text(&p, far);
    Plan::new(&p, &other, &one).apply(&mut p, &other, &|_, _| 1.0).expect("applied");
    assert_eq!(counts(&p, &other, &Scope::All), [0, 2, 0, 0, 0, 1]);
    assert_eq!(text(&p, far), kept);
}

#[test]
fn errors_and_twins() {
    let mut m = made();
    let mut p = project(&m);
    m.bcas[0].errors.push("Infield contains restricted tiles".to_owned());
    m.bcas.push(Bca { errors: vec!["DZ 0/0 is too small".to_owned()], ..bca("BCA 00003", "land_ambush", (50, 50), 204) });
    assert_eq!(counts(&p, &m, &Scope::All), [0, 0, 1, 1, 0, 2]);
    let plan = Plan::new(&p, &m, &Scope::All);
    assert_eq!(plan.of(Fate::Gone)[0].note, "Infield contains restricted tiles");

    // A second of a type at a place goes.
    let (xml, _) = terry_xml(&m.spec, &[&bca("twin", "land_bridge", (30, 30), 119)], 64, 64, p.next_id(), &|_, _| 1.0);
    p.insert_entities(&xml).expect("inserted");
    assert_eq!(counts(&p, &m, &Scope::All), [0, 0, 2, 1, 0, 2]);
}

#[test]
fn ambushes_the_game_never_uses_are_left_out() {
    use crate::cells::CellLayer;
    use crate::nogo::Allowed;
    let mut m = made();
    m.bcas.push(bca("BCA 00003", "land_ambush", (50, 50), 204));
    let p = project(&m);
    let mut l = CellLayer::filled(64, 64, true, Allowed::Land.colour());
    let counts = |m: &Made, l: &CellLayer| {
        let plan = Plan::on(&p, m, &Scope::All, Some(l));
        let gone: Vec<_> = plan.of(Fate::Gone).iter().map(|r| (r.at, r.blocked, r.partly())).collect();
        (plan.count(Fate::Same), gone)
    };
    assert_eq!(counts(&m, &l), (4, vec![]));
    // All of one's cells, which the bridge at its place has too; two of the other's.
    (0..20).flat_map(|y| (0..20).map(move |x| (x, y))).for_each(|(x, y)| assert!(l.paint(x, y, Allowed::Nothing.colour())));
    (l.paint(53, 53, Allowed::Sea.colour()), l.paint(46, 46, Allowed::Nothing.colour()));
    assert_eq!(counts(&m, &l), (2, vec![((50.0, 50.0), 2, true), ((10.0, 10.0), 64, false)]));
    let empty = TerryProject::parse(EMPTY.as_bytes().to_vec()).expect("xml");
    let plan = Plan::on(&empty, &m, &Scope::All, Some(&l));
    assert_eq!((plan.count(Fate::New), plan.count(Fate::LeftOut)), (2, 2));
    let mut kept = p.clone();
    kept.set_generated(&[id_of(&kept, "BCA 00003")], false).expect("protected");
    let plan = Plan::on(&kept, &m, &Scope::All, Some(&l));
    assert_eq!((plan.of(Fate::Protected)[0].blocked, plan.count(Fate::Gone)), (2, 1), "a protected one stays");
    m.spec.keep_unused = true;
    assert_eq!(counts(&m, &l), (4, vec![]));
}
