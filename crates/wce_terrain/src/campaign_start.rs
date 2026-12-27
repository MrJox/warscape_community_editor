//! A campaign's start as the kit's tables (`start_pos_*`) and its victory objectives' script: what the editor edits instead of the
//! campaign's `startpos.esf`, which `wce_terrain_io::attila::tables` makes of them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::table_xml::TableXml;

const CAMPAIGNS: &str = "EmpireDesignData/campaigns";

/// The victory objectives' file in a campaign's folder.
pub const OBJECTIVES: &str = "victory_objectives.txt";

/// A campaign's tables, by name (`start_pos_factions`), and its victory objectives' script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CampaignTables {
    pub campaign: String,
    pub tables: BTreeMap<String, TableXml>,
    pub victory_objectives: Vec<u8>,
}

impl CampaignTables {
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
