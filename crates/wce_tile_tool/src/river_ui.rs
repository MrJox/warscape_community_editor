//! The selected river in the Inspector, below its properties (docs/plans/rivers.md, step 3): its long profile (the water and the ground
//! under its middle along it; its points dragged up and down there, those joined to a link fixed), *Make downhill*, *Reverse river*, and a
//! ramp of its points' values between two of them, and its widths randomized within a deviation by a seed (`river_widths.rs`).

use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::{icons, theme};
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::TileDocument;
use wce_tile_editor::tile_document::river_profile::RAMPS;
use wce_tile_editor::tile_document::river_widths::DEFAULT_WIDTH_DEV;

use crate::styled;
use crate::tool::{TileTool, document_id, primary};

/// The profile's height (pixels) and a point's pick radius.
const GRAPH_HEIGHT: f32 = 170.0;
const PICK_PX: f32 = 7.0;

/// The profile's lines: the ground under the river's middle (earth) and its water (data colours, the same in every theme).
const GROUND_LINE: [f32; 4] = [0.59, 0.47, 0.31, 1.0];
const WATER_LINE: [f32; 4] = [0.31, 0.63, 1.0, 1.0];

/// The ramp's settings as chips, in `RAMPS`' order.
const RAMP_NAMES: [&str; 4] = ["Width", "Flow", "Foam", "Offset"];

/// The profile's state: the point being dragged (the river, its index, the drag's gesture), and the ramp's settings.
pub(crate) struct RiverUi {
    drag: Option<(usize, usize, u64)>,

    /// A press on the selected river draws a new ford (dragged along it from there).
    pub(crate) drawing_ford: bool,

    /// A ford's band in the profile being dragged: its index, its part, the drag's gesture and the history's place when it began.
    band_drag: Option<(usize, wce_tile_editor::tile_document::river_fords::FordPart, u64, usize)>,

    ramp: i32,
    from: i32,
    to: i32,
    values: [f32; 2],

    /// The width variation's settings shown (the deviation from and to, percent; the seed), and the river they were read from.
    width_for: Option<usize>,
    width_dev: [f32; 2],
    width_seed: i32,

    /// The flow at the mean width being dragged (the river, the value), written when let go (one undo entry).
    flow_draft: Option<(usize, f32)>,
}

impl Default for RiverUi {
    fn default() -> Self {
        Self {
            drag: None,
            drawing_ford: false,
            band_drag: None,
            ramp: 0,
            from: 0,
            to: -1,
            values: [45.0, 30.0],
            width_for: None,
            width_dev: [DEFAULT_WIDTH_DEV.0 as f32, DEFAULT_WIDTH_DEV.1 as f32],
            width_seed: 0,
            flow_draft: None,
        }
    }
}

impl RiverUi {
    /// A point of the profile is being dragged.
    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some() || self.band_drag.is_some()
    }
}

impl TileTool {
    /// A river's sections below its profile, the document's (its bed, its shores, the other attributes at the bottom), in the
    /// Inspector's rows.
    pub(crate) fn inspect_river_tail(&mut self, e: &mut Editor, id: DocumentId) {
        use wce_editor_core::inspector::Inspector;
        let Some(river) = primary(e) else { return };
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        if d.tile().tscene().type_of(river) != "SplineRiverInstance" {
            return;
        }

        let mut ins = wce_editor::panels::ImGuiInspector::default();
        ins.begin(id, wce_tile_editor::tile_document::item_of(river));
        d.inspect_river_tail(river, &mut ins);
    }

