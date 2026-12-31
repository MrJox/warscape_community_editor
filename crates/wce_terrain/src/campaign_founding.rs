//! Settlements put into a campaign's start and taken out of it, with their regions: the start's own rows, those a region made has in the
//! game's tables ([`REGIONS`], [`REGION_ROWS`]), and the list of the game's regions that are no more ([`GONE`]). The land itself is the
//! map's hexes (`wce_terrain_io::attila::map_source::founding`).

use std::collections::HashSet;

use crate::campaign_characters::text;
use crate::campaign_provinces::{GONE, JUNCTIONS, ProvinceRows, REGION_ROWS, REGIONS};
use crate::campaign_settlements::{ESTATES, Slot};
use crate::campaign_start::CampaignTables;

const START_REGIONS: &str = "start_pos_regions";
const SETTLEMENTS: &str = "start_pos_settlements";
const RELIGIONS: &str = "start_pos_region_religions";
const TEMPLATES: &str = "start_pos_region_slot_templates";
const RESOURCES: &str = "start_pos_regions_to_unit_resources";
const GARRISONS: &str = "start_pos_settlement_garrisons";
const VICTORY: &str = "start_pos_victory_conditions";

/// A settlement to add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSettlement {
    /// Its region's key.
    pub region: String,

    /// The region whose rows it starts with: its numbers, religions, slots and unit resources.
    pub like: String,

    /// `start_pos_factions.ID`.
    pub owner: String,
    pub main: String,

    /// Its port's building and its slot's template.
    pub port: Option<(String, String)>,
}

/// What went with a settlement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// The characters who started in it: off the map now.
    pub turned_out: Vec<String>,

    /// How many victory conditions asked for it.
    pub conditions: usize,
}

impl CampaignTables {
    /// The keys of the regions made.
    #[must_use]
    pub fn made_regions(&self) -> HashSet<String> {
        self.rows(REGIONS).map(|(t, i)| text(t, i, "key")).collect()
    }

    /// The game's regions that are no more.
    #[must_use]
    pub fn gone_regions(&self) -> HashSet<String> {
        self.rows(GONE).map(|(t, i)| text(t, i, "region")).collect()
    }

    /// Makes a region, with its colour (red, green, blue) and its rows of [`REGION_ROWS`].
    pub fn make_region(&mut self, key: &str, colour: [u8; 3], rows: &ProvinceRows) {
        let [r, g, b] = colour.map(|c| c.to_string());
        self.table_mut(REGIONS).push(&[("b", b), ("g", g), ("key", key.to_owned()), ("r", r)]);
        for (table, rows) in rows {
            for row in rows {
                self.table_mut(table).push(&row.iter().map(|(c, v)| (c.as_str(), v.clone())).collect::<Vec<_>>());
            }
        }
    }

    /// Takes a region out of the game's tables: one that was made leaves nothing, one of the game's is noted as gone. `texts`: the keys of
    /// its names.
    pub fn drop_region(&mut self, key: &str, texts: &[String]) {
        let made = self.made_regions().contains(key);
        self.drop_keyed(REGIONS, "key", key);
        for table in REGION_ROWS.into_iter().chain([JUNCTIONS]) {
            self.drop_keyed(table, "region", key);
        }
        texts.iter().for_each(|t| self.rename(t, None));
        if !made {
            self.table_mut(GONE).push(&[("region", key.to_owned())]);
        }
    }

    /// Adds a settlement and its region to the start: like another's, but for its owner and what is built in it, with nothing in its slots.
    ///
    /// # Errors
    ///
    /// Its region has one already; the start lacks the one it is like, or its owner.
    pub fn add_settlement(&mut self, new: &NewSettlement) -> Result<(), String> {
        if self.row_of(START_REGIONS, "region", &new.region).is_some() {
            return Err(format!("{} is in the start already", new.region));
        }
        self.row_of("start_pos_factions", "ID", &new.owner).ok_or_else(|| format!("no faction {} in the start", new.owner))?;
        let like = self.table_settlement(&new.like)?;

        let (region_id, id) = (self.new_id(START_REGIONS, "id"), self.new_id(SETTLEMENTS, "id"));
        self.copy_rows(START_REGIONS, ("id", &like.region_id), |_| {
            vec![
                ("id", region_id.clone()),
                ("region", new.region.clone()),
                ("owning_faction", new.owner.clone()),
                ("faction_capital", "0".to_owned()),
            ]
        });
        self.copy_rows(SETTLEMENTS, ("id", &like.id), |_| {
            vec![("id", id.clone()), ("region", region_id.clone()), ("settlement_id", format!("settlement:{}", new.region))]
        });
        self.copy_rows(RELIGIONS, ("region", &like.region_id), |_| vec![("region", region_id.clone())]);
        self.copy_rows(RESOURCES, ("key", &like.region_id), |_| vec![("key", region_id.clone())]);
        for (kind, template) in like.templates.iter().filter(|(k, _)| *k != Slot::Port.kind()) {
            self.set_template(&new.region, kind, template)?;
        }

        for i in 0..like.others.len() {
            self.set_building(&new.region, Slot::Other(i), "")?;
        }
        self.set_building(&new.region, Slot::Main, &new.main)?;
        self.set_building(&new.region, Slot::Port, new.port.as_ref().map_or("", |p| &p.0))?;
        if let Some((_, template)) = &new.port {
            self.set_template(&new.region, Slot::Port.kind(), template)?;
        }
        Ok(())
    }

