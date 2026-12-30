use super::super::town_upgrades::Kind;
use super::super::town_upgrades::tests::{A, B, XML, db, people};
use super::*;

const MEN: &str = "terrain\\tiles\\battle\\settlement_men";
const ELVES: &str = "terrain\\tiles\\battle\\settlement_elves\\city_a\\minor";

fn open(xml: &str) -> (Upgrades, UpgradesFile) {
    (Upgrades::new(xml, &db()), UpgradesFile::parse(xml.as_bytes().to_vec()).unwrap())
}

fn index(u: &Upgrades, name: &str) -> usize {
    u.groups.iter().position(|g| g.name == name).unwrap()
}

#[test]
fn what_groups_are_for() {
    let peoples = [people("men"), people("elves")];
    let of = |n: &str| purpose_of(n, &peoples);
    assert_eq!(of("men"), Purpose::Settlement);
    assert_eq!(of("level2_men_culture"), Purpose::Settlement);
    assert_eq!(of("level2"), Purpose::Level);
    assert_eq!(of("encampment_elves_culture"), Purpose::Encampment);
    assert_eq!(of("encampment_elves"), Purpose::Unasked);
    assert_eq!(of("farm_nordic"), Purpose::Farm);
    assert_eq!(of("farm_elves"), Purpose::Unasked);
    assert_eq!((of("road"), of("naval_normal"), of("level2_orcs")), (Purpose::Road, Purpose::Naval, Purpose::Unasked));
}

#[test]
fn lines_are_added_changed_and_moved() {
    let (u, f) = open(XML);
    let g = index(&u, "level2_men");
    let small = format!("{MEN}\\city_a\\small");

    // After the group's first line; the rest byte for byte.
    let out = u.line_added(&f, g, Some(0), "settlement_men\\city_a\\small", "settlement_men\\city_b\\medium").unwrap();
    let line = format!("<UPGRADE src='{small}' dst='{MEN}\\city_b\\medium' />\n");
    assert_eq!(out.text().replacen(&line, "", 1), XML);
    assert_eq!(u.with(&out.text()).groups[g].upgrades[1].src, small);

    // What the game passes over: no tile, another size, a set without counterparts, no source, the same again.
    for (src, dst) in [
        ("settlement_men\\city_a\\huge", "settlement_men\\city_b\\small"),
        (A, "settlement_men\\city_a\\huge"),
        (A, "settlement_men\\hall\\small"),
        ("settlement_orcs", "settlement_elves"),
        ("settlement_men", "settlement_orcs"),
        ("", "settlement_men\\hall\\small"),
        (A, "settlement_men\\city_b\\small"),
    ] {
        assert!(u.line_added(&f, g, None, src, dst).is_err(), "{src} -> {dst}");
    }
    assert_eq!(u.counterparts("settlement_men", "settlement_elves"), (1, 6));
    assert!(u.line_added(&f, g, None, "settlement_men", "settlement_elves").is_ok());

    let at = At { group: g, upgrade: 0 };
    let out = u.line_set(&f, at, B, &small).unwrap();
    assert_eq!(out.text().lines().zip(XML.lines()).filter(|(a, b)| a != b).count(), 1);

    let down = u.line_moved(&f, at, true).unwrap();
    let now = u.with(&down.text());
    assert_eq!(now.groups[g].upgrades[1].dst, u.groups[g].upgrades[0].dst);
    assert_eq!(now.line_moved(&down, At { group: g, upgrade: 1 }, false).unwrap().save(), XML.as_bytes());
    assert!(u.line_moved(&f, at, false).is_err());
}

#[test]
fn groups_are_made_and_taken_out() {
    let (u, f) = open(XML);
    let peoples = [people("men"), people("elves")];
    assert!(u.group_added(&f, "men", &peoples).is_err(), "its name is taken");
    assert!(u.group_added(&f, "a b", &peoples).is_err());

    // After the last of its purpose, and a line in it.
    let out = u.group_added(&f, "level1_men", &peoples).unwrap();
    let now = u.with(&out.text());
    let g = index(&now, "level1_men");
    assert_eq!(now.groups[g - 1].name, "level1_elves");
    let filled = now.line_added(&out, g, None, A, B).unwrap();
    assert_eq!(u.with(&filled.text()).groups[g].upgrades.len(), 1);
    assert_eq!(now.group_removed(&out, g).unwrap().save(), XML.as_bytes());

    let out = u.group_copied(&f, 0, "level1_men").unwrap();
    let now = u.with(&out.text());
    assert_eq!((now.groups[1].name.as_str(), now.groups[1].upgrades.len()), ("level1_men", 2));
    assert_eq!(now.group_removed(&out, 1).unwrap().save(), XML.as_bytes());

    let moved = u.group_moved(&f, 0, true, &peoples).unwrap();
    let now = u.with(&moved.text());
    assert_eq!(now.groups[1].name, "men");
    assert_eq!(now.group_moved(&moved, 1, false, &peoples).unwrap().save(), XML.as_bytes());

    // A comment stays with the line it is after.
    let (u, f) = open(&XML.replacen("minor'/>\n</", "minor'/> <!-- b -->\n</", 1));
    let out = u.line_added(&f, 0, None, A, B).unwrap();
    assert!(out.text().contains("<!-- b -->\n<UPGRADE"));

    // One of comments alone keeps them.
    let xml = "<TILE_UPGRADES>\r\n\t<UPGRADE_GROUP name='road'>\r\n\t\t<!-- none -->\r\n\t</UPGRADE_GROUP>\r\n</TILE_UPGRADES>";
    let (u, f) = open(xml);
    let out = u.line_added(&f, 0, None, A, B).unwrap();
    assert_eq!(out.text().replacen(&format!("\r\n\t\t<UPGRADE src='{A}' dst='{B}' />"), "", 1), xml);
}

