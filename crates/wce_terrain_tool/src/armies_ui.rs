//! The panels of the campaign start's armies, navies and agents (`armies`): the Terrain panel's section that lists them and makes new
//! ones, and the Inspector's page of the selected one.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, item_picker_of, matches};
use wce_editor::{gui, icons, styled, theme};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::{ForceKind, GENERAL, MAX_UNITS, Place, TableCharacter};
use wce_terrain_io::attila::places::Places;
use wce_terrain_io::attila::roster::{FAMILY_NAME, FORENAME};

use crate::armies::{Armies, Asked, Lists, New, Shown, What};
use crate::factions::Factions;
use crate::kin::KinAct;
use crate::lords::LordAct;
use crate::new_window::{NewWindow, Texts};
use crate::picker::list_height;
use crate::settlements::Settlements;

/// A unit card's size, pixels.
const CARD_W: f32 = 48.0;
const CARD_H: f32 = 104.0;

/// The least height of the lists of the start's armies, settlements, factions and people.
pub const LIST_HEIGHT: f32 = 220.0;

const UNITS_POPUP: &str = "##campaign_units";
const NEW_GENERAL: &str = "A new general";
pub const ANY: &str = "Every faction";

/// What the panels keep between frames.
#[derive(Default)]
pub struct UiState {
    /// What the page lists.
    pub list: Listed,
    list_filter: String,
    list_faction: String,
    unit_filter: String,

    /// The units list shows the ones the faction can't recruit too.
    every_unit: bool,

    /// The unit the units list replaces; none: it adds.
    replace: Option<String>,
    pub open_units: bool,
    new_window: NewWindow,

    /// The strength being dragged (unit, percent): one edit when let go.
    strength: Option<(String, i32)>,

    /// The age being dragged (character, years): one edit when let go.
    pub(crate) age: Option<(String, i32)>,

    /// The experience being dragged.
    pub(crate) experience: Option<(String, i32)>,
}

/// What the Campaign page lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listed {
    #[default]
    Characters,
    Settlements,
    Factions,
}

/// An edit asked for in the panel, done once it is drawn.
enum Act {
    Faction(String),
    Name(usize, Option<String>),
    Looks(String),
    OwnUnit(String),
    Settle(String),
    Add(String),
    Replace(String, String),
    Remove(String),
    Strength(String, u32),
    Disband,
    Delete,
}

fn icon(c: &TableCharacter) -> &'static str {
    match c.force {
        Some(ForceKind::Army) => icons::SWORDS,
        Some(ForceKind::Navy) => icons::FLAG,
        None => icons::USER,
    }
}

/// What a character is, in words: `army, 12 units`.
fn about(c: &TableCharacter) -> String {
    // The commander's own unit is one of its force's.
    let n = c.units.len() + 1;
    match c.force {
        Some(k) => format!("{}, {n} unit{}", k.name(), if n == 1 { "" } else { "s" }),
        None if !c.alive => format!("{}, dead", c.kind),
        None if c.in_pool => format!("{}, to be hired", c.kind),
        None => c.kind.clone(),
    }
}

/// The factions of the start as a list to choose from, by their ids.
pub fn faction_items(shown: &Shown, lists: &Lists) -> Vec<Item> {
    let mut items: Vec<Item> =
        shown.factions.iter().map(|(id, key)| Item { key: id.clone(), name: format!("{}  {key}", lists.game.faction_name(key)) }).collect();
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

/// A picker of `items` whose keys are ids no one reads: the names alone are shown. The key picked.
pub fn picker(
    filters: &mut wce_editor::pickers::Filters,
    id: &str,
    shown: &str,
    items: impl FnOnce() -> Vec<Item>,
    width: f32,
) -> Option<String> {
    let mut picked = None;
    gui::set_next_item_width(width);
    if gui::begin_combo(&format!("##{id}"), shown) {
        let items = items();
        let filter = filters.get_mut(id);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }
        gui::set_next_item_width(-1.0);
        gui::input_text(&format!("##{id}_filter"), Some("type to search"), filter, 128, 0);
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let found: Vec<&Item> = items.iter().filter(|i| matches(&i.name, &words)).collect();
        if found.is_empty() {
            gui::text_disabled("Nothing matches");
        }
        gui::clipped(found.len(), |k| {
            if gui::selectable(&format!("{}##{k}", found[k].name), found[k].name == shown, 0) {
                picked = Some(found[k].key.clone());
            }
        });
        gui::end_combo();
    }
    picked
}

