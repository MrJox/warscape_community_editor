//! The Scene panel's tree, shared by the tools: rows laid out like TEd's Scene tab (a name, then at the right edge the type's icon, an
//! eye and a cursor arrow, greyed when off, and the columns a tool adds), with selection (Ctrl, Shift, the arrow keys), renaming, and
//! drag and drop. The rows are drawn through a list clipper, so a tree with 100,000 of them costs what is on screen.
//!
//! A tool gives its rows through [`Rows`] and applies the [`Event`]s that come back, once the rows are drawn (its edits may move them).

use std::borrow::Cow;
use std::collections::HashSet;

use wce_scene::render_scene::SourceRef;

use crate::gui::{self, DrawList, Vec2, v2};
use crate::{icons, theme};
use wce_editor_core::selection::Selection;

pub const ICON_WIDTH: f32 = 22.0;

/// What a row's eye or arrow shows: its own switch, and whether it holds with those of what is above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub own: bool,
    pub whole: bool,
}

/// A row as it is drawn.
pub struct Row<'a> {
    pub depth: usize,

    /// It opens to show what it holds; whether it is open, and how many it has.
    pub branch: bool,
    pub open: bool,
    pub kids: usize,

    /// The name as it is shown, with how many it holds.
    pub label: Cow<'a, str>,

    /// The label's colour, when it is not the one of its switches.
    pub colour: Option<[f32; 4]>,

    /// An icon before the name, and words after it, in colours of their own.
    pub mark: Option<(&'static str, [f32; 4])>,
    pub note: Option<(String, [f32; 4])>,

    /// The type's icon and what its tooltip says.
    pub icon: &'static str,
    pub tip: String,
    pub shown: Switch,
    pub selectable: Switch,
}

/// Where a row is on the screen, for the columns a tool adds.
#[derive(Clone, Copy)]
pub struct Place {
    pub at: Vec2,
    pub width: f32,
    pub height: f32,
}

/// The widths of a tool's own columns: before the type's icon, and between it and the eye.
#[derive(Clone, Copy, Default)]
pub struct Columns {
    pub before: f32,
    pub middle: f32,
}

impl Columns {
    pub fn width(self) -> f32 {
        self.before + self.middle + 3.0 * ICON_WIDTH
    }
}

/// Where a drop on a row puts what is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Before,
    Into,
    After,
}

/// What a tool's tree is made of. A row is known by its key, whatever its place now is.
pub trait Rows {
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn key(&self, i: usize) -> u64;

    /// The row that has a key now.
    fn find(&self, key: u64) -> Option<usize>;
    fn row(&self, i: usize) -> Row<'_>;

    /// What a click on it selects (none: a heading).
    fn source(&self, i: usize) -> Option<SourceRef>;

    /// The name of what is dragged between the rows (none: nothing is).
    fn dragged(&self) -> Option<&'static str> {
        None
    }

    /// What a drag of the row takes along (empty: it is not dragged).
    fn drag(&self, _: usize) -> Vec<i32> {
        vec![]
    }

    fn draggable(&self, _: usize) -> bool {
        false
    }

    /// What a drop in a zone of the row does there: the zone it is, if it is one.
    fn drop_zone(&self, _: usize, _: Zone) -> Option<Zone> {
        None
    }

    fn columns(&self) -> Columns {
        Columns::default()
    }

    /// Draws the tool's own columns of a row.
    fn draw_columns(&mut self, _: usize, _: Place, _: DrawList) {}

    /// The right-click menu's lines.
    fn menu(&mut self, _: usize) {}
}

/// What was done to the rows.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The selection changed by a click or a key.
    Picked,
    DoubleClicked(usize),
    Open(usize, bool),
    Show(usize, bool),
    Unlock(usize, bool),
    Rename(usize, String),
    Drop {
        payload: Vec<i32>,
        onto: usize,
        zone: Zone,
    },
}

struct Rename {
    key: u64,
    text: String,
    focus: bool,
    active_seen: bool,
}

