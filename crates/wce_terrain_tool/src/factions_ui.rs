//! The panels of the campaign start's factions (`factions`): the Campaign page's list, and the Inspector's page of the selected one.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, matches};
use wce_editor::{gui, icons, styled, theme};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::TableCharacter;
use wce_terrain::campaign_factions::{Relation, Tie};
use wce_terrain_io::attila::estates::Estates;

use crate::armies::{Armies, Lists, Shown};
use crate::armies_ui::{LIST_HEIGHT, faction_items, picker};
use crate::factions::{Factions, tie_name};
use crate::picker::list_height;

/// What the panels keep between frames.
#[derive(Default)]
pub struct UiState {
    list_filter: String,
    people_filter: String,

    /// The treasury being written, of which faction: one edit when its field is left.
    treasury: Option<(String, i32)>,
}

/// An edit asked for in the panel, done once it is drawn.
enum Act {
    Treasury(i32),
    Religion(String),
    Relate(Relation),
    Estrange(String),
    Learn(String),
    Forget(String),
}

/// A character in a list of its faction's: `Flavius Stilicho, 41, faction leader`.
pub fn person(name: &str, c: &TableCharacter) -> String {
    let role = match c {
        c if !c.alive => ", dead",
        c if c.leader => ", leads the faction",
        c if c.force.is_some() => ", leads a force",
        _ => "",
    };
    format!("{name}, {}{role}", c.age)
}

impl Factions {
    /// The list of the start's factions. Whether one was selected now.
    pub fn draw_list(&mut self, e: &mut Editor, doc: DocumentId, shown: &Shown, lists: &Lists) -> bool {
        let all = self.all(e, doc).to_vec();
        gui::separator_text(&format!("{} in the start", all.len()));
        gui::set_next_item_width(-1.0);
        gui::input_text("##factions_filter", Some("filter: a name, playable..."), &mut self.ui.list_filter, 128, 0);

        let words: Vec<String> = self.ui.list_filter.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<(&str, String)> = all
            .iter()
            .map(|f| {
                let towns = shown.settlements.values().filter(|(_, owner)| *owner == f.id).count();
                let playable = if f.playable { ", playable" } else { "" };
                let towns = format!("{towns} settlement{}", if towns == 1 { "" } else { "s" });
                (f.id.as_str(), format!("{}  {}: {towns}{playable}  {}", icons::FLAG, lists.game.faction_name(&f.key), f.key))
            })
            .filter(|(_, label)| matches(label, &words))
            .collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        let mut clicked = None;
        if gui::begin_child("##factions_list", gui::v2(0.0, list_height(LIST_HEIGHT, 0.0)), 1, 0) {
            if found.is_empty() {
                gui::text_disabled("Nothing matches");
            }
            gui::clipped(found.len(), |k| {
                let (id, label) = &found[k];
                if gui::selectable(&format!("{label}##{id}"), self.selected.as_deref() == Some(*id), 0) {
                    clicked = Some((*id).to_owned());
                }
            });
        }
        gui::end_child();
        let new = clicked.is_some();
        if new {
            self.selected = clicked;
        }
        new
    }