    pub(crate) fn inspect_river(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(river) = primary(e) else { return };
        let selection = crate::tool::selected(e);
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        if d.tile().tscene().type_of(river) != "SplineRiverInstance" {
            self.river_ui.drag = None;
            return;
        }

        let Some(p) = d.river_profile(river) else { return };
        gui::separator_text("River profile");

        // The ranges: along, and the heights of the water and the ground with a margin.
        let lo = p.samples.iter().flat_map(|s| [s.water, s.ground]).fold(f64::INFINITY, f64::min) - 1.0;
        let hi = p.samples.iter().flat_map(|s| [s.water, s.ground]).fold(f64::NEG_INFINITY, f64::max) + 1.0;
        let width = gui::content_region_avail().x.max(120.0);
        let at = gui::cursor_screen_pos();
        gui::invisible_button("##river_profile", v2(width, GRAPH_HEIGHT), 0);
        let hovered = gui::is_item_hovered();
        let active = gui::is_item_active();
        let to_px = |along: f64, y: f64| {
            v2(
                at.x + (along / p.length.max(1e-6)) as f32 * width,
                at.y + GRAPH_HEIGHT - ((y - lo) / (hi - lo).max(1e-6)) as f32 * GRAPH_HEIGHT,
            )
        };
        let dl = gui::window_draw_list();
        let frame = gui::style_color(gui::COL_FRAME_BG);
        let bg = theme::mix(theme::palette_background(), [frame.x, frame.y, frame.z, 1.0], 0.5);
        dl.rect_filled(at, v2(at.x + width, at.y + GRAPH_HEIGHT), theme::u32(bg), 3.0);
        // The fords as bands over their length.
        let band_colour = theme::u32(theme::mix(bg, theme::success(), 0.3));
        for &(a, l) in &p.fords {
            let (x0, x1) = (to_px(a - l * 0.5, lo).x.max(at.x), to_px(a + l * 0.5, lo).x.min(at.x + width));
            dl.rect_filled(v2(x0, at.y), v2(x1, at.y + GRAPH_HEIGHT), band_colour, 0.0);
        }

        let ground = p.samples.iter().map(|s| to_px(s.along, s.ground)).collect::<Vec<_>>();
        let water = p.samples.iter().map(|s| to_px(s.along, s.water)).collect::<Vec<_>>();
        dl.polyline(&ground, theme::u32(GROUND_LINE), false, 2.0);
        dl.polyline(&water, theme::u32(WATER_LINE), false, 2.0);

        // The points: fixed ones (joined to a link) grey squares, the others circles; the one under the mouse or dragged lit.
        let mouse = gui::mouse_pos();
        let near = p
            .points
            .iter()
            .filter(|q| !q.locked)
            .map(|q| (q, to_px(q.along, q.water)))
            .filter(|(_, c)| (c.x - mouse.x).hypot(c.y - mouse.y) <= PICK_PX)
            .min_by(|a, b| (a.1.x - mouse.x).abs().total_cmp(&(b.1.x - mouse.x).abs()))
            .map(|(q, _)| q.index);
        for q in &p.points {
            let c = to_px(q.along, q.water);
            let lit = self.river_ui.drag.is_some_and(|(r, i, _)| r == river && i == q.index) || (hovered && near == Some(q.index));
            if q.locked {
                dl.rect_filled(v2(c.x - 4.0, c.y - 4.0), v2(c.x + 4.0, c.y + 4.0), theme::u32(theme::dim()), 0.0);
            } else {
                let colour = if lit { theme::palette().highlight } else { theme::text() };
                dl.circle_filled(c, if lit { 6.0 } else { 4.5 }, theme::u32(colour));
            }
        }

        // In the game's metres (the profile is in the scene's units: `units.rs`).
        let u = f64::from(self.scene_unit);
        let axis = theme::u32(theme::dim());
        dl.text(v2(at.x + 4.0, at.y + 2.0), axis, &format!("{:.1} m", hi * u));
        dl.text(v2(at.x + 4.0, at.y + GRAPH_HEIGHT - 16.0), axis, &format!("{:.1} m   {:.0} m long", lo * u, p.length * u));

        // A press on a point starts its drag; held, the point follows the mouse up and down; let go, the drag's entry closes.
        // A ford's band: near one of its edges, that end; inside it, the whole ford (when no point is under the mouse).
        use wce_tile_editor::tile_document::river_fords::FordPart;
        let band = p.fords.iter().enumerate().find_map(|(k, &(a, l))| {
            let (x0, x1) = (to_px(a - l * 0.5, lo).x, to_px(a + l * 0.5, lo).x);
            if (mouse.x - x0).abs() <= 5.0 {
                Some((k, FordPart::Start))
            } else if (mouse.x - x1).abs() <= 5.0 {
                Some((k, FordPart::End))
            } else {
                (mouse.x > x0 && mouse.x < x1).then_some((k, FordPart::Middle))
            }
        });
        if hovered && gui::is_mouse_clicked(0) {
            self.river_ui.drag = near.map(|i| (river, i, d.next_gesture()));
            if self.river_ui.drag.is_none() {
                use wce_editor_core::document::Document;
                let history = d.history().position();
                self.river_ui.band_drag = band.map(|(k, part)| (k, part, d.next_gesture(), history));
            }
        }

        if let Some((k, part, g, _)) = self.river_ui.band_drag {
            if active {
                let along = f64::from((mouse.x - at.x) / width) * p.length;
                d.move_ford_part(river, k, part, along, g);
            } else {
                use wce_editor_core::document::Document;
                self.river_ui.band_drag = None;
                d.history_mut().break_merge();
            }
        }

        if hovered && self.river_ui.drag.is_none() && self.river_ui.band_drag.is_none() && band.is_some() {
            gui::set_mouse_cursor_resize_ew();
        }

        if let Some((r, i, g)) = self.river_ui.drag {
            if active && r == river {
                let y = lo + f64::from((at.y + GRAPH_HEIGHT - mouse.y) / GRAPH_HEIGHT) * (hi - lo);
                if let Err(why) = d.set_river_heights(river, &[(i, y)], "Move river point height", g) {
                    self.status = why;
                }
            } else {
                self.river_ui.drag = None;
            }
        }

        if hovered && self.river_ui.drag.is_none() {
            gui::set_tooltip(
                "The river's water (blue) and the ground under its middle (brown) along it, from its first point. Drag a point up or \
                 down to set its water; the grey ones are joined to a river link and keep the link's height. Drag a ford's band by its \
                 edges or its middle to move it.",
            );
        }

        // Its actions, two rows over the Inspector's width.
        let gap = gui::item_spacing().x;
        let half = (gui::content_region_avail().x - gap) * 0.5;
        if styled::wide_button(
            &format!("{} Make downhill", icons::ARROW_DOWN_TO_LINE),
            half,
            true,
            "Lowers or raises points so that none is higher than the one before it, from the higher end to the lower one. Points \
             joined to a link keep their height.",
        ) {
            self.status = match d.make_river_downhill(river) {
                Ok(0) => "the river runs downhill already".to_owned(),
                Ok(n) => format!("{n} point(s) lowered or raised to run downhill"),
                Err(why) => why,
            };
        }

        gui::same_line();
        if styled::wide_button(
            &format!("{} Reverse river", icons::CHEVRONS_RIGHT_LEFT),
            half,
            true,
            "Turns the river's points the other way round: its first point becomes its last.",
        ) {
            self.status = match d.flip_spline(river) {
                Ok(()) => "the river runs the other way".to_owned(),
                Err(why) => why,
            };
        }

        // Split at the point picked in the viewport; join with another river selected with it; bake (asked first:
        // `draw_bake_prompt`).
        let point = self.poly_point.filter(|&i| i > 0 && i + 1 < p.points.len());
        let can_bake = d.can_bake_river(river);
        let other = selection.into_iter().find(|&s| s != river && d.tile().tscene().type_of(s) == "SplineRiverInstance");
        let n = if other.is_some() { 3.0 } else { 2.0 };
        let w = (gui::content_region_avail().x - gap * (n - 1.0)) / n;
        if styled::wide_button(
            &format!("{} Split here", icons::SCISSORS),
            w,
            point.is_some(),
            "Splits the river at the point picked in the viewport (not an end): the part after it becomes a river of its own.",
        ) && let Some(i) = point
        {
            self.status = match d.split_river(river, i) {
                Ok(_) => format!("split at point {i}: two rivers"),
                Err(why) => why,
            };
        }

        gui::same_line();
        let bake_tip = match &can_bake {
            Ok(()) => "Makes the river's shore pieces, AI hints and reed exclusions elements of their own to edit by hand, in an \
                       \"(autogen)\" layer; the river moves to a Don't Export layer."
                .to_owned(),
            Err(why) => format!("Can't bake: {why}."),
        };
        if styled::wide_button(&format!("{} Bake", icons::BOXES), w, can_bake.is_ok(), &bake_tip) {
            self.bake_prompt = Some(river);
            self.bake_prompt_open = true;
        }

        if let Some(other) = other {
            gui::same_line();
            if styled::wide_button(
                &format!("{} Join rivers", icons::LINK_2),
                w,
                true,
                "Joins the two selected rivers whose ends meet into one, turning either round as needed.",
            ) {
                self.status = match d.join_rivers(river, other) {
                    Ok(()) => "joined into one river".to_owned(),
                    Err(why) => why,
                };
            }
        }

        // Fords: a stretch raised to a wading depth, at the picked point or a place along it.
        gui::separator_text("Fords");
        let drawing = self.river_ui.drawing_ford;
        if styled::toggle_button(
            "drawford",
            &format!("{} Draw ford", icons::PENCIL),
            drawing,
            gui::content_region_avail().x,
            "Press on the river's water in the viewport and drag along it: a ford from there to where you let go. Its handles on the \
             water, and its band in the profile, move it.",
        ) {
            self.river_ui.drawing_ford = !drawing;
            self.status = if drawing {
                String::new()
            } else {
                "press on the river's water and drag along it: the ford runs from there to where you let go".to_owned()
            };
        }

        let mut remove = None;
        for (k, &(a, l)) in p.fords.iter().enumerate() {
            styled::inspector_row(&format!("Ford {}", k + 1), "Where the ford's middle is along the river, and its length.");
            let u = f64::from(self.scene_unit);
            gui::text(&format!("at {:.0} m, {:.0} m long", a * u, l * u));
            gui::same_line();
            if styled::icon_button(icons::X, &format!("ford{k}"), "Remove the ford.") {
                remove = Some(k);
            }
        }

        if let Some(k) = remove {
            d.remove_river_ford(river, k);
        }

        // The ramp: a value from one point to another, by the distance along.
        let n = p.points.len() as i32;
        if self.river_ui.to < 0 || self.river_ui.to >= n {
            self.river_ui.to = n - 1;
        }

        self.river_ui.from = self.river_ui.from.clamp(0, n - 1);
        gui::separator_text("Gradual change along the river");
        if gui::is_item_hovered() {
            gui::set_tooltip("Changes one setting of the points gradually from one point to another, by their distance along the river.");
        }

        let r = styled::inspector_row(
            "Setting",
            "What changes: the water's width (the game's metres), its flow speed, its foam or its terrain offset (m).",
        );
        let current = usize::try_from(self.river_ui.ramp).ok();
        if let Some(k) = styled::segmented("river_ramp_value", &RAMP_NAMES, current, r.width) {
            self.river_ui.ramp = k as i32;
        }

        let r = styled::inspector_row("From point", "The point the change starts at: 0 is the river's first point, left in the profile.");
        gui::set_next_item_width(r.width);
        gui::slider_int("##river_ramp_from", &mut self.river_ui.from, 0, n - 1);
        let r = styled::inspector_row("To point", "The point the change ends at.");
        gui::set_next_item_width(r.width);
        gui::slider_int("##river_ramp_to", &mut self.river_ui.to, 0, n - 1);
        let r = styled::inspector_row(
            "Start, end value",
            "The setting at the start point and at the end point; the points between take it by their distance along.",
        );
        gui::set_next_item_width(r.width);
        gui::drag_float2("##river_ramp_values", &mut self.river_ui.values, 0.1, "%.2f");
        let r = styled::inspector_row("", "");
        if styled::wide_button(
            "Apply##river_ramp",
            r.width,
            true,
            "Sets the setting on the points from the start value to the end value, by their distance along the river.",
        ) {
            let (attr, _) = RAMPS[self.river_ui.ramp.clamp(0, RAMPS.len() as i32 - 1) as usize];
            let [a, b] = self.river_ui.values;
            self.status =
                match d.ramp_river(river, attr, self.river_ui.from as usize, self.river_ui.to as usize, f64::from(a), f64::from(b)) {
                    Ok(()) => format!("{attr} changed gradually from point {} to point {}", self.river_ui.from, self.river_ui.to),
                    Err(why) => why,
                };
        }

        // The widths randomized: each point's within a deviation, drawn by a seed (the river's own settings, read when it is picked).
        if self.river_ui.width_for != Some(river) {
            let s = d.tile().river_width_settings(river);
            self.river_ui.width_for = Some(river);
            self.river_ui.width_dev = [s.min as f32, s.max as f32];
            self.river_ui.width_seed = (s.seed % 1_000_000) as i32;
        }

        gui::separator_text("Width variation");
        if gui::is_item_hovered() {
            gui::set_tooltip("Each point's width changed by a deviation drawn by the seed: the same seed, the same widths.");
        }

        let r = styled::inspector_row(
            "Deviation (%)",
            "How much narrower (the first, negative) to how much wider (the second) a point may get, in percent.",
        );
        gui::set_next_item_width(r.width);
        if gui::drag_float2("##river_width_dev", &mut self.river_ui.width_dev, 0.5, "%.0f %%") {
            for v in &mut self.river_ui.width_dev {
                *v = v.clamp(-90.0, 300.0);
            }
        }

        let r = styled::inspector_row("Seed", "The draw: another seed, another set of widths within the same deviation.");
        let reroll = gui::frame_height();
        gui::set_next_item_width(r.width - reroll - gap);
        gui::input_int("##river_width_seed", &mut self.river_ui.width_seed);
        self.river_ui.width_seed = self.river_ui.width_seed.max(0);
        gui::same_line();
        let mut apply = false;
        if styled::icon_button(icons::REFRESH_CW, "river_width_reroll", "Another seed, and randomize with it.") {
            self.river_ui.width_seed = ((self.river_ui.width_seed as u32).wrapping_mul(2_654_435_761).wrapping_add(1) % 1_000_000) as i32;
            apply = true;
        }

        let r = styled::inspector_row("", "");
        let half = (r.width - gap) * 0.5;
        apply |= styled::wide_button(
            &format!("{} Randomize widths", icons::SPARKLES),
            half,
            true,
            "Randomizes each point's width within the deviation, by the seed, from the widths it had before. Points joined to a river \
             link keep theirs.",
        );
        if apply {
            let [a, b] = self.river_ui.width_dev;
            self.status = match d.randomize_river_widths(river, f64::from(a), f64::from(b), self.river_ui.width_seed as u64) {
                Ok(n) => format!("{n} point width(s) randomized"),
                Err(why) => why,
            };
        }

        gui::same_line();
        if styled::wide_button(
            &format!("{} Reset widths", icons::UNDO_2),
            half,
            true,
            "Puts back the widths the points had before they were randomized (not those set by hand since).",
        ) {
            self.status = match d.reset_river_widths(river) {
                Ok(0) => "no randomized width to put back".to_owned(),
                Ok(n) => format!("{n} point width(s) put back"),
                Err(why) => why,
            };
        }

        self.river_flow_rows(d, river);
    }

