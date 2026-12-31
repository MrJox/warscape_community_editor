//! The settlements of a campaign's start, read from and edited in its tables ([`CampaignTables`]).
//!
//! A region with a settlement is a row of `start_pos_regions` (its owner, order, growth...) and one of `start_pos_settlements` (what is
//! built), its religions rows of `start_pos_region_religions`, and what its slots are for (a resource's mine) rows of
//! `start_pos_region_slot_templates`. The names and the provinces are the game's own tables, not the start's.

use std::collections::HashMap;

use crate::campaign_characters::{text, truth};
use crate::campaign_start::CampaignTables;

const REGIONS: &str = "start_pos_regions";
const SETTLEMENTS: &str = "start_pos_settlements";
/// Thrones of Britannia's: who starts with a settlement's estates, where it isn't its owner's leader.
pub(crate) const ESTATES: &str = "start_pos_character_estates";
const RELIGIONS: &str = "start_pos_region_religions";
const TEMPLATES: &str = "start_pos_region_slot_templates";
const FACTIONS: &str = "start_pos_factions";
const TO_SETTLEMENTS: &str = "start_pos_character_to_settlements";

/// The tables the view's settlements, borders and roads are made of.
pub const SETTLEMENT_TABLES: [&str; 4] = [REGIONS, SETTLEMENTS, RELIGIONS, TEMPLATES];

/// The columns of the buildings that are neither the main one nor the port's, in the slots' order.
const BUILDINGS: [&str; 5] = ["building1", "building2", "building3", "building4", "building5"];

/// What a slot is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Main,
    Port,

    /// One of the others, from 0.
    Other(usize),
}

impl Slot {
    fn column(self) -> Result<&'static str, String> {
        match self {
            Self::Main => Ok("primary_building"),
            Self::Port => Ok("port_building"),
            Self::Other(i) => BUILDINGS.get(i).copied().ok_or_else(|| format!("no slot {i} in the tables")),
        }
    }

    /// Its kind in the slots' templates.
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::Main => "primary",
            Self::Port => "port",
            Self::Other(_) => "secondary",
        }
    }
}

/// The numbers of a region that count at the start, by their column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Number {
    PublicOrder,

    /// Points to develop with (the province's sum of its owner's regions).
    Growth,
    Fertility,
    Wealth,
    Slaves,
}

impl Number {
    pub const ALL: [Self; 5] = [Self::PublicOrder, Self::Growth, Self::Fertility, Self::Wealth, Self::Slaves];

    fn column(self) -> &'static str {
        match self {
            Self::PublicOrder => "initial_public_order",
            Self::Growth => "development_points",
            Self::Fertility => "base_fertility",
            Self::Wealth => "town_wealth",
            Self::Slaves => "startpos_slave_points",
        }
    }

    /// The least and the most of it.
    #[must_use]
    pub fn range(self) -> (i32, i32) {
        match self {
            Self::PublicOrder => (-100, 100),
            Self::Growth => (0, 20),
            Self::Fertility => (0, 10),
            Self::Wealth => (0, 10_000),
            Self::Slaves => (0, 1_000),
        }
    }
}

/// A settlement of the tables, with its region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSettlement {
    /// `start_pos_settlements.id` and `start_pos_regions.id`.
    pub id: String,
    pub region_id: String,

    /// Its region's key.
    pub region: String,

    /// `start_pos_factions.ID`; empty: nobody's (abandoned).
    pub owner: String,
    pub capital: bool,

    /// The subculture that built it, which an abandoned one's look follows.
    pub originator: String,
    pub main: String,
    pub port: String,
    pub others: [String; 5],

    /// By [`Number::ALL`]'s order.
    pub numbers: [i32; 5],

    /// The religions with a share, in percent, by the table's order.
    pub religions: Vec<(String, u32)>,

    /// Its slots' templates, by [`Slot::kind`].
    pub templates: HashMap<String, String>,
}

impl TableSettlement {
    #[must_use]
    pub fn building(&self, slot: Slot) -> &str {
        match slot {
            Slot::Main => &self.main,
            Slot::Port => &self.port,
            Slot::Other(i) => self.others.get(i).map_or("", String::as_str),
        }
    }
}