/// What the tree keeps between frames.
#[derive(Default)]
pub struct Tree {
    /// The rows' right edge last frame (screen x): the header's icon columns line up with it (the tree's own padding, and a scrollbar only
    /// when the rows overflow).
    rows_right: Option<f32>,
    rename: Option<Rename>,

    /// The row to scroll to.
    pub scroll_to: Option<u64>,

    /// The row Up / Down steps from (the one last clicked or stepped to), and the one a Shift + click's range starts at.
    pub cursor: Option<u64>,
    pub anchor: Option<u64>,
}

/// What a header's column shows over the rows' own.
#[derive(Clone, Copy)]
pub enum Head {
    Icon(&'static str),
    Eye,
    Cursor,
}

fn icon_colour(on: bool, inherited_off: bool) -> u32 {
    if !on {
        theme::u32(theme::mix(theme::dim(), theme::palette_background(), 0.35))
    } else if inherited_off {
        theme::u32(theme::dim())
    } else {
        theme::u32(theme::text())
    }
}

pub fn draw_eye(dl: DrawList, c: Vec2, on: bool, inherited_off: bool) {
    let col = icon_colour(on, inherited_off);
    dl.ellipse(c, v2(6.5, 3.6), col, 20, 1.3);
    dl.circle_filled(c, 2.2, col);
    if !on {
        dl.line(v2(c.x - 6.0, c.y + 4.0), v2(c.x + 6.0, c.y - 4.0), col, 1.3);
    }
}

pub fn draw_cursor(dl: DrawList, c: Vec2, on: bool, inherited_off: bool) {
    let col = icon_colour(on, inherited_off);
    let tip = v2(c.x - 3.5, c.y - 6.0);
    dl.triangle_filled(tip, v2(tip.x, tip.y + 11.0), v2(tip.x + 7.5, tip.y + 8.0), col);
    dl.line(v2(tip.x + 3.0, tip.y + 8.0), v2(tip.x + 6.0, tip.y + 13.0), col, 1.8);
}

/// An icon (a glyph of the UI font) centred on `c`.
pub fn draw_icon(dl: DrawList, c: Vec2, icon: &str, col: u32) {
    let w = gui::calc_text_width(icon);
    dl.text(v2(c.x - w * 0.5, c.y - gui::text_line_height() * 0.5), col, icon);
}

impl Tree {
    /// The header over the rows: "Name", then an icon per column, each with what it is. `extra` draws a tool's own column before them, from
    /// the screen's `x` that they start at.
    pub fn header(&self, cols: &[(&str, &str, Head)], extra: impl FnOnce(Vec2, f32, f32, u32)) {
        let dl = gui::window_draw_list();
        let p0 = gui::cursor_screen_pos();
        let h = gui::text_line_height_with_spacing() + 2.0;
        let full = gui::content_region_avail().x;
        let right = self.rows_right.map(|r| (r - p0.x).min(full));
        let avail = right.unwrap_or(full - gui::style_scrollbar_size() - gui::style_frame_padding().x);
        let dim = theme::u32(theme::mix(theme::text(), theme::palette_background(), 0.35));
        dl.text(v2(p0.x + 6.0, p0.y + (h - gui::text_line_height()) * 0.5), dim, "Name");
        extra(p0, avail, h, dim);

        for (k, (id, tip, head)) in cols.iter().enumerate() {
            let x = p0.x + avail - (cols.len() - k) as f32 * ICON_WIDTH;
            gui::set_cursor_screen_pos(v2(x, p0.y));
            gui::invisible_button(id, v2(ICON_WIDTH, h), gui::BUTTON_LEFT);
            if gui::is_item_hovered() {
                gui::set_tooltip(tip);
            }

            let c = v2(x + ICON_WIDTH * 0.5, p0.y + h * 0.5);
            match head {
                Head::Icon(icon) => draw_icon(dl, c, icon, dim),
                Head::Eye => draw_eye(dl, c, true, false),
                Head::Cursor => draw_cursor(dl, c, true, false),
            }
        }

        gui::set_cursor_screen_pos(p0);
        gui::dummy(v2(full, h));
        dl.line(v2(p0.x, p0.y + h), v2(p0.x + full, p0.y + h), dim, 1.0);
    }

