//! A settlement tile's walls, as a battle's `tile_upgrade` keys (docs/re/battle_xml.md, gates G4b and G3x): the upgrade groups of the
//! battle `tile_upgrades.xml` that change the tile (at a placement the group picks the settlement's variation), and the tile's own
//! escalations (`bmd_data_escalation<n>`: the buildings of its gates and towers, loaded only when the battle names one).

use wce_vfs::files::Files;

/// The battle tiles' upgrade groups (tiles.pack).
pub const FILE: &str = "terrain/tiles/battle/tile_upgrades.xml";

/// An upgrade group: its name and its upgrades' source and destination folders (lower case, `/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeGroup {
    pub name: String,
    pub upgrades: Vec<(String, String)>,
}

/// A folder as the packs list it: lower case, `/`, no trailing `/`.
fn folder(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_lowercase()
}

/// An attribute of a tag's text (`name='x'` or `name="x"`).
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let at = rest.find(name)?;
        let before = rest[..at].chars().last();
        let after = rest[at + name.len()..].trim_start();
        rest = &rest[at + name.len()..];
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }

        let Some(value) = after.strip_prefix('=') else { continue };
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| *c == '\'' || *c == '"')?;
        let value = &value[1..];
        return value.find(quote).map(|end| value[..end].to_owned());
    }
}

/// An upgrade as it is written: its paths as they are, and its line in the file (from 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upgrade {
    pub src: String,
    pub dst: String,
    pub line: usize,
}

/// A group as it is written, with the line it starts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub line: usize,

    /// Its `id`: a custom battle's, by the colour of `culture_map.png`.
    pub id: Option<i32>,

    /// That colour (`red`, `green`, `blue`).
    pub colour: Option<[u8; 3]>,
    pub upgrades: Vec<Upgrade>,
}

/// The groups of a `tile_upgrades.xml` as they are written (comments left out).
pub fn read(xml: &str) -> Vec<Group> {
    let mut text = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find("<!--") {
        text.push_str(&rest[..at]);
        let end = rest[at + 4..].find("-->").map_or(rest.len(), |end| at + 4 + end + 3);
        // (The lines keep their numbers.)
        text.extend(rest[at..end].chars().filter(|c| *c == '\n'));
        rest = &rest[end..];
    }

    text.push_str(rest);
    let mut groups: Vec<Group> = vec![];
    let mut line = 1;
    for (i, piece) in text.split('<').enumerate() {
        let tag = piece.split('>').next().unwrap_or_default();
        if i == 0 {
            // (What is before the first tag.)
        } else if let Some(t) = tag.strip_prefix("UPGRADE_GROUP") {
            let id = attribute(t, "id").and_then(|v| v.trim().parse().ok());
            let part = |name| attribute(t, name).and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v as u8);
            let colour = part("red").zip(part("green")).zip(part("blue")).map(|((r, g), b)| [r, g, b]);
            groups.push(Group { name: attribute(t, "name").unwrap_or_default(), line, id, colour, upgrades: vec![] });
        } else if let (Some(t), Some(g)) = (tag.strip_prefix("UPGRADE").filter(|t| t.starts_with(char::is_whitespace)), groups.last_mut()) {
            let path = |name| attribute(t, name).unwrap_or_default();
            g.upgrades.push(Upgrade { src: path("src"), dst: path("dst"), line });
        }

        line += piece.matches('\n').count();
    }

    groups
}

/// The groups of a `tile_upgrades.xml` (comments left out).
pub fn parse(xml: &str) -> Vec<UpgradeGroup> {
    let folders = |g: Group| g.upgrades.iter().map(|u| (folder(&u.src), folder(&u.dst))).collect();
    read(xml).into_iter().map(|g| UpgradeGroup { name: g.name.clone(), upgrades: folders(g) }).collect()
}

/// The groups that change a tile at `location` (`terrain/tiles/battle/<set>/<tile>`, any variation of it): an upgrade's source is one
/// of its variations. Each name once (the file has several groups of one name), in the file's order.
pub fn groups_of(groups: &[UpgradeGroup], location: &str) -> Vec<String> {
    let location = folder(location);
    let mut names: Vec<String> = vec![];
    for g in groups.iter().filter(|g| g.upgrades.iter().any(|(src, _)| src.rsplit_once('/').is_some_and(|(parent, _)| parent == location)))
    {
        if !names.contains(&g.name) {
            names.push(g.name.clone());
        }
    }

    names
}

