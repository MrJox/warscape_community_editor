//! The Tile panel's Problems section: the check pass's report (`TileDocument::run_checks`, `tile_document/checks.rs`), made when the
//! tile opens, at every save and by its Check button, never while editing. A row's click selects what it is about (or picks the link); the rivers' fixes;
//! the platform check's edges in the viewport.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_editor::icons;
use wce_editor_core::command_registry::CommandRegistry;
use wce_scene::render_scene::{DocumentId, Overlay, SourceRef, overlay_colour};
use wce_tile_editor::tile_document::checks::{CheckKind, CheckPick};
use wce_tile_editor::tile_document::river_links::RiverFix;
use wce_tile_editor::tile_document::{BridgeEdge, TileDocument, item_of};

use crate::tool::{RIVER_SNAP_TIP, SELECT_AND_FRAME_TIP, TileTool};

/// What Check does (its tooltip).
const CHECK_TIP: &str = "Checks the tile as the export and the game take it, as opening it and every save do: TEd's scene integrity checks, the tile's \
     links, the rivers against their link targets (and the neighbours' in a map context), the manual trees BOB leaves out, the bridges and \
     wall walks as the game links them, and the AI hints as Attila's battles read them. The list is kept until the next check: after an \
     edit it is out of date, not made again.";

/// What the platform edges show (the checkbox's tooltip).
const EDGES_TIP: &str = "Draws the platform check's edges in the viewport (docs/re/platforms_and_bridges.md): green ground links, cyan \
     joints, blue ways onto other buildings, red ramp feet the ground does not link to, orange wall walks that do not join. The ground is \
     the editor's heights.";

/// The rows shown per kind; the rest are counted.
const SHOWN_PER_KIND: usize = 200;

/// A kind's icon in its rows.
fn icon(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::Maps => icons::MOUNTAIN,
        CheckKind::Integrity => icons::TRIANGLE_ALERT,
        CheckKind::Links => icons::ROUTE,
        CheckKind::Rivers => icons::WAVES,
        CheckKind::Trees => icons::TREE_PINE,
        CheckKind::Platforms => icons::CASTLE,
        CheckKind::AiHints => icons::BRAIN,
    }
}

/// A kind's heading: what its problems mean.
fn heading(kind: CheckKind, n: usize) -> String {
    match kind {
        CheckKind::Maps => format!(
            "{n} map problem(s): the terrain maps' size does not fit the tile's entry. The editor places them by their own size, the \
                 game by the entry's density, so it builds the terrain another size than the editor shows."
        ),
        CheckKind::Integrity => format!("{n} scene integrity error(s), TEd's checks (it lists them when it saves):"),
        CheckKind::Links => {
            format!("{n} link problem(s): the tile's links (Tile links) as the game would not use them, or as the kit never makes them.")
        }
        CheckKind::Rivers => format!(
            "{n} river problem(s): the rivers must end just past the edge, level with the centre of the cells the tile offers as river \
                 links, for the neighbours' rivers to meet them."
        ),
        CheckKind::Trees => format!(
            "{n} manual tree(s) are outside every vegetation exclusion polygon: the game leaves them out. Put them inside one (or draw \
                 one around them)."
        ),
        CheckKind::Platforms => format!("{n} platform problem(s): bridges units cannot cross, wall walks that do not join."),
        CheckKind::AiHints => format!(
            "{n} AI hint problem(s): hints Attila's battles drop or cannot use (docs/re/battle_ai.md), siege nodes and edges that crash the battle (docs/re/siege_ai.md)."
        ),
    }
}