impl CampaignTables {
    /// Every settlement, in the table's order.
    #[must_use]
    pub fn table_settlements(&self) -> Vec<TableSettlement> {
        let regions: HashMap<String, usize> = self.rows(REGIONS).map(|(t, i)| (text(t, i, "id"), i)).collect();
        let mut religions: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        for (t, i) in self.rows(RELIGIONS) {
            // A share may be written with decimals (tables read out of a startpos).
            let share = text(t, i, "percentage").parse::<f32>().unwrap_or(0.0).round() as u32;
            religions.entry(text(t, i, "region")).or_default().push((text(t, i, "religion"), share));
        }
        let mut templates: HashMap<String, HashMap<String, String>> = HashMap::new();
        for (t, i) in self.rows(TEMPLATES).filter(|(t, i)| text(t, *i, "campaign") == self.campaign) {
            templates.entry(text(t, i, "region")).or_default().insert(text(t, i, "slot_type"), text(t, i, "slot_template"));
        }

        let Some(r) = self.tables.get(REGIONS) else { return vec![] };
        self.rows(SETTLEMENTS)
            .filter_map(|(t, i)| {
                let region_id = text(t, i, "region");
                let k = *regions.get(&region_id)?;
                let region = text(r, k, "region");
                let number = |n: Number| {
                    let (t, row) = if n == Number::Slaves { (t, i) } else { (r, k) };
                    text(t, row, n.column()).parse::<f64>().unwrap_or(0.0) as i32
                };
                Some(TableSettlement {
                    id: text(t, i, "id"),
                    owner: text(r, k, "owning_faction"),
                    capital: truth(&text(r, k, "faction_capital")),
                    originator: text(r, k, "cultural_originator"),
                    main: text(t, i, "primary_building"),
                    port: text(t, i, "port_building"),
                    others: BUILDINGS.map(|c| text(t, i, c)),
                    numbers: Number::ALL.map(number),
                    religions: religions.remove(&region_id).unwrap_or_default(),
                    templates: templates.remove(&region).unwrap_or_default(),
                    region_id,
                    region,
                })
            })
            .collect()
    }

