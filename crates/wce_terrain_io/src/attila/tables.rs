//! A campaign's start as tables: the `start_pos_*` rows and victory objectives its startpos was built from, which the editor edits
//! instead of the startpos, and the startpos made of them again.
//!
//! They are files of the kit's layout, as `BOB_Campaign` lays out a campaign's (`EmpireDesignData/campaigns/<campaign>/<table>.xml` and
//! `victory_objectives.txt`), kept as text ([`CampaignTables`]). A campaign's are, in this order: the projects' ones; for a campaign of the
//! game's, the rows of the first Assembly Kit that has it; else the ones read out of its startpos (a mod's, which has no others). A
//! startpos does not hold all the kit's tables do: the past events are not read out of it, nor are the kit's own columns.
//!
//! The work is rpfm's (`rpfm_startpos`): this gives it the game's files through [`CampaignSource`]. A startpos made of tables is the
//! generator's, not the original with a change: what the game draws at random or keeps in hash order differs.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use rpfm_lib::error::{RLibError, Result as RpfmResult};
use rpfm_lib::files::db::DB;
use rpfm_lib::files::esf::ESF;
use rpfm_lib::files::loc::Loc;
use rpfm_lib::files::{Decodeable, DecodeableExtraData, Encodeable, EncodeableExtraData};
use rpfm_lib::games::supported_games::SupportedGames;
use rpfm_lib::schema::Schema;
use rpfm_startpos::extract::{ExtractedTables, extract_tables, script_values};
use rpfm_startpos::generator::{
    GameLayouts, ScriptValue, StartposFiles, StartposSources, VICTORY_OBJECTIVES_PATH, generate_startpos, load_region_map, load_tables,
};
use rpfm_startpos::layout::StartposLayout;
use rpfm_startpos::tables::StartposTables;

use wce_terrain::campaign_provinces::{LAND_TABLES, OWN_TABLES};
use wce_terrain::campaign_start::{CampaignTables, GAMES_OWN, OBJECTIVES};
use wce_terrain::table_xml::TableXml;

use super::lands;
use super::start::{CampaignSource, CampaignStart};
use super::table_db::{from_db, newest_definition, to_db};

/// Where a campaign's tables came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TablesFrom {
    Project(PathBuf),
    Kit(PathBuf),
    Startpos,
}

const FACTIONS: &str = "start_pos_factions";

/// The tables of the game's schema a campaign's folder has.
fn table_names(schema: &Schema) -> Vec<String> {
    let mut names: Vec<String> =
        schema.definitions().keys().filter(|n| n.starts_with("start_pos_")).map(|n| n.trim_end_matches("_tables").to_owned()).collect();
    names.sort();
    names
}

/// Those of the editor's tables the game doesn't have.
fn lacking(schema: &Schema) -> BTreeSet<&'static str> {
    GAMES_OWN.into_iter().filter(|name| newest_definition(schema, &format!("{name}_tables")).is_none()).collect()
}

/// The files a startpos is read against and built from: the campaign's own tables, then the game's and mods' files.
struct StartFiles<'a> {
    source: &'a CampaignSource,
    own: Option<(&'a CampaignTables, HashMap<String, DB>)>,

    /// The values the campaign's scripts saved.
    scripts: Option<Vec<(String, ScriptValue)>>,
    texts: HashMap<String, String>,
}

impl<'a> StartFiles<'a> {
    /// # Errors
    ///
    /// A value of `own` doesn't fit its column.
    fn new(
        source: &'a CampaignSource,
        own: Option<&'a CampaignTables>,
        scripts: Option<Vec<(String, ScriptValue)>>,
    ) -> Result<Self, String> {
        let own = own.map(|t| Ok::<_, String>((t, dbs(t, &source.schema)?))).transpose()?;
        let mut texts = HashMap::new();
        for path in by_priority(source, "text/", ".loc") {
            let Ok(bytes) = source.files.read(&path) else { continue };
            let Ok(loc) = Loc::decode(&mut Cursor::new(&bytes), &Some(DecodeableExtraData::default())) else { continue };
            for row in loc.data().iter() {
                if let (Some(key), Some(text)) = (row.first(), row.get(1)) {
                    texts.insert(key.data_to_string().into_owned(), text.data_to_string().into_owned());
                }
            }
        }

        if let Some((own, _)) = &own {
            texts.extend(own.renamed());
        }

        Ok(Self { source, own, scripts, texts })
    }
}

