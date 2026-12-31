//! The provinces and names of a campaign's regions: the game's, with what a project's tables change of them
//! (`wce_terrain::campaign_provinces`), and the files that change them in the game.
//!
//! A province or a region made and a text renamed are rows of their own, in files of their own. A region moved is a row changed, and one
//! that is gone rows less ([`WITHOUT_GONE`]): the file they are in is written whole, at its own path, for a pack to put in place of the
//! game's. Of a text two files have, the game takes the one of the file first by name, as the mods that change its texts count on (`!`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use rpfm_lib::files::db::DB;
use rpfm_lib::files::loc::Loc;
use rpfm_lib::files::table::DecodedData;
use rpfm_lib::files::{Encodeable, EncodeableExtraData};
use wce_terrain::campaign_provinces::{
    GONE, JUNCTIONS, LAND_TABLES, MAP_REGIONS, MOST_REGIONS, PROVINCE_ROWS, PROVINCES, ProvinceRows, REGION_ROWS, REGIONS, TEXTS,
};
use wce_terrain::campaign_start::CampaignTables;
use wce_vfs::db::{Row, decode_table, loc_texts};

use super::start::CampaignSource;
use super::table_db::to_db_as;

const REGION: &str = "regions_onscreen_";
const PROVINCE: &str = "provinces_onscreen_";
const SETTLEMENT: &str = "start_pos_settlements_onscreen_name_";
const BATTLE: &str = "regions_battle_name_";
const REBELS: &str = "start_pos_regions_rebel_faction_name_";

/// The tables a region that is gone has no row in: the rest have rows of regions no map has.
const WITHOUT_GONE: [&str; 2] = [JUNCTIONS, MAP_REGIONS];

/// The tables whose rows may name a region in a condition of an event.
const EVENT_OPTIONS: [&str; 3] =
    ["cdir_events_incident_option_junctions", "cdir_events_dilemma_option_junctions", "cdir_events_mission_option_junctions"];

/// The game's own.
#[derive(Debug, Default)]
struct Game {
    texts: HashMap<&'static str, HashMap<String, String>>,
    provinces: HashSet<String>,
    province_of: HashMap<String, String>,
    rows: Vec<(&'static str, Vec<Row>)>,

    /// The regions, those of other maps too, and their colours.
    regions: HashSet<String>,
    colours: HashSet<u32>,

    /// The scripts and the events' tables that name a region.
    named_in: HashMap<String, BTreeSet<String>>,
}

/// The words of a text that may be a key.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
}

/// Where the game's scripts and events name regions.
fn named_in(source: &CampaignSource, regions: &HashSet<String>) -> HashMap<String, BTreeSet<String>> {
    let mut out: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut note = |text: &str, place: &str| {
        for key in words(text).filter(|w| regions.contains(*w)) {
            out.entry(key.to_owned()).or_default().insert(place.to_owned());
        }
    };
    for path in source.files.list("", ".lua") {
        if let Ok(bytes) = source.files.read(&path) {
            note(&String::from_utf8_lossy(&bytes), &path);
        }
    }
    for table in EVENT_OPTIONS {
        for row in source.rows(&file_table(table)) {
            row.values().for_each(|v| note(v, table));
        }
    }
    out
}

/// What the regions, their settlements and their provinces are called, and which is in which.
#[derive(Clone, Debug, Default)]
pub struct Lands {
    game: Arc<Game>,
    renamed: HashMap<String, String>,
    moved: HashMap<String, String>,
    made: Vec<String>,
    made_regions: HashSet<String>,
    made_colours: HashSet<u32>,
    gone: HashSet<String>,
}

/// The key of a region's name in the game's texts.
#[must_use]
pub fn region_text(region: &str) -> String {
    format!("{REGION}{region}")
}

/// The key of a province's name.
#[must_use]
pub fn province_text(province: &str) -> String {
    format!("{PROVINCE}{province}")
}

