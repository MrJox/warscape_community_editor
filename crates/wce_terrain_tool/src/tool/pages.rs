//! The Terrain panel's pages, and what the keys do on the map. The left button selects on all of them, unless a chip of the mode strip
//! gave it to a sculpt brush or to the tiles (`tiles.rs`); Esc takes it back.

use wce_tool_ui::SculptBrush;

use super::*;

/// The panel's pages, in the order they are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    /// A campaign's start: its armies, navies and agents.
    Campaign,

    /// Checking and building the map. It edits nothing under the mouse.
    #[default]
    Export,
}

const PAGES: [(Page, &str, &str, &str); 2] = [
    (Page::Campaign, icons::SWORDS, "Campaign", "How the campaign starts: its armies, navies, agents and settlements"),
    (Page::Export, icons::UPLOAD, "Export", "Check the map, build its files, launch it in the game"),
];

impl TerrainTool {
    pub(super) fn campaign_shown(&self, e: &Editor) -> bool {
        e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| map_kind(&d.name).0 == MapKind::Campaign)
    }

    /// The page a map opens at.
    fn home(&self, e: &Editor) -> Page {
        if self.campaign_shown(e) { Page::Campaign } else { Page::Export }
    }

    pub(crate) fn go_home(&mut self, e: &Editor) {
        self.set_page(self.home(e));
    }

    /// Shows a page, where the left button selects.
    pub(crate) fn set_page(&mut self, page: Page) {
        self.page = page;
        self.armies.stop();
        self.settlements.borders.stop();
        self.settlements.making.stop();
        // The figures are picked wherever the left button is no brush's.
        self.armies.on = true;
        self.paint.on = false;
        self.terry.mode = crate::terry_view::Mode::Select;
        self.trees.act = crate::trees::Act::Select;
        self.stop_tiles();
    }

    /// The left button selects again, and nothing of the start's is being placed.
    pub(crate) fn leave_brush(&mut self) {
        if self.selects() {
            // (What is made from the Create panel goes on.)
            self.armies.stop();
            self.settlements.borders.stop();
            self.settlements.making.stop();
        } else {
            self.set_page(self.page);
        }
    }

    /// Another map is shown: its first page.
    pub(super) fn follow_page(&mut self, e: &mut Editor) {
        if self.page_of != self.shown {
            self.page_of = self.shown;
            self.go_home(e);
            e.pending_focus = Some("Terrain".to_owned());
        }
    }

    /// Something is on its way to being placed, or a brush is on.
    pub(super) fn in_mode(&self) -> bool {
        self.others_take_the_button() || self.paint.on || self.tiles.is_some() && self.shown != 0
    }

    /// Esc: stops what is being placed, then leaves the brush.
    fn cancel(&mut self, e: &mut Editor) {
        if self.armies.placing || self.armies.dragging() {
            self.armies.stop();
            self.figures.moved = None;
        } else if self.settlements.borders.on {
            self.settlements.borders.stop();
        } else if self.settlements.making.placing {
            self.settlements.making.stop();
        } else if self.explicit.placing {
            self.explicit.placing = false;
        } else if self.trees.claims() || self.terry.claims_left_button() {
            self.stop_making(e);
        } else if self.in_mode() {
            self.leave_brush();
        } else {
            (self.armies.selected, self.settlements.selected, self.factions.selected) = (None, None, None);
            e.selection.clear();
        }
    }

    pub(super) fn handle_keys(&mut self, e: &mut Editor) {
        use wce_editor::shortcuts::pressed;
        // (An Escape closes the list or question that was open, before this: it is no cancel too.)
        let popup = std::mem::replace(&mut self.popup_open, gui::is_any_popup_open());
        if self.shown == 0 || gui::io().WantTextInput {
            return;
        }
        if !popup && pressed("terrain.cancel", false) {
            if std::mem::take(&mut self.box_select).armed {
                return;
            }
            self.cancel(e);
        }
        for b in SculptBrush::ALL {
            if pressed(super::paint::sculpt_key(b), false) {
                self.pick_sculpt(e, b);
            }
        }
        if self.making().is_some() {
            if pressed("terrain.turn_placing", false) {
                self.turn_making(1);
            }
            if pressed("terrain.turn_placing_back", false) {
                self.turn_making(-1);
            }
        }
        if e.viewport.hovered && !gui::is_mouse_down(1) && pressed("terrain.quick_add", false) {
            self.create.list.request_quick_add();
        }
        if self.selects() && pressed("terrain.box_select", false) && !self.claims_left_button(e) {
            self.box_select.arm();
            e.status("box select: drag a rectangle (Shift adds, Ctrl takes away; Esc cancels)", false);
        }
        if self.selects() && !e.selection.is_empty() {
            let said = if pressed("terrain.delete", false) {
                crate::picked::delete_selected(e, self.shown)
            } else if pressed("terrain.duplicate", false) {
                crate::picked::duplicate_selected(e, self.shown)
            } else {
                return;
            };
            crate::armies::Armies::say(e, said);
            return;
        }
        if !self.armies.on {
            return;
        }
        let places = self.figures.places();
        if let Some(region) = self.settlements.selected.clone().filter(|_| self.armies.selected.is_none()) {
            if pressed("terrain.delete", false)
                && let Some((places, heir)) = places.zip(self.settlements.heir(e, self.shown, &region))
            {
                let said = self.settlements.delete(e, self.shown, &places, &region, &heir);
                crate::armies::Armies::say(e, said);
            }
            return;
        }
        let Some(id) = self.armies.selected.clone() else { return };
        let said = if pressed("terrain.delete", false) {
            self.armies.delete(e, self.shown, &id)
        } else if pressed("terrain.duplicate", false)
            && let Some(places) = &places
        {
            self.armies.duplicate(e, self.shown, places, &id)
        } else {
            return;
        };
        crate::armies::Armies::say(e, said);
    }

    /// The mode strip's chips: what takes the left button from selecting. Whether one of them is on.
    pub(super) fn draw_page_chips(&mut self, e: &mut Editor) -> bool {
        if self.shown == 0 {
            return false;
        }
        gui::separator();
        self.draw_sculpt_chip(e);
        self.draw_tile_chips(e);
        self.in_mode()
    }

    pub(super) fn draw_map_panel(&mut self, e: &mut Editor) {
        if !gui::begin("Terrain", None, 0) {
            gui::end();
            return;
        }

        self.maps.refresh(e, false);
        self.maps.follow(self.shown, e.docs.find_as::<MapDocument>(self.shown));
        let button = gui::calc_text_size("Open").x + 24.0;
        self.maps.draw((gui::content_region_avail().x - button - 8.0).max(80.0));
        gui::same_line();
        let chosen = self.maps.chosen().filter(|_| self.worker.is_none());
        const OPEN_TIP: &str =
            "Opens the map chosen. A battle map of the game's packs is made into a project first; asked about when there is one already.";
        if styled::wide_button("Open", button, chosen.is_some(), OPEN_TIP)
            && let Some((name, origin)) = chosen
        {
            self.open_or_ask(e, &name, &origin);
        }

        if let Some(note) = self.maps.empty_note() {
            gui::push_text_wrap_pos(0.0);
            gui::text_disabled(note);
            gui::pop_text_wrap_pos();
        }

        // What the workers are doing, and for how long (opening the kit's campaign map takes over a minute).
        let warning = theme::palette().warning;
        if !self.busy.is_empty() {
            let secs = self.busy_since.map_or(0, |t| t.elapsed().as_secs());
            gui::text_colored(warning, &format!("{}... {secs} s", self.busy));
        }
        if let Some(t) = self.refill.elapsed() {
            gui::text_colored(warning, &format!("filling the map with tiles again... {t:.0} s"));
        }
        if let Some(j) = &self.export {
            gui::text_colored(warning, &format!("exporting {}... {:.0} s", j.map, j.started.elapsed().as_secs_f64()));
        }

        if self.shown == 0 {
            if self.busy.is_empty() {
                gui::text_wrapped(if self.status.is_empty() { "Choose a map and open it." } else { &self.status });
            }
            gui::end();
            return;
        }

        self.draw_page_buttons(e);
        match self.page {
            Page::Campaign => {
                let busy = !self.busy.is_empty();
                self.armies.draw_section(e, self.shown, &mut self.settlements, &mut self.factions, busy);
            }
            Page::Export => {
                self.draw_battle_towns(e);
                self.draw_beds(e);
                self.draw_battle_areas(e);
                self.draw_checks(e);
                self.draw_export(e);
            }
        }
        gui::end();
    }

    fn draw_page_buttons(&mut self, e: &Editor) {
        // The Campaign page is a campaign map's.
        if !self.campaign_shown(e) {
            return;
        }
        let pages = PAGES;
        let mut picked = None;
        let labels: Vec<String> = pages.iter().map(|p| format!("{}  {}", p.1, p.2)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let tips: Vec<&str> = pages.iter().map(|p| p.3).collect();
        let at = pages.iter().position(|p| p.0 == self.page);
        if let Some(i) = styled::segmented_tips("terrain_pages", &labels, &tips, at, gui::content_region_avail().x) {
            picked = Some(pages[i].0);
        }
        if let Some(page) = picked {
            self.set_page(page);
        }
        gui::separator();
    }
}

