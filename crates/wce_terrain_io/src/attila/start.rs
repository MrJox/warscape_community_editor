//! Which campaign, and so which startpos, a campaign map starts from.
//!
//! The engine loads a campaign's startpos from `campaigns/<campaign key>/startpos.esf` (its path format `data/campaigns/%S/startpos.esf`,
//! the key of the `campaigns` table's row), not from the map's name: a map can have several campaigns (Attila's `main_attila_map`:
//! `main_attila` and `pro_attila`) and a campaign's key needs not be its map's (TDD's `rom_third_age_map` is the map of its campaign
//! `main_attila_map`, whose startpos `tdd_pack1` ships). The startpos names both: `CAMPAIGN_ENV/CAMPAIGN_SETUP`'s first text is the key,
//! `CAMPAIGN_ENV/CAMPAIGN_MODEL/CAMPAIGN_MAP_DATA`'s third the map.
//!
//! The campaigns of a map: the `campaigns` rows whose `map_name` is the map, the grand ones first (`is_grand`), then by `campaign_order`
//! and key; the first whose startpos is found and names the map. That check settles rows the merged table has twice: TDD's
//! `rom_campaigns` gives `main_attila` its map too, while `main_attila`'s startpos (a loose file of the game's `data`) stays the game's,
//! on `main_attila_map`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use rpfm_lib::schema::Schema;
use wce_foundation::game::GameProfile;
use wce_vfs::db::{Row, table_rows};
use wce_vfs::files::Files;

use super::esf::{self, STARTPOS, child, leaf, str_of};

/// A campaign's start: its key (the db's `campaign`, as `campaign_map_roads` names it) and its startpos.
#[derive(Clone, Debug, Default)]
pub struct CampaignStart {
    pub campaign: String,
    pub startpos: Vec<u8>,

    /// It is a pack's, and so a mod's: the game's own startposes are loose files. The Assembly Kit has the tables of the game's alone.
    pub modded: bool,

    /// The regions its tables have in another province than the game's.
    pub moved: HashMap<String, String>,

    /// The files of its map in place of the game's, by their paths in the packs: those of a map that was edited.
    pub files: Arc<Vec<(String, Vec<u8>)>>,
}

/// Files over others: read in their place.
struct Over {
    under: Arc<dyn Files>,
    start: Arc<CampaignStart>,
}

impl Over {
    fn get(&self, path: &str) -> Option<&Vec<u8>> {
        self.start.files.iter().find(|(p, _)| p.eq_ignore_ascii_case(path)).map(|f| &f.1)
    }
}

impl Files for Over {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.get(path).map_or_else(|| self.under.read(path), |b| Ok(b.clone()))
    }

    fn exists(&self, path: &str) -> bool {
        self.get(path).is_some() || self.under.exists(path)
    }

    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        let mut out = self.under.list(prefix, extension);
        let more = self.start.files.iter().map(|f| f.0.to_lowercase()).filter(|p| p.starts_with(prefix) && p.ends_with(extension));
        out.extend(more);
        out.sort();
        out.dedup();
        out
    }

    fn game(&self) -> Option<&GameProfile> {
        self.under.game()
    }

    fn mount_id(&self) -> u64 {
        self.under.mount_id()
    }

    fn source(&self, path: &str) -> Option<(usize, String)> {
        self.under.source(path)
    }
}

/// Where a campaign's files are read from: the packs (a mod's among them), the db's tables with the game's schema, and the game's `data`
/// folder for the startposes the packs don't have (the game's own campaigns').
#[derive(Clone)]
pub struct CampaignSource {
    pub files: Arc<dyn Files>,
    pub schema: Schema,
    pub(super) install: Option<PathBuf>,

    /// The game's key, which is also rpfm's.
    pub(super) game: &'static str,

    /// The start to give instead of the game's: the one made of a project's tables ([`Self::with_start`]).
    made: Option<Arc<CampaignStart>>,
}

impl CampaignSource {
    /// Over `files`, the game's, with its rpfm schema and its install folder.
    ///
    /// # Errors
    ///
    /// The game has no schema, or it does not load.
    pub fn open(files: Arc<dyn Files>, game: &GameProfile, install: Option<PathBuf>) -> Result<Self, String> {
        let path = wce_foundation::settings::rpfm_schema_path(game).ok_or("no rpfm schema")?;
        let schema = Schema::load(&path, None).map_err(|e| e.to_string())?;
        Ok(Self { files, schema, install, game: game.key, made: None })
    }

