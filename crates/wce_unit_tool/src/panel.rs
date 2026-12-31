//! The Units panel: the units and every other definition of the packs ([`crate::library`]), as pictures of the models, as the game's unit
//! cards or as a list. A click opens a definition, worn by its unit; it can be dragged onto a slot; its menu makes a new one from it.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::{icons, styled, theme};

use super::thumbs::{CELL, Thing, fit};
use super::{Action, UNIT_TOOL_ID, UnitSettings, UnitTool, document, lods, structure};
use crate::library::{Entry, Library, Scope};

/// How the panel shows its entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Look {
    #[default]
    Models,

    /// The game's unit cards: of units only, the rest are models.
    Cards,
    List,
}

/// A card's cell; the game's cards are 64 by about 152.
const CARD: gui::Vec2 = gui::Vec2 { x: 72.0, y: 156.0 };

/// The pictures in an entry's tooltip.
const TIP_PICTURE: f32 = 152.0;

#[derive(Default)]
pub(super) struct Panel {
    filter: String,
    project_only: bool,
}

impl UnitTool {
    fn look(&self) -> Look {
        match self.settings.units_look {
            Look::Cards if self.settings.units_scope != Scope::Units => Look::Models,
            look => look,
        }
    }

    pub(super) fn show_units(&mut self, e: &mut Editor, scope: Scope, look: Look) {
        (self.settings.units_scope, self.settings.units_look) = (scope, look);
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| (s.units_scope, s.units_look) = (scope, look));
    }

    /// `unit_list`: the filter set, and how many entries are listed.
    pub(super) fn filter_units(&mut self, filter: &str) -> Option<usize> {
        filter.clone_into(&mut self.panel.filter);
        let words = self.filter_words();
        Some(self.library.as_ref()?.listed(self.settings.units_scope, &words, self.panel.project_only).count())
    }

    fn filter_words(&self) -> Vec<String> {
        self.panel.filter.split_whitespace().map(str::to_lowercase).collect()
    }

    pub(super) fn draw_units(&mut self, e: &mut Editor) -> Vec<Action> {
        let mut actions = vec![];
        if !gui::begin("Units", None, 0) {
            gui::end();
            return actions;
        }

        self.units_toolbar(e);
        let Some(library) = self.library.clone() else {
            let failed = self.catalog_failed && !self.status.is_empty();
            gui::text_wrapped(if failed { &self.status } else { "Reading the units..." });
            gui::end();
            return actions;
        };

        let (scope, words) = (self.settings.units_scope, self.filter_words());
        let entries: Vec<&Entry> = library.listed(scope, &words, self.panel.project_only).collect();
        self.units_count(e, entries.len());
        if entries.is_empty() {
            self.nothing_listed(e, &library, &words);
        } else if gui::begin_child("##units_entries", v2(0.0, 0.0), 0, 0) {
            match self.look() {
                Look::List => gui::clipped(entries.len(), |k| self.unit_row(e, &library, entries[k], k, &mut actions)),
                look => {
                    let size = if look == Look::Cards { CARD } else { v2(CELL, CELL) };
                    let spacing = gui::item_spacing().x;
                    let across = (((gui::content_region_avail().x + spacing) / (size.x + spacing)) as usize).max(1);
                    gui::clipped(entries.len().div_ceil(across), |line| {
                        for k in line * across..((line + 1) * across).min(entries.len()) {
                            if k % across > 0 {
                                gui::same_line();
                            }

                            self.unit_cell(e, &library, entries[k], k, size, &mut actions);
                        }
                    });
                }
            }

            gui::end_child();
        } else {
            gui::end_child();
        }

        gui::end();
        actions
    }

    /// The filter, the project's own, a new definition; then what is listed.
    fn units_toolbar(&mut self, e: &mut Editor) {
        let button = gui::frame_height();
        gui::set_next_item_width(-2.0 * (button + gui::item_spacing().x));
        let hint = format!("{}  search: name, faction or file", icons::SEARCH);
        gui::input_text("##units_filter", Some(&hint), &mut self.panel.filter, 128, 0);
        gui::same_line();
        let ours = self.panel.project_only;
        if styled::toggle_button(
            "units_ours",
            icons::HARD_DRIVE,
            ours,
            button,
            "Only the definitions of the project: made or changed here.",
        ) {
            self.panel.project_only = !ours;
        }

        if !crate::viewer_only(e.game().key) {
            gui::same_line();
            if styled::toggle_button("units_new", icons::FILE_PLUS, false, button, "A new definition...") {
                self.ask_new_definition(None);
            }
        }
        // Three Kingdoms has no naval units.
        let naval = e.game().key != "three_kingdoms";
        let scopes: Vec<Scope> = Scope::EVERY.into_iter().filter(|s| naval || *s != Scope::Ships).collect();
        let labels: Vec<&str> = scopes.iter().map(|s| s.label()).collect();
        let tips: Vec<&str> = scopes.iter().map(|s| s.tip()).collect();
        let width = gui::content_region_avail().x;
        let widest = labels.iter().map(|l| gui::calc_text_width(l)).fold(0.0, f32::max) + 12.0;
        // In two rows where the names don't fit in one.
        let across = if widest * labels.len() as f32 > width { labels.len().div_ceil(2) } else { labels.len() };
        for from in (0..labels.len()).step_by(across) {
            let row = from..(from + across).min(labels.len());
            let current = scopes[row.clone()].iter().position(|s| *s == self.settings.units_scope);
            let picked = styled::segmented_tips(&format!("units_scope{from}"), &labels[row.clone()], &tips[row], current, width);
            if let Some(k) = picked {
                self.show_units(e, scopes[from + k], self.settings.units_look);
            }
        }
    }

    fn units_count(&mut self, e: &mut Editor, count: usize) {
        let mut looks = vec![
            (Look::Models, icons::LAYOUT_GRID, "Pictures of the models, as they are now."),
            (Look::Cards, icons::ID_CARD, "The game's unit cards."),
            (Look::List, icons::LIST_TREE, "A list."),
        ];
        looks.retain(|(l, ..)| *l != Look::Cards || self.settings.units_scope == Scope::Units);
        gui::align_text_to_frame_padding();
        gui::text_disabled(&format!("{count} {}", if self.settings.units_scope == Scope::Units { "units" } else { "definitions" }));
        let width = looks.len() as f32 * (gui::frame_height() + 8.0);
        gui::same_line_at(gui::window_width() - width - gui::item_spacing().x);
        let icons: Vec<&str> = looks.iter().map(|l| l.1).collect();
        let tips: Vec<&str> = looks.iter().map(|l| l.2).collect();
        let shown = self.look();
        let current = looks.iter().position(|(l, ..)| *l == shown);
        if let Some(k) = styled::segmented_tips("units_look", &icons, &tips, current, width) {
            self.show_units(e, self.settings.units_scope, looks[k].0);
        }
    }

    fn nothing_listed(&mut self, e: &mut Editor, library: &Library, words: &[String]) {
        gui::text_disabled(if self.panel.project_only { "None of the project's own here." } else { "Nothing matches." });
        let elsewhere = library.listed(Scope::All, words, self.panel.project_only).count();
        if self.settings.units_scope != Scope::All && elsewhere > 0 && gui::button(&format!("Show {elsewhere} among all definitions")) {
            self.show_units(e, Scope::All, self.settings.units_look);
        }
    }

    fn is_open(&self, entry: &Entry) -> bool {
        let unit = entry.unit.as_ref().is_none_or(|(unit, _)| *unit == self.unit);
        self.doc != 0 && unit && entry.path == self.preview_path
    }

    fn unit_row(&mut self, e: &mut Editor, library: &Library, entry: &Entry, k: usize, actions: &mut Vec<Action>) {
        let at = gui::cursor_screen_pos();
        let width = gui::content_region_avail().x;
        let clicked = gui::selectable_sized(&format!("##unit{k}"), self.is_open(entry), 0, v2(width, gui::text_line_height()));
        self.entry_item(e, library, entry, k, clicked, actions);
        let dl = gui::window_draw_list();
        dl.push_clip_rect(at, v2(at.x + width, at.y + gui::text_line_height_with_spacing()));
        let ours = library.is_ours(&entry.path);
        let colour = if entry.missing {
            theme::warning()
        } else if ours {
            theme::modified()
        } else {
            theme::text()
        };
        dl.text(v2(at.x + 2.0, at.y), theme::u32(colour), &entry.name);

        // A unit's file, a definition's folder: after the name, as far as there is room.
        let more = if entry.unit.is_some() {
            entry.file().to_owned()
        } else {
            let folder = entry.path.rsplit_once('/').map_or("", |(f, _)| f);
            folder.trim_start_matches("variantmeshes/").trim_start_matches("_variantmodels/").to_owned()
        };
        dl.text(v2(at.x + gui::calc_text_width(&entry.name) + 14.0, at.y), theme::u32(theme::dim()), &more);
        dl.pop_clip_rect();
    }

    fn unit_cell(&mut self, e: &mut Editor, library: &Library, entry: &Entry, k: usize, size: gui::Vec2, actions: &mut Vec<Action>) {
        let at = gui::cursor_screen_pos();
        let open = self.is_open(entry);
        let line = gui::text_line_height_with_spacing();
        let clicked = gui::selectable_sized(&format!("##unit{k}"), open, 0, v2(size.x, size.y + line));
        self.entry_item(e, library, entry, k, clicked, actions);
        let card = (self.look() == Look::Cards).then(|| self.card(e, entry)).flatten();
        let picture = match card {
            Some(card) => Some(card),
            None if entry.missing => None,
            None => self.picture(e, &thing_of(entry), false),
        };
        let dl = gui::window_draw_list();
        let (lo, hi) = (v2(at.x + 2.0, at.y + 2.0), v2(at.x + size.x - 2.0, at.y + size.y - 2.0));
        match picture {
            Some(img) if img.w > 0 && img.h > 0 => {
                // As large as fits, its shape kept.
                let by = ((hi.x - lo.x) / img.w as f32).min((hi.y - lo.y) / img.h as f32);
                let (w, h) = (img.w as f32 * by, img.h as f32 * by);
                let from = v2(lo.x + (hi.x - lo.x - w) * 0.5, lo.y + (hi.y - lo.y - h) * 0.5);
                dl.image(img.id, from, v2(from.x + w, from.y + h), v2(0.0, 0.0), v2(1.0, 1.0), 0xFFFF_FFFF);
            }

            _ => {
                dl.rect_filled(lo, hi, theme::u32(theme::mix(theme::palette_background(), theme::text(), 0.07)), 4.0);
                let (icon, colour) = if entry.missing { (icons::TRIANGLE_ALERT, theme::warning()) } else { (icons::USER, theme::dim()) };
                styled::centred_text(dl, lo, hi, colour, icon);
            }
        }

        // The project's own, and who else changes with it.
        if library.is_ours(&entry.path) {
            dl.text(v2(lo.x + 4.0, lo.y + 2.0), theme::u32(theme::modified()), icons::HARD_DRIVE);
        }

        if entry.unit.is_some() && entry.worn_by > 1 {
            let many = format!("{} {}", icons::USERS, entry.worn_by);
            let from = v2(hi.x - gui::calc_text_width(&many) - 8.0, hi.y - gui::text_line_height() - 4.0);
            dl.rect_filled(from, hi, theme::u32(theme::pill_background()), 4.0);
            dl.text(v2(from.x + 4.0, from.y + 2.0), theme::u32(theme::text()), &many);
        }

        if open {
            dl.rect(lo, hi, theme::u32(theme::palette().highlight), 4.0, 2.0);
        }

        dl.text(v2(at.x + 2.0, at.y + size.y), theme::u32(theme::text()), &fit(&entry.name, size.x - 4.0));
    }

    /// What an entry just drawn does: a click opens it, a drag takes it to a slot, its menu and its tooltip.
    fn entry_item(&mut self, e: &mut Editor, library: &Library, entry: &Entry, k: usize, clicked: bool, actions: &mut Vec<Action>) {
        let hovered = gui::is_item_hovered();
        let open = |unit: Option<(String, String)>| match unit {
            Some((unit, faction)) => Action::OpenUnit(unit, faction),
            None => Action::Open(entry.path.clone()),
        };
        if clicked {
            actions.push(open(entry.unit.clone()));
        }

        if !entry.missing && gui::begin_drag_drop_source() {
            gui::set_drag_drop_payload(structure::FILE_PAYLOAD, &[0]);
            gui::text(&format!("{} {}", icons::LINK_2, entry.file()));
            self.dragging_file = Some(entry.path.clone());
            gui::end_drag_drop_source();
        }

        if gui::begin_popup_context_item(&format!("##unit_menu{k}")) {
            if gui::menu_item(&format!("{}  Open", icons::FOLDER_OPEN), None, false, !entry.missing) {
                actions.push(open(entry.unit.clone()));
            }

            if let Some((unit, _)) = &entry.unit
                && entry.factions.len() > 1
                && gui::begin_menu(&format!("{}  Open as", icons::FLAG))
            {
                for faction in &entry.factions {
                    if gui::menu_item(&format!("{}##{faction}", self.faction_name(faction)), None, false, true) {
                        actions.push(open(Some((unit.clone(), faction.clone()))));
                    }
                }

                gui::end_menu();
            }

            if !crate::viewer_only(e.game().key)
                && gui::menu_item(&format!("{}  New from this...", icons::FILE_PLUS), None, false, !entry.missing)
            {
                self.ask_new_definition(Some(&entry.path));
            }

            gui::separator();

            // Opened too, or there would be nothing to look at.
            if lods::menu_item(!entry.missing) {
                actions.push(open(entry.unit.clone()));
                actions.push(Action::Lods(Self::models_of_definition(e, &entry.path)));
            }

            gui::end_popup();
        } else if hovered {
            self.entry_tooltip(e, library, entry);
        }
    }

    /// The model and the unit's card side by side, and what it is.
    fn entry_tooltip(&mut self, e: &mut Editor, library: &Library, entry: &Entry) {
        let model = if entry.missing { None } else { self.picture(e, &thing_of(entry), true) };
        let card = self.card(e, entry);
        if !gui::begin_tooltip() {
            return;
        }

        if let Some(img) = model {
            gui::image(img.id, v2(TIP_PICTURE, TIP_PICTURE));
        }

        if let Some(img) = card.filter(|c| c.h > 0) {
            if model.is_some() {
                gui::same_line();
            }

            gui::image(img.id, v2(TIP_PICTURE * img.w as f32 / img.h as f32, TIP_PICTURE));
        }

        gui::text(&entry.name);
        if let Some((unit, _)) = &entry.unit {
            gui::text_disabled(unit);
        }

        gui::text_disabled(entry.path.trim_start_matches("variantmeshes/"));
        if entry.missing {
            gui::text_colored(theme::warning(), "This file is in no pack.");
        } else if entry.worn_by > 1 {
            gui::text(&format!("Worn by {} units: a change shows on all of them.", entry.worn_by));
        }

        if library.is_ours(&entry.path) {
            gui::text_colored(theme::modified(), "The project's own.");
        }

        gui::end_tooltip();
    }

    fn card(&mut self, e: &mut Editor, entry: &Entry) -> Option<wce_editor::images::ImageRef> {
        if entry.card.is_empty() { None } else { self.card_image(e, &entry.card) }
    }

    /// A unit card of the packs, once read.
    pub(super) fn card_image(&mut self, e: &mut Editor, path: &str) -> Option<wce_editor::images::ImageRef> {
        if self.cards.is_none() {
            let files: Arc<dyn wce_vfs::files::Files> = e.vfs().cloned()?;
            self.cards = Some(wce_editor::unit_cards::Cards::new(files));
        }

        self.cards.as_mut()?.get(&mut e.images, path)
    }

    /// A faction for reading: its name on the screen, else its key.
    pub(super) fn faction_name(&self, key: &str) -> String {
        if key.is_empty() {
            return "Any faction".to_owned();
        }

        self.names.factions.get(key).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| key.to_owned())
    }

    /// Who is shown in the open definition, for reading: the unit and its faction, or the ship. None: nobody wears it.
    pub(super) fn wearer(&self) -> Option<(String, String)> {
        if self.ship.on {
            return self.ship.unit.as_ref().filter(|_| !self.ship.guessed).map(|u| (self.unit_name(u), String::new()));
        }

        let known = !self.unit.is_empty() && !self.worn_how.is_empty() && !self.worn_how.starts_with("alone");
        known.then(|| (self.unit_name(&self.unit), self.faction_name(&self.faction)))
    }

    pub(super) fn unit_name(&self, key: &str) -> String {
        self.names.units.get(key).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| key.to_owned())
    }

    /// The definition in the Structure panel, so that a new one can start from it.
    pub(super) fn open_path(e: &mut Editor) -> Option<String> {
        document(e).map(|d| d.source().vfs_path.clone()).filter(|p| !p.is_empty())
    }
}

fn thing_of(entry: &Entry) -> Thing {
    match &entry.unit {
        Some((unit, faction)) => Thing::Unit { unit: unit.clone(), faction: faction.clone() },
        None => Thing::Shown(entry.path.clone()),
    }
}