    /// Takes a settlement and its region out of the start. Its faction's capital passes on as when it is given away.
    ///
    /// # Errors
    ///
    /// There is no such settlement.
    pub fn remove_settlement(&mut self, region: &str) -> Result<Removed, String> {
        let s = self.table_settlement(region)?;
        let turned_out = self.give_settlement(region, "")?;
        for (table, column, id) in [
            (START_REGIONS, "id", &s.region_id),
            (SETTLEMENTS, "id", &s.id),
            (RELIGIONS, "region", &s.region_id),
            (RESOURCES, "key", &s.region_id),
            (GARRISONS, "settlement", &s.id),
            (TEMPLATES, "region", &s.region),
            (ESTATES, "region", &s.region),
        ] {
            self.drop_rows(table, column, id);
        }
        let conditions = self.rows(VICTORY).filter(|(t, i)| text(t, *i, "region") == region).count();
        self.drop_rows(VICTORY, "region", region);
        Ok(Removed { turned_out, conditions })
    }

    /// Copies the rows of a table whose column is `of`, with the values `new` gives for each.
    fn copy_rows(&mut self, table: &str, of: (&str, &str), new: impl Fn(usize) -> Vec<(&'static str, String)>) {
        let Some(t) = self.tables.get_mut(table) else { return };
        let theirs: Vec<usize> = (0..t.len()).filter(|i| t.get(*i, of.0).as_deref() == Some(of.1)).collect();
        for (n, i) in theirs.into_iter().enumerate() {
            let Some(row) = t.duplicate(i) else { continue };
            new(n).into_iter().for_each(|(c, v)| t.set(row, c, &v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaign_provinces::{MAP_REGIONS, TEXTS};

    fn tables() -> CampaignTables {
        let mut t = CampaignTables { campaign: "test".to_owned(), ..Default::default() };
        let mut push = |table: &str, row: &[(&str, &str)]| {
            t.table_mut(table).push(&row.iter().map(|(c, v)| (*c, (*v).to_owned())).collect::<Vec<_>>());
        };
        push("start_pos_factions", &[("ID", "10"), ("faction", "west")]);
        for (id, key, capital) in [("1", "rome", "1"), ("2", "ravenna", "0")] {
            push(
                START_REGIONS,
                &[("faction_capital", capital), ("id", id), ("owning_faction", "10"), ("region", key), ("town_wealth", "9")],
            );
            push(RELIGIONS, &[("percentage", "100"), ("region", id), ("religion", "catholic")]);
        }
        for (id, region) in [("21", "1"), ("22", "2")] {
            push(
                SETTLEMENTS,
                &[("building1", "farm"), ("id", id), ("primary_building", "city"), ("region", region), ("settlement_id", "x")],
            );
            push(GARRISONS, &[("id", id), ("settlement", id)]);
        }
        push(TEMPLATES, &[("campaign", "test"), ("id", "5"), ("region", "rome"), ("slot_template", "gold"), ("slot_type", "secondary")]);
        push("start_pos_character_to_settlements", &[("character", "31"), ("settlement", "21")]);
        push(VICTORY, &[("region", "rome"), ("start_pos_faction", "10")]);
        push(ESTATES, &[("character", "31"), ("estate_type", "church"), ("number", "1"), ("region", "rome")]);
        t
    }

    #[test]
    fn a_settlement_added_and_taken_out_leaves_the_start_as_it_was() {
        let (before, mut t) = (tables(), tables());
        let new = NewSettlement {
            region: "ostia".to_owned(),
            like: "rome".to_owned(),
            owner: "10".to_owned(),
            main: "village".to_owned(),
            port: Some(("jetty".to_owned(), "harbour".to_owned())),
        };
        t.add_settlement(&new).unwrap();
        assert!(t.add_settlement(&new).is_err());
        let s = t.table_settlement("ostia").unwrap();
        assert_eq!((s.main.as_str(), s.port.as_str(), s.others[0].as_str(), s.capital), ("village", "jetty", "", false));
        assert_eq!((s.numbers[3], s.religions.len(), s.templates["secondary"].as_str()), (9, 1, "gold"));
        assert!(s.id != "21" && s.region_id != "1" && t.table_settlement("rome").unwrap().main == "city");

        assert_eq!(t.remove_settlement("ostia"), Ok(Removed::default()));
        assert_eq!(t, before);
    }

    #[test]
    fn a_settlement_goes_with_all_that_names_it() {
        let mut t = tables();
        assert_eq!(t.remove_settlement("rome"), Ok(Removed { turned_out: vec!["31".to_owned()], conditions: 1 }));
        assert!(t.table_settlement("ravenna").unwrap().capital && t.table_settlement("rome").is_err());
        assert!([START_REGIONS, SETTLEMENTS, RELIGIONS, GARRISONS].iter().all(|n| t.tables[*n].len() == 1));
        assert!([TEMPLATES, VICTORY, ESTATES].iter().all(|n| t.tables[*n].is_empty()));
    }

    #[test]
    fn a_region_made_leaves_nothing_and_the_games_is_noted() {
        let mut t = CampaignTables::default();
        let rows = vec![(MAP_REGIONS, vec![vec![("campaign_map".to_owned(), "m".to_owned()), ("region".to_owned(), "ostia".to_owned())]])];
        t.make_region("ostia", [1, 2, 3], &rows);
        t.move_region("ostia", Some("lazio"));
        t.rename("name_ostia", Some("Ostia"));
        assert_eq!((t.made_regions(), t.tables[MAP_REGIONS].len()), (["ostia".to_owned()].into(), 1));
        t.drop_region("ostia", &["name_ostia".to_owned()]);
        assert_eq!(t, CampaignTables::default());

        t.move_region("rome", Some("tuscia"));
        t.drop_region("rome", &[]);
        assert_eq!(t.gone_regions(), ["rome".to_owned()].into());
        assert!(!t.tables.contains_key(JUNCTIONS) && !t.tables.contains_key(TEXTS));
    }
}
