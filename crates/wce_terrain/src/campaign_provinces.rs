//! What a campaign's tables change of the game's provinces and names: the regions moved to another province, the provinces made and the
//! texts renamed. Kept beside the start's own tables (`campaign_start`), each with the rows that differ from the game's and no others:
//! a pack is made of them over the game's tables (`wce_terrain_io::attila::lands`).

use std::collections::HashMap;

use crate::campaign_start::CampaignTables;
use crate::table_xml::TableXml;

/// The province a region is in: a row for each region moved.
pub const JUNCTIONS: &str = "region_to_province_junctions";

/// The provinces made. Their names are among the texts.
pub const PROVINCES: &str = "provinces";

/// The mercenaries of the provinces made.
pub const MERCENARIES: &str = "province_to_mercenary_set_junctions";

/// The seasons of the provinces made.
pub const SEASONS: &str = "season_province_effect_bundles";

/// The regions made, with their colours. Their names are among the texts.
pub const REGIONS: &str = "regions";

/// The regions of the campaign maps, the settlements on them, and what the regions made believe in.
pub const MAP_REGIONS: &str = "campaign_map_regions";
pub const MAP_SETTLEMENTS: &str = "campaign_map_settlements";
pub const REGION_RELIGIONS: &str = "region_religions";

/// The game's regions that the campaign's map has no more.
pub const GONE: &str = "wce_gone_regions";

/// The texts renamed, by their key in the game's localisation.
pub const TEXTS: &str = "wce_texts";

/// The tables the names and provinces are read from: [`CampaignTables::renamed`], `moved_regions`, `made_provinces`, `made_regions`,
/// `gone_regions`.
pub const NAME_TABLES: [&str; 5] = [TEXTS, JUNCTIONS, PROVINCES, REGIONS, GONE];

/// The tables that are the game's, but for their rows.
pub const LAND_TABLES: [&str; 8] = [JUNCTIONS, PROVINCES, MERCENARIES, SEASONS, REGIONS, MAP_REGIONS, MAP_SETTLEMENTS, REGION_RELIGIONS];

/// Those only a project's folder has.
pub const OWN_TABLES: [&str; 2] = [TEXTS, GONE];

/// The tables whose rows a province made takes from another.
pub const PROVINCE_ROWS: [&str; 2] = [MERCENARIES, SEASONS];

/// The tables whose rows a region made takes from another.
pub const REGION_ROWS: [&str; 3] = [MAP_REGIONS, MAP_SETTLEMENTS, REGION_RELIGIONS];

/// The most regions a province has, unless the game itself has larger ones.
pub const MOST_REGIONS: usize = 4;

/// The rows of a province in the tables of [`PROVINCE_ROWS`], or of a region in those of [`REGION_ROWS`], by table: their columns and values.
pub type ProvinceRows = Vec<(&'static str, Vec<Vec<(String, String)>>)>;

impl CampaignTables {
    /// The texts renamed, by key.
    #[must_use]
    pub fn renamed(&self) -> HashMap<String, String> {
        self.pairs(TEXTS, "key", "text")
    }

    /// The regions moved, with the province each is in now.
    #[must_use]
    pub fn moved_regions(&self) -> HashMap<String, String> {
        self.pairs(JUNCTIONS, "region", "province")
    }

    /// The keys of the provinces made.
    #[must_use]
    pub fn made_provinces(&self) -> Vec<String> {
        self.tables.get(PROVINCES).map(|t| (0..t.len()).filter_map(|i| t.get(i, "key")).collect()).unwrap_or_default()
    }

    /// Gives a text to `key`; `None`: the game's own again.
    pub fn rename(&mut self, key: &str, text: Option<&str>) {
        self.set_pair(TEXTS, ("key", key), text.map(|t| ("text", t)));
    }

    /// Puts a region in a province; `None`: the game's own again.
    pub fn move_region(&mut self, region: &str, province: Option<&str>) {
        self.set_pair(JUNCTIONS, ("region", region), province.map(|p| ("province", p)));
    }

    /// Makes a province, with `rows` of its own.
    pub fn make_province(&mut self, key: &str, rows: &ProvinceRows) {
        self.table(PROVINCES).push(&[("key", key.to_owned())]);
        for (table, rows) in rows {
            for row in rows {
                let values: Vec<(&str, String)> =
                    row.iter().map(|(c, v)| (c.as_str(), if c == "province" { key.to_owned() } else { v.clone() })).collect();
                self.table(table).push(&values);
            }
        }
    }

    /// Takes a province that was made away again, with its rows and its name (`text`: its key).
    pub fn unmake_province(&mut self, key: &str, text: &str) {
        self.drop_keyed(PROVINCES, "key", key);
        for table in PROVINCE_ROWS {
            self.drop_keyed(table, "province", key);
        }
        self.rename(text, None);
    }

    fn table(&mut self, name: &str) -> &mut TableXml {
        self.tables.entry(name.to_owned()).or_insert_with(|| TableXml::new(name))
    }

    /// Without the rows of a key. A table left with none goes: the campaign is as if it never had it.
    pub(crate) fn drop_keyed(&mut self, table: &str, column: &str, key: &str) {
        let Some(t) = self.tables.get_mut(table) else { return };
        t.retain(|t, i| t.get(i, column).as_deref() != Some(key));
        if t.is_empty() {
            self.tables.remove(table);
        }
    }

    fn set_pair(&mut self, table: &str, (column, key): (&str, &str), value: Option<(&str, &str)>) {
        let Some((to, value)) = value else { return self.drop_keyed(table, column, key) };
        let t = self.table(table);
        match (0..t.len()).find(|i| t.get(*i, column).as_deref() == Some(key)) {
            Some(i) => t.set(i, to, value),
            None => {
                let mut row = [(column, key.to_owned()), (to, value.to_owned())];
                row.sort();
                t.push(&row);
            }
        }
    }

    fn pairs(&self, table: &str, key: &str, value: &str) -> HashMap<String, String> {
        let Some(t) = self.tables.get(table) else { return HashMap::new() };
        (0..t.len()).filter_map(|i| Some((t.get(i, key)?, t.get(i, value)?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_undone_by_hand_leaves_nothing() {
        let mut t = CampaignTables::default();
        t.rename("regions_onscreen_a", Some("Aquí & allá"));
        t.rename("regions_onscreen_a", Some("Allá"));
        t.move_region("a", Some("north"));
        t.move_region("a", Some("south"));
        let row = |v: &str| vec![("mercenary_set".to_owned(), v.to_owned()), ("province".to_owned(), "north".to_owned())];
        t.make_province("new", &vec![(MERCENARIES, vec![row("x"), row("y")])]);
        assert_eq!(t.renamed(), [("regions_onscreen_a".to_owned(), "Allá".to_owned())].into());
        assert_eq!(t.moved_regions(), [("a".to_owned(), "south".to_owned())].into());
        assert_eq!((t.made_provinces(), t.tables[MERCENARIES].len()), (vec!["new".to_owned()], 2));
        assert_eq!(t.tables[MERCENARIES].get(1, "province").as_deref(), Some("new"));

        t.unmake_province("new", "provinces_onscreen_new");
        t.move_region("a", None);
        t.rename("regions_onscreen_a", None);
        assert_eq!(t, CampaignTables::default());
    }
}
