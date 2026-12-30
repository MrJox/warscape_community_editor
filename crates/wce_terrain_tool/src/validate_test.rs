use super::*;

fn ground(kind: Kind, off: f64, cell: (i32, i32), own: bool) -> Finding {
    Finding { bed: Some((kind, off)), own, ..Finding::new(Severity::Warning, format!("{cell:?}"), Some(cell)) }
}

#[test]
fn the_ground_is_told_of_by_kind_with_its_worst_place_and_the_kits_apart() {
    let found = fold_beds(vec![
        ground(Kind::Ford, 2.0, (1, 1), false),
        Finding::new(Severity::Error, "another".to_owned(), None),
        ground(Kind::Ford, 9.5, (2, 2), false),
        ground(Kind::Ford, 30.0, (3, 3), true),
        ground(Kind::River, 6.0, (4, 4), false),
    ]);
    let texts: Vec<(&str, bool, Option<(i32, i32)>)> = found.iter().map(|f| (f.text.as_str(), f.own, f.cell)).collect();
    assert_eq!(
        texts,
        [
            ("another", false, None),
            ("2 fords aren't level (the worst by 9.5 m at 2, 2): Bed the tiles... puts it right", false, Some((2, 2))),
            ("1 ford isn't level (by 30.0 m at 3, 3): Bed the tiles... puts it right", true, Some((3, 3))),
            ("1 stretch of river climbs on its way down (by 6.0 m at 4, 4): Bed the tiles... lists them", false, Some((4, 4))),
        ]
    );
}
