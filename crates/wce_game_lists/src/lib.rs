//! The game's data the tools choose from instead of typing keys, read from the mounted packs once (a second or two: on a worker): the
//! units (named, their men, caste and cards, who fields them), the factions and their generals, a siege's assault equipment and wall
//! artillery, and a settlement tile's walls ([`tile_upgrades`]). Shared by the Cinematic tool and Launch in game
//! (docs/plans/launch_in_game_rework.md, phase 2); the pickers that show them are `wce_editor::game_pickers`.

use std::collections::{BTreeSet, HashMap, HashSet};

use rpfm_lib::schema::Schema;
use wce_vfs::db::{loc_texts, table_rows};
use wce_vfs::files::Files;

pub mod tile_upgrades;

/// One choice: its key and what the user reads (a name, or the key again).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Item {
    pub key: String,
    pub name: String,
}

/// A piece of assault equipment a custom battle offers (`battlefield_siege_vehicles_custom_battles`), with the walls it works against
/// (`battlefield_siege_vehicles`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Equipment {
    pub key: String,
    pub name: String,
    pub uses_8m_wall: bool,
    pub uses_15m_wall: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GameLists {
    /// The units (`main_units`), named by their land unit, sorted by name.
    pub units: Vec<Item>,

    /// Faction key -> the units (`main_units` keys) it fields (custom battle permissions, then `unit_variants` by land unit).
    pub units_of_faction: HashMap<String, BTreeSet<String>>,

    /// Unit -> its cards by faction (`unit_variants.unit_card`; faction "" the generic one): `ui/units/icons/<card>.png`.
    pub cards: HashMap<String, Vec<(String, String)>>,

    /// Unit -> its men at the largest unit size (`main_units.num_men`) and its caste (infantry, cavalry...).
    pub men: HashMap<String, u32>,
    pub caste: HashMap<String, String>,

    /// The naval units (`main_units.is_naval`: ships, not land battles' units).
    pub naval: HashSet<String>,

    /// The pack each unit's `main_units_tables` row is read from (the highest priority one when several have it); none: the files
    /// don't say.
    pub pack_of: HashMap<String, String>,
    pub factions: Vec<Item>,

    /// Faction -> its custom battle generals (`units_custom_battle_permissions.general_unit`), in the table's order.
    pub generals: HashMap<String, Vec<String>>,

    /// The assault equipment of custom battles, in the game's order (`sort_order`).
    pub equipment: Vec<Equipment>,

    /// The units that stand on walls (`mountable_artillery_units`), and per faction the custom battles' (`..._custom_battles`).
    pub wall_artillery: Vec<Item>,
    pub wall_artillery_of_faction: HashMap<String, Vec<String>>,
}

/// A DB boolean as rpfm writes it.
fn yes(v: Option<&String>) -> bool {
    v.is_some_and(|v| v == "true" || v == "1")
}

