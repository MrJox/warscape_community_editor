//! The shared panels (inspector, assets, the log with its command line, history) and the Dear ImGui implementation of the inspector framework.

use wce_editor_core::command_registry::CommandRegistry;
use wce_editor_core::inspector::{InspectTarget, Inspector, SketchSquare, SketchTone};
use wce_foundation::log::{self, LogLevel};

use crate::editor::Editor;
use crate::gui::{self, label_column};

// ---- ImGuiInspector

thread_local! {
    /// The curve key being dragged (`Inspector::edit_curve`): the row's property path and the key's index. The inspector is made each frame.
    static CURVE_DRAG: std::cell::RefCell<Option<(String, usize)>> = const { std::cell::RefCell::new(None) };

    /// The text being typed into a mixed number (`Inspector::edit_floats_mixed`): the widget's id and its text.
    static MIXED_DRAFT: std::cell::RefCell<Option<(String, String)>> = const { std::cell::RefCell::new(None) };
}

/// Draws one property per call as a Dear ImGui row. `edit_*` return true on every frame the value changed; `gesture_ended` is true on the frame
/// an edit is finished (the widget lost focus after a change).
#[derive(Debug, Default)]
pub struct ImGuiInspector {
    target: InspectTarget,
    ended: bool,

    /// The marked fields and their notes (`Inspector::mark_fields`), for the current target.
    marks: Vec<(String, String)>,

    /// `Inspector::hint` / `dim_next` for the next row, and the hint of the row being drawn (its widget shows it too).
    next_hint: String,
    next_dim: bool,
    next_format: Option<String>,
    row_hint: String,

    /// `Inspector::reserve_row_buttons` for the next row, and for the row being drawn.
    next_reserve: usize,
    row_reserve: usize,

    /// Inside `Inspector::begin_table`: widgets go in cells without their labels; `cell_fresh` until the cell has an item.
    in_table: bool,
    cell_fresh: bool,

    /// The toolbar's coordinate system (`Inspector::local_coordinates`).
    local: bool,

    /// The pictures of the game's files ready to show (`Inspector::choice_icon`), by path in the packs, and those asked for that are not
    /// yet: the panel reads them after drawing ([`request_game_icons`]).
    icons: std::collections::HashMap<String, u64>,
    icons_wanted: Vec<String>,
}

/// The image store's key of a picture of the game's files.
fn game_icon_key(path: &str) -> String {
    format!("game_icon:{path}")
}

/// An Inspector with the game's pictures that are ready ([`Inspector::choice_icon`]).
fn new_inspector(e: &Editor) -> ImGuiInspector {
    ImGuiInspector { local: e.viewport.local_coordinates, icons: e.images.ready_with_prefix("game_icon:"), ..Default::default() }
}

/// The game's pictures an Inspector asked for and did not have: read from the packs (PNGs) into the image store, shown a frame later. One
/// that does not read is kept as an empty picture (asked for once).
fn request_game_icons(e: &mut Editor, wanted: Vec<String>) {
    let Some(files) = e.files() else { return };
    for path in wanted {
        let key = game_icon_key(&path);
        if e.images.knows(&key) {
            continue;
        }

        match files.read(&path).ok().and_then(|b| crate::images::png_rgba8(&b).ok()) {
            Some((w, h, rgba)) => e.images.submit(&key, w, h, rgba),
            None => e.images.submit(&key, 1, 1, vec![0; 4]),
        }
    }
}

/// The value column starts after the longest label that fits: 40% of the panel, at least 110 px.
impl ImGuiInspector {
    fn id(&self, field: &str) -> String {
        format!("##{}", self.path(field))
    }

    /// A field's mark note, when it is marked (or a field it is part of).
    fn mark(&self, field: &str) -> Option<&str> {
        self.marks
            .iter()
            .find(|(f, _)| field == f || field.strip_prefix(f.as_str()).is_some_and(|r| r.starts_with('.')))
            .map(|(_, n)| n.as_str())
    }

    /// A label: in the warning colour with the note as its tooltip when its field is marked.
    fn draw_label(&mut self, field: &str, label: &str, disabled: bool) {
        self.row_hint = std::mem::take(&mut self.next_hint);
        self.row_reserve = std::mem::take(&mut self.next_reserve);
        let dim = std::mem::take(&mut self.next_dim);
        if self.in_table {
            // A cell: no label (the column's header names it).
            self.cell_fresh = false;
            return;
        }

        match self.mark(field) {
            Some(note) => {
                gui::text_colored(crate::theme::warning(), &format!("{} {label}", crate::icons::TRIANGLE_ALERT));
                if gui::is_item_hovered() {
                    gui::set_tooltip(note);
                }
            }

            None => {
                if disabled || dim {
                    gui::text_disabled(label)
                } else {
                    gui::text(label)
                }
                self.show_hint();
            }
        }
    }

    /// The float format of this row: the one `format_next` asked for, else `default`.
    fn take_format(&mut self, default: &str) -> String {
        let format = self.next_format.take().unwrap_or_else(|| default.to_owned());
        // A table's cell is narrow: 3 digits (typing or Ctrl+click shows the whole number).
        if self.in_table { "%.3g".to_owned() } else { format }
    }

    /// The row's hint, when the last item is hovered.
    fn show_hint(&self) {
        if !self.row_hint.is_empty() && gui::is_item_hovered() {
            gui::set_tooltip(&self.row_hint);
        }
    }

    /// After a label: the value column (nothing in a table's cell).
    fn value_column(&self) {
        if !self.in_table {
            gui::same_line_at(label_column());
        }
    }

    fn label(&mut self, field: &str, label: &str, full_width: bool) {
        self.draw_label(field, label, false);
        self.value_column();
        if full_width {
            // Room for the row's buttons (`Inspector::reserve_row_buttons`): an icon button is about a frame high and as wide.
            let buttons = self.row_reserve as f32 * (gui::frame_height() + gui::item_spacing().x);
            gui::set_next_item_width(-1.0 - buttons);
        }
    }

    fn finish_widget(&mut self) {
        self.ended = gui::is_item_deactivated_after_edit();
        self.show_hint();
    }
}

impl Inspector for ImGuiInspector {
    fn target(&self) -> InspectTarget {
        self.target
    }

    fn local_coordinates(&self) -> bool {
        self.local
    }

    fn set_target(&mut self, target: InspectTarget) {
        if target != self.target {
            self.marks.clear();
        }

        self.target = target;
    }

    fn mark_fields(&mut self, marks: Vec<(String, String)>) {
        self.marks = marks;
    }

    fn hint(&mut self, text: &str) {
        self.next_hint = text.to_owned();
    }

    fn dim_next(&mut self) {
        self.next_dim = true;
    }

    fn reserve_row_buttons(&mut self, n: usize) {
        self.next_reserve = n;
    }

    fn format_next(&mut self, format: &str) {
        self.next_format = Some(format.to_owned());
    }

    fn wide_buttons(&mut self, buttons: &[(&str, &str, &str, bool)]) -> Option<usize> {
        gui::row("");
        let n = buttons.len().max(1) as f32;
        let w = (gui::content_region_avail().x - gui::item_spacing().x * (n - 1.0)) / n;
        let mut out = None;
        for (k, &(field, label, tip, enabled)) in buttons.iter().enumerate() {
            if k > 0 {
                gui::same_line();
            }

            gui::begin_disabled(!enabled);
            if gui::button_sized(&format!("{label}{}", self.id(field)), gui::v2(w, 0.0)) && enabled {
                out = Some(k);
            }

            gui::end_disabled();
            if !tip.is_empty() && gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(tip);
            }
        }

