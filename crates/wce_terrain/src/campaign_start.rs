//! A campaign's start as the kit's tables (`start_pos_*`) and its victory objectives' script: what the editor edits instead of the
//! campaign's `startpos.esf`, which `wce_terrain_io::attila::tables` makes of them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::campaign_settlements::ESTATES;
use crate::table_xml::TableXml;

const CAMPAIGNS: &str = "EmpireDesignData/campaigns";

/// The victory objectives' file in a campaign's folder.
pub const OBJECTIVES: &str = "victory_objectives.txt";

pub(crate) const NAVAL_UNITS: &str = "start_pos_naval_units";
pub(crate) const TECHNOLOGIES: &str = "start_pos_technologies";

pub(crate) const SKILLS: &str = "start_pos_character_skills";
pub(crate) const GOVERNORS: &str = "start_pos_governors";

/// The tables with rows the editor adds that some games don't have: Thrones of Britannia the first two, the others the last three.
pub const GAMES_OWN: [&str; 5] = [NAVAL_UNITS, TECHNOLOGIES, SKILLS, GOVERNORS, ESTATES];

/// A campaign's tables, by name (`start_pos_factions`), and its victory objectives' script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CampaignTables {
    pub campaign: String,
    pub tables: BTreeMap<String, TableXml>,
    pub victory_objectives: Vec<u8>,

    /// The start's tables the game doesn't have, out of [`GAMES_OWN`]: nothing can be put in them.
    pub lacking: BTreeSet<&'static str>,
}

impl CampaignTables {
    /// Fails for a table the game doesn't have; `what` it would hold.
    pub(crate) fn has_table(&self, table: &str, what: &str) -> Result<(), String> {
        if self.lacking.contains(table) { Err(format!("this game's campaigns start without {what}")) } else { Ok(()) }
    }

    /// Whether the game's campaigns can start with navies.
    #[must_use]
    pub fn has_navies(&self) -> bool {
        !self.lacking.contains(NAVAL_UNITS)
    }

    /// Whether the game's campaigns can start with technologies.
    #[must_use]
    pub fn has_technologies(&self) -> bool {
        !self.lacking.contains(TECHNOLOGIES)
    }

    /// A campaign's folder in a `raw_data` folder.
    #[must_use]
    pub fn folder(raw: &Path, campaign: &str) -> PathBuf {
        raw.join(CAMPAIGNS).join(campaign)
    }

    /// The files of the campaign's folder, by name.
    #[must_use]
    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<_> = self.tables.iter().map(|(name, t)| (format!("{name}.xml"), t.save())).collect();
        out.push((OBJECTIVES.to_owned(), self.victory_objectives.clone()));
        out
    }
}