/// A key as words: `battering_ram_heavy` -> "Battering ram heavy" (the game names no siege vehicle in its localisation).
pub fn readable(key: &str) -> String {
    let words = key.replace('_', " ");
    let mut c = words.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

impl GameLists {
    /// Reads the lists from the mounted packs; with no schema for the game, none of the tables' lists.
    pub fn load(files: &dyn Files) -> Self {
        let schema = files.game().and_then(wce_foundation::settings::rpfm_schema_path).and_then(|p| Schema::load(&p, None).ok());
        schema.map_or_else(Self::default, |s| Self::from_tables(&s, files))
    }

    fn from_tables(schema: &Schema, files: &dyn Files) -> Self {
        const UNIT_NAMES: &str = "land_units_onscreen_name_";
        const FACTION_NAMES: &str = "factions_screen_name_";
        let mut g = Self::default();
        let mut texts = loc_texts(files, &[UNIT_NAMES, FACTION_NAMES]);
        let unit_names = texts.remove(UNIT_NAMES).unwrap_or_default();
        let faction_names = texts.remove(FACTION_NAMES).unwrap_or_default();
        let mut mains = vec![];
        let mut ranked: HashMap<String, (usize, String)> = HashMap::new();
        for path in files.list("db/main_units_tables/", "") {
            let Ok(bytes) = files.read(&path) else { continue };
            let rows = wce_vfs::db::rows_of(schema, "main_units_tables", &bytes);
            if let Some((rank, pack)) = files.source(&path) {
                for u in rows.iter().filter_map(|r| r.get("unit")) {
                    if ranked.get(u).is_none_or(|(r, _)| rank < *r) {
                        ranked.insert(u.clone(), (rank, pack.clone()));
                    }
                }
            }

            mains.extend(rows);
        }

        g.pack_of = ranked.into_iter().map(|(u, (_, p))| (u, p)).collect();
        let land_of: HashMap<String, String> =
            mains.iter().filter_map(|r| Some((r.get("unit")?.clone(), r.get("land_unit")?.clone()))).collect();
        for r in &mains {
            let Some(u) = r.get("unit") else { continue };
            if let Some(n) = r.get("num_men").and_then(|n| n.parse::<u32>().ok()) {
                g.men.insert(u.clone(), n);
            }

            if let Some(c) = r.get("caste") {
                g.caste.insert(u.clone(), c.clone());
            }

            if yes(r.get("is_naval")) {
                g.naval.insert(u.clone());
            }
        }

        let mut mains_of_land: HashMap<&str, Vec<&str>> = HashMap::new();
        for (u, l) in &land_of {
            mains_of_land.entry(l.as_str()).or_default().push(u.as_str());
        }

        let mut units: Vec<Item> = land_of
            .iter()
            .map(|(unit, land)| Item { key: unit.clone(), name: unit_names.get(land).cloned().unwrap_or_else(|| unit.clone()) })
            .collect();
        units.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.key.cmp(&b.key)));
        g.units = units;

        // Who fields what: the custom battles' permissions (faction, main unit, its generals), then the variants below.
        for r in table_rows(schema, files, "units_custom_battle_permissions_tables") {
            let (Some(f), Some(u)) = (r.get("faction"), r.get("unit")) else { continue };
            g.units_of_faction.entry(f.clone()).or_default().insert(u.clone());
            if yes(r.get("general_unit")) {
                let generals = g.generals.entry(f.clone()).or_default();
                if !generals.contains(u) {
                    generals.push(u.clone());
                }
            }
        }

        for r in table_rows(schema, files, "unit_variants_tables") {
            let (Some(land), f) = (r.get("unit"), r.get("faction").cloned().unwrap_or_default()) else { continue };
            for &u in mains_of_land.get(land.as_str()).into_iter().flatten() {
                if !f.is_empty() {
                    g.units_of_faction.entry(f.clone()).or_default().insert(u.to_owned());
                }

                if let Some(card) = r.get("unit_card").filter(|c| !c.is_empty() && *c != "placeholder") {
                    g.cards.entry(u.to_owned()).or_default().push((f.clone(), card.clone()));
                }
            }
        }

        let mut factions: Vec<Item> = table_rows(schema, files, "factions_tables")
            .into_iter()
            .filter_map(|r| r.get("key").cloned())
            .map(|k| Item { name: faction_names.get(&k).cloned().unwrap_or_else(|| k.clone()), key: k })
            .collect();
        factions.sort_by_key(|a| a.name.to_lowercase());
        factions.dedup_by(|a, b| a.key == b.key);
        g.factions = factions;

        // Assault equipment: the custom battles' list, ordered and with its walls from the vehicles' table.
        let vehicles: HashMap<String, wce_vfs::db::Row> = table_rows(schema, files, "battlefield_siege_vehicles_tables")
            .into_iter()
            .filter_map(|r| Some((r.get("key")?.clone(), r)))
            .collect();
        let mut equipment: Vec<(i32, Equipment)> = table_rows(schema, files, "battlefield_siege_vehicles_custom_battles_tables")
            .into_iter()
            .filter_map(|r| r.get("vehicle").cloned())
            .map(|key| {
                let v = vehicles.get(&key);
                let order = v.and_then(|v| v.get("sort_order")).and_then(|o| o.parse().ok()).unwrap_or(i32::MAX);
                let e = Equipment {
                    name: readable(&key),
                    uses_8m_wall: yes(v.and_then(|v| v.get("uses_8m_wall"))),
                    uses_15m_wall: yes(v.and_then(|v| v.get("uses_15m_wall"))),
                    key,
                };
                (order, e)
            })
            .collect();
        equipment.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.key.cmp(&b.1.key)));
        equipment.dedup_by(|a, b| a.1.key == b.1.key);
        g.equipment = equipment.into_iter().map(|(_, e)| e).collect();

        // Wall artillery: units, named as units.
        let mut artillery: Vec<Item> = table_rows(schema, files, "mountable_artillery_units_tables")
            .into_iter()
            .filter_map(|r| r.get("unit_key").cloned())
            .map(|k| Item { name: g.unit_name(&k), key: k })
            .collect();
        artillery.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.key.cmp(&b.key)));
        artillery.dedup_by(|a, b| a.key == b.key);
        g.wall_artillery = artillery;
        for r in table_rows(schema, files, "mountable_artillery_units_custom_battles_tables") {
            let (Some(f), Some(u)) = (r.get("faction"), r.get("mountable_artillery")) else { continue };
            let of = g.wall_artillery_of_faction.entry(f.clone()).or_default();
            if !of.contains(u) {
                of.push(u.clone());
            }
        }

        g
    }

    pub fn unit_name(&self, key: &str) -> String {
        self.units.iter().find(|i| i.key == key).map_or_else(|| key.to_owned(), |i| i.name.clone())
    }

    /// The picture of a unit as `faction` fields it (its generic card, else any).
    pub fn card(&self, unit: &str, faction: &str) -> Option<String> {
        let cards = self.cards.get(unit)?;
        cards
            .iter()
            .find(|(f, _)| f == faction)
            .or_else(|| cards.iter().find(|(f, _)| f.is_empty()))
            .or_else(|| cards.first())
            .map(|(_, c)| format!("ui/units/icons/{c}.png"))
    }

    pub fn faction_name(&self, key: &str) -> String {
        self.factions.iter().find(|i| i.key == key).map_or_else(|| key.to_owned(), |i| i.name.clone())
    }

    /// A faction's first custom battle general of a land battle (decision 9: an army starts with its general; the ships' generals left
    /// out); None: the faction has none.
    pub fn general_of(&self, faction: &str) -> Option<&str> {
        self.generals.get(faction)?.iter().find(|u| !self.naval.contains(*u)).map(String::as_str)
    }

    pub fn equipment_name(&self, key: &str) -> String {
        self.equipment.iter().find(|e| e.key == key).map_or_else(|| readable(key), |e| e.name.clone())
    }
}
/// What a building of the game can be made of and armed with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildingLists {
    /// The materials of the sounds the game's buildings have, the most common first. (All there are is a table that is in no pack.)
    pub sounds: Vec<String>,

    /// The gun types the game's buildings have.
    pub guns: Vec<String>,
}

impl BuildingLists {
    /// Reads the lists from the mounted packs; empty with no schema for the game.
    pub fn load(files: &dyn Files) -> Self {
        let schema = files.game().and_then(wce_foundation::settings::rpfm_schema_path).and_then(|p| Schema::load(&p, None).ok());
        let Some(schema) = schema else { return Self::default() };
        let buildings = table_rows(&schema, files, "battlefield_buildings_tables");
        let used = |column: &str| -> Vec<String> {
            let mut count: HashMap<&str, usize> = HashMap::new();
            for v in buildings.iter().filter_map(|r| r.get(column)).filter(|v| !v.is_empty()) {
                *count.entry(v).or_default() += 1;
            }

            let mut all: Vec<(&str, usize)> = count.into_iter().collect();
            all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            all.into_iter().map(|(v, _)| v.to_owned()).collect()
        };
        Self { sounds: used("audio_material"), guns: used("gun_type") }
    }
}
