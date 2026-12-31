//! The panels of the campaign start's settlements (`settlements`): the Campaign page's list, and the Inspector's page of the selected one.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, matches};
use wce_editor::{gui, icons, styled, theme};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_lords::Estate;
use wce_terrain::campaign_settlements::{Number, Slot, TableSettlement};
use wce_terrain_io::attila::lands::Lands;
use wce_terrain_io::attila::places::Places;

use crate::armies::{Armies, Lists, Shown};
use crate::armies_ui::{ANY, LIST_HEIGHT, faction_items, picker};
use crate::picker::list_height;
use crate::provinces::{Named, provinces_of, settlements_of};
use crate::settlements::{Settlements, Table};

const NOBODY: &str = "Nobody (abandoned)";
const NOTHING: &str = "Nothing";

/// What the panels keep between frames.
#[derive(Default)]
pub struct UiState {
    list_filter: String,
    list_faction: String,

    /// The slider being dragged and its value: one edit when let go.
    sliding: Option<(Slider, i32)>,

    /// The name being written, of which of the region's: one edit when it is left.
    naming: Option<(String, Named, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Slider {
    Number(Number),
    Religion(String),
}

/// An edit asked for in the panel, done once it is drawn.
enum Act {
    Owner(String),
    Capital,
    Build(Slot, String),
    Convert,
    Template(&'static str, String),
    Slide(Slider, i32),
    Rename(Named, String),
    Province(String),
    NewProvince,

    /// To whom (empty: its owner's leader).
    Estate(Estate, String),

    /// Its land to this region.
    Delete(String),
}

pub fn number_name(n: Number) -> &'static str {
    match n {
        Number::PublicOrder => "Public order",
        Number::Growth => "Growth",
        Number::Fertility => "Fertility",
        Number::Wealth => "Wealth",
        Number::Slaves => "Slaves",
    }
}

fn number_tip(n: Number) -> &'static str {
    match n {
        Number::PublicOrder => "At the start. A province's is the sum of its owner's settlements'",
        Number::Growth => "Points to develop its settlements with. A province's are the sum of its owner's settlements'",
        Number::Fertility => "A province's is the sum of its settlements'",
        Number::Wealth => "The town's wealth",
        Number::Slaves => "The slaves it starts with",
    }
}

impl Settlements {
    /// The list of the start's settlements.
    pub fn draw_list(&mut self, e: &mut Editor, doc: DocumentId, shown: &Shown, lists: &Lists) {
        let Some(table) = self.table(e, doc) else { return };
        self.poll_estates(e, false);
        if self.loading() {
            gui::text_disabled("Reading the game's buildings...");
        }

        self.new_button(e, doc, shown, lists);
        gui::separator_text(&format!("{} in the start", table.all.len()));
        let row = styled::row("Faction", "Whose are listed");
        let items = || {
            let mut items = faction_items(shown, lists);
            items.insert(0, Item { key: String::new(), name: ANY.to_owned() });
            items
        };
        let of = shown.factions.get(&self.ui.list_faction).map_or(ANY.to_owned(), |k| format!("{}  {k}", lists.game.faction_name(k)));
        if let Some(f) = picker(&mut self.filters, "settlements_faction", &of, items, row.width) {
            self.ui.list_faction = f;
        }
        gui::set_next_item_width(-1.0);
        gui::input_text("##settlements_filter", Some("filter: a settlement, a province, a faction..."), &mut self.ui.list_filter, 128, 0);

        let lands = self.lands(e, doc);
        let words: Vec<String> = self.ui.list_filter.split_whitespace().map(str::to_lowercase).collect();
        let label = |s: &TableSettlement| {
            let owner = shown.factions.get(&s.owner).map_or(NOBODY.to_owned(), |k| lists.game.faction_name(k));
            let province = lands.province_of(&s.region).map_or(String::new(), |p| format!(" ({})", lands.province(p)));
            let star = if s.capital { format!("  {}", icons::STAR) } else { String::new() };
            format!("{}  {}{province}: {owner}{star}", icons::CASTLE, lands.region(&s.region))
        };
        let mut found: Vec<(&TableSettlement, String)> = table
            .all
            .iter()
            .filter(|s| !shown.factions.contains_key(&self.ui.list_faction) || s.owner == self.ui.list_faction)
            .map(|s| (s, label(s)))
            .filter(|(s, label)| matches(&format!("{label} {}", s.region), &words))
            .collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        let mut clicked = None;
        if gui::begin_child("##settlements_list", gui::v2(0.0, list_height(LIST_HEIGHT, 0.0)), 1, 0) {
            if found.is_empty() {
                gui::text_disabled("Nothing matches");
            }
            gui::clipped(found.len(), |k| {
                let (s, label) = &found[k];
                if gui::selectable(&format!("{label}##{}", s.region), self.selected.as_ref() == Some(&s.region), 0) {
                    clicked = Some(s.region.clone());
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip("Click: select it and look at it");
                }
            });
        }
        gui::end_child();
        if clicked.is_some() {
            self.look_at.clone_from(&clicked);
            self.selected = clicked;
        }
    }