        self.next_hint.clear();
        out
    }

    fn warning_note(&mut self, text: &str) {
        gui::push_text_wrap_pos(0.0);
        gui::text_colored(crate::theme::warning(), &format!("{} {text}", crate::icons::TRIANGLE_ALERT));
        gui::pop_text_wrap_pos();
    }

    fn button(&mut self, field: &str, label: &str, enabled: bool) -> bool {
        gui::begin_disabled(!enabled);
        let clicked = gui::small_button(&format!("{label}{}", self.id(field)));
        gui::end_disabled();

        // Its hint, greyed out too (it says why).
        let hint = std::mem::take(&mut self.next_hint);
        if !hint.is_empty() && gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(&hint);
        }

        clicked && enabled
    }

    fn row_buttons(&mut self, buttons: &[(&str, &str, &str, bool)], note: &str) -> Option<usize> {
        let mut clicked = None;
        for (i, &(field, icon, tip, enabled)) in buttons.iter().enumerate() {
            // The first item of a table's cell starts the cell.
            if !std::mem::take(&mut self.cell_fresh) {
                gui::same_line();
            }

            gui::begin_disabled(!enabled);
            if gui::button(&format!("{icon}{}", self.id(field))) && enabled {
                clicked = Some(i);
            }

            gui::end_disabled();
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(tip);
            }
        }

        if !(self.in_table && note.is_empty()) {
            gui::same_line();
            gui::align_text_to_frame_padding();
            gui::text_disabled(note);
        }

        clicked
    }

    fn begin_table(&mut self, field: &str, columns: &[(&str, &str, f32)]) -> bool {
        let flags = gui::TABLE_SIZING_STRETCH_PROP | gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V;
        if !gui::begin_table(&self.id(field), columns.len().max(1) as i32, flags, gui::v2(0.0, 0.0)) {
            return false;
        }

        for &(header, _, weight) in columns {
            if weight > 0.0 {
                gui::table_setup_column(header, gui::COLUMN_WIDTH_STRETCH, weight);
            } else {
                gui::table_setup_column(header, gui::COLUMN_WIDTH_FIXED, 0.0);
            }
        }

        gui::table_headers_row_tips(&columns.iter().map(|&(h, tip, _)| (h, tip)).collect::<Vec<_>>());
        // Narrow cells: less padding beside the values (popped by `end_table`).
        let padding = gui::style_frame_padding();
        gui::push_style_var_v(gui::VAR_FRAME_PADDING, gui::v2(padding.x.min(3.0), padding.y));
        self.in_table = true;
        true
    }

    fn table_row(&mut self) -> bool {
        gui::table_next_row();
        let hovered = gui::table_hovered_row();
        hovered >= 0 && hovered == gui::table_row_index()
    }

    fn table_cell(&mut self) {
        gui::table_next_column();
        self.cell_fresh = true;
    }

    fn highlight_row(&mut self) {
        let mut c = crate::theme::palette().highlight;
        c[3] = 0.16;
        gui::table_row_bg(crate::theme::u32(c));
    }

    fn end_table(&mut self) {
        gui::pop_style_var(1);
        gui::end_table();
        self.in_table = false;
        self.cell_fresh = false;
    }

    fn selectable(&mut self, field: &str, label: &str, selected: bool) -> bool {
        let hint = std::mem::take(&mut self.next_hint);
        self.cell_fresh = false;
        let clicked = gui::selectable(&format!("{label}{}", self.id(field)), selected, 0);
        if !hint.is_empty() && gui::is_item_hovered() {
            gui::set_tooltip(&hint);
        }

        clicked
    }

    fn sketch(&mut self, field: &str, label: &str, squares: &[SketchSquare], highlight: Option<usize>) -> Option<usize> {
        self.draw_label(field, label, true);
        // The view: every square and the origin, half a unit around them, at least 2 units across.
        let (mut lo, mut hi) = ([-1.0f32, -1.0], [1.0f32, 1.0]);
        for q in squares {
            for k in 0..2 {
                lo[k] = lo[k].min(q.centre[k] - q.side * 0.5);
                hi[k] = hi[k].max(q.centre[k] + q.side * 0.5);
            }
        }

        let span = [hi[0] - lo[0] + 1.0, hi[1] - lo[1] + 1.0];
        let w = gui::content_region_avail().x.max(80.0);
        let h = (w * span[1] / span[0]).clamp(90.0, 180.0);
        let scale = (w / span[0]).min(h / span[1]);
        let (min, size) = (gui::cursor_screen_pos(), gui::v2(w, h));
        let max = gui::v2(min.x + w, min.y + h);
        let mid = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        let to_px = |x: f32, y: f32| gui::v2(min.x + w * 0.5 + (x - mid[0]) * scale, min.y + h * 0.5 - (y - mid[1]) * scale);

        gui::invisible_button(&self.id(field), size, gui::BUTTON_LEFT);
        let hovered_canvas = gui::is_item_hovered();
        let mouse = gui::mouse_pos();
        let dl = gui::window_draw_list();
        dl.rect_filled(min, max, gui::col32(18, 18, 20, 255), 2.0);
        dl.push_clip_rect(min, max);

        // A grid line every unit, the axes through the origin stronger.
        let (grid, axis) = (gui::col32(255, 255, 255, 14), gui::col32(255, 255, 255, 40));
        let (half_w, half_h) = (w * 0.5 / scale, h * 0.5 / scale);
        for i in (mid[0] - half_w).floor() as i32..=(mid[0] + half_w).ceil() as i32 {
            let p = to_px(i as f32, 0.0);
            dl.line(gui::v2(p.x, min.y), gui::v2(p.x, max.y), if i == 0 { axis } else { grid }, 1.0);
        }

        for i in (mid[1] - half_h).floor() as i32..=(mid[1] + half_h).ceil() as i32 {
            let p = to_px(0.0, i as f32);
            dl.line(gui::v2(min.x, p.y), gui::v2(max.x, p.y), if i == 0 { axis } else { grid }, 1.0);
        }

        let accent = {
            let c = gui::style_color(gui::COL_CHECK_MARK);
            [c.x, c.y, c.z, c.w]
        };
        let with_alpha = |mut c: [f32; 4], a: f32| {
            c[3] = a;
            crate::theme::u32(c)
        };
        let mut under = None;
        for (i, q) in squares.iter().enumerate() {
            let a = to_px(q.centre[0] - q.side * 0.5, q.centre[1] + q.side * 0.5);
            let b = to_px(q.centre[0] + q.side * 0.5, q.centre[1] - q.side * 0.5);
            let base = match q.tone {
                SketchTone::Accent => accent,
                SketchTone::Text => crate::theme::text(),
                SketchTone::Dim | SketchTone::Off => crate::theme::dim(),
            };
            if q.tone != SketchTone::Off {
                dl.rect_filled(a, b, with_alpha(base, 0.35), 0.0);
            }

            let (outline, thick) = if highlight == Some(i) {
                (crate::theme::u32(crate::theme::palette().highlight), 2.0)
            } else if q.warn {
                (crate::theme::u32(crate::theme::warning()), 2.0)
            } else {
                (with_alpha(base, 0.9), 1.0)
            };
            dl.rect(a, b, outline, 0.0, thick);
            let t = gui::calc_text_size(&q.label);
            let c = to_px(q.centre[0], q.centre[1]);
            dl.text(gui::v2(c.x - t.x * 0.5, c.y - t.y * 0.5), crate::theme::u32(crate::theme::text()), &q.label);
            if hovered_canvas && mouse.x >= a.x && mouse.x <= b.x && mouse.y >= a.y && mouse.y <= b.y {
                under = Some(i);
            }
        }

        dl.pop_clip_rect();
        match under.and_then(|i| squares.get(i)) {
            Some(q) if !q.tip.is_empty() => gui::set_tooltip(&q.tip),
            None => self.show_hint(),
            _ => {}
        }

        under
    }

    fn section(&mut self, title: &str) {
        gui::separator_text(title);
    }

    fn open_section(&mut self, title: &str) -> bool {
        gui::collapsing_header(title, gui::TREE_DEFAULT_OPEN)
    }

    fn text(&mut self, field: &str, label: &str, value: &str) {
        self.draw_label(field, label, true);
        self.value_column();
        gui::text(value);
        self.show_hint();
    }

    fn images(&mut self, field: &str, label: &str, images: &[(u64, f32, f32, &str)]) {
        self.draw_label(field, label, true);
        for (i, (id, w, h, caption)) in images.iter().enumerate() {
            if i > 0 {
                gui::same_line();
            }

            gui::begin_group();
            gui::image(*id, gui::v2(*w, *h));
            self.show_hint();
            gui::text_disabled(caption);
            gui::end_group();
        }
    }

    fn plot(&mut self, field: &str, label: &str, series: &[([f32; 4], Vec<f32>)], x_end: &str) {
        self.draw_label(field, label, true);
        let w = gui::content_region_avail().x.max(60.0);
        let (lo, size) = (gui::cursor_screen_pos(), gui::v2(w, 64.0));
        let hi = gui::v2(lo.x + size.x, lo.y + size.y);
        let dl = gui::window_draw_list();
        dl.rect_filled(lo, hi, gui::col32(18, 18, 20, 255), 2.0);
        for (colour, values) in series {
            if values.len() < 2 {
                continue;
            }

            let step = size.x / (values.len() - 1) as f32;
            let pts = values
                .iter()
                .enumerate()
                .map(|(i, v)| gui::v2(lo.x + i as f32 * step, hi.y - 1.0 - v.clamp(0.0, 1.0) * (size.y - 2.0)))
                .collect::<Vec<_>>();
            dl.polyline(&pts, crate::theme::u32(*colour), false, 1.5);
        }

        let dim = crate::theme::u32(crate::theme::dim());
        dl.text(gui::v2(lo.x + 4.0, hi.y - 16.0), dim, "0");
        dl.text(gui::v2(hi.x - gui::calc_text_width(x_end) - 4.0, hi.y - 16.0), dim, x_end);
        gui::dummy(size);
        self.show_hint();
    }

    fn edit_curve(&mut self, field: &str, label: &str, keys: &mut Vec<(f32, f32)>, lo: f32, hi: f32, colour: [f32; 4]) -> bool {
        const GRAB: f32 = 7.0;
        self.ended = false;
        self.draw_label(field, label, false);
        let path = self.path(field).to_string();
        let w = gui::content_region_avail().x.max(80.0);
        let (min, size) = (gui::cursor_screen_pos(), gui::v2(w, 96.0));
        let max = gui::v2(min.x + size.x, min.y + size.y);
        let span = if hi - lo > 1e-6 { hi - lo } else { 1.0 };
        let to_px = |(t, v): (f32, f32)| gui::v2(min.x + t.clamp(0.0, 1.0) * size.x, max.y - ((v - lo) / span).clamp(0.0, 1.0) * size.y);
        let from_px = |p: gui::Vec2| (((p.x - min.x) / size.x).clamp(0.0, 1.0), lo + ((max.y - p.y) / size.y).clamp(0.0, 1.0) * span);

        gui::invisible_button(&self.id(field), size, gui::BUTTON_LEFT | gui::BUTTON_RIGHT);
        let (hovered, active) = (gui::is_item_hovered(), gui::is_item_active());
        let mouse = gui::mouse_pos();
        let near = keys.iter().position(|&k| {
            let p = to_px(k);
            (p.x - mouse.x).hypot(p.y - mouse.y) <= GRAB
        });

        let mut changed = false;
        let dragging = CURVE_DRAG.with(|d| d.borrow().as_ref().filter(|(f, _)| *f == path).map(|(_, k)| *k));
        if active
            && gui::is_mouse_clicked(0)
            && let Some(k) = near
        {
            CURVE_DRAG.with(|d| *d.borrow_mut() = Some((path.clone(), k)));
        }

        if let Some(k) = dragging.filter(|&k| k < keys.len()) {
            if active && gui::is_mouse_down(0) {
                // A key stays between its neighbours; the ends keep their t.
                let (mut t, v) = from_px(mouse);
                let first_or_last = k == 0 || k + 1 == keys.len();
                if first_or_last {
                    t = keys[k].0;
                } else {
                    t = t.clamp(keys[k - 1].0, keys[k + 1].0);
                }

                if keys[k] != (t, v) {
                    keys[k] = (t, v);
                    changed = true;
                }
            } else {
                CURVE_DRAG.with(|d| *d.borrow_mut() = None);
                self.ended = true;
            }
        } else if hovered && gui::is_mouse_double_clicked(0) && near.is_none() {
            let (t, v) = from_px(mouse);
            let at = keys.iter().position(|k| k.0 > t).unwrap_or(keys.len());
            keys.insert(at, (t, v));
            changed = true;
            self.ended = true;
        } else if hovered
            && gui::is_mouse_clicked(1)
            && keys.len() > 2
            && let Some(k) = near
        {
            keys.remove(k);
            changed = true;
            self.ended = true;
        }

        let dl = gui::window_draw_list();
        dl.rect_filled(min, max, gui::col32(18, 18, 20, 255), 2.0);
        let grid = gui::col32(255, 255, 255, 18);
        for i in 1..4 {
            let x = min.x + size.x * i as f32 / 4.0;
            dl.line(gui::v2(x, min.y), gui::v2(x, max.y), grid, 1.0);
            let y = min.y + size.y * i as f32 / 4.0;
            dl.line(gui::v2(min.x, y), gui::v2(max.x, y), grid, 1.0);
        }

        if !keys.is_empty() {
            // Flat before the first key and after the last (the runtime clamps).
            let mut pts = vec![to_px((0.0, keys[0].1))];
            pts.extend(keys.iter().map(|&k| to_px(k)));
            pts.push(to_px((1.0, keys[keys.len() - 1].1)));
            dl.polyline(&pts, crate::theme::u32(colour), false, 1.5);
        }

        let held = CURVE_DRAG.with(|d| d.borrow().as_ref().filter(|(f, _)| *f == path).map(|(_, k)| *k));
        for (i, &k) in keys.iter().enumerate() {
            let p = to_px(k);
            let hot = held == Some(i) || (held.is_none() && hovered && near == Some(i));
            dl.circle_filled(p, if hot { 5.0 } else { 3.5 }, if hot { gui::col32(255, 255, 255, 255) } else { crate::theme::u32(colour) });
        }

        let dim = crate::theme::u32(crate::theme::dim());
        dl.text(gui::v2(min.x + 4.0, min.y + 2.0), dim, &format!("{hi:.3}"));
        dl.text(gui::v2(min.x + 4.0, max.y - 16.0), dim, &format!("{lo:.3}"));
        if let Some(k) = held.or(near.filter(|_| hovered)).and_then(|k| keys.get(k)) {
            gui::set_tooltip(&format!("t {:.3}, {:.4}", k.0, k.1));
        } else if hovered {
            let tip = "Drag a key to move it, double-click to add one, right-click a key to remove it.";
            gui::set_tooltip(&if self.row_hint.is_empty() { tip.to_owned() } else { format!("{}\n\n{tip}", self.row_hint) });
        }

        changed
    }

    fn gradient(&mut self, field: &str, label: &str, stops: &[(f32, [f32; 4])]) {
        self.draw_label(field, label, true);
        gui::same_line_at(label_column());
        let w = gui::content_region_avail().x.max(40.0);
        let (min, size) = (gui::cursor_screen_pos(), gui::v2(w, gui::frame_height()));
        let dl = gui::window_draw_list();
        let cell = size.y * 0.5;
        let mut x = 0.0;
        while x < size.x {
            for row in 0..2 {
                let dark = ((x / cell) as i32 + row) % 2 == 0;
                let c = if dark { gui::col32(70, 70, 70, 255) } else { gui::col32(110, 110, 110, 255) };
                let y0 = min.y + row as f32 * cell;
                dl.rect_filled(gui::v2(min.x + x, y0), gui::v2(min.x + (x + cell).min(size.x), y0 + cell), c, 0.0);
            }

            x += cell;
        }

        let colour_at = |t: f32| -> [f32; 4] {
            let Some(first) = stops.first() else { return [0.0; 4] };
            if t <= first.0 {
                return first.1;
            }

            for pair in stops.windows(2) {
                let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
                if t <= t1 {
                    let a = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
                    return std::array::from_fn(|i| c0[i] + (c1[i] - c0[i]) * a);
                }
            }

            stops.last().map_or([0.0; 4], |s| s.1)
        };

        let n = (size.x / 3.0).ceil().max(1.0) as usize;
        for i in 0..n {
            let (x0, x1) = (size.x * i as f32 / n as f32, size.x * (i + 1) as f32 / n as f32);
            let c = colour_at((i as f32 + 0.5) / n as f32).map(|v| v.clamp(0.0, 1.0));
            dl.rect_filled(gui::v2(min.x + x0, min.y), gui::v2(min.x + x1 + 0.5, min.y + size.y), crate::theme::u32(c), 0.0);
        }

        gui::dummy(size);
        self.show_hint();
    }

    fn edit_float(&mut self, field: &str, label: &str, v: &mut f32, speed: f32, lo: f32, hi: f32) -> bool {
        self.label(field, label, true);
        let changed = gui::drag_float(&self.id(field), v, speed, lo, hi, &self.take_format("%.3f"));
        self.finish_widget();
        changed
    }

    fn edit_float3(&mut self, field: &str, label: &str, v: &mut [f32; 3], speed: f32) -> bool {
        self.label(field, label, true);
        let changed = gui::drag_float3(&self.id(field), v, speed, &self.take_format("%.3f"));
        self.finish_widget();
        changed
    }

    /// Each number its own widget, side by side as `edit_float3`'s: a shared one is dragged or typed as usual; a mixed one is a text box
    /// showing `??`, its number applied when the typing ends (Enter or a click elsewhere; Escape or nothing typed leaves it mixed).
    fn edit_floats_mixed(&mut self, field: &str, label: &str, v: &mut [f32], mixed: &[bool], speed: f32) -> Vec<bool> {
        self.label(field, label, false);
        let format = self.take_format("%.3f");
        let n = v.len().max(1) as f32;
        let spacing = gui::item_spacing().x * 0.5;
        let w = ((gui::content_region_avail().x - spacing * (n - 1.0)) / n).max(20.0);
        let mut changed = vec![false; v.len()];
        let mut ended = false;
        for (i, x) in v.iter_mut().enumerate() {
            if i > 0 {
                gui::same_line_spacing(spacing);
            }

            let id = format!("{}.{i}", self.id(field));
            gui::set_next_item_width(w);
            if mixed.get(i).copied().unwrap_or(false) {
                let mut text =
                    MIXED_DRAFT.with(|d| d.borrow().as_ref().filter(|(k, _)| *k == id).map(|(_, t)| t.clone())).unwrap_or_default();
                gui::input_text(&id, Some("??"), &mut text, 64, gui::INPUT_AUTO_SELECT_ALL);
                if gui::is_item_active() {
                    MIXED_DRAFT.with(|d| *d.borrow_mut() = Some((id.clone(), text.clone())));
                }

                if gui::is_item_deactivated() {
                    MIXED_DRAFT.with(|d| d.borrow_mut().take_if(|(k, _)| *k == id));
                    if let Ok(typed) = text.trim().replace(',', ".").parse::<f32>()
                        && typed.is_finite()
                    {
                        *x = typed;
                        changed[i] = true;
                        ended = true;
                    }
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Differs between the selected items. Type a number: it is set on all of them.");
                }
            } else {
                changed[i] = gui::drag_float(&id, x, speed, 0.0, 0.0, &format);
                ended |= gui::is_item_deactivated_after_edit();
                self.show_hint();
            }
        }

        self.ended = ended;
        changed
    }

    fn edit_float2(&mut self, field: &str, label: &str, v: &mut [f32; 2], speed: f32) -> bool {
        self.label(field, label, true);
        let changed = gui::drag_float2(&self.id(field), v, speed, &self.take_format("%.6g"));
        self.finish_widget();
        changed
    }

    fn edit_int(&mut self, field: &str, label: &str, v: &mut i64, speed: f32) -> bool {
        self.label(field, label, true);
        let changed = gui::drag_i64(&self.id(field), v, speed);
        self.finish_widget();
        changed
    }

    fn edit_color3(&mut self, field: &str, label: &str, v: &mut [f32; 3]) -> bool {
        self.label(field, label, true);
        let changed = gui::color_edit3(&self.id(field), v, gui::COLOR_FLOAT | gui::COLOR_HDR);
        self.finish_widget();
        changed
    }

    fn edit_color4(&mut self, field: &str, label: &str, v: &mut [f32; 4]) -> bool {
        self.label(field, label, true);
        let changed = gui::color_edit4(&self.id(field), v, gui::COLOR_FLOAT | gui::COLOR_HDR | gui::COLOR_ALPHA_BAR);
        self.finish_widget();
        changed
    }

    fn edit_bool(&mut self, field: &str, label: &str, v: &mut bool) -> bool {
        self.label(field, label, false);
        let changed = gui::checkbox(&self.id(field), v);
        self.ended = changed;
        self.show_hint();
        changed
    }

    fn disabled_bool(&mut self, field: &str, label: &str, v: bool) {
        self.label(field, label, false);
        gui::begin_disabled(true);
        let mut shown = v;
        gui::checkbox(&self.id(field), &mut shown);
        gui::end_disabled();
        self.show_hint();
    }

    fn disabled_float3(&mut self, field: &str, label: &str, v: [f32; 3]) {
        gui::begin_disabled(true);
        let mut shown = v;
        self.edit_float3(field, label, &mut shown, 0.0);
        gui::end_disabled();
    }

    fn edit_string(&mut self, field: &str, label: &str, v: &mut String) -> bool {
        self.label(field, label, true);
        let changed = gui::input_text(&self.id(field), None, v, 512, 0);
        self.finish_widget();
        changed
    }

    fn edit_choice(&mut self, field: &str, label: &str, index: &mut i32, choices: &[String]) -> bool {
        self.label(field, label, true);
        let mut changed = false;
        let shown = usize::try_from(*index).ok().and_then(|i| choices.get(i)).map_or("", String::as_str);
        let open = if self.in_table { gui::begin_combo_no_arrow(&self.id(field), shown) } else { gui::begin_combo(&self.id(field), shown) };
        if open {
            for (i, c) in choices.iter().enumerate() {
                if gui::selectable(c, i as i32 == *index, 0) {
                    *index = i as i32;
                    changed = true;
                }
            }

            gui::end_combo();
        }

        self.ended = changed;
        self.show_hint();
        changed
    }

    fn choice_icon(&mut self, path: &str) -> Option<u64> {
        let id = self.icons.get(&game_icon_key(path)).copied();
        if id.is_none() && !self.icons_wanted.iter().any(|w| w == path) {
            self.icons_wanted.push(path.to_owned());
        }

        id
    }

    fn edit_choice_icons(&mut self, field: &str, label: &str, index: &mut i32, choices: &[String], icons: &[Option<u64>]) -> bool {
        self.label(field, label, false);
        let size = gui::text_line_height();
        let icon = |i: usize| icons.get(i).copied().flatten();
        let current = usize::try_from(*index).ok();
        // The current one's picture before the box.
        if let Some(id) = current.and_then(icon) {
            gui::image(id, gui::Vec2 { x: size, y: size });
            gui::same_line();
        }

        gui::set_next_item_width(-1.0);
        let mut changed = false;
        let shown = current.and_then(|i| choices.get(i)).map_or("", String::as_str);
        if gui::begin_combo(&self.id(field), shown) {
            for (i, c) in choices.iter().enumerate() {
                match icon(i) {
                    Some(id) => gui::image(id, gui::Vec2 { x: size, y: size }),
                    None => gui::dummy(gui::Vec2 { x: size, y: size }),
                }

                gui::same_line();
                if gui::selectable(c, i as i32 == *index, 0) {
                    *index = i as i32;
                    changed = true;
                }
            }

            gui::end_combo();
        }

        self.ended = changed;
        self.show_hint();
        changed
    }

    fn edit_choice_tips(&mut self, field: &str, label: &str, index: &mut i32, choices: &[String], tips: &[String]) -> bool {
        self.label(field, label, true);
        let mut changed = false;
        let current = usize::try_from(*index).ok();
        let shown = current.and_then(|i| choices.get(i)).map_or("", String::as_str);
        if gui::begin_combo(&self.id(field), shown) {
            for (i, c) in choices.iter().enumerate() {
                if gui::selectable(c, i as i32 == *index, 0) {
                    *index = i as i32;
                    changed = true;
                }

                if let Some(tip) = tips.get(i).filter(|t| !t.is_empty())
                    && gui::is_item_hovered()
                {
                    gui::set_tooltip(tip);
                }
            }

            gui::end_combo();
        } else if let Some(tip) = current.and_then(|i| tips.get(i)).filter(|t| !t.is_empty())
            && gui::is_item_hovered()
        {
            gui::set_tooltip(tip);
        }

        self.ended = changed;
        changed
    }

    fn tooltip(&mut self, text: &str) {
        if gui::is_item_hovered() {
            gui::set_tooltip(text);
        }
    }

    fn gesture_ended(&mut self) -> bool {
        self.ended
    }

    fn edit_slider(&mut self, field: &str, label: &str, v: &mut f32, lo: f32, hi: f32) -> bool {
        self.label(field, label, false);
        gui::set_next_item_width(72.0);
        let mut changed = gui::drag_float(&format!("##{}.box", self.path(field)), v, (hi - lo) * 0.005, lo, hi, "%.3f");
        let mut ended = gui::is_item_deactivated_after_edit();
        gui::same_line();
        gui::set_next_item_width(-1.0);
        changed |= gui::slider_float(&format!("##{}.slider", self.path(field)), v, lo, hi, "");
        ended |= gui::is_item_deactivated_after_edit();
        self.ended = ended;
        self.show_hint();
        changed
    }

    fn edit_int_slider(&mut self, field: &str, label: &str, v: &mut i64, lo: i64, hi: i64) -> bool {
        self.label(field, label, false);
        let mut small = (*v).clamp(lo, hi) as i32;
        // A box to type the number in (double-click), as `edit_slider` has, then the slider.
        gui::set_next_item_width(72.0);
        let speed = ((hi - lo) as f32 * 0.005).max(0.1);
        let mut changed = gui::drag_int_range(&format!("##{}.box", self.path(field)), &mut small, speed, lo as i32, hi as i32, "%d");
        let mut ended = gui::is_item_deactivated_after_edit();
        gui::same_line();
        gui::set_next_item_width(-1.0);
        changed |= gui::slider_int(&format!("##{}.slider", self.path(field)), &mut small, lo as i32, hi as i32);
        ended |= gui::is_item_deactivated_after_edit();
        self.ended = ended;
        self.show_hint();
        if changed {
            *v = i64::from(small);
        }

        changed
    }

    fn edit_angle(&mut self, field: &str, label: &str, radians: &mut f32, max: f32) -> bool {
        self.label(field, label, true);
        let mut deg = radians.to_degrees();
        let changed = gui::drag_float(&self.id(field), &mut deg, 0.5, 0.0, max.to_degrees(), "%.1f\u{b0}");
        self.finish_widget();
        if changed {
            *radians = deg.to_radians();
        }

        changed
    }

    fn edit_checks(&mut self, field: &str, label: &str, names: &[&str], on: &mut [bool]) -> bool {
        self.draw_label(field, label, false);
        let mut changed = false;
        let mut ended = false;
        for (i, name) in names.iter().enumerate() {
            if i % 2 == 1 {
                gui::same_line_at(label_column() + 110.0);
            } else {
                if i > 0 {
                    gui::text("");
                }

                gui::same_line_at(label_column());
            }

            if gui::checkbox(&format!("{name}##{}.{name}", self.path(field)), &mut on[i]) {
                changed = true;
                ended = true;
            }

            self.show_hint();
        }

        self.ended = ended;
        changed
    }
}

