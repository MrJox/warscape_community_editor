use super::super::town_upgrades::tests::{A, B, XML, db, people};
use super::*;

const SMALL: &str = "terrain\\tiles\\battle\\settlement_men\\city_b\\small";

fn case<'a>(painted: &'a str, people: &'a People, level: u32) -> Case<'a> {
    Case { painted, people, level, capital: false, top: 4 }
}

fn tile(u: &Upgrades, c: Case) -> String {
    u.resolve(c.painted, &c.asked()).tile().to_owned()
}

fn open() -> (Upgrades, UpgradesFile) {
    (Upgrades::new(XML, &db()), UpgradesFile::parse(XML.as_bytes().to_vec()).unwrap())
}

/// The lines that differ, of two texts with as many lines.
fn differ(a: &str, b: &str) -> Vec<usize> {
    assert_eq!(a.lines().count(), b.lines().count());
    a.lines().zip(b.lines()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i + 1).collect()
}

#[test]
fn a_line_is_changed_and_the_rest_kept() {
    let (u, f) = open();
    assert_eq!(f.save(), XML.as_bytes());

    // Its own line, on line 7.
    let men = people("men");
    let out = u.changed(&f, case(A, &men, 4), Whom::People, "settlement_men\\city_a\\small").unwrap();
    assert_eq!(differ(XML, &out.text()), [7]);
    let now = u.with(&out.text());
    assert_eq!(told(&tile(&now, case(A, &men, 4))), "settlement_men\\city_a\\small");
    assert_eq!(told(&tile(&now, case(A, &men, 1))), "settlement_men\\city_a\\minor");

    // The first level's, in the group for every level: the second has its own.
    let out = u.changed(&f, case(A, &men, 1), Whom::People, "settlement_men\\city_a\\small").unwrap();
    assert_eq!(differ(XML, &out.text()), [3]);
    // A third would go by it too: a line for the first alone.
    let more = Case { top: 5, ..case(A, &men, 1) };
    assert_eq!(u.place(more, Whom::People), "level1_men");

    // No tile, and one of another size.
    assert!(u.changed(&f, case(A, &men, 4), Whom::People, "settlement_men\\city_a\\huge").is_err());
    assert!(u.changed(&f, case(A, &men, 4), Whom::People, "settlement_men\\hall\\small").err().unwrap().contains("4 x 4"));
}

#[test]
fn a_line_or_a_group_is_added() {
    let (u, f) = open();
    let elves = people("elves");

    // To the group there is: over the line about the whole set.
    let out = u.changed(&f, case(A, &elves, 1), Whom::People, SMALL).unwrap();
    let line = format!("<UPGRADE src='{A}' dst='{SMALL}' />\n");
    assert_eq!(out.text().replacen(&line, "", 1), XML);
    assert_eq!(tile(&u.with(&out.text()), case(A, &elves, 1)), SMALL);

    // To one of its own.
    let orcs = people("orcs");
    let out = u.changed(&f, case(B, &orcs, 4), Whom::Culture, SMALL).unwrap();
    let now = u.with(&out.text());
    assert_eq!((now.groups.len(), now.groups[5].name.as_str()), (6, "level2_orcs_culture"));
    assert_eq!((tile(&now, case(B, &orcs, 4)).as_str(), tile(&now, case(B, &orcs, 1)).as_str()), (SMALL, B));
    assert!(out.text().starts_with(XML.strip_suffix("</TILE_UPGRADES>").unwrap()));

    // For the culture: the people's own line, asked for first, goes.
    let men = people("men");
    let out = u.changed(&f, case(A, &men, 4), Whom::Culture, "settlement_men\\city_a\\small").unwrap();
    let now = u.with(&out.text());
    assert!(now.lines_of("level2_men", A).is_empty() && now.lines_of("level2_men_culture", A).len() == 1);

    // A line about the whole set of the people's stays, and would decide.
    assert!(u.changed(&f, case(A, &elves, 1), Whom::Culture, SMALL).is_err());
}

#[test]
fn a_line_is_taken_away() {
    let (u, f) = open();
    let men = people("men");
    let out = u.undecided(&f, case(A, &men, 4)).unwrap();
    assert_eq!(out.text().lines().count(), XML.lines().count() - 1);
    assert_eq!(tile(&u.with(&out.text()), case(A, &men, 4)), A);

    assert!(u.undecided(&f, case(A, &people("elves"), 1)).is_err());
    assert!(u.undecided(&f, case(A, &people("orcs"), 1)).is_err());
}

#[test]
fn problems_are_put_right() {
    let (u, f) = open();
    let found = u.problems(&Default::default());
    let of = |k: Kind| found.iter().filter(|p| p.kind == k).cloned().collect::<Vec<_>>();
    let all: Vec<Problem> = found.iter().filter(|p| p.kind.is_fixable()).cloned().collect();
    assert_eq!([Kind::Spelling, Kind::NoSource, Kind::Again].map(|k| of(k).len()), [1, 1, 1]);
    let out = u.fixed(&f, &all).unwrap();
    let left = u.with(&out.text()).problems(&Default::default());
    assert!(left.iter().all(|p| !p.kind.is_fixable()));

    let gone = of(Kind::NoTarget);
    assert!(u.fixed(&f, &gone).is_err());
    let out = u.retargeted(&f, &gone[0].at, SMALL).unwrap();
    assert_eq!(differ(XML, &out.text()), [8]);
    assert!(u.retargeted(&f, &gone[0].at, "settlement_men\\hall\\small").is_err());
}

#[test]
fn a_file_laid_out_otherwise_is_not_edited() {
    let parse = |t: &str| UpgradesFile::parse(t.as_bytes().to_vec());
    assert!(parse("<TILE_UPGRADES><UPGRADE_GROUP name='a'>").is_err());
    assert!(parse("<TILE_UPGRADES><UPGRADE_GROUP name='a'/><UPGRADE src='a' dst='b'/></TILE_UPGRADES>").is_err());
}