    /// The Inspector's page of the selected faction; the character picked in it. None when there is none.
    pub fn inspect(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Arc<Shown>,
        armies: &Armies,
        estates: &Estates,
    ) -> Option<Option<String>> {
        let id = self.selected.clone()?;
        let f = self.all(e, doc).iter().find(|f| f.id == id).cloned()?;
        let lists = armies.lists.clone();
        let title = format!("{}  {}", icons::FLAG, lists.game.faction_name(&f.key));
        if styled::inspector_header(&title, &format!("Faction, as the campaign starts. {}", f.key)) {
            self.selected = None;
            return Some(None);
        }

        let mut acts = vec![];
        let row = styled::inspector_row("Treasury", "What it starts with, besides its first turn's income");
        let mut v = self.ui.treasury.as_ref().filter(|(of, _)| *of == id).map_or(f.treasury as i32, |t| t.1);
        gui::set_next_item_width(row.width);
        if gui::input_int("##faction_treasury", &mut v) {
            self.ui.treasury = Some((id.clone(), v));
        }
        if !gui::is_item_active()
            && let Some((_, v)) = self.ui.treasury.take_if(|(of, _)| *of == id)
        {
            acts.push(Act::Treasury(v));
        }

        let row = styled::inspector_row("Religion", "The faction's own: its settlements' are theirs");
        let items = || estates.religions.iter().map(|(k, n)| Item { key: k.clone(), name: format!("{n}  {k}") }).collect();
        let now = format!("{}  {}", estates.religion(&f.religion), f.religion);
        if let Some(r) = picker(&mut self.filters, "faction_religion", &now, items, row.width)
            && r != f.religion
        {
            acts.push(Act::Religion(r));
        }

        let page = self.page(e, doc, &id);
        let (relations, technologies) = &*page;
        self.relation_rows(shown, &lists, &id, relations, &mut acts);
        let tree = if shown.technologies { self.tree(e, doc, &lists, &f.key) } else { Arc::default() };
        if shown.technologies {
            self.technology_rows(&lists, &tree, technologies, armies.loading(), &mut acts);
        }
        let person = self.people(shown, armies, &id);

        for act in acts {
            let said = match act {
                Act::Treasury(v) => Self::set_treasury(e, doc, &id, i64::from(v)),
                Act::Religion(r) => Self::set_religion(e, doc, &id, &r),
                Act::Relate(r) => Self::relate(e, doc, shown, &lists, &id, &r),
                Act::Estrange(other) => Self::estrange(e, doc, &id, &other),
                Act::Learn(k) => Self::learn(e, doc, &lists, &id, &tree, &k),
                Act::Forget(k) => Self::forget(e, doc, &lists, &id, &tree, &k),
            };
            if said.as_ref().map_or(true, |m| !m.is_empty()) {
                Armies::say(e, said);
            }
        }
        Some(person)
    }

    fn relation_rows(&mut self, shown: &Shown, lists: &Lists, id: &str, relations: &[Relation], acts: &mut Vec<Act>) {
        gui::separator_text(&format!("Relations: {}", relations.len()));
        for (i, r) in relations.iter().enumerate() {
            let key = shown.factions.get(&r.with).map_or("", String::as_str);
            let name = lists.game.faction_name(key);
            gui::push_id_int(i as i32);
            let row = styled::inspector_row(&name, &format!("{name}\n{key}\nWhat this faction is to it"));
            let button = gui::button_width(icons::X) + gui::item_spacing().x;
            gui::set_next_item_width(row.width - button);
            if gui::begin_combo("##tie", tie_name(r.tie)) {
                for tie in Tie::ALL {
                    if gui::selectable(tie_name(tie), tie == r.tie, 0) && tie != r.tie {
                        acts.push(Act::Relate(Relation { tie, ..r.clone() }));
                    }
                }
                gui::end_combo();
            }
            gui::same_line();
            if styled::icon_button(icons::X, "estrange", "Nothing between them: neutral, and strangers unless their regions touch") {
                acts.push(Act::Estrange(r.with.clone()));
            }
            if r.tie != Tie::War {
                let width = (gui::content_region_avail().x - 2.0 * gui::item_spacing().x) / 3.0;
                let trade = "A trade agreement: it needs a way between their capitals";
                if styled::toggle_chip("trade", "Trade", r.trade, width, trade) {
                    acts.push(Act::Relate(Relation { trade: !r.trade, ..r.clone() }));
                }
                gui::same_line();
                if styled::toggle_chip("pact", "Pact", r.pact, width, "A non-aggression pact. A vassal has none but with its master") {
                    acts.push(Act::Relate(Relation { pact: !r.pact, ..r.clone() }));
                }
                gui::same_line();
                if styled::toggle_chip("access", "Access", r.access, width, "Military access, both ways. A vassal's is its master's alone")
                {
                    acts.push(Act::Relate(Relation { access: !r.access, ..r.clone() }));
                }
            }
            gui::pop_id();
        }

        let others = || {
            let known = |i: &Item| i.key == id || relations.iter().any(|r| r.with == i.key);
            faction_items(shown, lists).into_iter().filter(|i| !known(i)).collect()
        };
        let width = gui::content_region_avail().x;
        if let Some(other) = picker(&mut self.filters, "faction_relation", "Add a relation", others, width) {
            acts.push(Act::Relate(Relation { with: other, ..Default::default() }));
        }
    }