    /// The settlement of a region, by its key.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn table_settlement(&self, region: &str) -> Result<TableSettlement, String> {
        self.table_settlements().into_iter().find(|s| s.region == region).ok_or_else(|| format!("{region} has no settlement in the start"))
    }

    fn set_region(&mut self, region: &str, column: &str, value: &str) -> Result<(), String> {
        let row = self.row_of(REGIONS, "region", region).ok_or_else(|| format!("no region {region} in the start"))?;
        self.table_mut(REGIONS).set(row, column, value);
        Ok(())
    }

    /// Gives a settlement to a faction (empty: to nobody), which takes its capital there when it has none; the faction that loses its
    /// capital takes the next of its settlements. The ones of its old owner's who started in it start off the map: their ids. Its estates
    /// go back to whom the game gives them, the new owner's leader.
    ///
    /// # Errors
    ///
    /// There is no such settlement or faction.
    pub fn give_settlement(&mut self, region: &str, faction: &str) -> Result<Vec<String>, String> {
        let s = self.table_settlement(region)?;
        if s.owner == faction {
            return Ok(vec![]);
        }
        if !faction.is_empty() {
            self.row_of(FACTIONS, "ID", faction).ok_or_else(|| format!("no faction {faction} in the start"))?;
        }

        let flag = |on| if on { "1" } else { "0" };
        let all = self.table_settlements();
        let first = !faction.is_empty() && !all.iter().any(|o| o.owner == faction && o.capital);
        self.set_region(region, "owning_faction", faction)?;
        self.set_region(region, "faction_capital", flag(first))?;
        if s.capital
            && let Some(next) = all.iter().find(|o| o.owner == s.owner && o.region != s.region)
        {
            self.set_region(&next.region, "faction_capital", flag(true))?;
        }

        let there: Vec<String> =
            self.rows(TO_SETTLEMENTS).filter(|(t, i)| text(t, *i, "settlement") == s.id).map(|(t, i)| text(t, i, "character")).collect();
        self.drop_rows(TO_SETTLEMENTS, "settlement", &s.id);
        self.drop_rows(ESTATES, "region", region);
        Ok(there)
    }

    /// Makes a settlement its faction's capital.
    ///
    /// # Errors
    ///
    /// It is nobody's.
    pub fn make_capital(&mut self, region: &str) -> Result<(), String> {
        let s = self.table_settlement(region)?;
        if s.owner.is_empty() {
            return Err("an abandoned settlement is nobody's capital".to_owned());
        }
        for o in self.table_settlements().iter().filter(|o| o.owner == s.owner && o.capital && o.region != s.region) {
            self.set_region(&o.region, "faction_capital", "0")?;
        }
        self.set_region(region, "faction_capital", "1")
    }

    /// Sets a slot's building (empty: none).
    ///
    /// # Errors
    ///
    /// The main one can't be empty; there is no such slot.
    pub fn set_building(&mut self, region: &str, slot: Slot, building: &str) -> Result<(), String> {
        if slot == Slot::Main && building.is_empty() {
            return Err("a settlement has a main building".to_owned());
        }
        let s = self.table_settlement(region)?;
        let row = self.row_of(SETTLEMENTS, "id", &s.id).ok_or("no such settlement")?;
        self.table_mut(SETTLEMENTS).set(row, slot.column()?, building);
        Ok(())
    }

    /// # Errors
    ///
    /// There is no such settlement.
    pub fn set_number(&mut self, region: &str, number: Number, value: i32) -> Result<(), String> {
        let s = self.table_settlement(region)?;
        let (least, most) = number.range();
        if !(least..=most).contains(&value) {
            return Err(format!("it goes from {least} to {most}"));
        }
        let value = value.to_string();
        if number != Number::Slaves {
            return self.set_region(region, number.column(), &value);
        }
        let row = self.row_of(SETTLEMENTS, "id", &s.id).ok_or("no such settlement")?;
        self.table_mut(SETTLEMENTS).set(row, number.column(), &value);
        Ok(())
    }

    /// Sets the share of a religion in a region, in percent (0: none of it). The game scales them to a whole.
    ///
    /// # Errors
    ///
    /// There is no such settlement.
    pub fn set_religion(&mut self, region: &str, religion: &str, percent: u32) -> Result<(), String> {
        let s = self.table_settlement(region)?;
        let row = self.rows(RELIGIONS).position(|(t, i)| text(t, i, "region") == s.region_id && text(t, i, "religion") == religion);
        let t = self.table_mut(RELIGIONS);
        let percent = percent.min(100);
        match row {
            Some(row) if percent == 0 => drop(t.remove(row)),
            Some(row) => t.set(row, "percentage", &percent.to_string()),
            None if percent > 0 => {
                t.push(&[("percentage", percent.to_string()), ("region", s.region_id), ("religion", religion.to_owned())]);
            }
            None => {}
        }
        Ok(())
    }

    /// Sets what a kind of slot of a region is for: its template (`att_minor_gold`), which says what it can have built.
    ///
    /// # Errors
    ///
    /// There is no such settlement.
    pub fn set_template(&mut self, region: &str, kind: &str, template: &str) -> Result<(), String> {
        self.table_settlement(region)?;
        let ours = |t: &crate::table_xml::TableXml, i: usize| {
            text(t, i, "campaign") == self.campaign && text(t, i, "region") == region && text(t, i, "slot_type") == kind
        };
        let row = self.rows(TEMPLATES).position(|(t, i)| ours(t, i));
        if let Some(row) = row {
            self.table_mut(TEMPLATES).set(row, "slot_template", template);
            return Ok(());
        }
        let (campaign, id) = (self.campaign.clone(), self.new_id(TEMPLATES, "id"));
        self.table_mut(TEMPLATES).push(&[
            ("campaign", campaign),
            ("id", id),
            ("region", region.to_owned()),
            ("slot_template", template.to_owned()),
            ("slot_type", kind.to_owned()),
        ]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table_xml::TableXml;

    fn table(name: &str, rows: &[&[(&str, &str)]]) -> (String, TableXml) {
        let mut t = TableXml::new(name);
        for r in rows {
            t.push(&r.iter().map(|(c, v)| (*c, (*v).to_owned())).collect::<Vec<_>>());
        }
        (name.to_owned(), t)
    }

    fn tables() -> CampaignTables {
        let region = |id: &'static str, key: &'static str, owner: &'static str, capital: &'static str| {
            vec![("faction_capital", capital), ("id", id), ("initial_public_order", "-5"), ("owning_faction", owner), ("region", key)]
        };
        let regions = [region("1", "rome", "10", "1"), region("2", "ravenna", "10", "0"), region("3", "carthago", "11", "1")];
        let settlement = |id: &'static str, region: &'static str| {
            vec![("building1", "farm"), ("id", id), ("primary_building", "city"), ("region", region), ("startpos_slave_points", "50")]
        };
        let settlements = [settlement("21", "1"), settlement("22", "2"), settlement("23", "3")];
        CampaignTables {
            campaign: "test".to_owned(),
            tables: [
                table(FACTIONS, &[&[("ID", "10"), ("faction", "west")], &[("ID", "11"), ("faction", "vandals")], &[("ID", "12")]]),
                table(REGIONS, &regions.iter().map(Vec::as_slice).collect::<Vec<_>>()),
                table(SETTLEMENTS, &settlements.iter().map(Vec::as_slice).collect::<Vec<_>>()),
                table(TO_SETTLEMENTS, &[&[("character", "31"), ("settlement", "21")], &[("character", "32"), ("settlement", "22")]]),
                table(RELIGIONS, &[&[("percentage", "33.4"), ("region", "1"), ("religion", "catholic")]]),
            ]
            .into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_settlement_given_away_moves_the_capitals_and_turns_out_who_was_in_it() {
        let mut t = tables();
        assert_eq!(t.give_settlement("rome", "12"), Ok(vec!["31".to_owned()]));
        let of = |t: &CampaignTables, r: &str| t.table_settlement(r).map(|s| (s.owner, s.capital)).unwrap();
        assert_eq!((of(&t, "rome"), of(&t, "ravenna")), (("12".to_owned(), true), ("10".to_owned(), true)));
        assert_eq!(t.tables[TO_SETTLEMENTS].len(), 1);

        // To one with a capital, then to nobody.
        t.give_settlement("rome", "11").unwrap();
        assert_eq!(of(&t, "rome"), ("11".to_owned(), false));
        t.make_capital("rome").unwrap();
        assert_eq!((of(&t, "rome").1, of(&t, "carthago").1), (true, false));
        t.give_settlement("rome", "").unwrap();
        assert_eq!((of(&t, "rome"), of(&t, "carthago").1), ((String::new(), false), true));
        assert!(t.make_capital("rome").is_err() && t.give_settlement("rome", "99").is_err());
    }

    #[test]
    fn what_a_settlement_has() {
        let mut t = tables();
        let s = t.table_settlement("rome").unwrap();
        assert_eq!(
            (s.main.as_str(), s.others[0].as_str(), s.numbers, s.religions),
            ("city", "farm", [-5, 0, 0, 0, 50], vec![("catholic".to_owned(), 33)])
        );
        t.set_building("rome", Slot::Other(1), "church").unwrap();
        t.set_building("rome", Slot::Port, "port").unwrap();
        assert!(t.set_building("rome", Slot::Main, "").is_err() && t.set_building("rome", Slot::Other(5), "x").is_err());
        assert!(t.set_number("rome", Number::PublicOrder, 200).is_err());
        t.set_number("rome", Number::PublicOrder, 100).unwrap();
        t.set_number("rome", Number::Slaves, 7).unwrap();
        t.set_religion("rome", "catholic", 0).unwrap();
        t.set_religion("rome", "arian", 60).unwrap();
        t.set_template("rome", "secondary", "gold").unwrap();
        t.set_template("rome", "secondary", "iron").unwrap();
        let s = t.table_settlement("rome").unwrap();
        assert_eq!((s.building(Slot::Other(1)), s.building(Slot::Port)), ("church", "port"));
        assert_eq!((s.numbers[0], s.numbers[4], s.religions), (100, 7, vec![("arian".to_owned(), 60)]));
        assert_eq!((s.templates["secondary"].as_str(), t.tables[TEMPLATES].len()), ("iron", 1));
    }
}