// ---- panel state

/// What the panels remember between frames.
#[derive(Debug)]
pub struct PanelState {
    // Assets: the folder (lower case, "" or ending with '/'), the filter, and the listing with what it was built for.
    asset_folder: String,
    asset_filter: String,
    asset_only_tool: bool,
    assets_built_for: String,
    asset_folders: Vec<String>,
    asset_files: Vec<String>,

    // Log.
    show_info: bool,
    show_warn: bool,
    show_error: bool,
    log_seen: u64,
    /// The picked lines (by their sequence) and the last one clicked (Shift+click picks from it).
    log_selected: std::collections::BTreeSet<u64>,
    log_anchor: Option<u64>,
    /// The line whose menu is open.
    log_menu: Option<u64>,
    log_view: LogView,
    /// The log's lines have the keyboard: Ctrl+C copies them, not what the tool has selected.
    pub(crate) log_focused: bool,
    /// Scroll to the end on the next frame (a command was run).
    log_follow: bool,

    // The command line (under the log).
    command_line: String,
    show_commands: bool,
    focus_command_line: bool,
    history: CommandHistory,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            asset_folder: String::new(),
            asset_filter: String::new(),
            asset_only_tool: true,
            assets_built_for: String::new(),
            asset_folders: vec![],
            asset_files: vec![],
            show_info: true,
            show_warn: true,
            show_error: true,
            log_seen: 0,
            log_selected: Default::default(),
            log_anchor: None,
            log_menu: None,
            log_view: LogView::default(),
            log_focused: false,
            log_follow: false,
            command_line: String::new(),
            show_commands: false,
            focus_command_line: false,
            history: CommandHistory::default(),
        }
    }
}

