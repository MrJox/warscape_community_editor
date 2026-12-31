//! What a campaign's settlements can be made of, from the game's tables: what each slot may have built and what it is called, the slots'
//! templates and the religions. For the start's settlements (`wce_terrain::campaign_settlements`).
//!
//! A slot takes a building when its template allows the building's superchain (`slot_template_to_building_superchain_junctions`) and the
//! owner has the building's chain (`building_chain_availabilities`: sets of chains by campaign, culture, subculture and faction, empty
//! for any). All 517 buildings of `main_attila`'s start are so.

use std::collections::{HashMap, HashSet};

use wce_terrain::campaign_lords::Estate;
use wce_terrain::campaign_settlements::TableSettlement;
use wce_vfs::db::{Row, loc_texts};

use super::start::CampaignSource;

const BUILDING: &str = "building_culture_variants_name_";
const RELIGION: &str = "religions_onscreen_";
const RESOURCE: &str = "resources_onscreen_text_";
const ESTATE: &str = "estates_display_name_";

/// The building instances (`building_levels.building_instance_key`) of a province's main town.
const MAJOR: [&str; 2] = ["att_city_major", "vik_settlement"];

/// A building level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Building {
    pub key: String,
    pub chain: String,
    superchain: String,
    pub level: u32,

    /// What a settlement or a port nobody has is left as.
    pub ruin: bool,

    /// A province's main town's.
    pub major: bool,
}

/// Whose chains a set has: empty for any.
#[derive(Clone, Debug, Default)]
struct Availability {
    campaign: String,
    culture: String,
    subculture: String,
    faction: String,
    set: String,
}

/// Who builds: a faction's, or, for a settlement nobody has, a subculture's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Builder<'a> {
    pub campaign: &'a str,
    pub faction: &'a str,
    pub subculture: &'a str,
}

#[derive(Clone, Debug, Default)]
pub struct Estates {
    /// By chain and level.
    buildings: Vec<Building>,
    place: HashMap<String, usize>,
    availability: Vec<Availability>,
    chains: HashMap<String, HashSet<String>>,

    /// The superchains a slot template takes, and the templates with the resource they are for.
    allowed: HashMap<String, HashSet<String>>,
    templates: HashMap<String, String>,
    culture: HashMap<String, String>,
    subculture: HashMap<String, String>,
    names: HashMap<String, String>,
    pub religions: Vec<(String, String)>,
    resources: HashMap<String, String>,

    /// The kinds of estate each building gives and how many of each (Thrones of Britannia), and what they are called.
    gives: HashMap<String, Vec<(String, u32)>>,
    estate_names: HashMap<String, String>,
}