/// The files under `prefix` in load order: the lowest priority first, so that a later one replaces what an earlier one has.
fn by_priority(source: &CampaignSource, prefix: &str, extension: &str) -> Vec<String> {
    let mut paths: Vec<(usize, String)> =
        source.files.list(prefix, extension).into_iter().map(|p| (source.files.source(&p).map_or(0, |s| s.0), p)).collect();
    paths.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    paths.into_iter().map(|p| p.1).collect()
}

impl StartposFiles for StartFiles<'_> {
    fn bytes(&self, path: &str) -> RpfmResult<Vec<u8>> {
        if path == VICTORY_OBJECTIVES_PATH
            && let Some((own, _)) = &self.own
        {
            return Ok(own.victory_objectives.clone());
        }

        self.source.read(path).ok_or_else(|| RLibError::FileNotFound(path.to_owned()))
    }

    fn table(&self, table: &str, extra: &Option<DecodeableExtraData>) -> RpfmResult<Vec<DB>> {
        // A start_pos table is the campaign's or none: the game's packs have them of its own campaigns.
        if table.starts_with("start_pos_")
            && let Some((_, own)) = &self.own
        {
            return Ok(own.get(table).cloned().or_else(|| self.empty(table)).into_iter().collect());
        }

        let mut fragments = vec![];
        for path in by_priority(self.source, &format!("db/{table}/"), "") {
            let bytes = self.source.files.read(&path).map_err(|_| RLibError::FileNotFound(path.clone()))?;
            let mut extra = extra.clone().unwrap_or_default();
            extra.set_table_name(Some(table));
            match DB::decode(&mut Cursor::new(bytes), &Some(extra)) {
                Ok(db) => fragments.push(db),
                Err(RLibError::DecodingDBNoDefinitionsFoundAndEmptyFile) => {}
                Err(e) => return Err(e),
            }
        }

        if fragments.is_empty() {
            fragments.extend(self.empty(table));
        }
        if let Some((own, _)) = &self.own {
            lands::change(table, own, &mut fragments).map_err(|e| RLibError::StartposInvalidValue(table.to_owned(), String::new(), e))?;
        }
        Ok(fragments)
    }

    fn text(&self, key: &str) -> Option<String> {
        self.texts.get(key).cloned()
    }

    fn text_keys(&self, prefix: &str) -> HashSet<String> {
        self.texts.iter().filter(|(_, t)| !t.is_empty()).filter_map(|(k, _)| k.strip_prefix(prefix).map(str::to_owned)).collect()
    }

    /// The scripts are not run: the values are the ones they saved in the campaign's own startpos.
    fn script_values(&self, _campaign: &str) -> Option<Vec<(String, ScriptValue)>> {
        self.scripts.clone()
    }
}

impl StartFiles<'_> {
    /// A table without rows, for the ones no pack has.
    fn empty(&self, table: &str) -> Option<DB> {
        Some(DB::new(newest_definition(&self.source.schema, table)?, None, table))
    }
}

/// A campaign's startpos, decoded with its layouts: what its tables are read out of, and what a startpos made of them is written with.
pub struct Startpos {
    esf: ESF,
    layout: StartposLayout,
}

impl Startpos {
    /// Its layouts are its own, completed with the ones of the game's startposes: read once into `cache`, then taken from there.
    ///
    /// # Errors
    ///
    /// The startpos can't be decoded, or the game has none to complete its layouts from.
    pub fn read(source: &CampaignSource, start: &CampaignStart, cache: &Path) -> Result<Self, String> {
        let games = SupportedGames::default();
        let game = games.game(source.game).ok_or("rpfm doesn't know the game")?;
        let data = source.install.as_ref().ok_or("the game's folder is not set")?.join("data");
        let game_layouts = GameLayouts::load_or_extract(cache, game, &data).map_err(|e| e.to_string())?;
        let esf = ESF::decode(&mut Cursor::new(&start.startpos), &None).map_err(|e| e.to_string())?;
        let layout = game_layouts.complete(StartposLayout::from_esf(&esf).map_err(|e| e.to_string())?);
        Ok(Self { esf, layout })
    }

