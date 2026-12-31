//! The factions of a campaign's start, read from and edited in its tables ([`CampaignTables`]): `start_pos_factions` (treasury,
//! religion), `start_pos_diplomacy` (a row a pair, the subject first when one is the other's vassal or client) and
//! `start_pos_technologies`.
//!
//! What the game makes of a pair's row: a vassal joins its master's wars and has no pact nor military access with others; two factions
//! without a row are neutral, and strangers unless their regions touch or something happened between them (`start_pos_past_events`).

use crate::campaign_characters::{text, truth};
use crate::campaign_start::{CampaignTables, TECHNOLOGIES};

const FACTIONS: &str = "start_pos_factions";
pub const DIPLOMACY: &str = "start_pos_diplomacy";

/// The tables a faction's relations and technologies are read from.
pub const RELATION_TABLES: [&str; 2] = [DIPLOMACY, TECHNOLOGIES];

/// The most a faction's treasury can be set to: the game keeps it as a signed 32-bit number, with room to grow.
pub const MOST_TREASURY: i64 = 1_000_000_000;

/// What a faction is to another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tie {
    #[default]
    Neutral,
    War,
    MilitaryAllies,
    DefensiveAllies,
    VassalOf,
    MasterOf,
    ClientOf,
    ProtectorOf,
}

impl Tie {
    pub const ALL: [Self; 8] = [
        Self::Neutral,
        Self::War,
        Self::MilitaryAllies,
        Self::DefensiveAllies,
        Self::VassalOf,
        Self::MasterOf,
        Self::ClientOf,
        Self::ProtectorOf,
    ];

    /// Its stance in a row, and whether the faction is the row's first: whose side does not matter for most.
    fn row(self) -> (&'static str, Option<bool>) {
        match self {
            Self::Neutral => ("neutral", None),
            Self::War => ("war", None),
            Self::MilitaryAllies => ("military_allies", None),
            Self::DefensiveAllies => ("defensive_allies", None),
            Self::VassalOf => ("vassal", Some(true)),
            Self::MasterOf => ("vassal", Some(false)),
            Self::ClientOf => ("client_state", Some(true)),
            Self::ProtectorOf => ("client_state", Some(false)),
        }
    }

    fn of(stance: &str, first: bool) -> Self {
        Self::ALL.into_iter().find(|t| t.row().0 == stance && t.row().1.is_none_or(|f| f == first)).unwrap_or_default()
    }

    /// Whether one of the two is the other's vassal.
    fn is_vassalage(self) -> bool {
        matches!(self, Self::VassalOf | Self::MasterOf)
    }
}

/// A faction's relation with another at the start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Relation {
    /// The other's `start_pos_factions.ID`.
    pub with: String,
    pub tie: Tie,
    pub trade: bool,

    /// A non-aggression pact.
    pub pact: bool,

    /// Military access, both ways.
    pub access: bool,
}

/// A faction of the tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableFaction {
    pub id: String,
    pub key: String,
    pub treasury: i64,
    pub religion: String,
    pub playable: bool,
}

const FLAGS: [&str; 3] = ["grants_trade_agreement", "non_aggression_pact", "grants_military_access"];

impl CampaignTables {
    /// The factions, in the table's order.
    #[must_use]
    pub fn table_factions(&self) -> Vec<TableFaction> {
        self.rows(FACTIONS)
            .map(|(t, i)| TableFaction {
                id: text(t, i, "ID"),
                key: text(t, i, "faction"),
                treasury: text(t, i, "treasury").parse().unwrap_or(0),
                religion: text(t, i, "state_religion"),
                playable: truth(&text(t, i, "playable")),
            })
            .collect()
    }

    fn set_faction(&mut self, id: &str, column: &str, value: &str) -> Result<(), String> {
        let row = self.known_faction(id)?;
        self.table_mut(FACTIONS).set(row, column, value);
        Ok(())
    }

    fn known_faction(&self, id: &str) -> Result<usize, String> {
        self.row_of(FACTIONS, "ID", id).ok_or_else(|| format!("no faction {id} in the start"))
    }

    /// Sets what a faction starts with in its treasury.
    ///
    /// # Errors
    ///
    /// No such faction, or a sum the game can't hold.
    pub fn set_treasury(&mut self, id: &str, treasury: i64) -> Result<(), String> {
        if !(-MOST_TREASURY..=MOST_TREASURY).contains(&treasury) {
            return Err(format!("a treasury is {MOST_TREASURY} at most"));
        }
        self.set_faction(id, "treasury", &treasury.to_string())
    }