impl Armies {
    pub fn say(e: &mut Editor, said: Result<String, String>) {
        match said {
            Ok(m) => e.status(&m, false),
            Err(m) => e.status(&m, true),
        }
    }

    /// The Terrain panel's page of the start. `busy`: something is being read.
    pub fn draw_section(&mut self, e: &mut Editor, doc: DocumentId, settlements: &mut Settlements, factions: &mut Factions, busy: bool) {
        let Some(shown) = self.shown(e, doc) else {
            if !busy {
                gui::text_wrapped("This campaign's start could not be read: the Log tells why.");
            }
            return;
        };
        self.poll_lists(e, false);
        if self.loading() {
            gui::text_disabled("Reading the game's units and names...");
        }

        gui::text_wrapped(
            "Click a figure or a settlement on the map to select it; drag a figure to move it; right-click the map for more.",
        );
        const LISTS: [(Listed, &str); 3] =
            [(Listed::Characters, "Armies"), (Listed::Settlements, "Settlements"), (Listed::Factions, "Factions")];
        const TIPS: [&str; 3] = ["The armies, navies and agents", "", "Their treasury, relations, technologies and families"];
        let (at, width) = (LISTS.iter().position(|(l, _)| *l == self.ui.list), gui::content_region_avail().x);
        if let Some(i) = styled::segmented_tips("campaign_lists", &LISTS.map(|(_, n)| n), &TIPS, at, width) {
            self.ui.list = LISTS[i].0;
        }
        match self.ui.list {
            Listed::Characters => {}
            Listed::Settlements => return settlements.draw_list(e, doc, &shown, &self.lists.clone()),
            Listed::Factions => {
                if factions.draw_list(e, doc, &shown, &self.lists.clone()) {
                    (self.selected, settlements.selected) = (None, None);
                    e.pending_focus = Some("Inspector".to_owned());
                }
                return;
            }
        }
        self.new_button(&shown);
        self.list(&shown);
    }

    /// The button that asks what a new one is to be, in a window, and has the next click on the map put it there.
    fn new_button(&mut self, shown: &Arc<Shown>) {
        const TEXTS: Texts = Texts {
            title: "New army, navy or agent",
            button: "New army, navy or agent",
            tip: "Whose it is, what and led by whom; then a click on the map puts it there",
            waiting: "Click where it starts",
            place: "The next click on the map puts it there: an army or an agent on land or in a settlement of its faction's, a navy at sea",
        };
        let lists = self.lists.clone();
        let default = || New { what: What::Force(ForceKind::Army), faction: String::new(), general: None };
        let mut new = self.new.clone().unwrap_or_else(default);
        // The start is another one's now.
        if !shown.factions.contains_key(&new.faction) {
            (new.faction, new.general) = (faction_items(shown, &lists).first().map(|i| i.key.clone()).unwrap_or_default(), None);
        }

        let (mut window, placing, ready) = (std::mem::take(&mut self.ui.new_window), self.placing, !self.loading());
        let place = window.draw(&TEXTS, placing, ready, || self.new_rows(shown, &mut new));
        self.ui.new_window = window;
        if let Some(start) = place {
            self.stop();
            self.placing = start;
        }
        // (Kept with the window closed too: the map's menu makes them of this faction at sea.)
        self.new = Some(new);
    }