impl Estates {
    /// Reads the tables (on a worker).
    #[must_use]
    pub fn read(source: &CampaignSource) -> Self {
        let text = |r: &Row, c: &str| r.get(c).cloned().unwrap_or_default();
        let pairs = |table: &str, k: &str, v: &str| -> Vec<(String, String)> {
            source.rows(table).iter().map(|r| (text(r, k), text(r, v))).collect()
        };
        let sets = |rows: Vec<(String, String)>| {
            let mut out: HashMap<String, HashSet<String>> = HashMap::new();
            for (k, v) in rows {
                out.entry(k).or_default().insert(v);
            }
            out
        };

        let superchain: HashMap<String, String> = pairs("building_chains_tables", "key", "building_superchain").into_iter().collect();
        let mut buildings: Vec<Building> = source
            .rows("building_levels_tables")
            .iter()
            .map(|r| {
                let chain = text(r, "chain");
                let level = text(r, "level").parse().unwrap_or(0);
                let superchain = superchain.get(&chain).cloned().unwrap_or_default();
                // Nobody pays for ruins. Thrones of Britannia has none: the first level of its chains is a building.
                let ends = matches!(text(r, "destruction_terminator").as_str(), "1" | "true");
                let ruin = level == 0 && ends && text(r, "create_cost").parse().unwrap_or(0) == 0;
                let major = MAJOR.contains(&text(r, "building_instance_key").as_str());
                Building { key: text(r, "level_name"), superchain, chain, level, ruin, major }
            })
            .collect();
        buildings.sort_by(|a, b| a.chain.cmp(&b.chain).then(a.level.cmp(&b.level)).then_with(|| a.key.cmp(&b.key)));

        let mut texts = loc_texts(source.files.as_ref(), &[BUILDING, RELIGION, RESOURCE, ESTATE]);
        let mut of = |prefix: &str| texts.remove(prefix).unwrap_or_default();
        let (building_texts, religion_texts) = (of(BUILDING), of(RELIGION));

        // The variant for everyone, else the first there is. A text's key is its row's: the building's, then whose it is.
        let mut names: HashMap<String, String> = HashMap::new();
        for r in source.rows("building_culture_variants_tables") {
            let key = text(&r, "building");
            let whose = [text(&r, "faction"), text(&r, "subculture"), text(&r, "culture")];
            const ORDERS: [[usize; 3]; 6] = [[2, 1, 0], [0, 1, 2], [1, 2, 0], [0, 2, 1], [1, 0, 2], [2, 0, 1]];
            let name = ORDERS.iter().find_map(|o| {
                building_texts.get(&format!("{key}{}", o.iter().map(|&i| whose[i].as_str()).collect::<String>())).filter(|t| !t.is_empty())
            });
            if let Some(name) = name
                && (whose.iter().all(String::is_empty) || !names.contains_key(&key))
            {
                names.insert(key, name.clone());
            }
        }

        // The effects that give estates, and the buildings that have them.
        let mut kinds: HashMap<String, String> = HashMap::new();
        for r in source.rows("effect_bonus_value_estate_junctions_tables") {
            if text(&r, "bonus_value_id") == "amount" {
                kinds.insert(text(&r, "effect"), text(&r, "estate"));
            }
        }
        let mut gives: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        for r in if kinds.is_empty() { vec![] } else { source.rows("building_effects_junction_tables") } {
            if let Some(kind) = kinds.get(&text(&r, "effect")) {
                let many = text(&r, "value").parse::<f32>().unwrap_or(0.0).max(0.0) as u32;
                gives.entry(text(&r, "building")).or_default().push((kind.clone(), many));
            }
        }

        Self {
            gives,
            estate_names: of(ESTATE),
            place: buildings.iter().enumerate().map(|(i, b)| (b.key.clone(), i)).collect(),
            buildings,
            availability: source
                .rows("building_chain_availabilities_tables")
                .iter()
                .map(|r| Availability {
                    campaign: text(r, "campaign"),
                    culture: text(r, "culture"),
                    subculture: text(r, "sub_culture"),
                    faction: text(r, "faction"),
                    set: text(r, "set_id"),
                })
                .collect(),
            chains: sets(pairs("building_chain_availability_sets_tables", "id", "building_chain")),
            allowed: sets(pairs("slot_template_to_building_superchain_junctions_tables", "slot_template", "building_superchain")),
            templates: pairs("slot_templates_tables", "key", "resource").into_iter().collect(),
            culture: pairs("cultures_subcultures_tables", "subculture", "culture").into_iter().collect(),
            subculture: pairs("factions_tables", "key", "subculture").into_iter().collect(),
            names,
            religions: source
                .rows("religions_tables")
                .iter()
                .map(|r| text(r, "religion_key"))
                .map(|k| (religion_texts.get(&k).filter(|t| !t.is_empty()).unwrap_or(&k).clone(), k))
                .map(|(name, key)| (key, name))
                .collect(),
            resources: of(RESOURCE),
        }
    }

    #[must_use]
    pub fn building(&self, key: &str) -> Option<&Building> {
        self.place.get(key).map(|&i| &self.buildings[i])
    }

    /// What `builder` can have in a slot of `template`, by chain and level.
    #[must_use]
    pub fn for_slot(&self, builder: Builder, template: &str) -> Vec<&Building> {
        let Some(superchains) = self.allowed.get(template) else { return vec![] };
        let chains = self.chains_of(builder);
        self.buildings.iter().filter(|b| superchains.contains(&b.superchain) && chains.contains(b.chain.as_str())).collect()
    }

