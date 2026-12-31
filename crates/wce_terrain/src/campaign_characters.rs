//! The armies, navies and agents of a campaign's start, read from and edited in its tables ([`CampaignTables`]).
//!
//! A character is a row of `start_pos_characters`. What it leads comes from the rows that name it: units in `start_pos_land_units` make
//! an army, units in `start_pos_naval_units` a navy, and a general with a unit of its own (`override_general_unit`) leads an army even
//! without unit rows. Its own unit is not among the rows. It stands at `startx` / `starty`, or in the settlement of its faction
//! `start_pos_character_to_settlements` links it to, or off the map. The game orders an army's units itself (`ui_unit_groupings`).

use std::collections::HashMap;

use crate::campaign_settlements::ESTATES;
use crate::campaign_start::{CampaignTables, GOVERNORS, NAVAL_UNITS, SKILLS};
use crate::table_xml::TableXml;

const CHARACTERS: &str = "start_pos_characters";
const TO_SETTLEMENTS: &str = "start_pos_character_to_settlements";
const LAND_UNITS: &str = "start_pos_land_units";
const HORDES: &str = "start_pos_horde_details";
const FAMILY: &str = "start_pos_family_relationships";
pub const FACTIONS: &str = "start_pos_factions";
const REGIONS: &str = "start_pos_regions";
const SETTLEMENTS: &str = "start_pos_settlements";

/// The columns that name a character, by table (the schema's references to `start_pos_characters.ID`).
const REFERENCES: [(&str, &str); 11] = [
    (TO_SETTLEMENTS, "character"),
    (LAND_UNITS, "general"),
    (NAVAL_UNITS, "admiral"),
    (HORDES, "general"),
    (FAMILY, "character"),
    (FAMILY, "related_to"),
    ("start_pos_character_ancillaries", "character_id"),
    ("start_pos_character_traits", "character_id"),
    (SKILLS, "id"),
    (GOVERNORS, "character"),
    (ESTATES, "character"),
];

/// New rows' ids start here: over the kit's and under a table's largest number. A character's id is also part of the text key its
/// army is named by, so a new one must not be one that another campaign's characters have.
const NEW_IDS: i64 = 2_146_000_000;

/// The tables [`CampaignTables::characters`] reads: another's edit leaves them as they are.
pub const CHARACTER_TABLES: [&str; 7] = [CHARACTERS, TO_SETTLEMENTS, LAND_UNITS, NAVAL_UNITS, HORDES, REGIONS, SETTLEMENTS];

/// Those [`CampaignTables::settlements`] reads.
pub const OWNER_TABLES: [&str; 2] = [REGIONS, SETTLEMENTS];

const LEADER: &str = "faction_leader";
pub const GENERAL: &str = "general";

/// The most units a force holds, its commander's own among them.
pub const MAX_UNITS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ForceKind {
    Army,
    Navy,
}

impl ForceKind {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Army => "army",
            Self::Navy => "navy",
        }
    }

    fn table(self) -> (&'static str, &'static str) {
        match self {
            Self::Army => (LAND_UNITS, "general"),
            Self::Navy => (NAVAL_UNITS, "admiral"),
        }
    }
}

/// A unit row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForceUnit {
    pub id: String,
    pub key: String,

    /// The men present, in percent of a full unit (a ship's always 100: its table has none).
    pub strength: u32,
}

/// Where a character starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// On a hex cell (column, row).
    Cell((u32, u32)),

    /// In a settlement (`start_pos_settlements.id`).
    Settlement(String),
    OffMap,
}