/// The key of a settlement's name: its region's, then the id of the region's row (`start_pos_regions.id`).
#[must_use]
pub fn settlement_text(region: &str, region_id: &str) -> String {
    format!("{SETTLEMENT}settlement:{region}{region_id}")
}

/// The key of a region's name in its battles.
#[must_use]
pub fn battle_text(region: &str) -> String {
    format!("{BATTLE}{region}")
}

/// The key of the name of a region's rebels in a campaign.
#[must_use]
pub fn rebels_text(region: &str, campaign: &str) -> String {
    format!("{REBELS}{region}{campaign}")
}

impl Lands {
    /// Reads the game's (on a worker).
    #[must_use]
    pub fn read(source: &CampaignSource) -> Self {
        let text = |r: &Row, c: &str| r.get(c).cloned().unwrap_or_default();
        let prefixes = [REGION, PROVINCE, SETTLEMENT, BATTLE, REBELS];
        let known = source.rows(&file_table(REGIONS));
        let regions: HashSet<String> = known.iter().map(|r| text(r, "key")).collect();
        let mut texts = loc_texts(source.files.as_ref(), &prefixes);
        let game = Game {
            texts: prefixes.into_iter().map(|p| (p, texts.remove(p).unwrap_or_default())).collect(),
            provinces: source.rows(&file_table(PROVINCES)).iter().map(|r| text(r, "key")).collect(),
            province_of: source.rows(&file_table(JUNCTIONS)).iter().map(|r| (text(r, "region"), text(r, "province"))).collect(),
            rows: PROVINCE_ROWS.into_iter().chain(REGION_ROWS).map(|t| (t, source.rows(&file_table(t)))).collect(),
            // The colour's three columns are one, whose name says nothing: the only value of six hexadecimal digits.
            colours: known
                .iter()
                .flat_map(|r| r.values())
                .filter(|v| v.len() == 6)
                .filter_map(|v| u32::from_str_radix(v, 16).ok())
                .collect(),
            named_in: named_in(source, &regions),
            regions,
        };
        Self { game: Arc::new(game), ..Self::default() }
    }

    /// The game's, with what a campaign's tables change.
    #[must_use]
    pub fn with(&self, tables: &CampaignTables) -> Self {
        let made_colours = tables.tables.get(REGIONS).map(|t| {
            let part = |i: usize, c: &str| t.get(i, c).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            (0..t.len()).map(|i| part(i, "r") << 16 | part(i, "g") << 8 | part(i, "b")).collect()
        });
        Self {
            game: self.game.clone(),
            renamed: tables.renamed(),
            moved: tables.moved_regions(),
            made: tables.made_provinces(),
            made_regions: tables.made_regions(),
            made_colours: made_colours.unwrap_or_default(),
            gone: tables.gone_regions(),
        }
    }

    /// Whether the game's are read.
    #[must_use]
    pub fn is_read(&self) -> bool {
        !self.game.provinces.is_empty()
    }

    /// A text as the game has it.
    #[must_use]
    pub fn game_text(&self, key: &str) -> Option<&str> {
        let (prefix, texts) = self.game.texts.iter().find(|(p, _)| key.starts_with(**p))?;
        texts.get(&key[prefix.len()..]).map(String::as_str).filter(|t| !t.is_empty())
    }