    fn technology_rows(
        &mut self,
        lists: &Lists,
        tree: &[wce_terrain_io::attila::lore::Technology],
        has: &[String],
        loading: bool,
        acts: &mut Vec<Act>,
    ) {
        gui::separator_text(&format!("Technologies: {}", has.len()));
        if loading {
            gui::text_disabled("Reading the game's technologies...");
            return;
        }
        let button = gui::button_width(icons::X) + gui::item_spacing().x;
        for key in has {
            let known = tree.iter().find(|t| t.key == *key);
            let at = gui::content_region_avail().x - button;
            let colour = if known.is_some() { theme::text() } else { theme::warning() };
            gui::push_style_color(gui::COL_TEXT, gui::v4(colour[0], colour[1], colour[2], colour[3]));
            gui::selectable_sized(&format!("{}##{key}", lists.lore.technology_name(key)), false, 0, gui::v2(at, 0.0));
            gui::pop_style_color(1);
            if gui::is_item_hovered() {
                let tier = known.map_or("Not in its tree: the game leaves it out".to_owned(), |t| format!("Tier {}", t.tier));
                gui::set_tooltip(&format!("{key}\n{tier}"));
            }
            gui::same_line();
            if styled::icon_button(icons::X, &format!("forget_{key}"), "Start without it, and those that need it") {
                acts.push(Act::Forget(key.clone()));
            }
        }
        let others = || {
            let other = tree.iter().filter(|t| !has.contains(&t.key));
            let kind = |military| if military { "military" } else { "civil" };
            other.map(|t| Item { key: t.key.clone(), name: format!("{}, {} {}  {}", t.name, kind(t.military), t.tier, t.key) }).collect()
        };
        let width = gui::content_region_avail().x;
        if let Some(t) = picker(&mut self.filters, "faction_technology", "Add a technology and those it needs", others, width) {
            acts.push(Act::Learn(t));
        }
    }

    /// The faction's characters, the dead of its family too. The one picked.
    fn people(&mut self, shown: &Shown, armies: &Armies, id: &str) -> Option<String> {
        let all: Vec<&TableCharacter> = shown.characters.iter().filter(|c| c.faction == id).collect();
        gui::separator_text(&format!("Characters: {}", all.len()));
        gui::set_next_item_width(-1.0);
        gui::input_text("##people_filter", Some("filter: a name, dead..."), &mut self.ui.people_filter, 128, 0);
        let words: Vec<String> = self.ui.people_filter.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<(&TableCharacter, String)> =
            all.into_iter().map(|c| (c, person(&armies.name(c), c))).filter(|(_, label)| matches(label, &words)).collect();
        found.sort_by_key(|(c, _)| (!c.leader, !c.alive, std::cmp::Reverse(c.age)));
        let mut picked = None;
        if gui::begin_child("##faction_people", gui::v2(0.0, list_height(LIST_HEIGHT, 0.0)), 1, 0) {
            if found.is_empty() {
                gui::text_disabled("Nobody");
            }
            gui::clipped(found.len(), |k| {
                let (c, label) = &found[k];
                if gui::selectable(&format!("{}  {label}##{}", icons::USER, c.id), false, 0) {
                    picked = Some(c.id.clone());
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip("Click: its page, with its family and traits");
                }
            });
        }
        gui::end_child();
        picked
    }
}