    /// The Inspector's page of the selected settlement. Whether there is one.
    pub fn inspect(&mut self, e: &mut Editor, doc: DocumentId, shown: &Arc<Shown>, lists: &Lists, places: Option<&Places>) -> bool {
        let Some(table) = self.table(e, doc) else { return false };
        // A name left by selecting another settlement is written all the same.
        if let Some((region, what, name)) = self.ui.naming.take_if(|(r, _, _)| self.selected.as_ref() != Some(r)) {
            let said = self.rename(e, doc, &region, what, &name);
            Armies::say(e, said);
        }
        let Some(s) = self.selected.as_ref().and_then(|r| table.of(r)).cloned() else { return false };
        self.poll_estates(e, false);
        let lands = self.lands(e, doc);
        let province = lands.province_of(&s.region).map_or("no province".to_owned(), |p| lands.province(p));
        let title = format!("{}  {}", icons::CASTLE, lands.settlement(&s.region, &s.region_id));
        if styled::inspector_header(&title, &format!("Settlement in {province}, as the campaign starts. {}", s.region)) {
            self.selected = None;
            return true;
        }

        let mut acts = vec![];
        self.owner_rows(shown, lists, &s, &mut acts);
        self.towns.draw();
        self.borders.draw(e, doc, &mut self.filters, &lands, &s.region);
        if lands.is_read() {
            self.land_rows(&table, &lands, &s, &mut acts);
        }
        if self.loading() || places.is_none() {
            gui::text_disabled("Reading the game's buildings...");
        } else if let Some(places) = places {
            self.building_rows(&table, shown, &s, places, &mut acts);
        }
        let land = if shown.lords { self.land(e, doc) } else { None };
        if let Some(land) = &land
            && let Some((estate, to)) = Self::estate_rows(&mut self.filters, e, doc, land, shown, lists, &s)
        {
            acts.push(Act::Estate(estate, to));
        }
        self.religion_rows(&s, &mut acts);
        acts.extend(self.delete_rows(e, doc, &lands, &s.region).map(Act::Delete));

        for act in acts {
            let (region, wait) = (s.region.as_str(), || "the map's places are still being read".to_owned());
            let said = match act {
                Act::Owner(f) => places.ok_or_else(wait).and_then(|p| self.give(e, doc, shown, p, region, &f)),
                Act::Capital => self.make_capital(e, doc, region),
                Act::Build(slot, b) => places.ok_or_else(wait).and_then(|p| self.build(e, doc, shown, p, region, slot, &b)),
                Act::Convert => self.convert(e, doc, shown, region),
                Act::Template(kind, t) => self.set_template(e, doc, shown, region, kind, &t),
                Act::Slide(Slider::Number(n), v) => self.set_number(e, doc, region, n, v),
                Act::Slide(Slider::Religion(r), v) => self.set_religion(e, doc, region, &r, v.max(0) as u32),
                Act::Rename(what, name) => self.rename(e, doc, region, what, &name),
                Act::Province(p) => self.move_to_province(e, doc, region, &p),
                Act::Delete(heir) => places.ok_or_else(wait).and_then(|p| self.delete(e, doc, p, region, &heir)),
                Act::Estate(estate, to) => {
                    land.as_ref().ok_or_else(wait).and_then(|land| crate::lords::give_estate(e, doc, land, &estate, &to))
                }
                Act::NewProvince => self.make_province(e, doc, region, ""),
            };
            if said.as_ref().map_or(true, |m| !m.is_empty()) {
                Armies::say(e, said);
            }
        }
        true
    }

    /// A slider that edits once, when it is let go.
    fn slider(&mut self, id: &str, which: Slider, now: i32, (least, most): (i32, i32), acts: &mut Vec<Act>) {
        let mut v = self.ui.sliding.as_ref().filter(|(s, _)| *s == which).map_or(now, |s| s.1);
        if gui::slider_int(&format!("##{id}"), &mut v, least, most) {
            self.ui.sliding = Some((which.clone(), v));
        }
        if !gui::is_item_active()
            && let Some((s, v)) = self.ui.sliding.take_if(|(s, _)| *s == which)
        {
            acts.push(Act::Slide(s, v));
        }
    }

