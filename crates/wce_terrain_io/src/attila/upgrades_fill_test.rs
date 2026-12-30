use wce_tile::battle_map::tile_db::{Tile, TileDatabase, TileSet, Variation};

use super::super::battle_checks::Settlement;
use super::super::town_upgrades::{Owner, Town};
use super::*;

fn db() -> TileDatabase {
    let tile = |set: usize, location: &str| Tile {
        location: format!("terrain\\tiles\\battle\\{location}"),
        set: Some(set),
        width: 8,
        height: 8,
        colour: [0.0; 3],
        mask: vec![],
        random_rotatable: false,
        encampable: false,
        variations: ["minor", "small"].map(|v| Variation { location: v.to_owned(), colour: [0.0; 3], barbarian: false }).to_vec(),
        links: vec![],
        link_targets: vec![],
        id: 0,
    };
    let men = ["men_city_a", "men_city_b", "men_city_c", "men_city_d", "men_city_bree", "men_city_dale", "men_city_new"];
    let mut tiles: Vec<Tile> = men.iter().map(|t| tile(0, &format!("settlement_men\\{t}"))).collect();
    tiles.extend(["orc_city_a", "orc_city_b", "orc_city_c"].map(|t| tile(1, &format!("settlement_orc\\{t}"))));
    let set = |name: &str| TileSet { name: name.to_owned(), ..Default::default() };
    TileDatabase { sets: vec![set("settlement_men"), set("settlement_orc")], tiles, ..Default::default() }
}

/// Men and orcs' lines for the towns `a`, `b`, `bree` and `dale` at both levels.
fn xml() -> String {
    let mut out = "<TILE_UPGRADES>\n".to_owned();
    for (group, size) in [("men", "minor"), ("level2_men", "small"), ("orcs", "minor"), ("level2_orcs", "small")] {
        out += &format!("\t<UPGRADE_GROUP name='{group}'>\n");
        for town in ["a", "b", "bree", "dale"] {
            let to = if group.ends_with("orcs") && town.len() == 1 { "settlement_orc\\orc" } else { "settlement_men\\men" };
            out += &format!(
                "\t\t<UPGRADE src='terrain\\tiles\\battle\\settlement_men\\men_city_{town}\\minor' \
                 dst='terrain\\tiles\\battle\\{to}_city_{town}\\{size}' />\n"
            );
        }
        out += "\t</UPGRADE_GROUP>\n";
    }
    out + "</TILE_UPGRADES>\n"
}

/// The table of these painted towns for men and orcs.
fn table(u: &Upgrades, towns: &[&str]) -> Table {
    let people = |k: &str| People { key: k.to_owned(), culture: format!("{k}_culture"), name: k.to_owned() };
    let peoples: Vec<Owner> = ["men", "orcs"].map(|k| Owner { people: people(k), starts: true }).to_vec();
    let town = |t: &&str| {
        let painted = format!("terrain\\tiles\\battle\\settlement_men\\men_city_{t}\\minor");
        let settlement = Settlement { region: (*t).to_owned(), top: 4, level: 1, ..Default::default() };
        let of = |o: &Owner| (1..=4).map(|l| u.resolve(&painted, &Upgrades::asked(&o.people, l, false))).collect();
        Town { settlement, rect: [0; 4], cells: peoples.iter().map(of).collect(), painted }
    };
    let towns = towns.iter().map(town).collect();
    Table { towns, peoples }
}

fn offers(gaps: &[Gap]) -> Vec<(usize, &str, Option<(&str, Why)>)> {
    let end = |l: &str| split(l).1.to_owned().leak() as &str;
    gaps.iter().map(|g| (g.owners[0], end(&g.layout), g.offer.as_ref().map(|o| (end(&o.layout), o.why)))).collect()
}

#[test]
fn what_all_the_lines_agree_on_is_offered() {
    let u = Upgrades::new(&xml(), &db());
    assert!(u.gaps(&table(&u, &["a", "bree"])).is_empty());

    let gaps = u.gaps(&table(&u, &["a", "c", "d", "new"]));
    let expected = [
        (0, "men_city_c", Some(("men_city_c", Why::Series))),
        (1, "men_city_c", Some(("orc_city_c", Why::Series))),
        (0, "men_city_d", Some(("men_city_d", Why::Series))),
        // The orcs have no d: to be chosen, from their own first.
        (1, "men_city_d", None),
        (0, "men_city_new", Some(("men_city_new", Why::Named))),
        (1, "men_city_new", Some(("men_city_new", Why::Named))),
    ];
    assert_eq!(offers(&gaps), expected);
    assert_eq!(u.layouts(&gaps[3])[..2], ["settlement_orc\\orc_city_a", "settlement_orc\\orc_city_b"]);

    // Two of the series don't go letter to letter: nothing is offered.
    let u = u.with(&xml().replace("orc_city_a", "orc_city_x").replace("orc_city_b", "orc_city_a").replace("orc_city_x", "orc_city_b"));
    assert_eq!(offers(&u.gaps(&table(&u, &["c"])))[1], (1, "men_city_c", None));
}

#[test]
fn a_level_without_a_line_is_a_gap() {
    let text = xml().replace("level2_orcs", "level2_gone");
    let u = Upgrades::new(&text, &db());
    let gaps = u.gaps(&table(&u, &["a", "bree"]));
    assert_eq!(
        offers(&gaps),
        [(1, "men_city_a", Some(("orc_city_a", Why::Itself))), (1, "men_city_bree", Some(("men_city_bree", Why::Itself)))]
    );
    assert_eq!(gaps[0].missing.iter().map(|m| m.1).collect::<Vec<_>>(), [2]);
}

#[test]
fn the_lines_are_written_where_the_others_are() {
    let text = xml();
    let u = Upgrades::new(&text, &db());
    let t = table(&u, &["c", "d"]);
    let gaps = u.gaps(&t);
    let file = UpgradesFile::parse(text.clone().into_bytes()).unwrap();
    let all: Vec<(&Gap, &str)> = gaps.iter().map(|g| (g, g.offer.as_ref().map_or("settlement_orc\\orc_city_a", |o| &o.layout))).collect();
    let out = u.filled(&file, &t, &all).unwrap().text();

    // In the groups there are of theirs; the rest is as it was.
    let mut lines = text.lines();
    let mut next = lines.next();
    for l in out.lines().filter(|l| !l.contains("city_c\\minor'") && !l.contains("city_d\\minor'")) {
        assert_eq!(Some(l), next);
        next = lines.next();
    }
    let now = u.with(&out);
    assert!(next.is_none() && now.gaps(&table(&now, &["c", "d"])).is_empty());
    assert_eq!(now.groups.iter().map(|g| g.upgrades.len()).collect::<Vec<_>>(), [6; 4]);

    // A people without any: groups of its culture's are made.
    let text = text.replace("orcs", "elves");
    let u = u.with(&text);
    let t = table(&u, &["a"]);
    let gaps = u.gaps(&t);
    assert_eq!((gaps.len(), gaps[0].whom, &gaps[0].offer), (1, Whom::Culture, &None));
    let file = UpgradesFile::parse(text.into_bytes()).unwrap();
    let now = u.with(&u.filled(&file, &t, &[(&gaps[0], "settlement_orc\\orc_city_a")]).unwrap().text());
    let names: Vec<&str> = now.groups[4..].iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["level1_orcs_culture", "level2_orcs_culture"]);
}