    /// A text as the campaign has it.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        self.renamed.get(key).map(String::as_str).or_else(|| self.game_text(key))
    }

    /// A region's name.
    #[must_use]
    pub fn region(&self, region: &str) -> String {
        self.text(&region_text(region)).unwrap_or(region).to_owned()
    }

    /// The name of a region's settlement: its own, else the region's.
    #[must_use]
    pub fn settlement(&self, region: &str, region_id: &str) -> String {
        self.text(&settlement_text(region, region_id)).map_or_else(|| self.region(region), str::to_owned)
    }

    /// The key of the province a region is in.
    #[must_use]
    pub fn province_of(&self, region: &str) -> Option<&str> {
        self.moved.get(region).map(String::as_str).or_else(|| self.game_province_of(region))
    }

    /// The key of the province the game has a region in.
    #[must_use]
    pub fn game_province_of(&self, region: &str) -> Option<&str> {
        self.game.province_of.get(region).map(String::as_str)
    }

    /// The most regions a province can have: [`MOST_REGIONS`], or as many as the game's largest has (5 in Thrones of Britannia).
    #[must_use]
    pub fn most_regions(&self) -> usize {
        let mut regions: HashMap<&str, usize> = HashMap::new();
        self.game.province_of.values().for_each(|p| *regions.entry(p).or_default() += 1);
        regions.into_values().max().unwrap_or(0).max(MOST_REGIONS)
    }

    /// A province's name.
    #[must_use]
    pub fn province(&self, province: &str) -> String {
        self.text(&province_text(province)).unwrap_or(province).to_owned()
    }

    #[must_use]
    pub fn has_province(&self, province: &str) -> bool {
        self.is_made(province) || self.game.provinces.contains(province)
    }

    /// Whether a province is one of the campaign's tables', not the game's.
    #[must_use]
    pub fn is_made(&self, province: &str) -> bool {
        self.made.iter().any(|m| m == province)
    }

    /// Whether the game or the campaign's tables have a region.
    #[must_use]
    pub fn has_region(&self, region: &str) -> bool {
        self.game.regions.contains(region) || self.made_regions.contains(region)
    }

    /// The game's regions that are no more on the campaign's map.
    pub fn gone(&self) -> impl Iterator<Item = &str> {
        self.gone.iter().map(String::as_str)
    }

    /// Whether a region is one of the campaign's tables', not the game's.
    #[must_use]
    pub fn is_made_region(&self, region: &str) -> bool {
        self.made_regions.contains(region)
    }

    /// A colour (red, green, blue) no region has.
    #[must_use]
    pub fn free_colour(&self) -> [u8; 3] {
        // The golden ratio's steps: each far from the ones before.
        const STEP: u32 = 0x9E_3779;
        let taken = |c: &u32| self.game.colours.contains(c) || self.made_colours.contains(c);
        let found = (1..=0xFF_FFFF_u32).map(|n| n.wrapping_mul(STEP) & 0xFF_FFFF).find(|c| *c != 0 && !taken(c));
        let [_, r, g, b] = found.unwrap_or(STEP).to_be_bytes();
        [r, g, b]
    }

    /// The scripts and the events' tables of the game that name a region.
    pub fn named_in(&self, region: &str) -> impl Iterator<Item = &str> {
        self.game.named_in.get(region).into_iter().flatten().map(String::as_str)
    }

    /// The rows of [`REGION_ROWS`] of a region made like another: for the map `map`, called `name`.
    #[must_use]
    pub fn region_rows_like(&self, like: &str, region: &str, name: &str, map: &str, also: &CampaignTables) -> ProvinceRows {
        let mut out = self.rows_of(&REGION_ROWS, "region", like, self.made_regions.contains(like).then_some(also));
        for (table, rows) in &mut out {
            if *table == MAP_REGIONS {
                rows.retain(|r| r.iter().any(|(c, v)| c == "campaign_map" && v == map));
            }
            for (column, value) in rows.iter_mut().flatten() {
                match column.as_str() {
                    "region" => region.clone_into(value),
                    "settlement_id" => *value = format!("settlement:{region}"),
                    "default_onscreen_name" => name.clone_into(value),
                    _ => {}
                }
            }
        }
        out.retain(|(_, rows)| !rows.is_empty());
        out
    }

    /// The rows a province made like one of the game's has: its mercenaries and its seasons. Of one made, those of `also`.
    #[must_use]
    pub fn rows_like(&self, province: &str, also: &CampaignTables) -> ProvinceRows {
        let is_made = also.made_provinces().iter().any(|m| m == province);
        self.rows_of(&PROVINCE_ROWS, "province", province, is_made.then_some(also))
    }

    /// The rows of some tables whose `column` is `key`: the game's, or those of `made`.
    fn rows_of(&self, tables: &[&str], column: &str, key: &str, made: Option<&CampaignTables>) -> ProvinceRows {
        let of = |r: &Row| {
            let mut row: Vec<(String, String)> = r.iter().map(|(c, v)| (c.clone(), v.clone())).collect();
            row.sort();
            row
        };
        let game = |rows: &[Row]| rows.iter().filter(|r| r.get(column).is_some_and(|p| p == key)).map(of).collect();
        let theirs = |table: &str, made: &CampaignTables| {
            let Some(t) = made.tables.get(table) else { return vec![] };
            let columns: Vec<String> = self
                .game
                .rows
                .iter()
                .find(|(n, _)| *n == table)
                .and_then(|(_, r)| r.first())
                .map(|r| of(r).into_iter().map(|c| c.0).collect())
                .unwrap_or_default();
            let theirs = (0..t.len()).filter(|i| t.get(*i, column).as_deref() == Some(key));
            theirs.map(|i| columns.iter().map(|c| (c.clone(), t.get(i, c).unwrap_or_default())).collect()).collect()
        };
        let wanted = self.game.rows.iter().filter(|(table, _)| tables.contains(table));
        wanted.map(|(table, rows)| (*table, made.map_or_else(|| game(rows), |m| theirs(table, m)))).collect()
    }
}