    fn owner_rows(&mut self, shown: &Shown, lists: &Lists, s: &TableSettlement, acts: &mut Vec<Act>) {
        let row = styled::inspector_row("Owner", "Those of its old owner's who start in it start beside it instead. Nobody's is in ruins");
        let name = shown.factions.get(&s.owner).map_or(NOBODY.to_owned(), |k| format!("{}  {k}", lists.game.faction_name(k)));
        let items = || {
            let mut items = faction_items(shown, lists);
            items.insert(0, Item { key: String::new(), name: NOBODY.to_owned() });
            items
        };
        let button = gui::button_width(icons::STAR) + gui::item_spacing().x;
        if let Some(f) = picker(&mut self.filters, "settlement_owner", &name, items, row.width - button)
            && f != s.owner
        {
            acts.push(Act::Owner(f));
        }
        gui::same_line();
        let tip = if s.capital { "Its faction's capital" } else { "Make it its faction's capital" };
        if styled::icon_button_enabled(icons::STAR, "make_capital", !s.capital && !s.owner.is_empty(), tip) {
            acts.push(Act::Capital);
        }

        for (n, now) in Number::ALL.into_iter().zip(s.numbers) {
            styled::inspector_row(number_name(n), number_tip(n));
            gui::set_next_item_width(-1.0);
            let (least, most) = n.range();
            self.slider(number_name(n), Slider::Number(n), now, (least.min(now), most.max(now)), acts);
        }
    }

    /// What it, its region and its province are called, and which province it is in.
    fn land_rows(&mut self, table: &Table, lands: &Lands, s: &TableSettlement, acts: &mut Vec<Act>) {
        const GAMES: &str = "Empty: the game's own. In every language: a mod's text has none of its own";
        gui::separator_text("Name and province");
        self.name_row(
            "Name",
            &format!("The settlement's, and its region's while both are the same. {GAMES}"),
            Named::Settlement,
            lands,
            s,
            acts,
        );
        self.name_row("Region", &format!("{GAMES}\n{}", s.region), Named::Region, lands, s, acts);

        let now = lands.province_of(&s.region).unwrap_or_default();
        let name = |key: &str| format!("{}  {key}", lands.province(key));
        let tip = format!("The one its region is in: of 1 to {} regions, one of them its main town", lands.most_regions());
        let row = styled::inspector_row("Province", &tip);
        let button = gui::button_width(icons::PLUS) + gui::item_spacing().x;
        let provinces = provinces_of(table, lands);
        let items = || {
            let mut items: Vec<Item> = provinces.keys().map(|k| Item { key: k.clone(), name: name(k) }).collect();
            items.sort_by(|a, b| a.name.cmp(&b.name));
            items
        };
        if let Some(p) = picker(&mut self.filters, "settlement_province", &name(now), items, row.width - button)
            && p != now
        {
            acts.push(Act::Province(p));
        }
        gui::same_line();
        let alone = provinces.get(now) == Some(&1);
        let tip = if alone { "It is alone in its province already" } else { "Make a new province of it, called as it is: rename it below" };
        if styled::icon_button_enabled(icons::PLUS, "new_province", !alone, tip) {
            acts.push(Act::NewProvince);
        }
        self.name_row("Its name", &format!("The province's. {GAMES}\n{now}"), Named::Province, lands, s, acts);

        let others: Vec<String> = settlements_of(table, lands, now)
            .into_iter()
            .filter(|o| o.region != s.region)
            .map(|o| match self.estates.is_major(&o.main) {
                true => format!("{} (main town)", lands.region(&o.region)),
                false => lands.region(&o.region),
            })
            .collect();
        if !others.is_empty() {
            gui::text_wrapped(&format!("With {}", others.join(", ")));
        }
    }

    /// A name that is edited once, when its field is left.
    fn name_row(&mut self, label: &str, tip: &str, what: Named, lands: &Lands, s: &TableSettlement, acts: &mut Vec<Act>) {
        let row = styled::inspector_row(label, tip);
        let now = match what {
            Named::Settlement => lands.settlement(&s.region, &s.region_id),
            Named::Region => lands.region(&s.region),
            Named::Province => lands.province_of(&s.region).map_or(String::new(), |p| lands.province(p)),
        };
        let mine = |(region, w, _): &&mut (String, Named, String)| *region == s.region && *w == what;
        let mut text = self.ui.naming.as_mut().filter(mine).map_or_else(|| now.clone(), |n| n.2.clone());
        gui::set_next_item_width(row.width);
        if gui::input_text(&format!("##name_{label}"), None, &mut text, 128, 0) {
            self.ui.naming = Some((s.region.clone(), what, text));
        }
        if !gui::is_item_active()
            && let Some((_, _, text)) = self.ui.naming.take_if(|n| mine(&n))
            && text != now
        {
            acts.push(Act::Rename(what, text));
        }
    }

