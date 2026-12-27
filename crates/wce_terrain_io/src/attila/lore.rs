//! The technologies and traits of the game's tables: which technologies a faction's tree has and what each needs, and which traits a
//! character can have. For the start's factions and characters (`wce_terrain::campaign_factions`, `campaign_families`).
//!
//! A faction's tree is the node sets of the campaign for it, else for its subculture, else for its culture; else the same of the sets of
//! no campaign. A node of the faction's own takes the place of the one everyone has. (rpfm's `faction_technologies`, checked against the
//! 118 factions of `main_attila`.) A technology needs those its node is linked under: every faction of `main_attila` starts with them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use wce_vfs::db::{Row, loc_texts};

use super::start::CampaignSource;

const TECHNOLOGY: &str = "technologies_onscreen_name_";
const TRAIT: &str = "character_trait_levels_onscreen_name_";

/// A technology of a faction's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Technology {
    pub key: String,
    pub name: String,
    pub military: bool,
    pub tier: i32,

    /// The technologies right before it.
    pub needs: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct NodeSet {
    key: String,
    campaign: String,
    faction: String,
    subculture: String,
    culture: String,
}

#[derive(Clone, Debug, Default)]
struct Node {
    key: String,
    set: String,
    campaign: String,
    faction: String,
    technology: String,
    slot: (i32, i32),
}

/// A trait's level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraitLevel {
    pub key: String,
    pub of: String,
    pub level: u32,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Lore {
    sets: Vec<NodeSet>,
    nodes: Vec<Node>,

    /// The nodes over each, by key.
    parents: HashMap<String, Vec<String>>,
    names: HashMap<String, String>,
    military: HashSet<String>,

    /// By trait and level.
    levels: Vec<TraitLevel>,

    /// The kinds of character a trait is for, and the traits it can't be with.
    agents: HashMap<String, HashSet<String>>,
    against: HashMap<String, HashSet<String>>,
}

impl Lore {
    /// Reads the tables (on a worker).
    #[must_use]
    pub fn read(source: &CampaignSource) -> Self {
        let text = |r: &Row, c: &str| r.get(c).cloned().unwrap_or_default();
        let number = |r: &Row, c: &str| r.get(c).and_then(|v| v.parse().ok()).unwrap_or(0);
        let truth = |r: &Row, c: &str| matches!(r.get(c).map(String::as_str), Some("true" | "1"));
        let mut texts = loc_texts(source.files.as_ref(), &[TECHNOLOGY, TRAIT]);
        let mut of = |prefix: &str| texts.remove(prefix).unwrap_or_default();
        let (names, trait_names) = (of(TECHNOLOGY), of(TRAIT));

        let mut levels: Vec<TraitLevel> = source
            .rows("character_trait_levels_tables")
            .iter()
            .map(|r| {
                let key = text(r, "key");
                let name = trait_names.get(&key).filter(|t| !t.is_empty()).unwrap_or(&key).clone();
                TraitLevel { of: text(r, "trait"), level: number(r, "level").max(0) as u32, name, key }
            })
            .collect();
        levels.sort_by(|a, b| a.of.cmp(&b.of).then(a.level.cmp(&b.level)));

        let mut agents: HashMap<String, HashSet<String>> = HashMap::new();
        for r in source.rows("trait_to_included_agents_tables") {
            agents.entry(text(&r, "trait")).or_default().insert(text(&r, "agent"));
        }
        let mut against: HashMap<String, HashSet<String>> = HashMap::new();
        for r in source.rows("trait_to_antitraits_tables") {
            let (a, b) = (text(&r, "trait"), text(&r, "antitrait"));
            against.entry(a.clone()).or_default().insert(b.clone());
            against.entry(b).or_default().insert(a);
        }
        let mut parents: HashMap<String, Vec<String>> = HashMap::new();
        for r in source.rows("technology_node_links_tables") {
            parents.entry(text(&r, "child_key")).or_default().push(text(&r, "parent_key"));
        }

        Self {
            sets: source
                .rows("technology_node_sets_tables")
                .iter()
                .map(|r| NodeSet {
                    key: text(r, "key"),
                    campaign: text(r, "campaign_key"),
                    faction: text(r, "faction_key"),
                    subculture: text(r, "subculture"),
                    culture: text(r, "culture"),
                })
                .collect(),
            nodes: source
                .rows("technology_nodes_tables")
                .iter()
                .map(|r| Node {
                    key: text(r, "key"),
                    set: text(r, "technology_node_set"),
                    campaign: text(r, "campaign_key"),
                    faction: text(r, "faction_key"),
                    technology: text(r, "technology_key"),
                    slot: (number(r, "tier"), number(r, "indent")),
                })
                .collect(),
            parents,
            names,
            military: source.rows("technologies_tables").iter().filter(|r| truth(r, "is_military")).map(|r| text(r, "key")).collect(),
            levels,
            agents,
            against,
        }
    }