    pub fn begin_rename(&mut self, key: u64, text: String) {
        self.rename = Some(Rename { key, text, focus: true, active_seen: false });
    }

    pub fn renaming(&self) -> bool {
        self.rename.is_some()
    }

    /// The rows, in the current window (a child of its own that scrolls).
    pub fn draw(&mut self, rows: &mut dyn Rows, selection: &mut Selection) -> Vec<Event> {
        let row_h = gui::text_line_height_with_spacing() + 2.0;
        let dl = gui::window_draw_list();
        let mut events = vec![];
        if let Some(i) = self.scroll_to.take().and_then(|k| rows.find(k)) {
            let (y, h) = (i as f32 * row_h, gui::window_height());
            if y < gui::scroll_y() || y + row_h > gui::scroll_y() + h {
                gui::set_scroll_y((y - (h - row_h) * 0.5).max(0.0));
            }
        }

        let columns = rows.columns();
        let right = columns.width();
        gui::clipped_rows(rows.len(), row_h, |i| {
            gui::push_id_int(i as i32);
            let key = rows.key(i);
            let source = rows.source(i);
            let is_sel = source.is_some_and(|r| selection.contains(r)) || source.is_none() && self.cursor == Some(key);
            let p0 = gui::cursor_screen_pos();
            let avail = gui::content_region_avail().x;
            self.rows_right = Some(p0.x + avail);

            // A selectable's highlight reaches half the item spacing past it at the top and the bottom (to meet the next one in a list):
            // made that much shorter and moved down by half of it, it fills its own row exactly (it overlapped the rows around).
            let spacing = gui::item_spacing().y;
            gui::set_cursor_screen_pos(v2(p0.x, p0.y + spacing * 0.5));
            gui::set_next_item_allow_overlap();
            let size = v2(avail - right, (row_h - spacing).max(1.0));
            let clicked = gui::selectable_sized("##row", is_sel, gui::SELECTABLE_ALLOW_DOUBLE_CLICK, size);
            let row_hovered = gui::is_item_hovered();
            let (rmin, rmax) = (p0, v2(p0.x + avail - right, p0.y + row_h));
            if clicked && self.rename.as_ref().is_none_or(|r| r.key != key) {
                self.click(rows, selection, i);
                events.push(Event::Picked);
                if gui::is_mouse_double_clicked(0) {
                    events.push(Event::DoubleClicked(i));
                }
            }

            if gui::is_item_clicked_with(1) && !is_sel {
                self.cursor = Some(key);
                if let Some(r) = source {
                    selection.set(r);
                    self.anchor = Some(key);
                }
            }

            let dragged = rows.dragged();
            if let Some(name) = dragged.filter(|_| rows.draggable(i))
                && gui::begin_drag_drop_source()
            {
                let payload = rows.drag(i);
                gui::set_drag_drop_payload(name, &payload);
                gui::text(&format!("{} item{}", payload.len(), if payload.len() == 1 { "" } else { "s" }));
                gui::end_drag_drop_source();
            }

            let (branch, open, kids) = {
                let r = rows.row(i);
                (r.branch, r.open, r.kids)
            };
            if let Some(name) = dragged
                && gui::begin_drag_drop_target()
            {
                if let Some((payload, delivered)) = gui::accept_drag_drop_payload(name) {
                    let y = (gui::mouse_pos().y - rmin.y) / row_h;
                    let zone = match (branch, y) {
                        (true, y) if y < 0.25 => Zone::Before,
                        (true, y) if y > 0.75 => Zone::After,
                        (true, _) => Zone::Into,
                        (false, y) if y < 0.5 => Zone::Before,
                        _ => Zone::After,
                    };
                    if let Some(zone) = rows.drop_zone(i, zone) {
                        let c = theme::u32(theme::palette().highlight);
                        if zone == Zone::Into {
                            dl.rect(rmin, rmax, c, 2.0, 1.5);
                        } else {
                            let y = if zone == Zone::Before { rmin.y } else { rmax.y };
                            dl.line(v2(rmin.x, y), v2(rmax.x, y), c, 2.0);
                        }
                        if delivered {
                            events.push(Event::Drop { payload, onto: i, zone });
                        }
                    }
                }
                gui::end_drag_drop_target();
            }

            if gui::begin_popup_context_item("rowmenu") {
                rows.menu(i);
                gui::end_popup();
            }

            // What is drawn on the row.
            let row = rows.row(i);
            let cy = p0.y + row_h * 0.5;
            let x0 = p0.x + 4.0 + row.depth as f32 * 14.0;
            if branch && kids != 0 {
                let c = v2(x0 + 5.0, cy);
                let ac = theme::u32(theme::mix(theme::text(), theme::dim(), 0.4));
                if open {
                    dl.triangle_filled(v2(c.x - 4.0, c.y - 2.5), v2(c.x + 4.0, c.y - 2.5), v2(c.x, c.y + 3.5), ac);
                } else {
                    dl.triangle_filled(v2(c.x - 2.5, c.y - 4.0), v2(c.x - 2.5, c.y + 4.0), v2(c.x + 3.5, c.y), ac);
                }

                // A click on the arrow toggles; the row's own click does not select then.
                let m = gui::mouse_pos();
                if row_hovered && gui::is_mouse_clicked(0) && m.x >= x0 - 2.0 && m.x < x0 + 12.0 && m.y >= p0.y && m.y < p0.y + row_h {
                    events.push(Event::Open(i, !open));
                }
            }

            let colour = theme::u32(row.colour.unwrap_or_else(|| {
                if !row.shown.whole {
                    theme::dim()
                } else if !row.selectable.whole {
                    theme::mix(theme::text(), theme::dim(), 0.5)
                } else {
                    theme::text()
                }
            }));
            let mut tx = x0 + 16.0;
            if let Some((icon, c)) = row.mark {
                draw_icon(dl, v2(tx + 7.0, cy), icon, theme::u32(c));
                tx += 18.0;
            }

            if self.rename.as_ref().is_some_and(|r| r.key == key) {
                gui::set_cursor_screen_pos(v2(tx, p0.y));
                gui::set_next_item_width((avail - right - (tx - p0.x) - 4.0).max(60.0));
                if let Some(name) = self.rename_box() {
                    events.push(Event::Rename(i, name));
                }
            } else {
                dl.push_clip_rect(v2(tx, p0.y), v2(p0.x + avail - right - 2.0, p0.y + row_h));
                let ty = p0.y + (row_h - gui::text_line_height()) * 0.5;
                dl.text(v2(tx, ty), colour, &row.label);
                if let Some((note, c)) = &row.note {
                    dl.text(v2(tx + gui::calc_text_size(&row.label).x + 8.0, ty), theme::u32(*c), note);
                }
                dl.pop_clip_rect();
            }

            let Row { icon, tip, shown, selectable, .. } = row;
            rows.draw_columns(i, Place { at: p0, width: avail, height: row_h }, dl);
            let x = p0.x + avail - columns.middle - 3.0 * ICON_WIDTH;
            gui::set_cursor_screen_pos(v2(x, p0.y));
            gui::invisible_button("##type", v2(ICON_WIDTH, row_h), gui::BUTTON_LEFT);
            if gui::is_item_hovered() {
                gui::set_tooltip(&tip);
            }
            draw_icon(dl, v2(x + 0.5 * ICON_WIDTH, cy), icon, colour);

            // The eye and the cursor arrow.
            gui::set_cursor_screen_pos(v2(p0.x + avail - 2.0 * ICON_WIDTH, p0.y));
            if gui::invisible_button("##eye", v2(ICON_WIDTH, row_h), gui::BUTTON_LEFT) {
                events.push(Event::Show(i, !shown.own));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip(if shown.own { "Visible: click to hide" } else { "Hidden: click to show" });
            }
            draw_eye(dl, v2(p0.x + avail - 1.5 * ICON_WIDTH, cy), shown.own, shown.own && !shown.whole);
            gui::set_cursor_screen_pos(v2(p0.x + avail - ICON_WIDTH, p0.y));
            if gui::invisible_button("##act", v2(ICON_WIDTH, row_h), gui::BUTTON_LEFT) {
                events.push(Event::Unlock(i, !selectable.own));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip(if selectable.own { "Selectable: click to lock" } else { "Locked: click to make selectable" });
            }
            draw_cursor(dl, v2(p0.x + avail - 0.5 * ICON_WIDTH, cy), selectable.own, selectable.own && !selectable.whole);

            // Dear ImGui 1.92 wants an item, not a bare cursor move, to advance to the next row; the item spacing it adds is taken off, so
            // that the next row starts row_h below.
            gui::set_cursor_screen_pos(p0);
            gui::dummy(v2(avail, row_h - gui::item_spacing().y));
            gui::pop_id();
        });
        events
    }