/// A character of the tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCharacter {
    pub id: String,

    /// `start_pos_factions.ID`.
    pub faction: String,

    /// `general`, `spy`, `champion`, `dignitary`.
    pub kind: String,

    /// The ids in `names` of its forename, family name, clan name and other name (empty: none).
    pub names: [String; 4],
    pub age: u32,
    pub male: bool,
    pub alive: bool,
    pub leader: bool,

    /// The one its faction's family comes from.
    pub progenitor: bool,

    /// Its political party (empty: none).
    pub party: String,

    /// Waiting to be hired: it can't lead a force.
    pub in_pool: bool,
    pub art_set: String,

    /// Its own unit, when not its faction's usual one.
    pub own_unit: String,
    pub place: Place,
    pub force: Option<ForceKind>,

    /// Its force's units, without its own, in the tables' order.
    pub units: Vec<ForceUnit>,
    pub horde: bool,
}

/// What a new character is made with.
#[derive(Clone, Debug, Default)]
pub struct NewCharacter {
    pub faction: String,
    pub kind: String,
    pub names: [String; 4],
    pub age: u32,
    pub female: bool,
    pub party: String,
    pub art_set: String,
    pub own_unit: String,
}

const NAME_COLUMNS: [&str; 4] = ["Name", "Surname", "clan_name", "other_name"];

/// A db flag, as the kit (`1`) or the tables read out of a startpos (`true`) write it.
pub(crate) fn truth(v: &str) -> bool {
    v == "1" || v.eq_ignore_ascii_case("true")
}

pub(crate) fn text(t: &TableXml, row: usize, column: &str) -> String {
    t.get(row, column).unwrap_or_default()
}

pub(crate) fn number(t: &TableXml, row: usize, column: &str) -> u32 {
    text(t, row, column).parse().unwrap_or(0)
}

impl CampaignTables {
    pub(crate) fn table_mut(&mut self, name: &str) -> &mut TableXml {
        self.tables.entry(name.to_owned()).or_insert_with(|| TableXml::new(name))
    }

