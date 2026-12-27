//! The factions of a campaign map's start: their treasury, religion, relations and technologies, edited in the Inspector
//! (`factions_ui`). Every edit is one of the start's tables (`wce_terrain::campaign_factions`), a step of the map's history.

use std::collections::HashSet;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::Filters;
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::FACTIONS;
use wce_terrain::campaign_factions::{RELATION_TABLES, Relation, TableFaction, Tie};
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::lore::{Technology, with_heirs, with_needs};

use crate::armies::{Armies, Cell, Lists, Shown};

pub fn tie_name(t: Tie) -> &'static str {
    match t {
        Tie::Neutral => "Neutral",
        Tie::War => "At war",
        Tie::MilitaryAllies => "Military allies",
        Tie::DefensiveAllies => "Defensive allies",
        Tie::VassalOf => "Its vassal",
        Tie::MasterOf => "Its master",
        Tie::ClientOf => "Its client state",
        Tie::ProtectorOf => "Its protector",
    }
}

#[derive(Default)]
pub struct Factions {
    /// The selected one's `start_pos_factions.ID`.
    pub selected: Option<String>,
    all: Option<((DocumentId, u64), Vec<TableFaction>)>,

    /// The selected one's tree: whose, of which reading of the game's lists.
    tree: Option<((String, usize), Arc<Vec<Technology>>)>,

    /// The selected one's relations and technologies, of a state of the tables.
    page: Option<((DocumentId, u64, String), Arc<Page>)>,
    pub filters: Filters,
    pub ui: crate::factions_ui::UiState,
}

type Page = (Vec<Relation>, Vec<String>);

/// What a faction of a campaign can research.
pub fn tree_of(lists: &Lists, campaign: &str, key: &str) -> Vec<Technology> {
    let facts = lists.roster.faction(key);
    let (subculture, culture) = facts.map_or(("", ""), |f| (&f.subculture, &f.culture));
    lists.lore.tree(campaign, key, subculture, culture)
}

fn campaign_of(e: &Editor, doc: DocumentId) -> String {
    let tables = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables);
    tables.map(|t| t.campaign.clone()).unwrap_or_default()
}

impl Factions {
    pub fn all(&mut self, e: &Editor, doc: DocumentId) -> &[TableFaction] {
        let Some((d, tables)) = e.docs.find_as::<MapDocument>(doc).and_then(|d| Some((d, d.start_tables()?))) else { return &[] };
        let key = (doc, d.start_revision_of(&[FACTIONS]));
        if self.all.as_ref().is_none_or(|(k, _)| *k != key) {
            wce_foundation::wce_prof!("start.factions");
            self.all = Some((key, tables.table_factions()));
        }
        self.all.as_ref().map_or(&[], |(_, f)| f)
    }

    /// What a faction can research, by its key.
    pub fn tree(&mut self, e: &Editor, doc: DocumentId, lists: &Arc<Lists>, key: &str) -> Arc<Vec<Technology>> {
        let campaign = campaign_of(e, doc);
        let of = (format!("{campaign}/{key}"), Arc::as_ptr(lists) as usize);
        match &self.tree {
            Some((k, tree)) if *k == of => tree.clone(),
            _ => {
                let tree = Arc::new(tree_of(lists, &campaign, key));
                self.tree = Some((of, tree.clone()));
                tree
            }
        }
    }