    /// Sets a faction's own religion.
    ///
    /// # Errors
    ///
    /// No such faction.
    pub fn set_state_religion(&mut self, id: &str, religion: &str) -> Result<(), String> {
        self.set_faction(id, "state_religion", religion)
    }

    /// The rows of a pair of factions.
    fn pair_rows(&self, a: &str, b: &str) -> Vec<usize> {
        let is = |x: &str, y: &str| (x == a && y == b) || (x == b && y == a);
        self.rows(DIPLOMACY).filter(|(t, i)| is(&text(t, *i, "faction1"), &text(t, *i, "faction2"))).map(|(_, i)| i).collect()
    }

    /// A faction's relations at the start, in the table's order.
    #[must_use]
    pub fn relations(&self, id: &str) -> Vec<Relation> {
        self.rows(DIPLOMACY)
            .filter_map(|(t, i)| {
                let (first, second) = (text(t, i, "faction1"), text(t, i, "faction2"));
                let with = if first == id { second } else { first.clone() };
                let [trade, pact, access] = FLAGS.map(|c| truth(&text(t, i, c)));
                let tie = Tie::of(&text(t, i, "stance"), first == id);
                (first == id || text(t, i, "faction2") == id).then_some(Relation { with, tie, trade, pact, access })
            })
            .collect()
    }

    /// Sets a faction's relation with another. War leaves no agreement between them; a new vassal keeps no pact nor access with others.
    ///
    /// # Errors
    ///
    /// The game would not have it so: why.
    pub fn set_relation(&mut self, id: &str, to: &Relation) -> Result<(), String> {
        let other = to.with.as_str();
        self.known_faction(id)?;
        self.known_faction(other)?;
        if id == other {
            return Err("a faction has no relation with itself".to_owned());
        }
        let subject = match to.tie {
            Tie::VassalOf => Some(id),
            Tie::MasterOf => Some(other),
            _ => None,
        };
        let is_vassal = |t: &Self, f: &str| t.relations(f).iter().any(|r| r.tie == Tie::VassalOf && r.with != id && r.with != other);
        if let Some(s) = subject
            && is_vassal(self, s)
        {
            return Err("a vassal has one master: it is another's already".to_owned());
        }
        if !to.tie.is_vassalage() && (to.pact || to.access) && (is_vassal(self, id) || is_vassal(self, other)) {
            return Err("a vassal has no pact nor military access but its master's".to_owned());
        }

        let rows = self.pair_rows(id, other);
        let key = self.new_id(DIPLOMACY, "key");
        let table = self.table_mut(DIPLOMACY);
        // Of a pair listed twice, the first stays.
        rows.iter().skip(1).rev().for_each(|i| {
            table.remove(*i);
        });
        let row = rows.first().copied().unwrap_or_else(|| {
            let own = |v: &str| v.to_owned();
            table.push(&[
                ("faction1", own(id)),
                ("faction2", own(other)),
                ("grants_military_access", own("0")),
                ("grants_trade_agreement", own("0")),
                ("key", key),
                ("non_aggression_pact", own("0")),
                ("relations_modifier", own("0")),
                ("stance", own("neutral")),
            ]);
            table.len() - 1
        });
        let (stance, first) = to.tie.row();
        table.set(row, "stance", stance);
        if let Some(first) = first {
            let (a, b) = if first { (id, other) } else { (other, id) };
            table.set(row, "faction1", a);
            table.set(row, "faction2", b);
        }
        let peace = to.tie != Tie::War;
        for (column, on) in FLAGS.into_iter().zip([to.trade, to.pact, to.access]) {
            set_flag(table, row, column, on && peace);
        }

        if let Some(vassal) = subject {
            for i in 0..table.len() {
                let names = [text(table, i, "faction1"), text(table, i, "faction2")];
                if i != row && names.iter().any(|n| n == vassal) {
                    set_flag(table, i, FLAGS[1], false);
                    set_flag(table, i, FLAGS[2], false);
                }
            }
        }
        Ok(())
    }

    /// Drops what the start says of two factions: they are neutral, and may not know each other.
    pub fn drop_relation(&mut self, id: &str, other: &str) {
        let rows = self.pair_rows(id, other);
        if let Some(t) = self.tables.get_mut(DIPLOMACY) {
            rows.into_iter().rev().for_each(|i| {
                t.remove(i);
            });
        }
    }

    /// The technologies a faction starts with, in the table's order.
    #[must_use]
    pub fn technologies(&self, id: &str) -> Vec<String> {
        let own = self.rows(TECHNOLOGIES).filter(|(t, i)| t.get(*i, "faction").as_deref() == Some(id));
        own.map(|(t, i)| text(t, i, "technology")).collect()
    }