    /// A click on a row: it alone; with Ctrl it comes or goes; with Shift the rows from the anchor to it.
    fn click(&mut self, rows: &dyn Rows, selection: &mut Selection, i: usize) {
        let io = gui::io();
        self.cursor = Some(rows.key(i));
        let Some(r) = rows.source(i) else { return };
        if io.KeyCtrl {
            selection.toggle(r);
        } else if io.KeyShift && !selection.is_empty() && self.anchor.is_some() {
            if let Some(a) = self.anchor.and_then(|a| rows.find(a)) {
                select_range(rows, selection, a, i, false);
            }
        } else {
            selection.set(r);
            self.anchor = Some(rows.key(i));
        }
    }

    /// The field a name is typed in: the name, once Enter takes it.
    fn rename_box(&mut self) -> Option<String> {
        let r = self.rename.as_mut()?;
        if std::mem::take(&mut r.focus) {
            gui::set_keyboard_focus_here(0);
            r.active_seen = false;
        }
        let flags = gui::INPUT_ENTER_RETURNS_TRUE | gui::INPUT_AUTO_SELECT_ALL;
        let enter = gui::input_text("##rename", None, &mut r.text, 128, flags);
        r.active_seen |= gui::is_item_active();
        if enter {
            return self.rename.take().map(|r| r.text);
        }
        if gui::is_key_pressed(gui::KEY_ESCAPE, true) || r.active_seen && !gui::is_item_active() {
            self.rename = None;
        }
        None
    }