#[test]
fn an_encampment_has_one_camp() {
    let peoples = [people("elves")];
    let (u, f) = open("<TILE_UPGRADES/>");
    let f = u.group_added(&f, "encampment_elves_culture", &peoples).unwrap();
    let u = u.with(&f.text());
    let f = u.line_added(&f, 0, None, "", "settlement_men\\hall\\small").unwrap();
    let u = u.with(&f.text());
    assert_eq!(u.groups[0].upgrades[0].src, "");
    assert!(u.line_added(&f, 0, None, "", ELVES).is_err());
    assert!(u.line_set(&f, At { group: 0, upgrade: 0 }, "", ELVES).is_ok());
    assert_eq!(u.camps()[0], "settlement_men\\hall\\small");
}

#[test]
fn custom_battles_are_numbered_as_the_game_counts() {
    let (mut u, mut f) = open("<TILE_UPGRADES/>");
    for k in 0..5_u8 {
        f = u.custom_added(&f, &format!("custom_{k}"), [k, 0, 0]).unwrap();
        u = u.with(&f.text());
    }
    assert_eq!(u.groups.iter().map(|g| g.id).collect::<Vec<_>>(), (0..5).map(Some).collect::<Vec<_>>());
    assert!(u.custom_added(&f, "sixth", [9, 9, 9]).err().unwrap().contains('5'));
    assert!(u.custom_coloured(&f, 1, [0, 0, 0]).is_err(), "the first has it");
    assert_eq!(u.with(&u.custom_coloured(&f, 1, [7, 8, 9]).unwrap().text()).groups[1].colour, Some([7, 8, 9]));

    // The places of those after one taken out change, and their ids with them.
    let out = u.group_removed(&f, 1).unwrap();
    let now = u.with(&out.text());
    assert_eq!(now.groups.iter().map(|g| (g.name.as_str(), g.id)).nth(1), Some(("custom_2", Some(1))));
    assert!((0..4).all(|g| now.custom_wrong(g).is_none()));

    let (u, _) = open("<A><UPGRADE_GROUP name='x' id='3' red='1' green='1' blue='1'/><UPGRADE_GROUP name='y' id='1'/></A>");
    assert!(u.custom_wrong(0).unwrap().contains("number 0") && u.custom_wrong(1).unwrap().contains("no colour"));
}

#[test]
fn a_culture_from_another() {
    let (u, f) = open(XML);
    let sets = [("settlement_men".to_owned(), "settlement_elves".to_owned())].into();
    let mut swaps = Swaps { sets, ..Default::default() };

    // The elves have no city_b: it is to be chosen; the misspelt lines aren't copied.
    let made = u.copied("men", "orcs", &swaps);
    let of = |l: &str| made.layouts.iter().find(|x| told(&x.0) == l).unwrap().1.clone();
    assert_eq!(of("settlement_men\\city_a").as_deref().map(told), Some("settlement_elves\\city_a"));
    assert_eq!(of("settlement_men\\city_b"), None);
    assert_eq!((made.lines.len(), made.ready(), made.kept), (3, 1, 0));

    swaps.layouts.insert(format!("{MEN}\\city_b"), format!("{MEN}\\city_b"));
    let made = u.copied("men", "orcs", &swaps);
    let out = u.with_copied(&f, &made).unwrap();
    let now = u.with(&out.text());
    assert_eq!(now.groups[index(&now, "orcs")].upgrades[0].dst, ELVES);
    assert_eq!(now.groups[index(&now, "level2_orcs")].upgrades[0].dst, format!("{MEN}\\city_b\\small"));
    // Again: nothing left.
    let again = now.copied("men", "orcs", &swaps);
    assert_eq!((again.lines.len(), again.kept), (0, 3));
}

#[test]
fn a_set_by_its_path_is_told() {
    let (u, _) = open(&XML.replace("src='settlement_men'", "src='terrain\\tiles\\battle\\settlement_men'"));
    let found = u.problems(&Default::default());
    assert!(found.iter().any(|p| p.kind == Kind::NoSource && p.text.contains("name alone")));
}