    fn new_rows(&mut self, shown: &Arc<Shown>, new: &mut New) {
        let lists = self.lists.clone();
        let key = shown.factions.get(&new.faction).cloned().unwrap_or_default();
        let name = |id: &str| faction_items(shown, &lists).into_iter().find(|i| i.key == id).map(|i| i.name).unwrap_or_default();
        let row = styled::row("Faction", "Whose it is");
        if let Some(f) = picker(&mut self.filters, "new_faction", &name(&new.faction), || faction_items(shown, &lists), row.width) {
            (new.faction, new.general) = (f, None);
        }

        let agents = lists.roster.faction(&key).map(|f| f.agents.clone()).unwrap_or_default();
        let row = styled::row("Kind", "");
        let agent = || What::Agent(agents.first().cloned().unwrap_or_else(|| "spy".to_owned()));
        let mut kinds = vec![("Army", What::Force(ForceKind::Army)), ("Navy", What::Force(ForceKind::Navy)), ("Agent", agent())];
        kinds.retain(|(_, what)| shown.navies || *what != What::Force(ForceKind::Navy));
        let names: Vec<&str> = kinds.iter().map(|(name, _)| *name).collect();
        let at = kinds.iter().position(|(_, what)| *what == new.what || matches!((what, &new.what), (What::Agent(_), What::Agent(_))));
        if let Some(i) = styled::segmented("new_kind", &names, at, row.width) {
            new.what = kinds.swap_remove(i).1;
        }

        if let What::Agent(kind) = &new.what {
            let row = styled::row("Agent", "The kinds of agent the faction can have");
            let names: Vec<String> = agents.iter().map(|a| wce_game_lists::readable(a)).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            if let Some(i) = styled::segmented("new_agent", &refs, agents.iter().position(|a| a == kind), row.width) {
                new.what = What::Agent(agents[i].clone());
            }
        } else {
            let row = styled::row("Led by", "A new general with a name of the faction's, or one of its men who leads nothing yet");
            let free = || {
                let idle = |c: &&TableCharacter| {
                    c.faction == new.faction && c.kind == GENERAL && c.alive && c.male && c.age >= 16 && c.force.is_none()
                };
                let men = shown.characters.iter().filter(idle);
                let men = men.map(|c| Item { key: c.id.clone(), name: format!("{}, {} years old", self.name(c), c.age) });
                std::iter::once(Item { key: String::new(), name: NEW_GENERAL.to_owned() }).chain(men).collect::<Vec<_>>()
            };
            let led = new.general.as_ref().and_then(|id| shown.character(id)).map_or(NEW_GENERAL.to_owned(), |c| self.name(c));
            let men = free();
            if let Some(id) = picker(&mut self.filters, "new_general", &led, || men, row.width) {
                new.general = Some(id).filter(|id| !id.is_empty());
            }
        }
    }

    fn list(&mut self, shown: &Arc<Shown>) {
        let lists = self.lists.clone();
        let here: Vec<&TableCharacter> = shown.characters.iter().filter(|c| c.alive && (c.force.is_some() || c.kind != GENERAL)).collect();
        gui::separator_text(&format!("{} in the start", here.len()));
        let row = styled::row("Faction", "Whose are listed");
        let items = || {
            let mut items = faction_items(shown, &lists);
            items.insert(0, Item { key: String::new(), name: ANY.to_owned() });
            items
        };
        let of = shown.factions.get(&self.ui.list_faction).map_or(ANY.to_owned(), |k| format!("{}  {k}", lists.game.faction_name(k)));
        if let Some(f) = picker(&mut self.filters, "list_faction", &of, items, row.width) {
            self.ui.list_faction = f;
        }

        gui::set_next_item_width(-1.0);
        gui::input_text("##armies_filter", Some("filter: a name, a faction, army, navy, spy..."), &mut self.ui.list_filter, 128, 0);
        let words: Vec<String> = self.ui.list_filter.split_whitespace().map(str::to_lowercase).collect();
        let found: Vec<(&TableCharacter, String)> = here
            .into_iter()
            .filter(|c| !shown.factions.contains_key(&self.ui.list_faction) || c.faction == self.ui.list_faction)
            .map(|c| (c, format!("{}  {}  {}: {}", icon(c), self.name(c), lists.game.faction_name(shown.faction(c)), about(c))))
            .filter(|(_, label)| matches(label, &words))
            .collect();
        let mut clicked = None;
        if gui::begin_child("##armies_list", gui::v2(0.0, list_height(LIST_HEIGHT, 0.0)), 1, 0) {
            if found.is_empty() {
                gui::text_disabled("Nothing matches");
            }
            gui::clipped(found.len(), |k| {
                let (c, label) = &found[k];
                if gui::selectable(&format!("{label}##{}", c.id), self.selected.as_ref() == Some(&c.id), 0) {
                    clicked = Some(c.id.clone());
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip("Click: select it and look at it");
                }
            });
        }
        gui::end_child();
        if let Some(id) = clicked {
            self.look_at_character = Some(id.clone());
            self.selected = Some(id);
        }
    }

