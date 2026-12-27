//! What a campaign's characters can be made of, from the game's tables: each faction's names, agents, units, usual general's unit, party
//! and looks. For the start's armies, navies and agents (`wce_terrain::campaign_characters`).

use std::collections::{HashMap, HashSet};

use wce_vfs::db::loc_texts;

use super::start::CampaignSource;

const NAME_TEXTS: &str = "names_name_";

/// The kinds of a name (`names.type`), the order of a character's name columns.
pub const FORENAME: usize = 0;
pub const FAMILY_NAME: usize = 1;

/// A faction's facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactionFacts {
    pub culture: String,
    pub subculture: String,
    military_group: String,
    name_group: String,

    /// The party that rules it: its generals'.
    pub party: String,

    /// The unit its generals and its admirals have as their own.
    pub general_unit: Option<String>,
    pub admiral_unit: Option<String>,

    /// The kinds of agent it can have (`spy`, `champion`...), without generals.
    pub agents: Vec<String>,
}

/// A name of the game (`names`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub id: String,
    pub text: String,
    group: String,
    kind: usize,
    male: bool,
}

/// An art set of the campaign's characters.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ArtSet {
    id: String,
    agent: String,
    male: bool,
    culture: String,
    subculture: String,
    faction: String,
}

#[derive(Clone, Debug, Default)]
pub struct Roster {
    factions: HashMap<String, FactionFacts>,
    names: Vec<Name>,

    /// Place in `names`, by id.
    name_of: HashMap<String, usize>,
    units_of_group: HashMap<String, HashSet<String>>,
    pub naval: HashSet<String>,
    art_sets: Vec<ArtSet>,
}

fn truth(v: Option<&String>) -> bool {
    v.is_some_and(|v| v == "true" || v == "1")
}

/// `names.gender` as compiled: 0 men's, 1 women's, 2 both's.
const FEMALE: &str = "1";

