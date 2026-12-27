use super::*;

fn tree(x: f32, z: f32) -> Tree {
    Tree { at: [x, 1.0, z], removable: 0, turn: 2, seasons: EVERY_SEASON, gone: false }
}

/// A list of three models: two trees, none, one.
fn file() -> Vec<u8> {
    let mut b = 3u32.to_le_bytes().to_vec();
    b.extend([0f32, 0.0, 100.0, 50.0].iter().flat_map(|v| v.to_le_bytes()));
    b.extend(3u32.to_le_bytes());
    for (path, trees) in [("A\\Oak.m", vec![(10f32, 20f32), (30.0, 40.0)]), ("a/none.m", vec![]), ("a/palm.m", vec![(50.0, 25.0)])] {
        b.extend((path.len() as u16).to_le_bytes());
        b.extend(path.as_bytes());
        b.extend((trees.len() as u32).to_le_bytes());
        for (x, z) in trees {
            b.extend([x, -0.0, z].iter().flat_map(|v| v.to_le_bytes()));
            b.extend([1, 4, 7]);
        }
    }
    b
}

const NO: fn(f64, f64) -> f32 = |_, _| 0.0;

#[test]
fn a_list_comes_back_as_it_was() {
    let f = Forest::parse(&file()).unwrap();
    assert_eq!((f.standing(), f.kinds[0].model()), (3, "a/oak.m".to_owned()));
    assert_eq!(f.write(NO), file());
}

#[test]
fn a_bad_list_is_refused() {
    let mut b = file();
    assert!(Forest::parse(&b[..b.len() - 1]).is_err());
    b.push(0);
    assert!(Forest::parse(&b).is_err());
    b[0] = 4;
    assert!(Forest::parse(&b).is_err());
}

#[test]
fn an_edit_changes_its_tree_alone() {
    let was = Forest::parse(&file()).unwrap();
    let mut f = was.clone();
    assert!(f.edit(TreeId { kind: 0, tree: 1 }, |t| t.turn = 5));
    let (a, b) = (file(), f.write(NO));
    assert_eq!((a.len(), a.iter().zip(&b).filter(|(a, b)| a != b).count()), (b.len(), 1));
    // The other models' trees are still the same ones in memory.
    assert!(Arc::ptr_eq(&was.kinds[2].trees, &f.kinds[2].trees));
}

#[test]
fn a_deleted_tree_leaves_the_others_their_places() {
    let mut f = Forest::parse(&file()).unwrap();
    let (first, second) = (TreeId { kind: 0, tree: 0 }, TreeId { kind: 0, tree: 1 });
    assert!(f.delete(first) && !f.delete(first));
    assert_eq!(f.tree(second).unwrap().at[0], 30.0);
    assert_eq!(f.write(NO).len(), file().len() - RECORD);

    // Its last tree gone, the model goes from the file; the one that had none stays.
    f.delete(second);
    let again = Forest::parse(&f.write(NO)).unwrap();
    assert_eq!(again.kinds.iter().map(TreeKind::model).collect::<Vec<_>>(), ["a/none.m", "a/palm.m"]);
}

#[test]
fn a_new_model_joins_the_list_and_a_known_one_does_not() {
    let mut f = Forest::parse(&file()).unwrap();
    assert_eq!(f.add("a/oak.m", tree(1.0, 1.0)).unwrap(), TreeId { kind: 0, tree: 2 });
    assert_eq!(f.add("a/pine.m", tree(1.0, 1.0)).unwrap(), TreeId { kind: 3, tree: 0 });
    let moved = f.set_model(TreeId { kind: 2, tree: 0 }, "a/pine.m").unwrap();
    assert_eq!((moved, f.standing(), f.tree(moved).unwrap().at[0]), (TreeId { kind: 3, tree: 1 }, 5, 50.0));
    assert!(f.add("", tree(1.0, 1.0)).is_err());
}

#[test]
fn trees_are_raised_where_the_land_is() {
    let f = Forest::parse(&file()).unwrap();
    let up = Forest::parse(&f.write(|u, v| if u < 0.2 && v > 0.5 { 2.0 } else { 0.0 })).unwrap();
    assert_eq!(up.kinds[0].trees.iter().map(|t| t.at[1]).collect::<Vec<_>>(), [2.0, 0.0]);
}