    /// The map's right-click menu: what can start on the hex, and what can be done with the figure there.
    pub fn draw_context_menu(&mut self, e: &mut Editor, doc: DocumentId, places: Option<&Places>) {
        if std::mem::take(&mut self.menu_opens) {
            gui::open_popup("campaign_context");
        }
        if !gui::begin_popup("campaign_context") {
            return;
        }
        let done = (|| {
            let (menu, places, shown) = (self.menu.clone()?, places?, self.shown(e, doc)?);
            self.poll_lists(e, false);
            let lists = self.lists.clone();
            let mut said = None;
            if let Some(c) = menu.figure.as_ref().and_then(|id| shown.character(id)) {
                gui::text_disabled(&format!("{}  {}: {}", icon(c), self.name(c), about(c)));
                let key = |id: &str| wce_editor::shortcuts::label(id);
                if gui::menu_item(&format!("{}  Duplicate", icons::COPY), key("terrain.duplicate").as_deref(), false, !self.loading()) {
                    said = Some(self.duplicate(e, doc, places, &c.id));
                }
                if c.force.is_some() && gui::menu_item(&format!("{}  Disband", icons::X), None, false, true) {
                    said = Some(self.disband(e, doc, &c.id));
                }
                if gui::menu_item(&format!("{}  Delete", icons::TRASH_2), key("terrain.delete").as_deref(), false, true) {
                    said = Some(self.delete(e, doc, &c.id));
                }
                return said;
            }

            if let Some(s) = menu.settlement.as_ref().and_then(|r| shown.settlements.values().find(|(region, _)| region == r)) {
                let enabled = !s.1.is_empty() && !menu.capital;
                if gui::menu_item(&format!("{}  Make it the capital", icons::STAR), None, false, enabled) {
                    let region = s.0.clone();
                    said = Some(
                        Self::edit(e, doc, "a faction's capital", |t| t.make_capital(&region))
                            .map(|()| format!("{region} is its faction's capital")),
                    );
                }
                let key = wce_editor::shortcuts::label("terrain.delete");
                if gui::menu_item(&format!("{}  Delete the settlement", icons::TRASH_2), key.as_deref(), false, true) {
                    self.asked = Some(Asked::Delete(s.0.clone()));
                }
                gui::separator();
            }

            // Of the faction the land is of; at sea, of the panel's.
            let owner = places.region(menu.cell).and_then(|r| shown.settlements.values().find(|(region, _)| region == r)).map(|(_, o)| o);
            let faction = owner.or(self.new.as_ref().map(|n| &n.faction)).filter(|f| shown.factions.contains_key(*f))?.clone();
            let key = shown.factions.get(&faction)?;
            gui::text_disabled(&format!("{}, hex {}, {}", lists.game.faction_name(key), menu.cell.0, menu.cell.1));
            let agents = lists.roster.faction(key).map(|f| f.agents.clone()).unwrap_or_default();
            let forces = [(ForceKind::Army, icons::SWORDS), (ForceKind::Navy, icons::FLAG)];
            let kinds = forces.into_iter().filter(|(k, _)| shown.navies || *k != ForceKind::Navy).map(|(k, i)| (What::Force(k), i));
            for (what, icon) in kinds.chain(agents.into_iter().map(|a| (What::Agent(a), icons::USER))) {
                let force = if let What::Force(k) = &what { Some(*k) } else { None };
                let why = places.at(menu.cell, "", &faction, force, &shown.standing).err();
                let name = wce_game_lists::readable(what.name()).to_lowercase();
                if gui::menu_item(&format!("{icon}  New {name} here"), None, false, why.is_none() && !self.loading()) {
                    let new = New { what, faction: faction.clone(), general: None };
                    said = Some(
                        self.create(e, doc, places, &new, menu.cell).map(|_| format!("new {name} of {}", lists.game.faction_name(key))),
                    );
                }
                if let Some(why) = why
                    && gui::is_item_hovered_allow_disabled()
                {
                    gui::set_tooltip(&why);
                }
            }
            let land = places.region(menu.cell).is_some() && menu.settlement.is_none();
            if gui::menu_item(&format!("{}  New settlement here", icons::CASTLE), None, false, land && !self.loading()) {
                self.asked = Some(Asked::New(menu.cell));
            }
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip("As the Settlements list's New settlement has it. It takes the land around it");
            }
            said
        })();
        if let Some(said) = done {
            Self::say(e, said);
        }
        gui::end_popup();
    }

    /// The Inspector's page of the selected character. Whether there is one.
    pub fn inspect(&mut self, e: &mut Editor, doc: DocumentId, settlements: &mut Settlements, places: Option<&Places>) -> bool {
        if !self.on {
            return false;
        }
        let Some(shown) = self.shown(e, doc) else { return false };
        let Some(c) = self.selected.as_ref().and_then(|id| shown.character(id)).cloned() else { return false };
        self.poll_lists(e, false);
        if styled::inspector_header(&format!("{}  {}", icon(&c), self.name(&c)), &format!("{}, as the campaign starts.", about(&c))) {
            self.selected = None;
            return true;
        }

        let mut acts: Vec<Act> = vec![];
        self.identity_rows(&shown, &c, places, &mut acts);
        if c.force.is_some() {
            self.units(e, &shown, &c, &mut acts);
        }
        let mut kin: Vec<KinAct> = vec![];
        self.kin_rows(e, doc, &shown, &c, &mut kin);
        let land = if shown.lords { settlements.land(e, doc) } else { None };
        let mut lord: Vec<LordAct> = vec![];
        self.lord_rows(e, doc, land.as_ref(), &shown, &c, &mut lord);
        self.buttons(&c, &mut acts);
        self.units_popup(&shown, &c, &mut acts);

        for act in kin {
            let said = self.do_kin(e, doc, &c.id, act);
            if said.as_ref().map_or(true, |m| !m.is_empty()) {
                Self::say(e, said);
            }
        }
        for act in lord {
            if let LordAct::Show(region) = act {
                (settlements.selected, self.selected) = (Some(region), None);
                continue;
            }
            let said = self.do_lord(e, doc, land.as_ref(), &c.id, act);
            if said.as_ref().map_or(true, |m| !m.is_empty()) {
                Self::say(e, said);
            }
        }
        for act in acts {
            let id = c.id.as_str();
            let said = match act {
                Act::Faction(f) => match places {
                    Some(p) => self.give(e, doc, p, id, &f),
                    None => Err("the map's places are still being read".to_owned()),
                },
                Act::Name(which, name) => self.rename(e, doc, id, which, name.as_deref()),
                Act::Looks(a) => self.set_looks(e, doc, id, &a),
                Act::OwnUnit(u) => self.set_own_unit(e, doc, id, &u),
                Act::Settle(region) => match places.and_then(|p| Some((p, p.settlement_cell(&region)?))) {
                    Some((p, cell)) => self.move_to(e, doc, p, id, cell),
                    None => Err(format!("{region} has no settlement on the map")),
                },
                Act::Add(u) => self.add_units(e, doc, id, &[u]),
                Act::Replace(unit, key) => self.replace_unit(e, doc, id, &unit, &key),
                Act::Remove(u) => self.remove_unit(e, doc, id, &u),
                Act::Strength(u, percent) => self.set_strength(e, doc, &u, percent),
                Act::Disband => self.disband(e, doc, id),
                Act::Delete => self.delete(e, doc, id),
            };
            Self::say(e, said);
        }
        true
    }

    fn identity_rows(&mut self, shown: &Shown, c: &TableCharacter, places: Option<&Places>, acts: &mut Vec<Act>) {
        let lists = self.lists.clone();
        let key = shown.faction(c).to_owned();

        let row = styled::inspector_row("Faction", if c.leader { "It leads its faction: it can't change it" } else { "Whose it is" });
        gui::begin_disabled(c.leader);
        let name = format!("{}  {key}", lists.game.faction_name(&key));
        if let Some(f) = picker(&mut self.filters, "character_faction", &name, || faction_items(shown, &lists), row.width)
            && f != c.faction
        {
            acts.push(Act::Faction(f));
        }
        gui::end_disabled();

        let names = |kind: usize, none: bool| {
            let given = lists.roster.names_of(&key, c.male, kind).map(|n| Item { key: n.id.clone(), name: n.text.clone() });
            let none = none.then(|| Item { key: String::new(), name: "None".to_owned() });
            none.into_iter().chain(given).collect::<Vec<_>>()
        };
        let row = styled::inspector_row("Name", "A name of its faction's");
        let button = gui::button_width(icons::REFRESH_CW) + gui::item_spacing().x;
        let name = lists.roster.name(&c.names[FORENAME]).unwrap_or("None");
        if let Some(n) = picker(&mut self.filters, "character_name", name, || names(FORENAME, false), row.width - button) {
            acts.push(Act::Name(FORENAME, Some(n)));
        }
        gui::same_line();
        if styled::icon_button(icons::REFRESH_CW, "another_name", "Another name of its faction's") {
            acts.push(Act::Name(FORENAME, None));
        }

        let row = styled::inspector_row("Family name", "");
        let name = lists.roster.name(&c.names[FAMILY_NAME]).unwrap_or("None");
        if let Some(n) = picker(&mut self.filters, "character_family", name, || names(FAMILY_NAME, true), row.width) {
            acts.push(Act::Name(FAMILY_NAME, Some(n)));
        }

        let row = styled::inspector_row("Looks", "Its art set: its figure on the map and its portrait");
        const DRAWN: &str = "Drawn by the game";
        let looks = || {
            let sets = lists.roster.art_sets(&key, c.male, &c.kind).into_iter().map(|s| Item { key: s.to_owned(), name: s.to_owned() });
            std::iter::once(Item { key: String::new(), name: DRAWN.to_owned() }).chain(sets).collect::<Vec<_>>()
        };
        let now = if c.art_set.is_empty() { DRAWN } else { &c.art_set };
        if let Some(a) = picker(&mut self.filters, "character_looks", now, looks, row.width) {
            acts.push(Act::Looks(a));
        }

        let row = styled::inspector_row("Starts at", "Drag its figure on the map to move it, or choose a settlement of its faction's");
        let place = match &c.place {
            Place::Cell((x, y)) => format!("Hex {x}, {y}"),
            Place::Settlement(s) => shown.settlements.get(s).map(|(r, _)| r.clone()).unwrap_or_default(),
            Place::OffMap => "Off the map".to_owned(),
        };
        let settlements = || {
            let own = shown.settlements.values().filter(|(_, owner)| *owner == c.faction);
            let mut items: Vec<Item> = own.map(|(r, _)| Item { key: r.clone(), name: r.clone() }).collect();
            items.sort();
            items
        };
        let button = gui::button_width(icons::CROSSHAIR) + gui::item_spacing().x;
        gui::begin_disabled(c.force == Some(ForceKind::Navy) || places.is_none());
        if let Some(r) = picker(&mut self.filters, "character_place", &place, settlements, row.width - button) {
            acts.push(Act::Settle(r));
        }
        gui::end_disabled();
        gui::same_line();
        if styled::icon_button_enabled(icons::CROSSHAIR, "look_at_character", c.place != Place::OffMap, "Look at it") {
            self.look_at_character = Some(c.id.clone());
        }

        if c.force == Some(ForceKind::Army) {
            let row = styled::inspector_row("Own unit", "The general's bodyguard: the army's first unit");
            let usual = lists.roster.faction(&key).and_then(|f| f.general_unit.as_ref()).map(|u| lists.game.unit_name(u));
            let usual = format!("The faction's{}", usual.map(|u| format!(" ({u})")).unwrap_or_default());
            let now = if c.own_unit.is_empty() { usual.clone() } else { lists.game.unit_name(&c.own_unit) };
            let items = || {
                let units = lists.game.units.iter().filter(|u| lists.roster.recruits(&key, &u.key) && !lists.roster.naval.contains(&u.key));
                std::iter::once(Item { key: String::new(), name: usual.clone() }).chain(units.cloned()).collect::<Vec<_>>()
            };
            if let Some(u) = item_picker_of(&mut self.filters, "character_unit", &now, || items().into(), row.width) {
                acts.push(Act::OwnUnit(u));
            }
        }
    }

    /// The force's units as cards: the commander's own, the others, and the button that adds one.
    fn units(&mut self, e: &mut Editor, shown: &Shown, c: &TableCharacter, acts: &mut Vec<Act>) {
        let lists = self.lists.clone();
        let faction = shown.faction(c);
        let navy = c.force == Some(ForceKind::Navy);
        gui::separator_text(&format!("Units: {} of {MAX_UNITS}", c.units.len() + 1));
        let facts = lists.roster.faction(faction);
        let usual = facts.and_then(|f| if navy { f.admiral_unit.clone() } else { f.general_unit.clone() });
        let own = Some(c.own_unit.clone()).filter(|u| !u.is_empty() && !navy).or(usual);

        let spacing = gui::item_spacing().x;
        let across = (((gui::content_region_avail().x + spacing) / (CARD_W + spacing)) as usize).max(1);
        let cards = own.iter().map(|key| (None, key.as_str(), 100)).chain(c.units.iter().map(|u| (Some(u), u.key.as_str(), u.strength)));
        let mut n = 0;
        for (unit, key, strength) in cards {
            if n % across != 0 {
                gui::same_line();
            }
            n += 1;
            let known = lists.game.units.is_empty() || lists.game.units.iter().any(|i| i.key == key);
            let recruited = lists.game.units.is_empty() || unit.is_none() || lists.roster.recruits(faction, key);
            let at = gui::cursor_screen_pos();
            gui::invisible_button(&format!("##unit{n}"), gui::v2(CARD_W, CARD_H), 0);
            let hovered = gui::is_item_hovered();
            if hovered {
                let men = lists.game.men.get(key).map(|m| format!("{} men", m * strength / 100)).unwrap_or_default();
                let note = match (unit, known, recruited) {
                    (None, ..) => "\nThe commander's own unit",
                    (_, false, _) => "\nNot in the loaded packs: the campaign would not start",
                    (_, _, false) => "\nIts faction can't recruit it: it starts with it, and can't get another",
                    _ => "\nRight-click: replace, copy, remove, its men",
                };
                gui::set_tooltip(&format!("{}\n{key}\n{men}{note}", lists.game.unit_name(key)));
            }
            if let Some(u) = unit
                && gui::begin_popup_context_item(&format!("##unitmenu{n}"))
            {
                if gui::menu_item(&format!("{}  Replace...", icons::REPEAT), None, false, true) {
                    (self.ui.replace, self.ui.open_units) = (Some(u.id.clone()), true);
                }
                if gui::menu_item(&format!("{}  Copy", icons::COPY), None, false, c.units.len() + 1 < MAX_UNITS) {
                    acts.push(Act::Add(u.key.clone()));
                }
                if gui::menu_item(&format!("{}  Remove", icons::TRASH_2), None, false, true) {
                    acts.push(Act::Remove(u.id.clone()));
                }
                if !navy {
                    let mut percent = self.ui.strength.as_ref().filter(|(id, _)| *id == u.id).map_or(u.strength as i32, |s| s.1);
                    gui::set_next_item_width(160.0);
                    if gui::slider_int("% of its men", &mut percent, 1, 100) {
                        self.ui.strength = Some((u.id.clone(), percent));
                    }
                    if !gui::is_item_active()
                        && let Some((id, percent)) = self.ui.strength.take()
                    {
                        acts.push(Act::Strength(id, percent as u32));
                    }
                }
                gui::end_popup();
            }

            let dl = gui::window_draw_list();
            let hi = gui::v2(at.x + CARD_W, at.y + CARD_H);
            let picture = lists.game.card(key, faction).and_then(|p| self.cards.as_mut()?.get(&mut e.images, &p));
            match picture.filter(|i| i.w > 0 && i.h > 0) {
                Some(img) => {
                    let k = (CARD_W / img.w as f32).min(CARD_H / img.h as f32);
                    let (w, h) = (img.w as f32 * k, img.h as f32 * k);
                    let o = gui::v2(at.x + (CARD_W - w) * 0.5, at.y + (CARD_H - h) * 0.5);
                    dl.image(img.id, o, gui::v2(o.x + w, o.y + h), gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), gui::col32(255, 255, 255, 255));
                }
                None => {
                    dl.rect_filled(at, hi, theme::u32(styled::frame_bg()), styled::ROUNDING);
                    styled::centred_text(dl, at, hi, theme::dim(), icons::USERS);
                }
            }
            if strength < 100 {
                let top = hi.y - gui::text_line_height() - 4.0;
                dl.rect_filled(gui::v2(at.x, top), hi, theme::u32(theme::pill_background()), styled::ROUNDING);
                styled::centred_text(dl, gui::v2(at.x, top), hi, theme::text(), &format!("{strength} %"));
            }
            let (frame, thick) = match (known, recruited, unit.is_none()) {
                (false, ..) => (theme::error(), 2.0),
                (_, false, _) => (theme::warning(), 2.0),
                (_, _, true) => (styled::accent(), 2.0),
                _ => (theme::mix(styled::frame_bg(), theme::text(), if hovered { 1.0 } else { 0.2 }), 1.0),
            };
            dl.rect(at, hi, theme::u32(frame), styled::ROUNDING, thick);
        }

        if n % across != 0 {
            gui::same_line();
        }
        gui::begin_disabled(c.units.len() + 1 >= MAX_UNITS || self.loading());
        if gui::button_sized(&format!("{}##add_campaign_unit", icons::PLUS), gui::v2(CARD_W, CARD_H)) {
            (self.ui.replace, self.ui.open_units) = (None, true);
        }
        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(if navy { "Add a ship" } else { "Add a unit" });
        }
    }

    fn buttons(&mut self, c: &TableCharacter, acts: &mut Vec<Act>) {
        gui::spacing();
        gui::separator();
        let width = gui::content_region_avail().x;
        let half = (width - gui::item_spacing().x) * 0.5;
        let what = c.force.map_or(if c.kind == GENERAL { "character" } else { "agent" }, ForceKind::name);
        if let Some(k) = c.force {
            let tip = "Its units go, and its general starts off the map, a man of his faction's court";
            if styled::wide_button(&format!("{}  Disband", icons::USER), half, true, tip) {
                acts.push(Act::Disband);
            }
            gui::same_line();
            let tip = if c.leader {
                "It is led by its faction's leader, who must stay: disband it instead"
            } else {
                "It goes with its general, and what the start has of him (his family, his traits)"
            };
            if styled::wide_button(&format!("{}  Delete the {}", icons::TRASH_2, k.name()), half, !c.leader, tip) {
                acts.push(Act::Delete);
            }
        } else if styled::wide_button(
            &format!("{}  Delete the {what}", icons::TRASH_2),
            width,
            !c.leader,
            "With its traits and its place in its family",
        ) {
            acts.push(Act::Delete);
        }
    }

    /// The list a unit is added or replaced from: the ones its faction recruits, or every one.
    fn units_popup(&mut self, shown: &Shown, c: &TableCharacter, acts: &mut Vec<Act>) {
        if std::mem::take(&mut self.ui.open_units) {
            gui::open_popup(UNITS_POPUP);
        }
        if !gui::begin_popup(UNITS_POPUP) {
            return;
        }

        const WIDTH: f32 = 460.0;
        let lists = self.lists.clone();
        let faction = shown.faction(c);
        let navy = c.force == Some(ForceKind::Navy);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }
        gui::set_next_item_width(WIDTH);
        gui::input_text("##campaign_unit_filter", Some("type to search"), &mut self.ui.unit_filter, 128, 0);
        gui::checkbox("Units its faction can't recruit too", &mut self.ui.every_unit);
        let words: Vec<String> = self.ui.unit_filter.split_whitespace().map(str::to_lowercase).collect();
        let found: Vec<(&Item, bool)> = lists
            .game
            .units
            .iter()
            .filter(|u| lists.roster.naval.contains(&u.key) == navy && matches(&format!("{} {}", u.name, u.key), &words))
            .map(|u| (u, lists.roster.recruits(faction, &u.key)))
            .filter(|(_, recruited)| *recruited || self.ui.every_unit)
            .collect();
        if gui::begin_child("##campaign_units_list", gui::v2(WIDTH, 320.0), 0, 0) {
            if found.is_empty() {
                gui::text_disabled("Nothing matches");
            }
            gui::clipped(found.len(), |k| {
                let (u, recruited) = found[k];
                if gui::selectable(&format!("{}  ({})##{k}", u.name, u.key), false, 0) {
                    acts.push(match &self.ui.replace {
                        Some(unit) => Act::Replace(unit.clone(), u.key.clone()),
                        None => Act::Add(u.key.clone()),
                    });
                    gui::close_current_popup();
                }
                if !recruited && gui::is_item_hovered() {
                    gui::set_tooltip("Its faction can't recruit it: it starts with it, and can't get another");
                }
            });
        }
        gui::end_child();
        gui::end_popup();
    }
}