impl Roster {
    /// Reads the tables (seconds: on a worker).
    #[must_use]
    pub fn read(source: &CampaignSource) -> Self {
        let mut out = Self::default();
        let text = |r: &wce_vfs::db::Row, c: &str| r.get(c).cloned().unwrap_or_default();
        for r in source.rows("units_to_groupings_military_permissions_tables") {
            out.units_of_group.entry(text(&r, "military_group")).or_default().insert(text(&r, "unit"));
        }
        out.naval = source.rows("main_units_tables").iter().filter(|r| truth(r.get("is_naval"))).map(|r| text(r, "unit")).collect();

        let mut texts = loc_texts(source.files.as_ref(), &[NAME_TEXTS]).remove(NAME_TEXTS).unwrap_or_default();
        for r in source.rows("names_tables") {
            let id = text(&r, "id");
            let Some(name) = texts.remove(&id).filter(|t| !t.is_empty()) else { continue };
            let Some(kind) = r.get("type").and_then(|k| k.parse().ok()) else { continue };
            out.names.push(Name { id, text: name, group: text(&r, "names_group"), kind, male: text(&r, "gender") != FEMALE });
        }
        out.names.sort_by(|a, b| a.text.to_lowercase().cmp(&b.text.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        out.name_of = out.names.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();

        out.art_sets = source
            .rows("campaign_character_art_sets_tables")
            .iter()
            .filter(|r| !truth(r.get("is_custom")))
            .map(|r| ArtSet {
                id: text(r, "art_set_id"),
                agent: text(r, "agent_type"),
                male: truth(r.get("is_male")),
                culture: text(r, "culture"),
                subculture: text(r, "subculture"),
                faction: text(r, "faction"),
            })
            .collect();

        let cultures: HashMap<String, String> =
            source.rows("cultures_subcultures_tables").iter().map(|r| (text(r, "subculture"), text(r, "culture"))).collect();
        let ruling: HashSet<String> =
            source.rows("political_parties_tables").iter().filter(|r| truth(r.get("playable"))).map(|r| text(r, "key")).collect();
        let parties: HashMap<String, String> = source
            .rows("faction_political_parties_junctions_tables")
            .iter()
            .filter(|r| r.get("political_party_key").is_some_and(|p| ruling.contains(p)))
            .map(|r| (text(r, "faction_key"), text(r, "political_party_key")))
            .collect();
        // The kinds of agent a faction may recruit at all: garrisons' colonels and ministers have a cap of 0.
        let capped: HashSet<String> = source
            .rows("agents_tables")
            .iter()
            .filter(|r| r.get("faction_total_cap").and_then(|c| c.parse::<i64>().ok()).is_some_and(|c| c > 0))
            .map(|r| text(r, "key"))
            .collect();
        let agents: Vec<(String, String)> =
            source.rows("agent_culture_details_tables").iter().map(|r| (text(r, "culture"), text(r, "agent"))).collect();
        let commanders = source.rows("commander_unit_permissions_tables");
        let upgrades: Vec<(String, String)> =
            source.rows("technology_unit_upgrades_tables").iter().map(|r| (text(r, "unit"), text(r, "target_unit"))).collect();

        for r in source.rows("factions_tables") {
            let (key, subculture) = (text(&r, "key"), text(&r, "subculture"));
            let mut f = FactionFacts {
                culture: cultures.get(&subculture).cloned().unwrap_or_default(),
                subculture,
                military_group: text(&r, "military_group"),
                name_group: text(&r, "name_group"),
                party: parties.get(&key).cloned().unwrap_or_default(),
                ..Default::default()
            };
            for (_, agent) in agents.iter().filter(|(c, a)| *c == f.culture && capped.contains(a) && a != "general") {
                if !f.agents.contains(agent) {
                    f.agents.push(agent.clone());
                }
            }

            // As the game picks a general's own unit (rpfm's `world::bodyguards`): of the faction's, its subculture's and its culture's
            // the first none of the others upgrades into.
            let allowed = out.units_of_group.get(&f.military_group);
            let own = |naval: bool| {
                let mut units: Vec<&String> = vec![];
                for c in &commanders {
                    let at = |column: &str| c.get(column).map_or("", String::as_str);
                    let (faction, sub) = (at("faction_key"), at("subculture_key"));
                    let ours =
                        faction == key || faction.is_empty() && (sub == f.subculture || sub.is_empty() && at("culture_key") == f.culture);
                    if let Some(u) = c.get("unit_key").filter(|u| {
                        ours && allowed.is_some_and(|a| a.contains(*u)) && out.naval.contains(*u) == naval && !units.contains(u)
                    }) {
                        units.push(u);
                    }
                }
                let better: HashSet<&String> = upgrades.iter().filter(|(u, _)| units.contains(&u)).map(|(_, t)| t).collect();
                units.into_iter().find(|u| !better.contains(u)).cloned()
            };
            (f.general_unit, f.admiral_unit) = (own(false), own(true));
            out.factions.insert(key, f);
        }
        out
    }

    #[must_use]
    pub fn faction(&self, key: &str) -> Option<&FactionFacts> {
        self.factions.get(key)
    }

    /// Whether a faction can recruit a unit (its military group has it).
    #[must_use]
    pub fn recruits(&self, faction: &str, unit: &str) -> bool {
        self.factions.get(faction).and_then(|f| self.units_of_group.get(&f.military_group)).is_some_and(|u| u.contains(unit))
    }

    /// A name's text by its id.
    #[must_use]
    pub fn name(&self, id: &str) -> Option<&str> {
        self.name_of.get(id).map(|&i| self.names[i].text.as_str())
    }

    /// A character's names, as the game's order for most of them: forename, family name, clan name, other name.
    #[must_use]
    pub fn full_name(&self, names: &[String; 4]) -> String {
        names.iter().filter_map(|n| self.name(n)).collect::<Vec<_>>().join(" ")
    }

    /// The names a faction gives its men (`male`) or its women, of a kind ([`FORENAME`], [`FAMILY_NAME`]), by their text.
    pub fn names_of<'a>(&'a self, faction: &str, male: bool, kind: usize) -> impl Iterator<Item = &'a Name> + 'a {
        let group = self.factions.get(faction).map(|f| f.name_group.clone()).unwrap_or_default();
        self.names.iter().filter(move |n| n.male == male && n.kind == kind && n.group == group)
    }

    /// One of the faction's men's (`male`) or women's forenames, by `seed`; empty when it has none.
    #[must_use]
    pub fn draw_forename(&self, faction: &str, male: bool, seed: u64) -> String {
        let names: Vec<&Name> = self.names_of(faction, male, FORENAME).collect();
        // A seed's neighbours far apart (Fibonacci hashing).
        let at = (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize;
        names.get(at % names.len().max(1)).map(|n| n.id.clone()).unwrap_or_default()
    }

    /// The looks the game would draw a faction's man (`male`) or woman of `agent` from: its own, its subculture's or its culture's.
    #[must_use]
    pub fn art_sets(&self, faction: &str, male: bool, agent: &str) -> Vec<&str> {
        let Some(f) = self.factions.get(faction) else { return vec![] };
        self.art_sets
            .iter()
            .filter(|s| s.agent == agent && s.male == male)
            .filter(|s| {
                s.faction == faction
                    || s.faction.is_empty() && (s.subculture == f.subculture || s.subculture.is_empty() && s.culture == f.culture)
            })
            .map(|s| s.id.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_factions_men_and_drawn_among_them() {
        let name =
            |id: &str, group: &str, kind, male| Name { id: id.to_owned(), text: format!("N{id}"), group: group.to_owned(), kind, male };
        let names = vec![
            name("1", "a", 0, true),
            name("2", "a", 0, false),
            name("3", "b", 0, true),
            name("4", "a", 1, true),
            name("5", "a", 0, true),
        ];
        let facts = FactionFacts { name_group: "a".to_owned(), ..Default::default() };
        let r = Roster {
            factions: [("f".to_owned(), facts)].into(),
            name_of: names.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect(),
            names,
            ..Default::default()
        };
        assert_eq!(r.names_of("f", true, FORENAME).map(|n| n.id.as_str()).collect::<Vec<_>>(), ["1", "5"]);
        assert!((0..50).all(|s| ["1", "5"].contains(&r.draw_forename("f", true, s).as_str())));
        assert_ne!((0..50).map(|s| r.draw_forename("f", true, s)).collect::<HashSet<_>>().len(), 1);
        assert_eq!(r.draw_forename("none", true, 3), "");
        assert_eq!(r.full_name(&["1".to_owned(), "4".to_owned(), String::new(), String::new()]), "N1 N4");
    }
}