    /// The arrow keys while the panel has the keyboard (not typing in its filter or a rename), as a tree view's: Up / Down select the row
    /// above or below the one picked last, as a click there would (with Shift, the rows from the anchor to it, as Shift + click); Right
    /// opens a closed row and goes into an open one (its first row), Left closes an open one and goes to the row holding anything else.
    pub fn keys(&mut self, rows: &dyn Rows, selection: &mut Selection) -> Option<Event> {
        if !gui::is_window_focused_with_children() || gui::io().WantTextInput || self.rename.is_some() || rows.is_empty() {
            return None;
        }
        let key = [gui::KEY_DOWN_ARROW, gui::KEY_UP_ARROW, gui::KEY_LEFT_ARROW, gui::KEY_RIGHT_ARROW]
            .into_iter()
            .position(|k| gui::is_key_pressed(k, true))?;
        let (down, up, left) = (key == 0, key == 1, key == 2);

        // From the row picked last (the selection's last row in the tree when it was made elsewhere); none: the first or last row.
        let selected = |i: usize| rows.source(i).is_none_or(|r| selection.contains(r));
        let last = || selection.items().last().and_then(|r| rows.find(r.item));
        let at = self.cursor.and_then(|c| rows.find(c)).filter(|&i| selected(i)).or_else(last);
        let next = match at {
            None if down || !(up || left) => 0,
            None => rows.len() - 1,
            Some(i) if down => (i + 1).min(rows.len() - 1),
            Some(i) if up => i.saturating_sub(1),
            Some(i) => {
                let r = rows.row(i);
                if r.branch && r.open == left {
                    return Some(Event::Open(i, !left));
                }
                if left {
                    // The row above it one level up.
                    (0..i).rev().find(|&p| rows.row(p).depth < r.depth)?
                } else {
                    Some(i + 1).filter(|&n| r.branch && r.kids > 0 && n < rows.len() && rows.row(n).depth > r.depth)?
                }
            }
        };

        let range = self.anchor.filter(|_| gui::io().KeyShift && (up || down)).and_then(|a| rows.find(a));
        if let Some(a) = range {
            select_range(rows, selection, a, next, true);
        } else if let Some(r) = rows.source(next) {
            selection.set(r);
            self.anchor = Some(rows.key(next));
        }
        self.cursor = Some(rows.key(next));
        self.scroll_to = self.cursor;
        Some(Event::Picked)
    }
}

/// Selects the rows between two (`alone`: nothing else stays selected).
fn select_range(rows: &dyn Rows, selection: &mut Selection, a: usize, b: usize, alone: bool) {
    let mut now = if alone { vec![] } else { selection.items().to_vec() };
    let mut seen: HashSet<SourceRef> = now.iter().copied().collect();
    now.extend((a.min(b)..=a.max(b)).filter_map(|x| rows.source(x)).filter(|r| seen.insert(*r)));
    selection.replace(now);
}

/// A type the filter lists: its key, icon, name and what its tooltip says, how many there are and whether it is shown.
pub struct Type {
    pub key: String,
    pub icon: &'static str,
    pub name: String,
    pub tip: String,
    pub count: usize,
    pub shown: bool,
}

/// The name filter, and the types' filter at its right: a button (lit, with the count, while some are hidden) that opens the types with
/// their icons and counts. A right click shows that type alone; a right click on the only one shown shows them all again. The types that
/// change, and whether each is shown now.
pub fn filters(text: &mut String, hint: &str, hidden: usize, types: impl FnOnce() -> Vec<Type>) -> Vec<(String, bool)> {
    let label = if hidden == 0 { icons::FUNNEL.to_owned() } else { format!("{} {hidden}", icons::FUNNEL) };
    let width = gui::calc_text_width(&label) + gui::style_frame_padding().x * 2.0;
    gui::set_next_item_width(-(width + gui::item_spacing().x));
    gui::input_text("##treefilter", Some(hint), text, 256, 0);
    gui::same_line();
    if hidden != 0 {
        let h = theme::palette().highlight;
        gui::push_style_color(gui::COL_TEXT, gui::v4(h[0], h[1], h[2], h[3]));
    }
    if gui::button(&format!("{label}##typefilter")) {
        gui::open_popup("typefilter");
    }
    if hidden != 0 {
        gui::pop_style_color(1);
    }
    if gui::is_item_hovered() {
        let tip = format!("{hidden} type(s) hidden: click to choose");
        gui::set_tooltip(if hidden == 0 { "Types shown: all" } else { &tip });
    }
    if !gui::begin_popup("typefilter") {
        return vec![];
    }

    let types = types();
    let mut change = vec![];
    let all = |on: bool| types.iter().map(|t| (t.key.clone(), on)).collect();
    if gui::small_button("All") {
        change = all(true);
    }
    if gui::is_item_hovered() {
        gui::set_tooltip("Shows every type in the tree and the viewport.");
    }
    gui::same_line();
    if gui::small_button("None") {
        change = all(false);
    }
    if gui::is_item_hovered() {
        gui::set_tooltip("Hides every type from the tree and the viewport.");
    }
    gui::same_line();
    gui::text_disabled("Right click: only that one");
    gui::separator();
    for t in &types {
        let mut on = t.shown;
        if gui::checkbox(&format!("{}  {}  ({})##ty{}", t.icon, t.name, t.count, t.key), &mut on) {
            change = vec![(t.key.clone(), on)];
        }
        if gui::is_item_clicked_with(1) {
            let only = types.iter().all(|x| x.shown == (x.key == t.key));
            change = types.iter().map(|x| (x.key.clone(), only || x.key == t.key)).collect();
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(&t.tip);
        }
    }
    gui::end_popup();
    change
}
