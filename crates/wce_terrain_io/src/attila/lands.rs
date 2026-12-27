//! The provinces and names of a campaign's regions: the game's, with what a project's tables change of them
//! (`wce_terrain::campaign_provinces`), and the files that change them in the game.
//!
//! A province made and a text renamed are rows of their own, in files of their own. A region moved is a row changed: the file it is in is
//! written whole, at its own path, for a pack to put in place of the game's. Of a text two files have, the game takes the one of the file
//! first by name, as the mods that change its texts count on (`!`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rpfm_lib::files::db::DB;
use rpfm_lib::files::loc::Loc;
use rpfm_lib::files::table::DecodedData;
use rpfm_lib::files::{Encodeable, EncodeableExtraData};
use wce_terrain::campaign_provinces::{JUNCTIONS, LAND_TABLES, PROVINCE_ROWS, PROVINCES, ProvinceRows, TEXTS};
use wce_terrain::campaign_start::CampaignTables;
use wce_vfs::db::{Row, decode_table, loc_texts};

use super::start::CampaignSource;
use super::table_db::to_db_as;

const REGION: &str = "regions_onscreen_";
const PROVINCE: &str = "provinces_onscreen_";
const SETTLEMENT: &str = "start_pos_settlements_onscreen_name_";

/// The game's own.
#[derive(Debug, Default)]
struct Game {
    texts: HashMap<&'static str, HashMap<String, String>>,
    provinces: HashSet<String>,
    province_of: HashMap<String, String>,
    rows: Vec<(&'static str, Vec<Row>)>,
}

/// What the regions, their settlements and their provinces are called, and which is in which.
#[derive(Clone, Debug, Default)]
pub struct Lands {
    game: Arc<Game>,
    renamed: HashMap<String, String>,
    moved: HashMap<String, String>,
    made: Vec<String>,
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

impl Lands {
    /// Reads the game's (on a worker).
    #[must_use]
    pub fn read(source: &CampaignSource) -> Self {
        let text = |r: &Row, c: &str| r.get(c).cloned().unwrap_or_default();
        let prefixes = [REGION, PROVINCE, SETTLEMENT];
        let mut texts = loc_texts(source.files.as_ref(), &prefixes);
        let game = Game {
            texts: prefixes.into_iter().map(|p| (p, texts.remove(p).unwrap_or_default())).collect(),
            provinces: source.rows(&file_table(PROVINCES)).iter().map(|r| text(r, "key")).collect(),
            province_of: source.rows(&file_table(JUNCTIONS)).iter().map(|r| (text(r, "region"), text(r, "province"))).collect(),
            rows: PROVINCE_ROWS.into_iter().map(|t| (t, source.rows(&file_table(t)))).collect(),
        };
        Self { game: Arc::new(game), ..Self::default() }
    }

    /// The game's, with what a campaign's tables change.
    #[must_use]
    pub fn with(&self, tables: &CampaignTables) -> Self {
        Self { game: self.game.clone(), renamed: tables.renamed(), moved: tables.moved_regions(), made: tables.made_provinces() }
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

    fn text(&self, key: &str) -> Option<&str> {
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

    /// The rows a province made like one of the game's has: its mercenaries and its seasons. Of one made, those of `also`.
    #[must_use]
    pub fn rows_like(&self, province: &str, also: &CampaignTables) -> ProvinceRows {
        let of = |r: &Row| {
            let mut row: Vec<(String, String)> = r.iter().map(|(c, v)| (c.clone(), v.clone())).collect();
            row.sort();
            row
        };
        let game = |rows: &[Row]| rows.iter().filter(|r| r.get("province").is_some_and(|p| p == province)).map(of).collect();
        let made = |table: &str| {
            let Some(t) = also.tables.get(table) else { return vec![] };
            let columns: Vec<String> = self
                .game
                .rows
                .iter()
                .find(|(n, _)| *n == table)
                .and_then(|(_, r)| r.first())
                .map(|r| of(r).into_iter().map(|c| c.0).collect())
                .unwrap_or_default();
            let theirs = (0..t.len()).filter(|i| t.get(*i, "province").as_deref() == Some(province));
            theirs.map(|i| columns.iter().map(|c| (c.clone(), t.get(i, c).unwrap_or_default())).collect()).collect()
        };
        let is_made = also.made_provinces().iter().any(|m| m == province);
        self.game.rows.iter().map(|(table, rows)| (*table, if is_made { made(table) } else { game(rows) })).collect()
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

/// The campaign's changes into the files of a table (`regions_tables`), as they are read.
pub(super) fn change(table: &str, tables: &CampaignTables, files: &mut Vec<DB>) -> Result<(), String> {
    let Some(table) = LAND_TABLES.into_iter().find(|t| file_table(t) == table) else { return Ok(()) };
    let mut found = HashSet::new();
    if table == JUNCTIONS {
        let moved = tables.moved_regions();
        files.iter_mut().for_each(|db| found.extend(move_regions(db, &moved)));
    } else {
        // The packs may have them already, from an export.
        let made = tables.made_provinces();
        for db in files.iter_mut() {
            if let Some(c) = db.column_position_by_name(if table == PROVINCES { "key" } else { "province" }) {
                db.data_mut().retain(|r| !made.iter().any(|m| *m == r[c].data_to_string()));
            }
        }
    }
    if let Some(rows) = new_rows(table, tables, &found) {
        let definition = files.first().map(|f| f.definition().clone()).ok_or_else(|| format!("the game has no {table}"))?;
        files.push(to_db_as(&rows, &definition)?);
    }
    Ok(())
}

/// The path of the texts' file.
fn loc_path(tables: &CampaignTables) -> String {
    format!("text/db/!!wce_{}.loc", tables.campaign)
}

/// Where [`pack_files`]' files are: the folders of the tables changed, and the texts' file.
#[must_use]
pub fn pack_places(tables: &CampaignTables) -> Vec<String> {
    let changed = LAND_TABLES.into_iter().filter(|t| tables.tables.contains_key(*t));
    let mut out: Vec<String> = changed.map(|t| format!("db/{}", file_table(t))).collect();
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
    for table in LAND_TABLES.into_iter().filter(|t| tables.tables.contains_key(*t)) {
        let name = file_table(table);
        let fragment = format!("db/{name}/{own}");
        let mut found = HashSet::new();
        let mut template: Option<DB> = None;
        for path in source.files.list(&format!("db/{name}/"), "") {
            let bytes = source.files.read(&path).map_err(|e| format!("{path}: {e}"))?;
            let Some(mut db) = decode_table(&source.schema, &name, &bytes) else { continue };
            template.get_or_insert_with(|| db.clone());
            if table == JUNCTIONS && !path.eq_ignore_ascii_case(&fragment) {
                let here = move_regions(&mut db, &tables.moved_regions());
                if !here.is_empty() {
                    out.push((path, encoded(&mut db)?));
                    found.extend(here);
                }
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