    /// Whether the tables are read.
    #[must_use]
    pub fn is_read(&self) -> bool {
        !self.nodes.is_empty()
    }

    /// A technology's name, else its key.
    #[must_use]
    pub fn technology_name(&self, key: &str) -> String {
        self.names.get(key).filter(|t| !t.is_empty()).map_or(key, String::as_str).to_owned()
    }

    /// The nodes of a faction's tree, a technology each.
    fn nodes_of(&self, campaign: &str, faction: &str, subculture: &str, culture: &str) -> Vec<&Node> {
        let pick = |of: &str, own: fn(&NodeSet) -> [&str; 3], wants: [&str; 3]| -> Vec<&NodeSet> {
            self.sets.iter().filter(|s| s.campaign == of && own(s) == wants).collect()
        };
        let sets = [campaign, ""].into_iter().find_map(|of| {
            [
                pick(of, |s| [&s.faction, "", ""], [faction, "", ""]),
                pick(of, |s| [&s.faction, &s.subculture, ""], ["", subculture, ""]),
                pick(of, |s| [&s.faction, &s.subculture, &s.culture], ["", "", culture]),
            ]
            .into_iter()
            .find(|found| !found.is_empty())
        });

        let mut out: Vec<&Node> = vec![];
        for set in sets.unwrap_or_default() {
            let mut slots: BTreeMap<(i32, i32), &Node> = BTreeMap::new();
            for n in self.nodes.iter().filter(|n| n.set == set.key) {
                if !(n.campaign.is_empty() || n.campaign == campaign) || !(n.faction.is_empty() || n.faction == faction) {
                    continue;
                }
                if slots.get(&n.slot).is_none_or(|was| was.faction.is_empty() || !n.faction.is_empty()) {
                    slots.insert(n.slot, n);
                }
            }
            for n in slots.into_values() {
                if !out.iter().any(|o| o.technology == n.technology) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// The technologies a faction can research, by tier.
    #[must_use]
    pub fn tree(&self, campaign: &str, faction: &str, subculture: &str, culture: &str) -> Vec<Technology> {
        let nodes = self.nodes_of(campaign, faction, subculture, culture);
        let mut out: Vec<Technology> = nodes
            .iter()
            .map(|n| {
                let over = self.parents.get(&n.key).into_iter().flatten();
                let needs: BTreeSet<String> =
                    over.filter_map(|p| nodes.iter().find(|n| n.key == *p)).map(|p| p.technology.clone()).collect();
                Technology {
                    name: self.technology_name(&n.technology),
                    military: self.military.contains(&n.technology),
                    tier: n.slot.0,
                    needs: needs.into_iter().filter(|k| *k != n.technology).collect(),
                    key: n.technology.clone(),
                }
            })
            .collect();
        out.sort_by(|a, b| a.military.cmp(&b.military).then(a.tier.cmp(&b.tier)).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// A trait's level by its key.
    #[must_use]
    pub fn trait_level(&self, key: &str) -> Option<&TraitLevel> {
        self.levels.iter().find(|l| l.key == key)
    }

    /// The trait levels a character of `kind` can have (a trait for no kind in particular is for all).
    #[must_use]
    pub fn traits_of(&self, kind: &str) -> Vec<&TraitLevel> {
        self.levels.iter().filter(|l| self.agents.get(&l.of).is_none_or(|a| a.contains(kind))).collect()
    }

    /// The levels a character can't have along with one: its trait's others and those of the traits against it.
    #[must_use]
    pub fn against(&self, key: &str) -> Vec<String> {
        let Some(of) = self.trait_level(key).map(|l| &l.of) else { return vec![] };
        let against = self.against.get(of);
        let not = |l: &&TraitLevel| l.key != key && (l.of == *of || against.is_some_and(|a| a.contains(&l.of)));
        self.levels.iter().filter(not).map(|l| l.key.clone()).collect()
    }
}

/// A technology with all that comes before it in its tree, first to last.
#[must_use]
pub fn with_needs(tree: &[Technology], key: &str) -> Vec<String> {
    let (mut out, mut next) = (vec![], vec![key.to_owned()]);
    while let Some(at) = next.pop() {
        if !out.contains(&at) {
            next.extend(tree.iter().filter(|t| t.key == at).flat_map(|t| t.needs.clone()));
            out.push(at);
        }
    }
    out.reverse();
    out
}

/// A technology with those of `has` that come after it.
#[must_use]
pub fn with_heirs(tree: &[Technology], key: &str, has: &[String]) -> Vec<String> {
    let after = has.iter().filter(|h| with_needs(tree, h).iter().any(|k| k == key));
    std::iter::once(key.to_owned()).chain(after.filter(|h| *h != key).cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_factions_tree_has_its_own_nodes_and_what_each_needs() {
        let set = |key: &str, campaign: &str, culture: &str| NodeSet {
            key: key.to_owned(),
            campaign: campaign.to_owned(),
            culture: culture.to_owned(),
            ..Default::default()
        };
        let node = |key: &str, set: &str, faction: &str, tier| Node {
            key: key.to_owned(),
            set: set.to_owned(),
            faction: faction.to_owned(),
            technology: format!("t_{key}"),
            slot: (tier, 0),
            ..Default::default()
        };
        let up = |child: &str, parent: &str| (child.to_owned(), vec![parent.to_owned()]);
        let lore = Lore {
            sets: vec![set("all", "", "rome"), set("theirs", "charles", "rome")],
            nodes: vec![
                node("a", "all", "", 1),
                node("b", "all", "", 2),
                node("b2", "all", "west", 2),
                node("c", "all", "", 3),
                node("x", "theirs", "", 1),
            ],
            parents: [up("b", "a"), up("b2", "a"), up("c", "b2")].into(),
            ..Default::default()
        };
        let keys = |t: &[Technology]| t.iter().map(|t| t.key.clone()).collect::<Vec<_>>();
        let west = lore.tree("main", "west", "s", "rome");
        assert_eq!(keys(&west), ["t_a", "t_b2", "t_c"]);
        assert_eq!(keys(&lore.tree("main", "east", "s", "rome")), ["t_a", "t_b", "t_c"]);
        assert_eq!(keys(&lore.tree("charles", "west", "s", "rome")), ["t_x"]);
        assert_eq!(with_needs(&west, "t_c"), ["t_a", "t_b2", "t_c"]);
        assert_eq!(with_heirs(&west, "t_b2", &["t_a".into(), "t_b2".into(), "t_c".into()]), ["t_b2", "t_c"]);
    }

    #[test]
    fn a_trait_is_not_with_its_other_levels_nor_its_opposite() {
        let level = |of: &str, level: u32| TraitLevel { key: format!("{of}_{level}"), of: of.to_owned(), level, name: String::new() };
        let lore = Lore {
            levels: vec![level("brave", 1), level("brave", 2), level("coward", 1), level("rich", 1)],
            agents: [("rich".to_owned(), HashSet::from(["spy".to_owned()]))].into(),
            against: [("brave".to_owned(), HashSet::from(["coward".to_owned()]))].into(),
            ..Default::default()
        };
        assert_eq!(lore.against("brave_1"), ["brave_2", "coward_1"]);
        assert_eq!((lore.traits_of("general").len(), lore.traits_of("spy").len()), (3, 4));
    }
}