    /// Has a faction start with technologies.
    ///
    /// # Errors
    ///
    /// No such faction, or the game's starts have no technologies.
    pub fn learn(&mut self, id: &str, technologies: &[String]) -> Result<(), String> {
        self.has_table(TECHNOLOGIES, "technologies")?;
        self.known_faction(id)?;
        let has = self.technologies(id);
        for key in technologies.iter().filter(|k| !has.contains(k)) {
            self.table_mut(TECHNOLOGIES).push(&[("faction", id.to_owned()), ("technology", key.clone())]);
        }
        Ok(())
    }

    /// Has a faction start without technologies.
    pub fn forget(&mut self, id: &str, technologies: &[String]) {
        if let Some(t) = self.tables.get_mut(TECHNOLOGIES) {
            t.retain(|t, i| t.get(i, "faction").as_deref() != Some(id) || !technologies.contains(&text(t, i, "technology")));
        }
    }
}

/// Sets a yes or no as its table writes them; one that says so already is left as it is written.
pub(crate) fn set_flag(table: &mut crate::table_xml::TableXml, row: usize, column: &str, on: bool) {
    if truth(&text(table, row, column)) != on {
        table.set(row, column, if on { "1" } else { "0" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table_xml::TableXml;

    fn tables() -> CampaignTables {
        let mut factions = TableXml::new(FACTIONS);
        for (id, key) in [("1", "rome"), ("2", "huns"), ("3", "goths"), ("4", "franks")] {
            factions.push(&[("ID", id.to_owned()), ("faction", key.to_owned()), ("treasury", "4000".to_owned())]);
        }
        CampaignTables { campaign: "test".to_owned(), tables: [(FACTIONS.to_owned(), factions)].into(), ..Default::default() }
    }

    fn with(other: &str, tie: Tie) -> Relation {
        Relation { with: other.to_owned(), tie, ..Default::default() }
    }

    #[test]
    fn both_sides_of_a_pair_see_its_row() {
        let mut t = tables();
        t.set_relation("1", &with("2", Tie::MasterOf)).unwrap();
        assert_eq!((t.relations("1"), t.relations("2")), (vec![with("2", Tie::MasterOf)], vec![with("1", Tie::VassalOf)]));
        assert_eq!(t.tables[DIPLOMACY].get(0, "faction1").as_deref(), Some("2"));

        t.set_relation("2", &Relation { trade: true, ..with("1", Tie::MilitaryAllies) }).unwrap();
        assert_eq!(t.relations("1"), vec![Relation { trade: true, ..with("2", Tie::MilitaryAllies) }]);
        t.set_relation("1", &Relation { trade: true, ..with("2", Tie::War) }).unwrap();
        assert_eq!(t.relations("2"), vec![with("1", Tie::War)]);
        t.drop_relation("2", "1");
        assert!(t.relations("1").is_empty() && t.set_relation("1", &with("1", Tie::War)).is_err());
    }

    #[test]
    fn a_vassal_has_one_master_and_no_pact_with_others() {
        let mut t = tables();
        t.set_relation("2", &Relation { trade: true, pact: true, access: true, ..with("3", Tie::Neutral) }).unwrap();
        t.set_relation("2", &with("1", Tie::VassalOf)).unwrap();
        assert_eq!(t.relations("3"), vec![Relation { trade: true, ..with("2", Tie::Neutral) }]);
        assert!(t.set_relation("4", &with("2", Tie::MasterOf)).is_err());
        assert!(t.set_relation("4", &Relation { pact: true, ..with("2", Tie::Neutral) }).is_err());
        assert!(t.set_relation("2", &Relation { pact: true, ..with("1", Tie::VassalOf) }).is_ok());
    }

    #[test]
    fn treasury_and_technologies_are_the_factions_alone() {
        let mut t = tables();
        t.set_treasury("2", 9000).unwrap();
        assert!(t.set_treasury("2", i64::MAX).is_err() && t.set_treasury("9", 1).is_err());
        assert_eq!(t.table_factions().iter().map(|f| f.treasury).collect::<Vec<_>>(), [4000, 9000, 4000, 4000]);
        let techs = ["a".to_owned(), "b".to_owned()];
        t.learn("1", &techs).unwrap();
        t.learn("1", &techs).unwrap();
        t.learn("2", &techs).unwrap();
        t.forget("1", &techs[..1]);
        assert_eq!((t.technologies("1"), t.technologies("2")), (vec!["b".to_owned()], techs.to_vec()));
    }
}