/// A river fix's button and tooltip.
fn fix_label(f: &RiverFix) -> (&'static str, &'static str) {
    match f {
        RiverFix::AddLink { .. } => (
            "Add river link",
            "Adds a river link at this cell: a target and the rule that the tile past the edge is a river's too, as the kit's river tiles have them (Tile links).",
        ),
        RiverFix::DrawFrom { .. } => {
            ("Draw river from here", "Starts drawing a river from this link: its first point where a river's end goes, snapped to it.")
        }
        RiverFix::MatchNeighbour { .. } => {
            ("Match neighbour", "Moves the river's end along the edge to the neighbour's river, at its water height and width.")
        }
        RiverFix::LakeLevel { .. } => {
            ("Lower to its shore", "Puts the lake's water just under the lowest ground of its outline, so that it stays inside it.")
        }
        RiverFix::CutBed { .. } => {
            ("Cut its bed", "The river cuts its bed along its line (the Inspector's River bed): the ground over its water goes.")
        }
    }
}

/// What a click in the list asked for.
enum Action {
    Pick(CheckPick),
    Fix(RiverFix),
    SnapRivers,
}

impl TileTool {
    /// Keeps the open tile's neighbour river ends (the map context's) with the document, for the pass to check the seams at a save. Made
    /// again only when the map context's frame changes.
    pub(crate) fn feed_neighbour_ends(&mut self, e: &mut Editor, id: DocumentId) {
        let frame = self.context.view.streamer.as_ref().filter(|_| self.context.view.doc() == id).map(|s| Arc::as_ptr(&s.frame()) as usize);
        let key = (id, frame.unwrap_or(0));
        if self.neighbour_ends_for == Some(key) {
            return;
        }

        self.neighbour_ends_for = Some(key);
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let ends = self.neighbour_river_ends(d);
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let seams = ends.is_some();
        d.set_neighbour_river_ends(ends);
        // The map context came after the opening's pass: the report, still current, takes the seams too (not logged again).
        if seams && !d.checks_stale() && d.check_report().is_some_and(|r| !r.seams) {
            d.run_checks();
        }
    }

    /// The pass on a tile just opened, so that its problems show at once: logged, their count in the status line.
    pub(crate) fn check_on_open(&mut self, d: &mut TileDocument) {
        if let Some(w) = d.run_and_log_checks() {
            self.status = if self.status.is_empty() { w } else { format!("{}; {w}", self.status) };
        }
    }