/// The escalations of a tile variation's folder in the packs (`escalation1`...), in order. The game's own tiles have each as `.xml` and
/// `.bin`, a mod's can have the `.bin` alone (TDD's all do).
pub fn escalations(files: &dyn Files, variation: &str) -> Vec<String> {
    let prefix = format!("{}/bmd_data_escalation", folder(variation));
    let mut found: Vec<(u32, String)> = [".xml", ".bin"]
        .into_iter()
        .flat_map(|ext| files.list(&prefix, ext).into_iter().map(move |p| (p, ext)))
        .filter_map(|(p, ext)| {
            let n = p.strip_prefix(&prefix)?.strip_suffix(ext)?.parse::<u32>().ok()?;
            Some((n, format!("escalation{n}")))
        })
        .collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<!--
	UPGRADE_GROUP::	a comment that names <UPGRADE src='x' /> tags
-->
<TILE_UPGRADES>
	<UPGRADE_GROUP name='encampment_rom_Roman'>
		<UPGRADE src='' dst='terrain\tiles\battle\encampments\att_encampment_roman_west_8x8\att_encampment_roman_west_8x8' />
	</UPGRADE_GROUP>
	<!--
	<UPGRADE_GROUP name='commented_out'>
		<UPGRADE src='terrain\tiles\battle\settlement_western_cities\western_city_a\minor' dst='x' />
	</UPGRADE_GROUP>-->
	<UPGRADE_GROUP name="level1">
		<UPGRADE src='terrain\tiles\battle\settlement_western_cities\western_city_a\minor' dst='terrain\tiles\battle\settlement_western_cities\western_city_a\small' enable_sprawl='true'/>
	</UPGRADE_GROUP>
	<UPGRADE_GROUP name='level2'>
		<UPGRADE src='terrain\tiles\battle\settlement_western_cities\western_city_b\minor' dst='terrain\tiles\battle\settlement_western_cities\western_city_b\medium' />
	</UPGRADE_GROUP>
</TILE_UPGRADES>
"#;

    #[test]
    fn groups_and_the_tiles_they_change() {
        let g = parse(XML);
        assert_eq!(g.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["encampment_rom_Roman", "level1", "level2"]);
        assert_eq!(
            g[1].upgrades,
            [(
                "terrain/tiles/battle/settlement_western_cities/western_city_a/minor".to_owned(),
                "terrain/tiles/battle/settlement_western_cities/western_city_a/small".to_owned()
            )]
        );
        assert_eq!(groups_of(&g, r"terrain\tiles\battle\settlement_western_cities\western_city_a"), ["level1"]);
        assert_eq!(groups_of(&g, "terrain/tiles/battle/settlement_western_cities/western_city_b/"), ["level2"]);
        assert!(groups_of(&g, "terrain/tiles/battle/settlement_western_cities/western_city_c").is_empty());
    }

    #[test]
    fn lines_are_the_files() {
        let g = read(XML);
        assert_eq!(g.iter().map(|g| (g.line, g.upgrades[0].line)).collect::<Vec<_>>(), [(5, 6), (12, 13), (15, 16)]);
        assert_eq!(g[1].upgrades[0].src, r"terrain\tiles\battle\settlement_western_cities\western_city_a\minor");
        assert_eq!(read("<UPGRADE_GROUP name='custom' red='1' id='2'></UPGRADE_GROUP>")[0].id, Some(2));
    }

    /// A folder's files by their names alone.
    struct Named(&'static [&'static str]);

    impl Files for Named {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            Err(path.to_owned())
        }

        fn exists(&self, path: &str) -> bool {
            self.0.contains(&path)
        }

        fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
            self.0.iter().filter(|p| p.starts_with(prefix) && p.ends_with(extension)).map(|p| (*p).to_owned()).collect()
        }
    }

    #[test]
    fn escalations_of_both_kinds_of_file() {
        let both =
            Named(&["t/a/small/bmd_data_escalation1.bin", "t/a/small/bmd_data_escalation1.xml", "t/a/small/bmd_data_escalation3.xml"]);
        assert_eq!(escalations(&both, "t\\a\\small"), ["escalation1", "escalation3"]);
        let compiled =
            Named(&["t/a/small/bmd_data_escalation2.bin", "t/a/small/bmd_data_escalation1.bin", "t/a/medium/bmd_data_escalation3.bin"]);
        assert_eq!(escalations(&compiled, "t/a/small"), ["escalation1", "escalation2"]);
    }

    #[test]
    fn attributes() {
        assert_eq!(attribute(" src='a' dst=\"b\"", "dst").as_deref(), Some("b"));
        assert_eq!(attribute(" xsrc='a' src='b'", "src").as_deref(), Some("b"));
        assert_eq!(attribute(" src = 'a'", "src").as_deref(), Some("a"));
        assert_eq!(attribute(" dst='a'", "src"), None);
    }
}