    /// The river's flow following its widths (`river_files::FLOW_BY_WIDTH_ATTR`): on, each point's flow is the base times the mean
    /// width over its own, as the export and the water take it (user 2026-11-28).
    fn river_flow_rows(&mut self, d: &mut TileDocument, river: usize) {
        use wce_tile::river_files::{DEFAULT_FLOW, FLOW_BASE_ATTR, FLOW_BY_WIDTH_ATTR, width_flows};
        gui::separator_text("Flow");
        if gui::is_item_hovered() {
            gui::set_tooltip("How fast the river's ripples and foam run down it: each point's flow speed, 0.5 the game's own speed.");
        }

        let sc = d.tile().tscene();
        let mut on = sc.get(river, FLOW_BY_WIDTH_ATTR).is_some_and(|v| v.trim() == "1" || v.trim() == "true");
        let (_, clicked) = styled::inspector_toggle_row(
            "river_flow_by_width",
            "Follows width",
            &mut on,
            "On: each point's flow is the flow at the mean width times the mean width over the point's (a quarter to four times): \
             faster through the narrows, slower where it widens. Off: each point's own flow speed.",
        );
        if clicked {
            d.set_attribute(river, FLOW_BY_WIDTH_ATTR, if on { "1" } else { "0" });
        }

        // The points' flows beside the toggle.
        match width_flows(d.tile().tscene(), river).filter(|_| on) {
            Some(f) => {
                let (lo, hi) = f.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
                gui::text_disabled(&format!("Points' flow {lo:.2} to {hi:.2}"));
            }
            None => gui::new_line(),
        }

        if !on {
            return;
        }

        let base = d.tile().tscene().get(river, FLOW_BASE_ATTR).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(DEFAULT_FLOW as f32);
        let mut v = self.river_ui.flow_draft.filter(|f| f.0 == river).map_or(base, |f| f.1);
        let r =
            styled::inspector_row("At mean width", "The flow of a point as wide as the river is on average (0.5: the game's own speed).");
        gui::set_next_item_width(r.width);
        if gui::slider_float("##river_flow_base", &mut v, 0.0, 2.0, "%.2f") {
            self.river_ui.flow_draft = Some((river, v));
        }

        if gui::is_item_deactivated_after_edit() {
            self.river_ui.flow_draft = None;
            d.set_attribute(river, FLOW_BASE_ATTR, &wce_tile::ted_scene::format_number(f64::from(v)));
        }
    }