/// A table's name in the packs.
fn file_table(table: &str) -> String {
    format!("{table}_tables")
}

/// The regions of a junctions' file to the provinces they were moved to. Those it has.
fn move_regions(db: &mut DB, moved: &HashMap<String, String>) -> HashSet<String> {
    let (Some(region), Some(province)) = (db.column_position_by_name("region"), db.column_position_by_name("province")) else {
        return HashSet::new();
    };
    let mut found = HashSet::new();
    for row in db.data_mut() {
        let key = row[region].data_to_string().into_owned();
        if let Some(to) = moved.get(&key) {
            row[province] = DecodedData::StringU8(to.clone());
            found.insert(key);
        }
    }
    found
}

/// The rows of a table that no file of the game's has: a province's made; of the junctions', the regions no file has, all but `found`.
fn new_rows(table: &str, tables: &CampaignTables, found: &HashSet<String>) -> Option<wce_terrain::table_xml::TableXml> {
    let mut rows = tables.tables.get(table)?.clone();
    if table == JUNCTIONS {
        rows.retain(|t, i| t.get(i, "region").is_none_or(|r| !found.contains(&r)));
    }
    (!rows.is_empty()).then_some(rows)
}

/// A table's file without the regions that are gone. Whether it had any.
fn drop_gone(table: &str, db: &mut DB, gone: &HashSet<String>) -> bool {
    let Some(region) = db.column_position_by_name("region").filter(|_| WITHOUT_GONE.contains(&table)) else { return false };
    let had = db.data().len();
    db.data_mut().retain(|r| !gone.contains(&*r[region].data_to_string()));
    db.data().len() != had
}

/// The column of a table that says whose a row is, and what the campaign made of those.
fn made_keys(table: &str, tables: &CampaignTables) -> (&'static str, HashSet<String>) {
    let provinces = || tables.made_provinces().into_iter().collect();
    match table {
        PROVINCES => ("key", provinces()),
        REGIONS => ("key", tables.made_regions()),
        t if PROVINCE_ROWS.contains(&t) => ("province", provinces()),
        _ => ("region", tables.made_regions()),
    }
}

/// The campaign's changes into the files of a table (`regions_tables`), as they are read.
pub(super) fn change(table: &str, tables: &CampaignTables, files: &mut Vec<DB>) -> Result<(), String> {
    let Some(table) = LAND_TABLES.into_iter().find(|t| file_table(t) == table) else { return Ok(()) };
    let mut found = HashSet::new();
    let gone = tables.gone_regions();
    for db in files.iter_mut() {
        drop_gone(table, db, &gone);
    }
    if table == JUNCTIONS {
        let moved = tables.moved_regions();
        files.iter_mut().for_each(|db| found.extend(move_regions(db, &moved)));
    } else {
        // The packs may have them already, from an export.
        let (column, made) = made_keys(table, tables);
        for db in files.iter_mut() {
            if let Some(c) = db.column_position_by_name(column) {
                db.data_mut().retain(|r| !made.contains(&*r[c].data_to_string()));
            }
        }
    }
    if let Some(rows) = new_rows(table, tables, &found) {
        let definition = files.first().map(|f| f.definition().clone()).ok_or_else(|| format!("the game has no {table}"))?;
        files.push(to_db_as(&rows, &definition)?);
    }
    Ok(())
}