    /// The rows it was built from.
    ///
    /// # Errors
    ///
    /// A record the rows are read from is missing.
    pub fn extract(&self, source: &CampaignSource, campaign: &str) -> Result<ExtractedTables, String> {
        let files = StartFiles::new(source, None, None)?;
        let tables = load_tables(&files, &source.schema).map_err(|e| e.to_string())?;
        let map = load_region_map(&files, &tables, campaign).map_err(|e| e.to_string())?;
        extract_tables(&self.esf, &self.layout, &tables, &map).map_err(|e| e.to_string())
    }

    /// The startpos of `tables`, encoded.
    ///
    /// # Errors
    ///
    /// The tables lack something the build needs.
    pub fn generate(&self, source: &CampaignSource, tables: &CampaignTables) -> Result<Vec<u8>, String> {
        let games = SupportedGames::default();
        let game = games.game(source.game).ok_or("rpfm doesn't know the game")?;
        let scripts = script_values(&self.esf).map_err(|e| e.to_string())?;
        let files = StartFiles::new(source, Some(tables), Some(scripts))?;
        let build: StartposTables = load_tables(&files, &source.schema).map_err(|e| e.to_string())?;
        let sources = StartposSources::from_tables(game, build, &files, &tables.campaign).map_err(|e| e.to_string())?;
        let mut esf = generate_startpos(&sources, &self.layout).map_err(|e| e.to_string())?;
        let mut out = vec![];
        esf.encode(&mut out, &Some(EncodeableExtraData::default())).map_err(|e| e.to_string())?;
        Ok(out)
    }
}

/// The campaign's tables: the ones of `raw_data` folders `projects`, of the `kits`, or read out of its startpos (the module's notes).
///
/// # Errors
///
/// A file of the projects can't be read (the others are not tried: it is the user's work), or the startpos can't.
pub fn open_tables(
    source: &CampaignSource,
    start: &CampaignStart,
    projects: &Path,
    kits: &[PathBuf],
    cache: &Path,
) -> Result<(CampaignTables, TablesFrom), String> {
    let folder = CampaignTables::folder(projects, &start.campaign);
    if let Some(tables) = read_folder(&source.schema, &folder, &start.campaign)? {
        return Ok((tables, TablesFrom::Project(folder)));
    }

    for kit in kits.iter().filter(|_| !start.modded) {
        match from_kit(&source.schema, kit, &start.campaign) {
            Ok(Some(tables)) => return Ok((tables, TablesFrom::Kit(kit.clone()))),
            Ok(None) => {}
            Err(e) => wce_foundation::log::warn(format!("{}: {e}", kit.display())),
        }
    }

    let extracted = Startpos::read(source, start, cache)?.extract(source, &start.campaign)?;
    Ok((from_extracted(source, &extracted)?, TablesFrom::Startpos))
}

/// The tables of a campaign's folder; none when it has no factions.
pub fn read_folder(schema: &Schema, folder: &Path, campaign: &str) -> Result<Option<CampaignTables>, String> {
    let mut out = CampaignTables { campaign: campaign.to_owned(), lacking: lacking(schema), ..Default::default() };
    let lands = LAND_TABLES.into_iter().chain(OWN_TABLES).map(str::to_owned);
    for name in table_names(schema).into_iter().chain(lands) {
        if let Some(bytes) = read_file(&folder.join(format!("{name}.xml")))? {
            out.tables.insert(name.clone(), TableXml::parse(&name, bytes)?);
        }
    }
    if !out.tables.contains_key(FACTIONS) {
        return Ok(None);
    }

    out.victory_objectives = read_file(&folder.join(OBJECTIVES))?.ok_or_else(|| format!("{}: no {OBJECTIVES}", folder.display()))?;
    Ok(Some(out))
}