    /// The question before a river is baked: its baked elements are its own from then on, and changing or baking the river again may
    /// leave them out of place or duplicated.
    pub(crate) fn draw_bake_prompt(&mut self, e: &mut Editor) {
        const TITLE: &str = "Bake river";
        if std::mem::take(&mut self.bake_prompt_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(river) = self.bake_prompt else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::text("Baking makes the river's shore, AI hints and reed exclusions elements of their own, to edit by hand.");
        gui::text("The river goes into a Don't Export layer and makes none of them any more.");
        gui::text_colored(
            wce_editor::theme::warning(),
            "Changing the river afterwards (or baking it again, or exporting it again) may leave the baked elements out of place or \
             duplicated:",
        );
        gui::text_colored(wce_editor::theme::warning(), "your manual changes to them may be lost.");
        gui::separator();
        let mut done = None;
        if gui::button("Bake") {
            done = Some(match document_id(e).and_then(|id| e.docs.find_as_mut::<TileDocument>(id)) {
                Some(d) => d.bake_river(river).unwrap_or_else(|why| format!("bake failed: {why}")),
                None => "no tile is open".to_owned(),
            });
        }

        gui::same_line();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, true) {
            done = Some("bake cancelled".to_owned());
        }

        if let Some(msg) = done {
            e.status(&msg, false);
            self.bake_prompt = None;
            gui::close_current_popup();
        }

        gui::end_popup();
    }
}