/// The game's tables a campaign changes.
fn changed(tables: &CampaignTables) -> impl Iterator<Item = &'static str> {
    let gone = tables.tables.contains_key(GONE);
    LAND_TABLES.into_iter().filter(move |t| tables.tables.contains_key(*t) || gone && WITHOUT_GONE.contains(t))
}

/// The path of the texts' file.
fn loc_path(tables: &CampaignTables) -> String {
    format!("text/db/!!wce_{}.loc", tables.campaign)
}

/// Where [`pack_files`]' files are: the folders of the tables changed, and the texts' file.
#[must_use]
pub fn pack_places(tables: &CampaignTables) -> Vec<String> {
    let mut out: Vec<String> = changed(tables).map(|t| format!("db/{}", file_table(t))).collect();
    out.extend(tables.tables.contains_key(TEXTS).then(|| loc_path(tables)));
    out
}

/// The files that make a campaign's changes in the game, by their path in its data; none when it has none.
///
/// # Errors
///
/// A value doesn't fit its column.
pub fn pack_files(source: &CampaignSource, tables: &CampaignTables) -> Result<Vec<(String, Vec<u8>)>, String> {
    let own = format!("wce_{}", tables.campaign);
    let mut out = vec![];
    let gone = tables.gone_regions();
    for table in changed(tables) {
        let name = file_table(table);
        let fragment = format!("db/{name}/{own}");
        let mut found = HashSet::new();
        let mut template: Option<DB> = None;
        for path in source.files.list(&format!("db/{name}/"), "") {
            let bytes = source.files.read(&path).map_err(|e| format!("{path}: {e}"))?;
            let Some(mut db) = decode_table(&source.schema, &name, &bytes) else { continue };
            template.get_or_insert_with(|| db.clone());
            if path.eq_ignore_ascii_case(&fragment) {
                continue;
            }
            let less = drop_gone(table, &mut db, &gone);
            let here = if table == JUNCTIONS { move_regions(&mut db, &tables.moved_regions()) } else { HashSet::new() };
            if less || !here.is_empty() {
                out.push((path, encoded(&mut db)?));
                found.extend(here);
            }
        }
        if let Some(rows) = new_rows(table, tables, &found) {
            // Of the version of the game's own: it reads no later one.
            let mut db = template.ok_or_else(|| format!("the game has no {name}"))?;
            db.set_data(&to_db_as(&rows, db.definition())?.data()).map_err(|e| e.to_string())?;
            out.push((fragment, encoded(&mut db)?));
        }
    }

    let mut texts: Vec<(String, String)> = tables.renamed().into_iter().collect();
    if !texts.is_empty() {
        texts.sort();
        let mut loc = Loc::new();
        let row = |(k, t): &(String, String)| {
            vec![DecodedData::StringU16(k.clone()), DecodedData::StringU16(t.clone()), DecodedData::Boolean(true)]
        };
        loc.set_data(&texts.iter().map(row).collect::<Vec<_>>()).map_err(|e| e.to_string())?;
        let mut bytes = vec![];
        loc.encode(&mut bytes, &None).map_err(|e| e.to_string())?;
        out.push((loc_path(tables), bytes));
    }
    Ok(out)
}

fn encoded(db: &mut DB) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    let mut extra = EncodeableExtraData::default();
    extra.set_table_has_guid(!db.guid().is_empty());
    db.encode(&mut out, &Some(extra)).map_err(|e| e.to_string())?;
    Ok(out)
}