// ---- inspector

pub fn inspector(e: &mut Editor) {
    // It comes back while a tree is walked with the arrow keys: the focus stays there.
    if !gui::begin("Inspector", Some(&mut e.panels.inspector), gui::WINDOW_NO_FOCUS_ON_APPEARING) {
        gui::end();
        return;
    }

    // The active tool's contents first (what it is about to make).
    let mut ins = new_inspector(e);
    if e.with_active_tool(|t, e| t.inspect(e, &mut ins)) == Some(true) {
        request_game_icons(e, std::mem::take(&mut ins.icons_wanted));
        gui::end();
        return;
    }

    if e.selection.is_empty() {
        gui::text_disabled("Nothing selected.");
    } else {
        let r = e.selection.items()[0];
        let count = e.selection.items().len();
        match e.docs.find_mut(r.doc) {
            None => gui::text_disabled("The document is closed."),
            Some(d) => {
                // Several: what they have in common, when the document tells (the items of the first one's document).
                if count > 1 {
                    let items = e.selection.items().iter().copied().filter(|i| i.doc == r.doc).collect::<Vec<_>>();
                    let mut ins = ImGuiInspector { local: e.viewport.local_coordinates, ..Default::default() };
                    ins.icons = e.images.ready_with_prefix("game_icon:");
                    ins.begin(r.doc, r.item);
                    if d.inspect_many(&items, &mut ins) {
                        e.with_active_tool(|t, e| t.inspect_below(e));
                        gui::end();
                        return;
                    }

                    gui::text_disabled(&format!("{count} items selected, showing the first"));
                }

                wce_foundation::wce_prof!("inspector.item");
                let what = d.describe(r);
                gui::text(if what.is_empty() { "Item" } else { &what });
                gui::separator();
                let mut ins = ImGuiInspector { local: e.viewport.local_coordinates, ..Default::default() };
                ins.icons = e.images.ready_with_prefix("game_icon:");
                ins.begin(r.doc, r.item);
                d.inspect(r, &mut ins);
                let wanted = std::mem::take(&mut ins.icons_wanted);
                e.with_active_tool(|t, e| t.inspect_below(e));
                request_game_icons(e, wanted);
            }
        }
    }

    gui::end();
}