    /// A faction's relations and technologies at the start.
    pub(crate) fn page(&mut self, e: &Editor, doc: DocumentId, id: &str) -> Arc<Page> {
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return Arc::default() };
        let key = (doc, d.start_revision_of(&RELATION_TABLES), id.to_owned());
        match &self.page {
            Some((k, page)) if *k == key => page.clone(),
            _ => {
                let page = Arc::new(d.start_tables().map(|t| (t.relations(id), t.technologies(id))).unwrap_or_default());
                self.page = Some((key, page.clone()));
                page
            }
        }
    }

    pub fn set_treasury(e: &mut Editor, doc: DocumentId, id: &str, treasury: i64) -> Result<String, String> {
        Armies::edit(e, doc, "a treasury", |t| t.set_treasury(id, treasury))?;
        Ok(String::new())
    }

    pub fn set_religion(e: &mut Editor, doc: DocumentId, id: &str, religion: &str) -> Result<String, String> {
        Armies::edit(e, doc, "a faction's religion", |t| t.set_state_religion(id, religion))?;
        Ok(String::new())
    }

    pub fn relate(e: &mut Editor, doc: DocumentId, shown: &Shown, lists: &Lists, id: &str, to: &Relation) -> Result<String, String> {
        let name = |id: &str| shown.factions.get(id).map_or(id.to_owned(), |k| lists.game.faction_name(k));
        Armies::edit(e, doc, "a relation", |t| t.set_relation(id, to))?;
        let agreed = [(to.trade, "trade"), (to.pact, "non-aggression pact"), (to.access, "military access")];
        let agreed: Vec<&str> = agreed.into_iter().filter(|(on, _)| *on && to.tie != Tie::War).map(|(_, n)| n).collect();
        let agreed = if agreed.is_empty() { String::new() } else { format!(", {}", agreed.join(", ")) };
        Ok(format!("{} and {}: {}{agreed}", name(id), name(&to.with), tie_words(to.tie)))
    }

    pub fn estrange(e: &mut Editor, doc: DocumentId, id: &str, other: &str) -> Result<String, String> {
        Armies::edit(e, doc, "no relation", |t| {
            t.drop_relation(id, other);
            Ok(())
        })?;
        Ok(String::new())
    }

    /// Has a faction start with a technology and all that comes before it.
    pub fn learn(e: &mut Editor, doc: DocumentId, lists: &Lists, id: &str, tree: &[Technology], key: &str) -> Result<String, String> {
        if !tree.iter().any(|t| t.key == key) {
            return Err(format!("{key} is not in its tree: the game would leave it out"));
        }
        let all = with_needs(tree, key);
        let has = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables).map(|t| t.technologies(id)).unwrap_or_default();
        let name = lists.lore.technology_name(key);
        Armies::edit(e, doc, &format!("start with {name}"), |t| t.learn(id, &all))?;
        Ok(match all.iter().filter(|k| *k != key && !has.contains(k)).count() {
            0 => format!("it starts with {name}"),
            n => format!("it starts with {name} and the {n} it needs"),
        })
    }

    /// Has a faction start without a technology and those that come after it.
    pub fn forget(e: &mut Editor, doc: DocumentId, lists: &Lists, id: &str, tree: &[Technology], key: &str) -> Result<String, String> {
        let has = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables).map(|t| t.technologies(id)).unwrap_or_default();
        if !has.iter().any(|k| k == key) {
            return Err(format!("it does not start with {key}"));
        }
        let all = with_heirs(tree, key, &has);
        let name = lists.lore.technology_name(key);
        Armies::edit(e, doc, &format!("start without {name}"), |t| {
            t.forget(id, &all);
            Ok(())
        })?;
        Ok(match all.len() - 1 {
            0 => format!("it starts without {name}"),
            n => format!("it starts without {name} and the {n} that need it"),
        })
    }

    /// What the game would not make of the start's factions as they are.
    pub fn check(&mut self, e: &Editor, doc: DocumentId, shown: Option<&Shown>, lists: &Lists) -> Vec<(bool, String, Option<Cell>)> {
        let campaign = campaign_of(e, doc);
        let all = self.all(e, doc).to_vec();
        let (Some(shown), Some(tables)) = (shown, e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables)) else {
            return vec![];
        };
        let name = |id: &str| shown.factions.get(id).map_or(id.to_owned(), |k| lists.game.faction_name(k));
        let mut out = vec![];
        for f in &all {
            let relations = tables.relations(&f.id);
            let masters: HashSet<&str> = relations.iter().filter(|r| r.tie == Tie::VassalOf).map(|r| r.with.as_str()).collect();
            if masters.len() > 1 {
                out.push((true, format!("{} is the vassal of {} factions", name(&f.id), masters.len()), None));
            }
            let agreed = relations.iter().filter(|r| (r.pact || r.access) && !matches!(r.tie, Tie::VassalOf | Tie::MasterOf));
            for r in agreed.filter(|_| !masters.is_empty()) {
                let text = "is a vassal and has a pact or military access with";
                out.push((false, format!("{} {text} {}: the game leaves it out", name(&f.id), name(&r.with)), None));
            }
            if relations.iter().map(|r| &r.with).collect::<HashSet<_>>().len() < relations.len() {
                out.push((false, format!("{} has two relations with one faction", name(&f.id)), None));
            }
            if !lists.lore.is_read() {
                continue;
            }
            let has = tables.technologies(&f.id);
            let tree = if has.is_empty() { vec![] } else { tree_of(lists, &campaign, &f.key) };
            for key in &has {
                let technology = lists.lore.technology_name(key);
                if !tree.iter().any(|t| t.key == *key) {
                    out.push((false, format!("{}: {technology} ({key}) is not in its tree: the game leaves it out", name(&f.id)), None));
                } else if with_needs(&tree, key).iter().any(|k| !has.contains(k)) {
                    out.push((false, format!("{} starts with {technology} ({key}) and not all it needs", name(&f.id)), None));
                }
            }
        }
        out
    }
}

/// A tie as a sentence has it, the faction first.
fn tie_words(t: Tie) -> &'static str {
    match t {
        Tie::Neutral => "neutral",
        Tie::War => "at war",
        Tie::MilitaryAllies => "military allies",
        Tie::DefensiveAllies => "defensive allies",
        Tie::VassalOf => "vassal and master",
        Tie::MasterOf => "master and vassal",
        Tie::ClientOf => "client state and protector",
        Tie::ProtectorOf => "protector and client state",
    }
}