    pub(crate) fn rows<'a>(&'a self, name: &str) -> impl Iterator<Item = (&'a TableXml, usize)> + 'a {
        self.tables.get(name).into_iter().flat_map(|t| (0..t.len()).map(move |i| (t, i)))
    }

    pub(crate) fn row_of(&self, table: &str, column: &str, id: &str) -> Option<usize> {
        self.rows(table).find(|(t, i)| t.get(*i, column).as_deref() == Some(id)).map(|(_, i)| i)
    }

    /// The factions: their ids and keys.
    #[must_use]
    pub fn factions(&self) -> Vec<(String, String)> {
        self.rows(FACTIONS).map(|(t, i)| (text(t, i, "ID"), text(t, i, "faction"))).collect()
    }

    /// The settlements by id: their region's key and the id of the faction that owns it.
    #[must_use]
    pub fn settlements(&self) -> HashMap<String, (String, String)> {
        let regions: HashMap<String, (String, String)> =
            self.rows(REGIONS).map(|(t, i)| (text(t, i, "id"), (text(t, i, "region"), text(t, i, "owning_faction")))).collect();
        self.rows(SETTLEMENTS).filter_map(|(t, i)| Some((text(t, i, "id"), regions.get(&text(t, i, "region"))?.clone()))).collect()
    }

    /// Every character, in the table's order.
    #[must_use]
    pub fn characters(&self) -> Vec<TableCharacter> {
        let owners: HashMap<String, String> = self.settlements().into_iter().map(|(id, (_, owner))| (id, owner)).collect();
        let mut links: HashMap<String, Vec<String>> = HashMap::new();
        for (t, i) in self.rows(TO_SETTLEMENTS) {
            links.entry(text(t, i, "character")).or_default().push(text(t, i, "settlement"));
        }

        let units = |kind: ForceKind| {
            let (table, commander) = kind.table();
            let mut out: HashMap<String, Vec<ForceUnit>> = HashMap::new();
            for (t, i) in self.rows(table) {
                let strength = t.get(i, "soldiers").and_then(|s| s.parse().ok()).unwrap_or(100);
                out.entry(text(t, i, commander)).or_default().push(ForceUnit {
                    id: text(t, i, "id"),
                    key: text(t, i, "unit_type"),
                    strength,
                });
            }
            out
        };
        let (mut land, mut naval) = (units(ForceKind::Army), units(ForceKind::Navy));
        let hordes: std::collections::HashSet<String> = self.rows(HORDES).map(|(t, i)| text(t, i, "general")).collect();

        self.rows(CHARACTERS)
            .map(|(t, i)| {
                let (id, faction) = (text(t, i, "ID"), text(t, i, "faction"));
                let cell = (number(t, i, "startx"), number(t, i, "starty"));
                let linked = links.get(&id).and_then(|l| l.iter().find(|s| owners.get(*s) == Some(&faction)));
                let place = match linked {
                    _ if cell != (0, 0) => Place::Cell(cell),
                    Some(s) => Place::Settlement(s.clone()),
                    None => Place::OffMap,
                };
                let (kind, own_unit) = (text(t, i, "Type"), text(t, i, "override_general_unit"));
                let alive = text(t, i, "death_type").is_empty();
                let (force, units) = match (land.remove(&id), naval.remove(&id)) {
                    _ if !alive => (None, vec![]),
                    (Some(u), _) => (Some(ForceKind::Army), u),
                    (None, Some(u)) => (Some(ForceKind::Navy), u),
                    (None, None) if kind == GENERAL && !own_unit.is_empty() => (Some(ForceKind::Army), vec![]),
                    (None, None) => (None, vec![]),
                };
                TableCharacter {
                    names: NAME_COLUMNS.map(|c| text(t, i, c)),
                    age: number(t, i, "Age"),
                    male: t.get(i, "is_male").is_none_or(|v| truth(&v)),
                    alive,
                    leader: text(t, i, "ministerial_position") == LEADER,
                    progenitor: truth(&text(t, i, "progenitor")),
                    party: text(t, i, "political_party"),
                    in_pool: truth(&text(t, i, "is_in_generals_pool")),
                    art_set: text(t, i, "portrait_id"),
                    own_unit,
                    place,
                    force,
                    units,
                    horde: hordes.contains(&id),
                    id,
                    faction,
                    kind,
                }
            })
            .collect()
    }

    /// The character of an id.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn character(&self, id: &str) -> Result<TableCharacter, String> {
        self.characters().into_iter().find(|c| c.id == id).ok_or_else(|| format!("no character {id} in the start"))
    }

    /// A row id no row of a table has.
    pub(crate) fn new_id(&self, table: &str, column: &str) -> String {
        let used: std::collections::HashSet<i64> = self.rows(table).filter_map(|(t, i)| t.get(i, column)?.parse().ok()).collect();
        let top = used.iter().copied().max().map_or(NEW_IDS, |m| (m + 1).max(NEW_IDS));
        let id = if top <= i64::from(i32::MAX) { top } else { (NEW_IDS..).find(|i| !used.contains(i)).unwrap_or(NEW_IDS) };
        id.to_string()
    }

    pub(crate) fn set_character(&mut self, id: &str, values: &[(&str, &str)]) -> Result<(), String> {
        let row = self.row_of(CHARACTERS, "ID", id).ok_or_else(|| format!("no character {id} in the start"))?;
        let t = self.table_mut(CHARACTERS);
        values.iter().for_each(|(c, v)| t.set(row, c, v));
        Ok(())
    }

    /// Drops the rows of `table` whose `column` is `id`.
    pub(crate) fn drop_rows(&mut self, table: &str, column: &str, id: &str) {
        if let Some(t) = self.tables.get_mut(table) {
            t.retain(|t, i| t.get(i, column).as_deref() != Some(id));
        }
    }

    /// A new character, off the map and leading nothing. Its id.
    ///
    /// # Errors
    ///
    /// Its faction is not in the start.
    pub fn add_character(&mut self, new: &NewCharacter) -> Result<String, String> {
        self.row_of(FACTIONS, "ID", &new.faction).ok_or_else(|| format!("no faction {} in the start", new.faction))?;
        let id = self.new_id(CHARACTERS, "ID");
        let [name, surname, clan, other] = new.names.clone();
        let own = |v: &str| v.to_owned();
        self.table_mut(CHARACTERS).push(&[
            ("Age", new.age.to_string()),
            ("ID", id.clone()),
            ("Name", name),
            ("Surname", surname),
            ("Type", new.kind.clone()),
            ("ambition", own("50")),
            ("clan_name", clan),
            ("death_type", own("")),
            ("faction", new.faction.clone()),
            ("immortal", own("0")),
            ("is_in_generals_pool", own("0")),
            ("is_male", own(if new.female { "0" } else { "1" })),
            ("legacy_override", own("")),
            ("loyalty", own("6")),
            ("ministerial_position", own("")),
            ("model", own("")),
            ("other_name", other),
            ("override_general_unit", new.own_unit.clone()),
            ("political_party", new.party.clone()),
            ("portrait_id", new.art_set.clone()),
            ("progenitor", own("0")),
            ("startx", own("0")),
            ("starty", own("0")),
            ("turns_died_before_start", own("")),
        ]);
        Ok(id)
    }

    /// The generals of its faction who stand with a character's force on its cell and lead none: a horde's family, an army's other
    /// lords. The map shows the army alone.
    fn companions(&self, id: &str) -> Result<Vec<String>, String> {
        let characters = self.characters();
        let c = characters.iter().find(|c| c.id == id).ok_or_else(|| format!("no character {id} in the start"))?;
        if c.force.is_none() || !matches!(c.place, Place::Cell(_)) {
            return Ok(vec![]);
        }
        let with = |o: &&TableCharacter| {
            o.id != c.id && o.alive && o.force.is_none() && o.kind == GENERAL && o.faction == c.faction && o.place == c.place
        };
        Ok(characters.iter().filter(with).map(|o| o.id.clone()).collect())
    }

    /// Puts a character on a cell, in a settlement or off the map, and the generals who stand with its force along with it.
    ///
    /// # Errors
    ///
    /// There is no such character.
    pub fn place_character(&mut self, id: &str, place: &Place) -> Result<(), String> {
        let companions = self.companions(id)?;
        companions.iter().map(String::as_str).chain([id]).try_for_each(|id| self.place_one(id, place))
    }

    fn place_one(&mut self, id: &str, place: &Place) -> Result<(), String> {
        let (x, y) = if let Place::Cell(c) = place { *c } else { (0, 0) };
        self.set_character(id, &[("startx", &x.to_string()), ("starty", &y.to_string())])?;
        self.drop_rows(TO_SETTLEMENTS, "character", id);
        if let Place::Settlement(s) = place {
            self.table_mut(TO_SETTLEMENTS).push(&[("character", id.to_owned()), ("settlement", s.clone())]);
        }
        Ok(())
    }

    /// Adds units to a character's force, or gives it one of `kind`. A general out of the pool leads it.
    ///
    /// # Errors
    ///
    /// It is no living general, leads a force of the other kind, or the force would be too large.
    pub fn add_units(&mut self, id: &str, kind: ForceKind, units: &[String]) -> Result<(), String> {
        if kind == ForceKind::Navy {
            self.has_table(NAVAL_UNITS, "navies")?;
        }
        let c = self.character(id)?;
        if c.kind != GENERAL || !c.alive {
            return Err("only a living general leads an army or a navy".to_owned());
        }
        if self.row_of(GOVERNORS, "character", id).is_some() {
            return Err(format!("it governs a province: a governor leads no {}", kind.name()));
        }
        // A general whose army is himself alone may take a navy instead: the ships replace it.
        if let Some(f) = c.force.filter(|f| *f != kind && !c.units.is_empty()) {
            return Err(format!("it leads a {}: it can't take a {}'s units", f.name(), kind.name()));
        }
        // The commander's own unit is one of them.
        if c.units.len() + units.len() + 1 > MAX_UNITS {
            return Err(format!("a force holds {MAX_UNITS} units at most, the commander's own among them"));
        }
        if c.in_pool {
            self.set_character(id, &[("is_in_generals_pool", "0")])?;
        }

        // His own unit was a land one.
        if kind == ForceKind::Navy && c.force == Some(ForceKind::Army) {
            self.set_character(id, &[("override_general_unit", "")])?;
        }

        let (table, commander) = kind.table();
        for unit in units {
            let row_id = self.new_id(table, "id");
            // The land units' table names it `id`, the naval ones' `ID`; reading either takes both.
            let id_column = if kind == ForceKind::Army { "id" } else { "ID" };
            let mut row = vec![(commander, id.to_owned()), (id_column, row_id), ("unit_type", unit.clone())];
            if kind == ForceKind::Army {
                row.insert(2, ("soldiers", "100".to_owned()));
            }
            self.table_mut(table).push(&row);
        }
        Ok(())
    }

    fn unit_row(&self, kind: ForceKind, unit: &str) -> Result<usize, String> {
        self.row_of(kind.table().0, "id", unit).ok_or_else(|| format!("no unit {unit} in the start"))
    }

    /// Changes which unit a unit row is.
    ///
    /// # Errors
    ///
    /// There is no such row.
    pub fn replace_unit(&mut self, kind: ForceKind, unit: &str, key: &str) -> Result<(), String> {
        let row = self.unit_row(kind, unit)?;
        self.table_mut(kind.table().0).set(row, "unit_type", key);
        Ok(())
    }

    /// Sets the men of a land unit, in percent of a full one (1 to 100).
    ///
    /// # Errors
    ///
    /// There is no such row.
    pub fn set_strength(&mut self, unit: &str, percent: u32) -> Result<(), String> {
        let row = self.unit_row(ForceKind::Army, unit)?;
        self.table_mut(LAND_UNITS).set(row, "soldiers", &percent.clamp(1, 100).to_string());
        Ok(())
    }

    /// Takes a unit out of a character's force. `usual`: its faction's usual general's unit, which keeps an army whose last unit this is.
    ///
    /// # Errors
    ///
    /// It is a navy's last ship, or the army's last unit and there is no usual one.
    pub fn remove_unit(&mut self, id: &str, unit: &str, usual: Option<&str>) -> Result<(), String> {
        let c = self.character(id)?;
        let kind = c.force.filter(|_| c.units.iter().any(|u| u.id == unit)).ok_or_else(|| format!("{id} has no unit {unit}"))?;
        if c.units.len() == 1 {
            match (kind, usual) {
                (ForceKind::Navy, _) => return Err("a navy's last ship: delete the navy instead".to_owned()),
                (ForceKind::Army, _) if !c.own_unit.is_empty() => {}
                (ForceKind::Army, Some(usual)) => self.set_character(id, &[("override_general_unit", usual)])?,
                (ForceKind::Army, None) => return Err("the army's last unit: delete the army instead".to_owned()),
            }
        }

        let row = self.unit_row(kind, unit)?;
        self.table_mut(kind.table().0).remove(row);
        Ok(())
    }

    /// Changes a character's own unit (empty: its faction's usual one).
    ///
    /// # Errors
    ///
    /// It would leave an army without any unit.
    pub fn set_own_unit(&mut self, id: &str, unit: &str) -> Result<(), String> {
        let c = self.character(id)?;
        if unit.is_empty() && c.force == Some(ForceKind::Army) && c.units.is_empty() {
            return Err("the general's own unit is the army's only one".to_owned());
        }
        self.set_character(id, &[("override_general_unit", unit)])
    }

    /// Changes a character's names (ids in `names`).
    ///
    /// # Errors
    ///
    /// There is no such character.
    pub fn rename_character(&mut self, id: &str, names: &[String; 4]) -> Result<(), String> {
        let values: Vec<(&str, &str)> = NAME_COLUMNS.iter().copied().zip(names.iter().map(String::as_str)).collect();
        self.set_character(id, &values)
    }

    /// Changes a character's art set (empty: the game draws one of its faction's).
    ///
    /// # Errors
    ///
    /// There is no such character.
    pub fn set_art_set(&mut self, id: &str, art_set: &str) -> Result<(), String> {
        self.set_character(id, &[("portrait_id", art_set)])
    }

    /// Takes a character's force from it and the character off the map, with the generals who stood with it: men of their faction's court.
    ///
    /// # Errors
    ///
    /// There is no such character.
    pub fn disband(&mut self, id: &str) -> Result<(), String> {
        self.place_character(id, &Place::OffMap)?;
        for (table, column) in [(LAND_UNITS, "general"), (NAVAL_UNITS, "admiral"), (HORDES, "general")] {
            self.drop_rows(table, column, id);
        }
        self.set_character(id, &[("override_general_unit", "")])
    }

    /// Takes a character out of the start, with its force and every row that names it. The generals who stood with it start off the map.
    ///
    /// # Errors
    ///
    /// It leads its faction, which can't start without a leader.
    pub fn remove_character(&mut self, id: &str) -> Result<(), String> {
        if self.character(id)?.leader {
            return Err("it is its faction's leader: disband its force instead".to_owned());
        }
        self.place_character(id, &Place::OffMap)?;
        REFERENCES.iter().for_each(|(table, column)| self.drop_rows(table, column, id));
        self.drop_rows(CHARACTERS, "ID", id);
        Ok(())
    }

    /// Gives a character, with its force, to another faction: of its party `party`, without the family it had, and with the looks and the
    /// horde's buildings of neither (the game draws the looks). The generals who stood with it stay their faction's, off the map.
    ///
    /// # Errors
    ///
    /// It leads its faction, or the start has no such faction.
    pub fn give_to_faction(&mut self, id: &str, faction: &str, party: &str) -> Result<(), String> {
        self.row_of(FACTIONS, "ID", faction).ok_or_else(|| format!("no faction {faction} in the start"))?;
        if self.character(id)?.leader {
            return Err("it is its faction's leader: it can't change faction".to_owned());
        }
        for companion in self.companions(id)? {
            self.place_one(&companion, &Place::OffMap)?;
        }
        for (table, column) in
            [(FAMILY, "character"), (FAMILY, "related_to"), (HORDES, "general"), (GOVERNORS, "character"), (ESTATES, "character")]
        {
            self.drop_rows(table, column, id);
        }
        self.set_character(
            id,
            &[("faction", faction), ("political_party", party), ("portrait_id", ""), ("ministerial_position", ""), ("progenitor", "0")],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str, columns: &[&str], rows: &[&[&str]]) -> (String, TableXml) {
        let mut t = TableXml::new(name);
        for r in rows {
            t.push(&columns.iter().copied().zip(r.iter().map(|v| (*v).to_owned())).collect::<Vec<_>>());
        }
        (name.to_owned(), t)
    }

    fn tables() -> CampaignTables {
        let characters = ["ID", "faction", "Type", "ministerial_position", "startx", "starty", "override_general_unit", "is_male"];
        CampaignTables {
            campaign: "test".to_owned(),
            tables: [
                table(FACTIONS, &["ID", "faction"], &[&["1", "rome"], &["2", "huns"]]),
                table(REGIONS, &["id", "region", "owning_faction"], &[&["10", "latium", "1"]]),
                table(SETTLEMENTS, &["id", "region"], &[&["20", "10"]]),
                table(
                    CHARACTERS,
                    &characters,
                    &[
                        &["100", "1", "general", "faction_leader", "0", "0", "", "1"],
                        &["101", "1", "general", "", "5", "6", "", "true"],
                        &["102", "1", "general", "", "0", "0", "guards", "1"],
                        &["103", "2", "spy", "", "7", "8", "", "1"],
                    ],
                ),
                table(TO_SETTLEMENTS, &["character", "settlement"], &[&["100", "20"], &["103", "20"]]),
                table(LAND_UNITS, &["general", "id", "soldiers", "unit_type"], &[&["100", "1", "80", "legion"]]),
                table(NAVAL_UNITS, &["ID", "admiral", "unit_type"], &[&["1", "101", "ship"]]),
                table(FAMILY, &["character", "related_to"], &[&["101", "100"]]),
            ]
            .into(),
            ..Default::default()
        }
    }

    /// What is read of the start hangs on no other table than those said, so that an edit of another need not read it again.
    #[test]
    fn what_is_read_hangs_on_the_tables_said() {
        let t = tables();
        for name in t.tables.keys() {
            let mut without = t.clone();
            without.tables.remove(name);
            let same = [
                (without.characters() == t.characters(), CHARACTER_TABLES.contains(&name.as_str())),
                (without.settlements() == t.settlements(), OWNER_TABLES.contains(&name.as_str())),
                (without.factions() == t.factions(), name == FACTIONS),
                (
                    without.table_settlements() == t.table_settlements(),
                    crate::campaign_settlements::SETTLEMENT_TABLES.contains(&name.as_str()),
                ),
                (without.table_factions() == t.table_factions(), name == FACTIONS),
            ];
            assert!(same.iter().all(|(same, said)| *same || *said), "{name}: {same:?}");
        }
    }

    #[test]
    fn who_leads_what_and_where() {
        let c = tables().characters();
        assert_eq!((c[0].force, &c[0].place, c[0].leader), (Some(ForceKind::Army), &Place::Settlement("20".to_owned()), true));
        assert_eq!(c[0].units, [ForceUnit { id: "1".to_owned(), key: "legion".to_owned(), strength: 80 }]);
        assert_eq!((c[1].force, &c[1].place, c[1].male), (Some(ForceKind::Navy), &Place::Cell((5, 6)), true));
        // Its own unit is an army by itself; an agent leads none.
        assert_eq!((c[2].force, c[2].units.len(), &c[2].place), (Some(ForceKind::Army), 0, &Place::OffMap));
        assert_eq!((c[3].force, &c[3].place), (None, &Place::Cell((7, 8))));
    }

    #[test]
    fn a_new_army_is_made_moved_and_deleted_without_a_trace() {
        let before = tables();
        let mut t = before.clone();
        let new = NewCharacter { faction: "2".to_owned(), kind: GENERAL.to_owned(), age: 30, ..Default::default() };
        let id = t.add_character(&new).unwrap();
        assert_eq!(id, NEW_IDS.to_string());
        t.add_units(&id, ForceKind::Army, &["riders".to_owned(), "archers".to_owned()]).unwrap();
        t.place_character(&id, &Place::Cell((30, 40))).unwrap();
        let c = t.character(&id).unwrap();
        assert_eq!((c.force, c.place, c.units.len()), (Some(ForceKind::Army), Place::Cell((30, 40)), 2));
        assert_ne!(c.units[0].id, c.units[1].id);
        t.remove_character(&id).unwrap();
        assert_eq!(t, before);
    }

    #[test]
    fn a_character_moves_into_and_out_of_a_settlement() {
        let mut t = tables();
        t.place_character("101", &Place::Settlement("20".to_owned())).unwrap();
        assert_eq!(t.character("101").unwrap().place, Place::Settlement("20".to_owned()));
        t.place_character("101", &Place::Cell((9, 9))).unwrap();
        assert_eq!(t.character("101").unwrap().place, Place::Cell((9, 9)));
        assert_eq!(t.tables[TO_SETTLEMENTS].len(), 2);
    }

    #[test]
    fn the_generals_with_an_army_go_where_it_goes() {
        let mut t = tables();
        let new = NewCharacter { faction: "1".to_owned(), kind: GENERAL.to_owned(), ..Default::default() };
        let (with, away) = (t.add_character(&new).unwrap(), t.add_character(&new).unwrap());
        t.place_character(&with, &Place::Cell((5, 6))).unwrap();
        t.place_character(&away, &Place::Cell((5, 7))).unwrap();
        t.place_character("101", &Place::Cell((9, 9))).unwrap();
        let place = |t: &CampaignTables, id: &str| t.character(id).unwrap().place;
        assert_eq!((place(&t, &with), place(&t, &away)), (Place::Cell((9, 9)), Place::Cell((5, 7))));
        // One of them moves alone.
        t.place_character(&with, &Place::Cell((9, 10))).unwrap();
        assert_eq!(place(&t, "101"), Place::Cell((9, 9)));
        t.place_character(&with, &Place::Cell((9, 9))).unwrap();
        t.remove_character("101").unwrap();
        assert_eq!((place(&t, &with), place(&t, &away)), (Place::OffMap, Place::Cell((5, 7))));
    }

    #[test]
    fn an_army_keeps_a_unit_and_a_navy_a_ship() {
        let mut t = tables();
        assert!(t.remove_unit("100", "1", None).is_err());
        t.remove_unit("100", "1", Some("palatina")).unwrap();
        let c = t.character("100").unwrap();
        assert_eq!((c.force, c.units.len(), c.own_unit.as_str()), (Some(ForceKind::Army), 0, "palatina"));
        assert!(t.set_own_unit("100", "").is_err());
        assert!(t.remove_unit("101", "1", Some("palatina")).is_err());
    }

    #[test]
    fn a_force_is_led_by_a_general_and_has_a_size() {
        let mut t = tables();
        let one = ["legion".to_owned()];
        assert!(t.add_units("103", ForceKind::Army, &one).is_err());
        assert!(t.add_units("101", ForceKind::Army, &one).is_err());
        assert!(t.add_units("100", ForceKind::Army, &vec!["legion".to_owned(); MAX_UNITS - 1]).is_err());
        t.add_units("100", ForceKind::Army, &vec!["legion".to_owned(); MAX_UNITS - 2]).unwrap();
        assert_eq!(t.character("100").unwrap().units.len(), MAX_UNITS - 1);
    }

    /// Thrones of Britannia's own tables, and one it doesn't have.
    #[test]
    fn skills_estates_and_provinces_go_with_their_character() {
        let mut t = tables();
        let rows = [
            table("start_pos_character_skills", &["id", "level", "skill"], &[&["100", "0", "zeal"], &["101", "0", "zeal"]]),
            table(GOVERNORS, &["character", "province"], &[&["101", "wessex"]]),
            table(ESTATES, &["character", "region"], &[&["101", "latium"]]),
        ];
        t.tables.extend(rows);
        let left = |t: &CampaignTables| ["start_pos_character_skills", GOVERNORS, ESTATES].map(|n| t.tables[n].len());
        let mut given = t.clone();
        given.give_to_faction("101", "2", "").unwrap();
        assert_eq!(left(&given), [2, 0, 0]);
        t.remove_character("101").unwrap();
        assert_eq!(left(&t), [1, 0, 0]);
    }

    #[test]
    fn a_game_without_navies_takes_none() {
        let mut t = tables();
        t.lacking.insert(NAVAL_UNITS);
        let before = t.clone();
        assert!(t.add_units("102", ForceKind::Navy, &["ship".to_owned()]).unwrap_err().contains("navies"));
        assert_eq!(t, before);
    }

    #[test]
    fn a_leader_stays_and_another_may_change_faction() {
        let mut t = tables();
        assert!(t.remove_character("100").is_err());
        assert!(t.give_to_faction("100", "2", "").is_err());
        t.give_to_faction("101", "2", "elders").unwrap();
        let c = t.character("101").unwrap();
        assert_eq!((c.faction.as_str(), c.force), ("2", Some(ForceKind::Navy)));
        assert_eq!(t.tables[FAMILY].len(), 0);
        t.disband("100").unwrap();
        let c = t.character("100").unwrap();
        assert_eq!((c.force, c.place), (None, Place::OffMap));
    }
}