// ---- assets

fn rebuild_assets(e: &Editor, st: &mut PanelState) {
    st.asset_folders.clear();
    st.asset_files.clear();
    let Some(vfs) = e.vfs() else { return };
    let exts: &[String] = if st.asset_only_tool { e.active_tool_opens() } else { &[] };
    let filter = st.asset_filter.to_lowercase();
    let mut last_folder = String::new();
    for path in vfs.files().range(st.asset_folder.clone()..).map(|(p, _)| p).take_while(|p| p.starts_with(&st.asset_folder)) {
        let rest = &path[st.asset_folder.len()..];

        // a file counts when it passes the extension and text filters; folders show only if they hold such a file
        let passes = (exts.is_empty() || exts.iter().any(|x| path.ends_with(x.as_str()))) && (filter.is_empty() || path.contains(&filter));
        if let Some(slash) = rest.find('/') {
            let sub = &rest[..slash];
            if passes && sub != last_folder {
                last_folder = sub.to_owned();
                st.asset_folders.push(last_folder.clone());
            }

            continue;
        }

        if !passes {
            continue;
        }

        if st.asset_files.len() < 3000 {
            st.asset_files.push(rest.to_owned());
        }
    }
}

pub fn assets(e: &mut Editor) {
    if !gui::begin("Assets", Some(&mut e.panels.assets), 0) {
        gui::end();
        return;
    }

    let Some(file_count) = e.vfs().map(|v| v.files().len()) else {
        gui::text_disabled("The game packs are not mounted.");
        gui::end();
        return;
    };

    let mut st = std::mem::take(&mut e.panel_data);
    let has_exts = !e.active_tool_opens().is_empty();
    gui::set_next_item_width(220.0);
    gui::input_text("##filter", Some("filter"), &mut st.asset_filter, 128, 0);
    gui::same_line();
    if has_exts {
        gui::checkbox("only this tool's files", &mut st.asset_only_tool);
    }

    gui::same_line();
    gui::text_disabled(&format!("/{}", st.asset_folder));
    let key = format!(
        "{}|{}|{}{}|{file_count}",
        st.asset_folder,
        st.asset_filter,
        e.active_tool_id(),
        if st.asset_only_tool { "1" } else { "0" }
    );
    if key != st.assets_built_for {
        rebuild_assets(e, &mut st);
        st.assets_built_for = key;
    }

    if gui::begin_child("##list", gui::v2(0.0, 0.0), gui::CHILD_BORDERS, 0) {
        if !st.asset_folder.is_empty() && gui::selectable("[..]", false, 0) {
            let f = &st.asset_folder[..st.asset_folder.len() - 1];
            st.asset_folder = f.rfind('/').map_or_else(String::new, |cut| f[..=cut].to_owned());
        }

        let mut into = None;
        for f in &st.asset_folders {
            if gui::selectable(&format!("[{f}]"), false, 0) {
                into = Some(format!("{f}/"));
            }
        }

        let mut open = None;
        for f in &st.asset_files {
            let full = format!("{}{f}", st.asset_folder);
            if gui::selectable(f, false, gui::SELECTABLE_ALLOW_DOUBLE_CLICK) && gui::is_mouse_double_clicked(0) {
                open = Some(full.clone());
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("{full}\n(double-click to open)"));
            }
        }

        if let Some(sub) = into {
            st.asset_folder += &sub;
        }

        if let Some(full) = open {
            match e.open_path(&full, true, true) {
                Ok(msg) => e.status(&msg, false),
                Err(msg) => e.status(&msg, true),
            }
        }
    }

    gui::end_child();
    gui::end();
    e.panel_data = st;
}