    /// Runs the pass on the open tile (the neighbours' rivers read again) and logs it; the message says what it found.
    pub(crate) fn run_checks(&mut self, e: &mut Editor, id: DocumentId) -> String {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return "no tile is open".to_owned() };
        let ends = self.neighbour_river_ends(d);
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return "no tile is open".to_owned() };
        d.set_neighbour_river_ends(ends);
        d.run_and_log_checks().unwrap_or_else(|| "no problems".to_owned())
    }

    /// Problems: the last check pass's report, grouped by check.
    pub(crate) fn draw_problems_section(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let n = d.check_report().map(|r| r.problems.len());
        let title = match n {
            None => "Problems (not checked)###problems".to_owned(),
            Some(0) => "Problems (none)###problems".to_owned(),
            Some(n) => format!("{}  Problems ({n})###problems", icons::TRIANGLE_ALERT),
        };

        if !gui::collapsing_header(&title, 0) {
            return;
        }

        if gui::button(&format!("{}  Check", icons::SEARCH)) {
            self.status = self.run_checks(e, id);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(CHECK_TIP);
        }

        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let Some(r) = d.check_report() else {
            gui::text_disabled("Not checked: Check, or save the tile.");
            return;
        };

        if !r.platforms.edges.is_empty() {
            gui::same_line();
            gui::checkbox("show platform edges##platforms", &mut self.bridge_overlay);
            if gui::is_item_hovered() {
                gui::set_tooltip(EDGES_TIP);
            }
        }

        if d.checks_stale() {
            gui::text_disabled("The tile changed since the last check: Check again, or save.");
        }

        if r.problems.is_empty() {
            gui::text_disabled(&format!(
                "Nothing the game would leave out or not use ({} bridge(s), {} wall building(s) checked{}).",
                r.platforms.bridges,
                r.platforms.walls,
                if r.seams { ", the rivers against the neighbours'" } else { "" }
            ));
        }

        let mut action = None;
        for kind in CheckKind::ALL {
            let n = r.count(kind);
            if n == 0 {
                continue;
            }

            gui::text_wrapped(&heading(kind, n));
            for (i, p) in r.of(kind).take(SHOWN_PER_KIND).enumerate() {
                if gui::selectable(&format!("{}  {}##check{kind:?}{i}", icon(kind), p.message), false, 0) {
                    action = Some(Action::Pick(p.pick.clone()));
                }

                if gui::is_item_hovered() {
                    match p.pick {
                        CheckPick::None => {}
                        CheckPick::Elems(_) => gui::set_tooltip(SELECT_AND_FRAME_TIP),
                        CheckPick::Link { .. } => gui::set_tooltip("Click: picks this link in the Tile links section."),
                    }
                }

                if let Some(f) = &p.fix {
                    let (label, tip) = fix_label(f);
                    gui::same_line();
                    if gui::small_button(&format!("{label}##checkfix{i}")) {
                        action = Some(Action::Fix(f.clone()));
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(tip);
                    }
                }
            }

            if n > SHOWN_PER_KIND {
                gui::text_disabled(&format!("... {} more", n - SHOWN_PER_KIND));
            }

            if kind == CheckKind::Rivers {
                if gui::button("Snap river ends to link targets") {
                    action = Some(Action::SnapRivers);
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(&RIVER_SNAP_TIP);
                }
            }

            gui::separator();
        }

        for note in &r.notes {
            gui::text_disabled(&format!("{}  {note}", icons::INFO));
        }

        match action {
            None | Some(Action::Pick(CheckPick::None)) => {}
            Some(Action::Pick(CheckPick::Elems(elems))) => {
                e.selection.clear();
                for el in elems {
                    e.selection.add(SourceRef { doc: id, item: item_of(el) });
                }

                let _ = CommandRegistry::run(e, "focus");
            }

            Some(Action::Pick(CheckPick::Link { target, index })) => {
                self.link_pick = Some((target, index));
                self.status = "picked in the Tile panel's Tile links".to_owned();
            }

            Some(Action::Fix(f)) => self.apply_river_fix(e, id, f),
            Some(Action::SnapRivers) => {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                self.status = match d.snap_river_ends() {
                    Ok(0) => "no river end at a target cell needed moving".to_owned(),
                    Ok(k) => format!("{k} river end(s) snapped to their link targets"),
                    Err(why) => why,
                };
            }
        }
    }

    /// The platform check's edges over the viewport, while they are shown.
    pub(crate) fn platform_overlay(&self, d: &TileDocument, o: &mut Overlay) {
        let Some(r) = d.check_report().filter(|_| self.bridge_overlay) else { return };
        let lift = wce_foundation::math::Float3::new(0.0, 0.08, 0.0);
        for &(a, b, kind) in &r.platforms.edges {
            let rgba = match kind {
                BridgeEdge::Ground => overlay_colour(0.2, 1.0, 0.3, 1.0),
                BridgeEdge::Joint => overlay_colour(0.2, 0.9, 1.0, 1.0),
                BridgeEdge::Exit => overlay_colour(0.3, 0.45, 1.0, 1.0),
                BridgeEdge::LooseFoot => overlay_colour(1.0, 0.2, 0.15, 1.0),
                BridgeEdge::WallJoint => overlay_colour(0.2, 0.9, 1.0, 1.0),
                BridgeEdge::WallGap => overlay_colour(1.0, 0.55, 0.0, 1.0),
            };

            // Thick enough to see from afar: three lines side by side.
            for k in [-0.04f32, 0.0, 0.04] {
                let up = wce_foundation::math::Float3::new(0.0, k, 0.0);
                o.line(a + lift + up, b + lift + up, rgba);
            }
        }
    }
}