/// The campaign's rows of a kit's tables (`raw_data/db`), which hold those of every campaign; none when it has no faction in them.
///
/// # Errors
///
/// A table can't be read, or the kit lacks the victory objectives.
pub fn from_kit(schema: &Schema, raw: &Path, campaign: &str) -> Result<Option<CampaignTables>, String> {
    let mut out = CampaignTables { campaign: campaign.to_owned(), lacking: lacking(schema), ..Default::default() };
    for name in table_names(schema) {
        if let Some(bytes) = read_file(&raw.join("db").join(format!("{name}.xml")))? {
            out.tables.insert(name.clone(), TableXml::parse(&name, bytes)?);
        }
    }

    keep_campaign(&mut out, schema);
    if out.tables.get(FACTIONS).is_none_or(TableXml::is_empty) {
        return Ok(None);
    }

    let objectives = CampaignTables::folder(raw, campaign).join(OBJECTIVES);
    out.victory_objectives = read_file(&objectives)?.ok_or_else(|| format!("{}: not found", objectives.display()))?;
    Ok(Some(out))
}

/// Drops the other campaigns' rows: the ones that name another campaign, then the ones that refer to a row dropped, until none does.
fn keep_campaign(tables: &mut CampaignTables, schema: &Schema) {
    let campaign = tables.campaign.clone();
    let mut dropped: HashMap<(String, String), HashSet<String>> = HashMap::new();
    let references: Vec<(String, Vec<(String, (String, String))>)> = (tables.tables.keys())
        .filter_map(|name| {
            let fields = newest_definition(schema, &format!("{name}_tables"))?.fields_processed();
            let to = fields.iter().filter_map(|f| Some((f.name().to_owned(), f.is_reference(None)?)));
            Some((name.clone(), to.filter(|(_, (t, _))| tables.tables.contains_key(t)).collect()))
        })
        .collect();
    let targets: HashSet<(String, String)> = references.iter().flat_map(|(_, r)| r.iter().map(|(_, t)| t.clone())).collect();

    loop {
        let mut changed = false;
        for (name, columns) in &references {
            let Some(table) = tables.tables.get_mut(name) else { continue };
            let keys: Vec<&String> = targets.iter().filter(|(t, _)| t == name).map(|(_, c)| c).collect();
            let mut gone: Vec<(String, String)> = vec![];
            table.retain(|t, i| {
                let other = t.get(i, "campaign").is_some_and(|c| c != campaign);
                let lost =
                    |(c, to): &(String, (String, String))| dropped.get(to).is_some_and(|d| t.get(i, c).is_some_and(|v| d.contains(&v)));
                let keep = !other && !columns.iter().any(lost);
                if !keep {
                    gone.extend(keys.iter().filter_map(|k| Some(((*k).clone(), t.get(i, k)?))));
                }
                keep
            });
            for (column, value) in gone {
                changed |= dropped.entry((name.clone(), column)).or_default().insert(value);
            }
        }
        if !changed {
            return;
        }
    }
}

/// # Errors
///
/// The schema lacks a table, or a value doesn't fit its column.
pub fn from_extracted(source: &CampaignSource, extracted: &ExtractedTables) -> Result<CampaignTables, String> {
    let dbs = extracted.to_dbs(&source.schema).map_err(|e| e.to_string())?;
    let table = |db: &DB| {
        let name = db.table_name_without_tables();
        (name.clone(), from_db(&name, db))
    };
    Ok(CampaignTables {
        campaign: extracted.campaign().clone(),
        tables: dbs.iter().map(table).collect(),
        victory_objectives: extracted.victory_objectives_script().into_bytes(),
        lacking: lacking(&source.schema),
    })
}

/// The start's own tables as the game's, by their name there (`start_pos_factions_tables`).
///
/// # Errors
///
/// The schema lacks a table, or a value doesn't fit its column.
pub fn dbs(tables: &CampaignTables, schema: &Schema) -> Result<HashMap<String, DB>, String> {
    let own = tables.tables.values().filter(|t| t.name().starts_with("start_pos_"));
    own.map(|t| to_db(t, schema).map(|db| (db.table_name().to_owned(), db))).collect()
}

/// A file's bytes; none when there is none.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