pub(super) const SHORTCUTS: &[wce_editor::shortcuts::Action] = {
    use wce_editor::shortcuts::{Action, Scope};
    const fn brush(id: &'static str, label: &'static str) -> Action {
        Action { id, scope: Scope::Tool("terrain"), group: "Terrain: brushes", label, defaults: &[], held: false }
    }
    const fn a(id: &'static str, label: &'static str, defaults: &'static [&'static str]) -> Action {
        Action { id, scope: Scope::Tool("terrain"), group: "Terrain", label, defaults, held: false }
    }
    &[
        a("terrain.cancel", "Cancel: stop placing, or leave the brush", &["Escape"]),
        a("terrain.box_select", "Box select (a drag that starts on nothing does too)", &["B"]),
        a("terrain.delete", "Delete what is selected: an army or agent, a settlement, props, trees", &["Delete"]),
        a("terrain.rename", "Rename (Scene panel)", &["F2"]),
        a("terrain.quick_add", "Quick add: search what can be made", &["Space"]),
        a("terrain.turn_placing", "Turn what is placed", &["R"]),
        a("terrain.turn_placing_back", "Turn what is placed back", &["Shift+R"]),
        a("terrain.duplicate", "Duplicate what is selected: an army or agent, props, trees", &["Ctrl+D"]),
        Action {
            id: super::paint::EYEDROPPER,
            scope: Scope::Tool("terrain"),
            group: "Terrain",
            label: "Eyedropper: hold it and click with a sculpt brush (Flatten takes the height there)",
            defaults: &["I"],
            held: true,
        },
        // No keys until one is set.
        brush("terrain.brush.raise", "Sculpt: Raise (again: back to selecting)"),
        brush("terrain.brush.lower", "Sculpt: Lower"),
        brush("terrain.brush.smooth", "Sculpt: Smooth"),
        brush("terrain.brush.flatten", "Sculpt: Flatten"),
        brush("terrain.brush.level", "Sculpt: Level"),
        brush("terrain.brush.noise", "Sculpt: Noise"),
        brush("terrain.brush.stamp", "Sculpt: Stamp"),
        brush("terrain.brush.terrace", "Sculpt: Terrace"),
        brush("terrain.brush.pinch", "Sculpt: Pinch"),
    ]
};