// ---- log (and the command line under it)

/// The most commands listed above the command line at once (the list scrolls past them).
const COMMAND_ROWS: usize = 8;

pub fn log(e: &mut Editor) {
    let shown = gui::begin("Log", Some(&mut e.panels.log), 0);
    e.imports.dock = gui::window_dock_id();
    if !shown {
        e.panel_data.log_focused = false;
        gui::end();
        return;
    }

    let st = &mut e.panel_data;
    gui::checkbox("info", &mut st.show_info);
    gui::same_line();
    gui::checkbox("warnings", &mut st.show_warn);
    gui::same_line();
    gui::checkbox("errors", &mut st.show_error);
    gui::same_line();
    if gui::small_button("Clear") {
        log::clear();
        st.log_selected.clear();
        st.log_anchor = None;
    }

    gui::same_line();
    gui::checkbox("commands", &mut st.show_commands);
    if gui::is_item_hovered() {
        gui::set_tooltip("Lists every command the line at the bottom runs (typing a word there lists the ones that match)");
    }

    // The command line's first word filters the commands as it is typed (`command_matches`); with nothing typed, the list only shows when
    // asked for.
    let word = st.command_line.split_whitespace().next().unwrap_or_default().to_owned();
    let listed = st.show_commands || !word.is_empty();
    let matches = if listed { command_matches(&word, e.commands().entries().map(|c| (c.name.as_str(), c.help.as_str()))) } else { vec![] };

    let row_h = gui::text_line_height_with_spacing();
    let list_h = if listed { matches.len().clamp(1, COMMAND_ROWS) as f32 * row_h + gui::item_spacing().y * 2.0 + 1.0 } else { 0.0 };
    let footer = gui::frame_height_with_spacing() + list_h;

    gui::separator();
    log_lines(&mut e.panel_data, footer);

    if listed {
        gui::separator();
        let entries = e.commands().entries().map(|c| (c.name.clone(), c.usage.clone(), c.help.clone())).collect::<Vec<_>>();
        if gui::begin_child("##commands", gui::v2(0.0, list_h - gui::item_spacing().y * 2.0 - 1.0), 0, 0) {
            if matches.is_empty() {
                gui::text_disabled(&format!("No command matches '{word}'"));
            }

            for &i in &matches {
                let (name, usage, help) = &entries[i];
                if gui::selectable(&format!("{usage}##cmd_{name}"), false, 0) {
                    e.panel_data.command_line = format!("{name} ");
                    e.panel_data.focus_command_line = true;
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Click: put it in the command line");
                }

                gui::same_line_at(300.0);
                gui::text_disabled(help);
            }
        }

        gui::end_child();
    }

    // The command line: what it runs and what that answers go to the log above.
    gui::set_next_item_width(-1.0);
    if std::mem::take(&mut e.panel_data.focus_command_line) {
        gui::set_keyboard_focus_here(0);
    }

    // Up / Down walk the lines run before (kept between sessions in the settings folder, `HISTORY_FILE`).
    let file = e.settings_ref().paths().config_dir().join(HISTORY_FILE);
    let history = &mut e.panel_data.history;
    history.load_once(&file);
    let mut line = std::mem::take(&mut e.panel_data.command_line);
    let hint = "command, e.g. help or select 1   (Enter runs it; Up / Down: the ones run before)";
    let entered =
        gui::input_text_history("##cmd", hint, &mut line, 256, gui::INPUT_ENTER_RETURNS_TRUE, &mut |up, now| history.step(up, now));
    if entered {
        let run = line.trim().to_owned();
        line.clear();
        if !run.is_empty() {
            e.panel_data.history.push(&run);
            e.panel_data.history.save(&file);
            run_command_line(e, &run);
        }

        gui::set_keyboard_focus_here(-1);
    }

    e.panel_data.command_line = line;
    gui::end();
}