    /// The source with a map's start made of its tables in place of the game's, and the map's files that come with it, for every reader of
    /// it.
    #[must_use]
    pub fn with_start(mut self, made: Option<Arc<CampaignStart>>) -> Self {
        if let Some(start) = made.as_ref().filter(|m| !m.files.is_empty()) {
            self.files = Arc::new(Over { under: self.files, start: start.clone() });
        }
        self.made = made;
        self
    }

    /// A db table's rows by column name.
    #[must_use]
    pub fn rows(&self, table: &str) -> Vec<Row> {
        table_rows(&self.schema, self.files.as_ref(), table)
    }

    /// A file of a map's folder in `campaign_maps`.
    ///
    /// # Errors
    ///
    /// The map has none.
    pub fn map_file(&self, map: &str, file: &str) -> Result<Vec<u8>, String> {
        self.files.read(&format!("campaign_maps/{map}/{file}")).map_err(|e| format!("{file}: {e}"))
    }

    /// A file's bytes by its path in the packs, or in the game's `data` folder (its own campaigns' `campaigns/<key>/startpos.esf`).
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files.read(path).ok().or_else(|| std::fs::read(self.install.as_ref()?.join("data").join(path)).ok())
    }

    /// The regions the made start has in another province than the db's.
    pub(super) fn moved(&self) -> HashMap<String, String> {
        self.made.as_ref().map(|m| m.moved.clone()).unwrap_or_default()
    }

    /// The campaigns of `map` by the db, in the order they are tried.
    fn campaigns_of(&self, map: &str) -> Vec<String> {
        let mut rows: Vec<(bool, i64, String)> = self
            .rows("campaigns_tables")
            .into_iter()
            .filter(|r| r.get("map_name").is_some_and(|m| m.eq_ignore_ascii_case(map)))
            .filter_map(|r| {
                let grand = r.get("is_grand").is_some_and(|g| g == "true" || g == "1");
                let order = r.get("campaign_order").and_then(|o| o.parse().ok()).unwrap_or(0);
                Some((grand, order, r.get("campaign_name")?.clone()))
            })
            .collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        rows.dedup_by(|a, b| a.2.eq_ignore_ascii_case(&b.2));
        rows.into_iter().map(|r| r.2).collect()
    }

    /// The start of `map`: the first of its campaigns whose startpos is found and names the map.
    ///
    /// # Errors
    ///
    /// There is none: what was tried.
    pub fn start(&self, map: &str) -> Result<CampaignStart, String> {
        if let Some(made) = &self.made {
            return Ok(CampaignStart::clone(made));
        }

        let campaigns = self.campaigns_of(map);
        let mut tried = vec![];
        for campaign in &campaigns {
            let path = format!("campaigns/{campaign}/startpos.esf");
            let Some(bytes) = self.read(&path) else {
                tried.push(format!("{path}: not found"));
                continue;
            };

            match named(&bytes) {
                Some((_, on)) if on.eq_ignore_ascii_case(map) => {
                    return Ok(CampaignStart {
                        campaign: campaign.clone(),
                        startpos: bytes,
                        modded: self.files.exists(&path),
                        ..CampaignStart::default()
                    });
                }
                Some((_, on)) => tried.push(format!("{path}: on {on}")),
                None => tried.push(format!("{path}: no map named")),
            }
        }

        Err(if campaigns.is_empty() {
            format!("no campaign of {map} in the db")
        } else {
            format!("no startpos of {map}: {}", tried.join("; "))
        })
    }
}

/// The campaign key and map name a startpos names (`CAMPAIGN_SETUP`, `CAMPAIGN_MAP_DATA`).
pub fn named(startpos: &[u8]) -> Option<(String, String)> {
    let sp = esf::decode(STARTPOS, startpos).ok()?;
    let env = child(esf::root(STARTPOS, &sp).ok()?, "CAMPAIGN_ENV")?;
    let first = |r: &rpfm_lib::files::esf::RecordNode, n: usize| -> Option<String> {
        r.children().iter().find_map(|g| leaf(g, None, n).and_then(str_of)).map(str::to_owned)
    };
    let campaign = first(child(env, "CAMPAIGN_SETUP")?, 1)?;
    let map = first(esf::at(env, &["CAMPAIGN_MODEL", "CAMPAIGN_MAP_DATA"])?, 3)?;
    Some((campaign, map))
}
