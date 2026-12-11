//! A settlement tile's walls, as a battle's `tile_upgrade` keys (docs/re/battle_xml.md, gates G4b and G3x): the upgrade groups of the
//! battle `tile_upgrades.xml` that change the tile (at a placement the group picks the settlement's variation), and the tile's own
//! escalations (`bmd_data_escalation<n>.xml`: the buildings of its gates and towers, loaded only when the battle names one).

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

/// The groups of a `tile_upgrades.xml` (comments left out).
pub fn parse(xml: &str) -> Vec<UpgradeGroup> {
    let mut text = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find("<!--") {
        text.push_str(&rest[..at]);
        rest = rest[at..].find("-->").map_or("", |end| &rest[at + end + 3..]);
    }

    text.push_str(rest);
    let mut groups: Vec<UpgradeGroup> = vec![];
    for tag in text.split('<').skip(1).map(|t| t.split('>').next().unwrap_or_default()) {
        if let Some(t) = tag.strip_prefix("UPGRADE_GROUP") {
            groups.push(UpgradeGroup { name: attribute(t, "name").unwrap_or_default(), upgrades: vec![] });
        } else if let (Some(t), Some(g)) = (tag.strip_prefix("UPGRADE").filter(|t| t.starts_with(char::is_whitespace)), groups.last_mut()) {
            g.upgrades.push((folder(&attribute(t, "src").unwrap_or_default()), folder(&attribute(t, "dst").unwrap_or_default())));
        }
    }

    groups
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

/// The escalations of a tile variation's folder in the packs (`escalation1`...), in order.
pub fn escalations(files: &dyn Files, variation: &str) -> Vec<String> {
    let prefix = format!("{}/bmd_data_escalation", folder(variation));
    let mut found: Vec<(u32, String)> = files
        .list(&prefix, ".xml")
        .into_iter()
        .filter_map(|p| {
            let n = p.strip_prefix(&prefix)?.strip_suffix(".xml")?.parse::<u32>().ok()?;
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
    fn attributes() {
        assert_eq!(attribute(" src='a' dst=\"b\"", "dst").as_deref(), Some("b"));
        assert_eq!(attribute(" xsrc='a' src='b'", "src").as_deref(), Some("b"));
        assert_eq!(attribute(" src = 'a'", "src").as_deref(), Some("a"));
        assert_eq!(attribute(" dst='a'", "src"), None);
    }
}