/// The settings folder's file of the command line's history, a line each, the oldest first.
const HISTORY_FILE: &str = "command_history.txt";

/// The lines run from the Log's command line, and where Up / Down are in them.
#[derive(Debug, Default)]
struct CommandHistory {
    /// The oldest first; no two the same in a row; at most `MAX`.
    lines: Vec<String>,
    /// The line shown (an index into `lines`), or None: the line being typed.
    at: Option<usize>,
    /// What was typed before Up was first pressed, back after Down past the newest.
    draft: String,
    loaded: bool,
}

impl CommandHistory {
    const MAX: usize = 200;

    /// Reads the history file the first time (a missing or unreadable one: none).
    fn load_once(&mut self, file: &std::path::Path) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }

        if let Ok(text) = std::fs::read_to_string(file) {
            for line in text.lines() {
                self.push(line);
            }
        }
    }

    /// Writes the history file; a failure is logged.
    fn save(&self, file: &std::path::Path) {
        let text = self.lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        if let Err(err) = std::fs::write(file, text) {
            log::warn(format!("cannot write the command history {}: {err}", file.display()));
        }
    }

    /// A line run: it becomes the newest (unless it is the newest already), and Up starts again from the newest.
    fn push(&mut self, line: &str) {
        let line = line.trim();
        if !line.is_empty() && self.lines.last().is_none_or(|l| l != line) {
            self.lines.push(line.to_owned());
            let over = self.lines.len().saturating_sub(Self::MAX);
            self.lines.drain(..over);
        }

        self.at = None;
        self.draft.clear();
    }

    /// Up (`up`) or Down, the field holding `now`: the text to show, or None when there is nowhere to go.
    fn step(&mut self, up: bool, now: &str) -> Option<String> {
        let next = match (self.at, up) {
            (None, true) if !self.lines.is_empty() => {
                self.draft = now.to_owned();
                Some(self.lines.len() - 1)
            }
            (Some(i), true) if i > 0 => Some(i - 1),
            (Some(i), false) if i + 1 < self.lines.len() => Some(i + 1),
            (Some(_), false) => {
                self.at = None;
                return Some(std::mem::take(&mut self.draft));
            }
            _ => return None,
        };

        self.at = next;
        next.map(|i| self.lines[i].clone())
    }
}

#[cfg(test)]
mod command_history_tests {
    use super::CommandHistory;

    #[test]
    fn up_walks_back_down_walks_forward_to_what_was_typed() {
        let mut h = CommandHistory::default();
        for l in ["a", "b", "b", " c "] {
            h.push(l);
        }

        assert_eq!(h.lines, ["a", "b", "c"]);
        assert_eq!(h.step(false, "typing"), None);
        assert_eq!(h.step(true, "typing").as_deref(), Some("c"));
        assert_eq!(h.step(true, "c").as_deref(), Some("b"));
        assert_eq!(h.step(true, "b").as_deref(), Some("a"));
        assert_eq!(h.step(true, "a"), None);
        assert_eq!(h.step(false, "a").as_deref(), Some("b"));
        assert_eq!(h.step(false, "b").as_deref(), Some("c"));
        assert_eq!(h.step(false, "c").as_deref(), Some("typing"));
        assert_eq!(h.step(false, "typing"), None);

        // Running a line starts again from the newest.
        h.step(true, "");
        h.push("d");
        assert_eq!(h.step(true, "").as_deref(), Some("d"));
    }

    #[test]
    fn it_keeps_the_newest_lines() {
        let mut h = CommandHistory::default();
        for i in 0..CommandHistory::MAX + 5 {
            h.push(&i.to_string());
        }

        assert_eq!(h.lines.len(), CommandHistory::MAX);
        assert_eq!(h.lines[0], "5");
    }
}

/// Runs a line typed in the Log's command line: the line, then what the command answers, go to the log, which scrolls to them.
fn run_command_line(e: &mut Editor, line: &str) {
    log::info(format!("> {line}"));
    let r = CommandRegistry::run(e, line);
    if !r.message.is_empty() {
        log::add(if r.ok { LogLevel::Info } else { LogLevel::Error }, r.message);
    } else if !r.ok {
        log::error(format!("{line}: failed"));
    }

    e.panel_data.log_follow = true;
}

/// The log's lines, leaving `footer` points under them: each one selectable (a click picks it, Ctrl+click adds or removes it, Shift+click a
/// run of them), Ctrl+C or the right-click menu copies the picked ones, Ctrl+A picks them all.
/// The log's lines shown and where each lies, kept until the log, the levels shown or the font change (each of 2000 lines measured and drawn
/// again took 1 to 2 ms of every frame).
#[derive(Debug, Default)]
struct LogView {
    built: Option<((u64, usize), [bool; 3], u32)>,
    lines: Vec<log::LogEntry>,
    sizes: Vec<gui::Vec2>,
    /// The top of each line from the first's, and the end of the last.
    tops: Vec<f32>,
    width: f32,
}

impl LogView {
    /// With the lines' font set.
    fn refresh(&mut self, levels: [bool; 3]) {
        let row = gui::text_line_height_with_spacing();
        let key = (log::stamp(), levels, row.to_bits());
        if self.built == Some(key) {
            return;
        }

        // The sizes of the lines that were here already, in the same font.
        let same_font = self.built.is_some_and(|b| b.2 == key.2);
        let (old, sizes) = (std::mem::take(&mut self.lines), std::mem::take(&mut self.sizes));
        self.built = Some(key);
        self.lines = log::entries();
        self.lines.retain(|entry| match entry.level {
            LogLevel::Info => levels[0],
            LogLevel::Warning => levels[1],
            LogLevel::Error => levels[2],
        });
        self.sizes = self
            .lines
            .iter()
            .map(|entry| match old.binary_search_by_key(&entry.sequence, |o| o.sequence) {
                Ok(k) if same_font => sizes[k],
                _ => gui::calc_text_size(&entry.text),
            })
            .collect();
        self.width = self.sizes.iter().map(|s| s.x).fold(0.0, f32::max);
        // As the items lay themselves out: whole pixels.
        let spacing = gui::item_spacing().y;
        self.tops.clear();
        self.tops.push(0.0);
        let mut y = 0.0f32;
        for s in &self.sizes {
            y = (y + s.y + spacing).floor();
            self.tops.push(y);
        }
    }
}

