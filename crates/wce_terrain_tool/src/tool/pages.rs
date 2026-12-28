//! The Terrain panel's pages. A page is also what the left button does over the map (its brush, its figures), so there is nothing else to
//! switch on: choosing the page is enough, and Esc goes back to the first one.

use wce_tool_ui::SculptBrush;

use super::*;

/// The panel's pages, in the order they are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    /// A campaign's start: its armies, navies and agents.
    Campaign,
    Tiles,

    /// What is drawn, and what the map has. It edits nothing.
    #[default]
    View,
    Export,
}

const PAGES: [(Page, &str, &str, &str); 4] = [
    (Page::Campaign, icons::SWORDS, "Campaign", "How the campaign starts: its armies, navies, agents and settlements"),
    (Page::Tiles, icons::GRID_3X3, "Tiles", "The map's tiles: painted by kind, or placed one by one"),
    (Page::View, icons::EYE, "View", "Season, weather, borders, how far things are drawn"),
    (Page::Export, icons::UPLOAD, "Export", "Check the map, build its files, launch it in the game"),
];

/// How the Tiles page edits them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TilesBy {
    #[default]
    Paint,
    Place,

    /// The placements of a map that has only its built form (Rome 2's).
    Built,
}

impl TerrainTool {
    fn campaign_shown(&self, e: &Editor) -> bool {
        e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| map_kind(&d.name).0 == MapKind::Campaign)
    }

    /// The page a map opens at, and Esc goes back to: what is picked there turns nothing under the mouse into a stroke.
    fn home(&self, e: &Editor) -> Page {
        if self.campaign_shown(e) { Page::Campaign } else { Page::View }
    }

    pub(crate) fn go_home(&mut self, e: &Editor) {
        self.set_page(self.home(e));
    }

    /// Shows a page: the left button is its own from now on.
    pub(crate) fn set_page(&mut self, page: Page) {
        self.page = page;
        self.armies.stop();
        self.settlements.borders.stop();
        self.settlements.making.stop();
        // The figures are picked wherever the left button is no other page's.
        self.armies.on = matches!(page, Page::Campaign | Page::View | Page::Export);
        self.paint.on = false;
        self.terry.mode = crate::terry_view::Mode::Select;
        self.trees.act = crate::trees::Act::Select;
        self.set_tiles_by(self.tiles_by);
    }

    /// Off the pages whose brush has the left button, and nothing of the start's being placed.
    pub(crate) fn leave_brush(&mut self, e: &Editor) {
        if self.paint.on {
            self.set_page(self.page);
        } else if self.selects() {
            self.armies.stop();
            self.settlements.borders.stop();
            self.settlements.making.stop();
        } else {
            self.go_home(e);
        }
    }

    fn set_tiles_by(&mut self, by: TilesBy) {
        self.tiles_by = by;
        let on = self.page == Page::Tiles;
        self.cells.on = on && by == TilesBy::Paint;
        self.explicit.placing = false;
        self.placements.mode = if on && by == TilesBy::Built { crate::placements::Mode::Select } else { crate::placements::Mode::Off };
    }

    /// Another map is shown: its first page.
    pub(super) fn follow_page(&mut self, e: &mut Editor) {
        if self.page_of != self.shown {
            self.page_of = self.shown;
            self.go_home(e);
            e.pending_focus = Some("Terrain".to_owned());
        }
    }

    /// Something is on its way to being placed, or a page's brush is on.
    pub(super) fn in_mode(&self) -> bool {
        self.armies.placing
            || self.settlements.borders.on
            || self.settlements.making.placing
            || self.explicit.placing
            || self.terry.claims_left_button()
            || self.trees.claims()
            || self.paint.on
            || self.page == Page::Tiles && self.shown != 0
    }

    /// Esc: stops what is being placed, then leaves the page's brush.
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
            self.leave_brush(e);
        } else {
            (self.armies.selected, self.settlements.selected, self.factions.selected) = (None, None, None);
            e.selection.clear();
        }
    }

    pub(super) fn handle_keys(&mut self, e: &mut Editor) {
        use wce_editor::shortcuts::pressed;
        if self.shown == 0 || gui::io().WantTextInput {
            return;
        }
        if pressed("terrain.cancel", false) {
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

    /// The mode strip's chips: the pages that take the left button. Whether one of them is on.
    pub(super) fn draw_page_chips(&mut self, e: &mut Editor) -> bool {
        if self.shown == 0 {
            return false;
        }
        gui::separator();
        self.draw_sculpt_chip(e);
        for (page, icon, name, tip) in PAGES.iter().filter(|p| p.0 == Page::Tiles) {
            let on = self.page == *page && !self.paint.on;
            let tip = format!("{name}: {tip}\nIts settings are in the Terrain panel; Esc goes back to selecting");
            if wce_editor::chips::chip(on, icon, &format!("page{name}"), &tip) {
                if on {
                    self.go_home(e);
                } else {
                    self.set_page(*page);
                    e.pending_focus = Some("Terrain".to_owned());
                }
            }
        }
        self.in_mode()
    }

    pub(super) fn draw_map_panel(&mut self, e: &mut Editor) {
        if !gui::begin("Terrain", None, 0) {
            gui::end();
            return;
        }

        self.refresh_maps(e);
        let names: Vec<&str> = self.map_labels.iter().map(String::as_str).collect();
        let button = gui::calc_text_size("Open").x + 24.0;
        gui::set_next_item_width((gui::content_region_avail().x - button - 8.0).max(80.0));
        gui::combo("##map", &mut self.map, &names);
        gui::same_line();
        let can = self.worker.is_none() && !names.is_empty();
        if styled::wide_button("Open", button, can, "Opens the map chosen: a kit's or a project's, or one of the game's files") {
            let name = self.maps[self.map as usize].clone();
            self.start_open(e, &name);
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
        gui::separator();
        match self.page {
            Page::Campaign => {
                let busy = !self.busy.is_empty();
                self.armies.draw_section(e, self.shown, &mut self.settlements, &mut self.factions, busy);
            }
            Page::Tiles => self.draw_tiles(e),
            Page::View => self.draw_view(e),
            Page::Export => {
                self.draw_battle_areas(e);
                self.draw_validation(e);
                self.draw_export(e);
            }
        }
        gui::end();
    }

    fn draw_page_buttons(&mut self, e: &Editor) {
        // The Campaign page is a campaign map's.
        let pages: Vec<_> = PAGES.iter().filter(|p| p.0 != Page::Campaign || self.campaign_shown(e)).collect();
        let mut picked = None;
        for (row, pages) in pages.chunks(if pages.len() == 4 { 2 } else { 3 }).enumerate() {
            let labels: Vec<String> = pages.iter().map(|p| format!("{}  {}", p.1, p.2)).collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            let tips: Vec<&str> = pages.iter().map(|p| p.3).collect();
            let at = pages.iter().position(|p| p.0 == self.page);
            let width = gui::content_region_avail().x;
            if let Some(i) = styled::segmented_tips(&format!("terrain_pages{row}"), &labels, &tips, at, width) {
                picked = Some(pages[i].0);
            }
        }
        if let Some(page) = picked {
            self.set_page(page);
        }
    }

    /// A battle map's battle catchment areas made from its tiles.
    fn draw_battle_areas(&mut self, e: &mut Editor) {
        let battle = |d: &&MapDocument| d.project().is_some() && !d.terry_frame.y_from_lf;
        if e.docs.find_as::<MapDocument>(self.shown).filter(battle).is_none() {
            return;
        }
        gui::separator_text("Battle areas");
        let tip = "Terry's generator: the procedural battle catchment areas replaced by those bca_generation_spec.xml makes from the map's \
                   tiles, with their deployment zones";
        if styled::wide_button("Generate battle catchment areas", gui::content_region_avail().x, true, tip) {
            let said = crate::terry_view::generate_bcas(e, self.shown);
            crate::armies::Armies::say(e, said);
        }
    }

    fn draw_tiles(&mut self, e: &mut Editor) {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        let Some(m) = d.model() else {
            gui::text_wrapped("This map can only be looked at.");
            self.cells.on = false;
            return;
        };
        let mut ways = vec![];
        if !m.layers.is_empty() && (!m.built || wce_terrain_io::built::painted(m)) {
            ways.push((TilesBy::Paint, "Paint", "The kinds of tile painted by cell: the map is filled with tiles that fit"));
        }
        if !m.built {
            ways.push((TilesBy::Place, "Place", "Tiles put at a cell of their own, whatever is painted there"));
        }
        if self.placements.has(d) {
            ways.push((TilesBy::Built, "Placements", "The tiles of the map's built form, one by one"));
        }
        let Some(first) = ways.first() else {
            gui::text_wrapped("This map has no tiles that can be edited.");
            self.cells.on = false;
            return;
        };

        if !ways.iter().any(|w| w.0 == self.tiles_by) {
            self.set_tiles_by(first.0);
        }
        if ways.len() > 1 {
            let labels: Vec<&str> = ways.iter().map(|w| w.1).collect();
            let tips: Vec<&str> = ways.iter().map(|w| w.2).collect();
            let at = ways.iter().position(|w| w.0 == self.tiles_by);
            if let Some(i) = styled::segmented_tips("tiles_by", &labels, &tips, at, gui::content_region_avail().x) {
                self.set_tiles_by(ways[i].0);
            }
        }
        match self.tiles_by {
            TilesBy::Paint => {
                if self.cells.draw_section(e, self.shown)
                    && let Err(err) = self.refill_whole(e)
                {
                    e.status(&format!("Terrain: {err}"), true);
                }
                let told = crate::big_tiles::text(&self.big_tiles).unwrap_or_else(|| self.fill_told.clone());
                if !told.is_empty() && self.pointed_cell(e).is_some() {
                    // At the cursor, over the map.
                    gui::set_tooltip(&told);
                }
            }
            TilesBy::Place => self.explicit.draw_section(e, self.shown),
            TilesBy::Built => self.placements.draw_section(e, self.shown),
        }
    }

    fn draw_view(&mut self, e: &mut Editor) {
        self.draw_roads_control(e);
        self.layout.draw_controls(e, self.shown);

        if let Some(campaign) = e.docs.find_as::<MapDocument>(self.shown).filter(|d| d.project().is_some()).map(|d| d.terry_frame.y_from_lf)
        {
            self.terry.draw_marks(campaign);
        }

        gui::separator_text("Drawn around the camera, in map cells");
        let mut rings = false;
        for (id, label, tip, value, most) in [
            ("near", "Full detail", "Everything the tiles hold", &mut self.rings.near, 128),
            ("mid", "Buildings", "The tiles' ground and buildings", &mut self.rings.mid, 512),
            ("ground", "Tile ground", "The tiles' ground alone", &mut self.rings.ground, 1024),
            ("far", "Far ground", "The map's heights without its tiles", &mut self.rings.far, 1024),
        ] {
            styled::row(label, tip);
            gui::set_next_item_width(-1.0);
            rings |= gui::slider_int(&format!("##ring_{id}"), value, 1, most);
        }
        if rings {
            self.rings_edited[usize::from(self.rings_campaign)] = true;
            self.view.set_rings(&self.rings);
        }
        if self.view.far_view() > self.rings.far {
            gui::text_disabled(&format!("far ground to the camera's view: {} cells", self.view.far_view()));
        }

        let whole = e
            .docs
            .find_as::<MapDocument>(self.shown)
            .map_or(GAME_FAR_PLANE * 4.0, |d| (d.placed.width.max(d.placed.height) as f32 * CELL as f32).max(GAME_FAR_PLANE));
        styled::row("View distance", "How far the camera sees");
        gui::set_next_item_width(-1.0);
        gui::slider_float("##view_distance", &mut self.rings.view_distance, GAME_FAR_PLANE, whole, "%.0f");
        styled::toggle_row("rings_follow", "Follow the camera", &mut self.rings.follow, "Off: what is drawn stays where it is");

        gui::separator_text("The map");
        self.draw_status(e);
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