    /// Why a building is not one `builder` has, or not one of a slot of `template`.
    ///
    /// # Errors
    ///
    /// It is not.
    pub fn fits(&self, builder: Builder, template: &str, key: &str) -> Result<(), String> {
        let b = self.building(key).ok_or_else(|| format!("the game has no building {key}"))?;
        if !self.allowed.get(template).is_some_and(|s| s.contains(&b.superchain)) {
            return Err(format!("the slot takes no {} (its template, {template}, has not its chain)", self.name(key)));
        }
        if !self.chains_of(builder).contains(b.chain.as_str()) {
            return Err(format!("its owner has no {}", self.name(key)));
        }
        Ok(())
    }

    fn chains_of(&self, b: Builder) -> HashSet<&str> {
        let subculture = self.subculture.get(b.faction).map_or(b.subculture, String::as_str);
        let culture = self.culture.get(subculture).map_or("", String::as_str);
        let any = |of: &str, is: &str| of.is_empty() || of == is;
        self.availability
            .iter()
            .filter(|a| {
                any(&a.campaign, b.campaign) && any(&a.culture, culture) && any(&a.subculture, subculture) && any(&a.faction, b.faction)
            })
            .filter_map(|a| self.chains.get(&a.set))
            .flatten()
            .map(String::as_str)
            .collect()
    }

    /// The building `builder` has in place of another of a slot's: the same superchain's of the same level, else the nearest under it.
    #[must_use]
    pub fn as_built_by(&self, builder: Builder, template: &str, key: &str) -> Option<&Building> {
        let was = self.building(key)?;
        let theirs = self.for_slot(builder, template).into_iter().filter(|b| b.superchain == was.superchain);
        theirs.min_by_key(|b| (b.level > was.level, was.level.abs_diff(b.level)))
    }

    /// The estates a settlement's buildings give, as the start counts them: the main building's, the port's, the others'.
    #[must_use]
    pub fn estates_of(&self, s: &TableSettlement) -> Vec<Estate> {
        let mut many: HashMap<&str, u32> = HashMap::new();
        let mut out = vec![];
        for building in [&s.main, &s.port].into_iter().chain(&s.others) {
            for (kind, n) in self.gives.get(building).into_iter().flatten() {
                for _ in 0..*n {
                    let number = many.entry(kind).or_default();
                    *number += 1;
                    out.push(Estate { region: s.region.clone(), kind: kind.clone(), number: *number });
                }
            }
        }
        out
    }