fn log_lines(st: &mut PanelState, footer: f32) {
    let open = gui::begin_child("##log", gui::v2(0.0, -footer), 0, gui::WINDOW_HORIZONTAL_SCROLLBAR);
    st.log_focused = open && gui::is_window_focused_with_children();
    if !open {
        gui::end_child();
        return;
    }

    let at_bottom = gui::scroll_y() >= gui::scroll_max_y() - 4.0;
    let mut copy = false;
    crate::theme::push_mono();
    let mut view = std::mem::take(&mut st.log_view);
    view.refresh([st.show_info, st.show_warn, st.show_error]);
    let shown = &view.lines;

    // The lines in sight (and a few around them for the keyboard), the one whose menu is open and the last, which ends the list. The widest
    // one's width is held for the horizontal scrollbar.
    let origin = gui::cursor_screen_pos();
    gui::dummy(gui::v2(view.width, 0.0));
    let (lo, hi) = (gui::scroll_y() - 200.0, gui::scroll_y() + gui::window_height() + 200.0);
    let first = view.tops.partition_point(|&y| y < lo).saturating_sub(1);
    let last = view.tops.partition_point(|&y| y < hi).min(shown.len());
    let menu = st.log_menu.take().and_then(|m| shown.binary_search_by_key(&m, |x| x.sequence).ok());
    let rows = menu.filter(|&m| m < first).into_iter().chain(first..last.max(first));
    let rows = rows.chain(menu.filter(|&m| m >= last && m + 1 < shown.len())).chain(shown.len().checked_sub(1).filter(|&k| k >= last));
    for k in rows {
        let entry = &shown[k];
        let seq = entry.sequence;
        let selected = st.log_selected.contains(&seq);
        let pos = gui::v2(origin.x, origin.y + view.tops[k]);
        gui::set_cursor_screen_pos(pos);
        let height = view.sizes[k].y;
        if gui::selectable_sized(&format!("##log{seq}"), selected, 0, gui::v2(0.0, height)) {
            let io = gui::io();
            let anchor = st.log_anchor.and_then(|a| shown.iter().position(|x| x.sequence == a));
            match anchor {
                Some(a) if io.KeyShift => {
                    if !io.KeyCtrl {
                        st.log_selected.clear();
                    }

                    st.log_selected.extend(shown[a.min(k)..=a.max(k)].iter().map(|x| x.sequence));
                }

                _ if io.KeyCtrl => {
                    if !st.log_selected.remove(&seq) {
                        st.log_selected.insert(seq);
                    }

                    st.log_anchor = Some(seq);
                }

                _ => {
                    st.log_selected.clear();
                    st.log_selected.insert(seq);
                    st.log_anchor = Some(seq);
                }
            }
        }

        if gui::begin_popup_context_item(&format!("##log_menu{seq}")) {
            st.log_menu = Some(seq);
            if !selected {
                st.log_selected.clear();
                st.log_selected.insert(seq);
                st.log_anchor = Some(seq);
            }

            if gui::menu_item("Copy", Some("Ctrl+C"), false, true) {
                copy = true;
            }

            if gui::menu_item("Copy all", None, false, true) {
                gui::set_clipboard_text(&shown.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join("\n"));
            }

            if gui::menu_item("Select all", Some("Ctrl+A"), false, true) {
                st.log_selected.extend(shown.iter().map(|x| x.sequence));
            }

            gui::end_popup();
        }

        let colour = match entry.level {
            LogLevel::Error => crate::theme::v4(crate::theme::error()),
            LogLevel::Warning => crate::theme::v4(crate::theme::warning()),
            LogLevel::Info => gui::style_color(gui::COL_TEXT),
        };

        gui::set_cursor_screen_pos(pos);
        gui::push_style_color(gui::COL_TEXT, colour);
        gui::text(&entry.text);
        gui::pop_style_color(1);
    }

    crate::theme::pop_font();

    if st.log_focused && gui::io().KeyCtrl {
        copy |= gui::is_key_pressed(gui::KEY_C, false);
        if gui::is_key_pressed(gui::KEY_A, false) {
            st.log_selected.extend(shown.iter().map(|x| x.sequence));
        }
    }

    if copy {
        let picked = shown.iter().filter(|x| st.log_selected.contains(&x.sequence)).map(|x| x.text.as_str()).collect::<Vec<_>>();
        if !picked.is_empty() {
            gui::set_clipboard_text(&picked.join("\n"));
        }
    }

    // The picked lines the log has since dropped are forgotten.
    let (added, kept) = log::stamp();
    if kept > 0 && st.log_selected.first().is_some_and(|&s| s + kept as u64 <= added) {
        st.log_selected.retain(|&s| s + kept as u64 > added);
    }

    st.log_view = view;
    let now = log::sequence();
    if (now != st.log_seen && at_bottom) || std::mem::take(&mut st.log_follow) {
        gui::set_scroll_here_y(1.0);
    }

    st.log_seen = now;
    gui::end_child();
}

// ---- history

pub fn history(e: &mut Editor) {
    if !gui::begin("History", Some(&mut e.panels.history), 0) {
        gui::end();
        return;
    }

    let Some(d) = e.docs.active_mut() else {
        gui::text_disabled("No document.");
        gui::end();
        return;
    };

    gui::text_disabled(&d.title());
    let h = d.history_mut();
    gui::begin_disabled(!h.can_undo());
    if gui::small_button("Undo") {
        h.undo();
    }

    gui::end_disabled();
    gui::same_line();
    gui::begin_disabled(!h.can_redo());
    if gui::small_button("Redo") {
        h.redo();
    }

    gui::end_disabled();
    gui::separator();
    if gui::selectable("(opened)", h.position() == 0, 0) {
        h.jump_to(0);
    }

    for i in 0..h.size() {
        let applied = i < h.position();
        if !applied {
            gui::push_style_color(gui::COL_TEXT, gui::style_color(gui::COL_TEXT_DISABLED));
        }

        if gui::selectable(&format!("{}##h{i}", h.name(i)), h.position() == i + 1, 0) {
            h.jump_to(i + 1);
        }

        if !applied {
            gui::pop_style_color(1);
        }
    }

    gui::end();
}

/// The commands a typed word picks (indices into `commands`, given as name and help), best first: the name itself, then the names that
/// start with it, that have it, and last the commands whose help mentions it; case aside. No word: all of them, in their order.
fn command_matches<'a>(word: &str, commands: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<usize> {
    let word = word.to_lowercase();
    let mut ranked = commands
        .enumerate()
        .filter_map(|(i, (name, help))| {
            let name = name.to_lowercase();
            let rank = if word.is_empty() || name == word {
                0
            } else if name.starts_with(&word) {
                1
            } else if name.contains(&word) {
                2
            } else if help.to_lowercase().contains(&word) {
                3
            } else {
                return None;
            };
            Some((rank, i))
        })
        .collect::<Vec<_>>();
    ranked.sort();
    ranked.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod command_filter_tests {
    use super::command_matches;

    #[test]
    fn the_first_word_picks_the_name_then_its_starts_then_the_rest_then_the_help() {
        let cmds = [("tile_select", "select elements"), ("select", "select by index"), ("selection_info", "log it"), ("quit", "close")];
        let pick = |w: &str| command_matches(w, cmds.iter().copied());
        assert_eq!(pick(""), vec![0, 1, 2, 3], "no word: all, in order");
        assert_eq!(pick("select"), vec![1, 2, 0], "the name, a name starting with it, one having it");
        assert_eq!(pick("SEL"), vec![1, 2, 0]);
        assert_eq!(pick("elements"), vec![0], "the help, last");
        assert!(pick("nothing").is_empty());
    }
}