    fn building_rows(&mut self, table: &Table, shown: &Shown, s: &TableSettlement, places: &Places, acts: &mut Vec<Act>) {
        let estates = self.estates.clone();
        let builder = table.builder(shown, s);
        let foreign = self.foreign(table, shown, s);
        let (port, others) = places.slot_counts(&s.region);
        gui::separator_text("Buildings");
        let abandoned = s.owner.is_empty();
        if abandoned {
            gui::text_wrapped("In ruins: give it to a faction to build in it.");
        }
        let others = if abandoned { 0 } else { others };

        let slots = std::iter::once((Slot::Main, "Settlement".to_owned()))
            .chain(port.then(|| (Slot::Port, "Port".to_owned())))
            .chain((0..others.min(s.others.len())).map(|i| (Slot::Other(i), format!("Slot {}", i + 1))));
        for (slot, label) in slots {
            let key = s.building(slot);
            let row = styled::inspector_row(&label, if key.is_empty() { "" } else { key });
            let template = s.templates.get(slot.kind()).map_or("", String::as_str);
            let wrong = foreign.contains(&slot);
            // Many buildings share a name: the key tells them apart.
            let name = |key: &str| match estates.name(key) {
                name if name == key => name,
                name => format!("{name}  {key}"),
            };
            let now = if key.is_empty() { NOTHING.to_owned() } else { name(key) };
            let items = || {
                let none = (slot != Slot::Main && !abandoned).then(|| Item { key: String::new(), name: NOTHING.to_owned() });
                let theirs = if abandoned { estates.ruins(template) } else { estates.for_slot(builder, template) };
                let has = theirs.into_iter().map(|b| Item { key: b.key.clone(), name: name(&b.key) });
                none.into_iter().chain(has).collect()
            };
            if wrong {
                let c = theme::warning();
                gui::push_style_color(gui::COL_TEXT, gui::v4(c[0], c[1], c[2], c[3]));
            }
            let picked = picker(&mut self.filters, &format!("settlement_slot_{label}"), &now, items, row.width);
            if wrong {
                gui::pop_style_color(1);
                if gui::is_item_hovered() {
                    gui::set_tooltip("Its owner can't build this one: it keeps it until it converts it");
                }
            }
            if let Some(b) = picked
                && b != key
            {
                acts.push(Act::Build(slot, b));
            }
        }
        if !foreign.is_empty() {
            let tip = "The buildings its owner can't build become its own of the same kind and level, or go";
            if styled::wide_button("Make them its owner's", gui::content_region_avail().x, true, tip) {
                acts.push(Act::Convert);
            }
        }

        // What the slots are for: a resource's take its mines.
        for (kind, label) in [("secondary", "Slots for"), ("port", "Port for")] {
            if kind == "port" && !port {
                continue;
            }
            let Some(used) = table.templates.get(kind) else { continue };
            let name = |k: &str, resource: &str| if resource.is_empty() { k.to_owned() } else { format!("{resource}  {k}") };
            let templates = estates.templates_like(used);
            let now = s.templates.get(kind).cloned().unwrap_or_default();
            let shown = templates.iter().find(|(k, _)| *k == now).map_or(NOTHING.to_owned(), |(k, r)| name(k, r));
            let row = styled::inspector_row(label, "What they can have built: any of the campaign's kinds, a resource's among them");
            let items = || templates.iter().map(|(k, r)| Item { key: k.clone(), name: name(k, r) }).collect();
            if let Some(t) = picker(&mut self.filters, &format!("settlement_template_{kind}"), &shown, items, row.width)
                && t != now
            {
                acts.push(Act::Template(kind, t));
            }
        }
    }

    fn religion_rows(&mut self, s: &TableSettlement, acts: &mut Vec<Act>) {
        let estates = self.estates.clone();
        let sum: u32 = s.religions.iter().map(|r| r.1).sum();
        gui::separator_text(&if sum == 100 { "Religion".to_owned() } else { format!("Religion: {sum} %, scaled to 100") });
        let button = gui::button_width(icons::X) + gui::item_spacing().x;
        for (key, percent) in &s.religions {
            let row = styled::inspector_row(&estates.religion(key), key);
            gui::set_next_item_width(row.width - button);
            self.slider(key, Slider::Religion(key.clone()), *percent as i32, (0, 100), acts);
            gui::same_line();
            if styled::icon_button(icons::X, &format!("no_{key}"), "None of it") {
                acts.push(Act::Slide(Slider::Religion(key.clone()), 0));
            }
        }
        let rest = || {
            let others = estates.religions.iter().filter(|(k, _)| !s.religions.iter().any(|r| r.0 == *k));
            others.map(|(k, n)| Item { key: k.clone(), name: format!("{n}  {k}") }).collect()
        };
        let width = gui::content_region_avail().x;
        if let Some(r) = picker(&mut self.filters, "settlement_religion", "Add a religion", rest, width) {
            acts.push(Act::Slide(Slider::Religion(r), 10));
        }
    }
}