    /// What a kind of estate is called.
    #[must_use]
    pub fn estate_name(&self, kind: &str) -> String {
        self.estate_names.get(kind).filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| kind.to_owned())
    }

    /// The ruins a slot of `template` can have.
    #[must_use]
    pub fn ruins(&self, template: &str) -> Vec<&Building> {
        let Some(superchains) = self.allowed.get(template) else { return vec![] };
        self.buildings.iter().filter(|b| b.ruin && superchains.contains(&b.superchain)).collect()
    }

    /// The ruin a building leaves: of its superchain, one of `used` (the campaign's own) before the others, then its own chain's.
    #[must_use]
    pub fn ruin_of(&self, key: &str, used: &HashSet<&str>) -> Option<&Building> {
        let was = self.building(key)?;
        let ruins = self.buildings.iter().filter(|b| b.ruin && b.superchain == was.superchain);
        ruins.min_by_key(|b| (!used.contains(b.key.as_str()), b.chain != was.chain))
    }

    /// The first town put up where a ruin is: the lowest of its superchain that `builder` can have, the most seen in `theirs` (the main
    /// buildings of the campaign's settlements like it) before the others.
    #[must_use]
    pub fn town_on(&self, builder: Builder, template: &str, ruin: &str, theirs: &[&str]) -> Option<&Building> {
        let was = self.building(ruin)?;
        let towns = self.for_slot(builder, template).into_iter().filter(|b| !b.ruin && b.superchain == was.superchain);
        towns.min_by_key(|b| (b.level, std::cmp::Reverse(theirs.iter().filter(|k| **k == b.key).count())))
    }

    #[must_use]
    pub fn is_ruin(&self, key: &str) -> bool {
        self.building(key).is_some_and(|b| b.ruin)
    }

    /// Whether a main building is a province's main town's.
    #[must_use]
    pub fn is_major(&self, key: &str) -> bool {
        self.building(key).is_some_and(|b| b.major)
    }

    #[must_use]
    pub fn subculture_of(&self, faction: &str) -> &str {
        self.subculture.get(faction).map_or("", String::as_str)
    }

    /// The templates slots of a kind can have, with the resource they are for: those of the campaign's own that take buildings.
    #[must_use]
    pub fn templates_like(&self, used: &HashSet<String>) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .templates
            .iter()
            .filter(|(k, _)| used.contains(*k))
            .map(|(k, r)| (k.clone(), if r.is_empty() { String::new() } else { self.resource(r) }))
            .collect();
        out.sort();
        out
    }

    #[must_use]
    pub fn name(&self, building: &str) -> String {
        self.names.get(building).cloned().unwrap_or_else(|| building.to_owned())
    }

    #[must_use]
    pub fn religion(&self, key: &str) -> String {
        self.religions.iter().find(|(k, _)| k == key).map_or(key, |(_, n)| n).to_owned()
    }

    fn resource(&self, key: &str) -> String {
        self.resources.get(key).filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| key.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_takes_what_its_template_and_its_owner_have() {
        let b = |chain: &str, superchain: &str, level: u32| Building {
            key: format!("{chain}_{level}"),
            chain: chain.to_owned(),
            superchain: superchain.to_owned(),
            level,
            ruin: level == 0,
            major: false,
        };
        let buildings = vec![
            b("all", "city", 0),
            b("hut", "city", 0),
            b("hut", "city", 1),
            b("hut", "city", 2),
            b("villa", "city", 1),
            b("villa", "city", 3),
            b("mine", "gold", 1),
        ];
        let set = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<HashSet<_>>();
        let of = |culture: &str, set: &str| Availability { culture: culture.to_owned(), set: set.to_owned(), ..Default::default() };
        let e = Estates {
            place: buildings.iter().enumerate().map(|(i, b)| (b.key.clone(), i)).collect(),
            buildings,
            availability: vec![of("rome", "r"), of("north", "n"), of("", "all")],
            chains: [("r".to_owned(), set(&["villa"])), ("n".to_owned(), set(&["hut"])), ("all".to_owned(), set(&["mine"]))].into(),
            allowed: [("main".to_owned(), set(&["city"])), ("gold".to_owned(), set(&["gold"]))].into(),
            subculture: [("west".to_owned(), "west_rome".to_owned())].into(),
            culture: [("west_rome".to_owned(), "rome".to_owned()), ("goths".to_owned(), "north".to_owned())].into(),
            ..Default::default()
        };
        let (west, goths) = (Builder { faction: "west", ..Default::default() }, Builder { subculture: "goths", ..Default::default() });
        let keys = |b, t| e.for_slot(b, t).into_iter().map(|b| b.key.clone()).collect::<Vec<_>>();
        assert_eq!(
            (keys(west, "main"), keys(goths, "main"), keys(goths, "gold")),
            (
                vec!["villa_1".to_owned(), "villa_3".to_owned()],
                vec!["hut_0".to_owned(), "hut_1".to_owned(), "hut_2".to_owned()],
                vec!["mine_1".to_owned()]
            )
        );
        assert!(
            e.fits(west, "main", "villa_1").is_ok() && e.fits(west, "main", "hut_1").is_err() && e.fits(west, "gold", "villa_1").is_err()
        );
        assert_eq!(e.as_built_by(goths, "main", "villa_3").map(|b| b.key.as_str()), Some("hut_2"));
        assert_eq!(e.as_built_by(west, "main", "hut_2").map(|b| b.key.as_str()), Some("villa_1"));

        // Left by its owner, and built again.
        let key = |b: Option<&Building>| b.map(|b| b.key.clone()).unwrap_or_default();
        assert_eq!(key(e.ruin_of("hut_2", &HashSet::new())), "hut_0");
        assert_eq!(key(e.ruin_of("hut_2", &["all_0"].into())), "all_0");
        assert_eq!(
            (key(e.town_on(goths, "main", "all_0", &[])), key(e.town_on(west, "main", "all_0", &[]))),
            ("hut_1".into(), "villa_1".into())
        );
        assert_eq!(key(e.town_on(west, "gold", "all_0", &[])), "");
    }
}
