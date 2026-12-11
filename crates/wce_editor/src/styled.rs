//! The styled controls the tools share (first made for the Tile tool's texture rules and biomes windows): a label column and a value
//! column that fill the panel's width and keep their places whatever is switched on, toggles over a row's width, segmented choices
//! (one of a few), lit toggle buttons, wide and primary buttons, swatches, section headers. Drawn with the window's draw list over
//! invisible buttons.

use crate::{gui, theme};

/// Space between segments and between swatches, pixels.
pub const GAP: f32 = 3.0;

/// The rounding of a chip, pixels.
pub const ROUNDING: f32 = 2.0;

/// The label column's width: a third of the window, 90 to 150 pixels. Asked at the start of a line.
fn label_width() -> f32 {
    (gui::content_region_avail().x * 0.32).clamp(90.0, 150.0)
}

/// A row's place: where its value column starts (window x) and how wide it is.
#[derive(Clone, Copy)]
pub struct Row {
    pub x: f32,
    pub width: f32,
}

impl Row {
    /// The cursor to the value column of a new line (a second line of the same row).
    pub fn next_line(self) {
        gui::set_cursor_pos_x(self.x);
    }
}

/// A row with a label: the label (with its tooltip) in the label column, the cursor then in the value column.
pub fn row(label: &str, tip: &str) -> Row {
    row_at(label_width(), label, tip)
}

/// [`row`] lined up with the Inspector's property grid (its label column, `gui::label_column`), for a tool's rows below it.
pub fn inspector_row(label: &str, tip: &str) -> Row {
    row_at(grid_label_width(), label, tip)
}

/// [`toggle_row`] lined up with the Inspector's property grid.
pub fn inspector_toggle_row(id: &str, label: &str, on: &mut bool, tip: &str) -> (Row, bool) {
    toggle_row_at(grid_label_width(), id, label, on, tip)
}

/// The grid's label column from the cursor (`gui::label_column` counts from the window's edge, the padding included).
fn grid_label_width() -> f32 {
    gui::label_column() - gui::cursor_pos_x()
}

fn row_at(lw: f32, label: &str, tip: &str) -> Row {
    let start = gui::cursor_pos_x();
    let avail = gui::content_region_avail().x;
    gui::align_text_to_frame_padding();
    gui::text_colored(theme::dim(), label);
    if !tip.is_empty() && gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }

    gui::same_line_at(start + lw);
    Row { x: start + lw, width: (avail - lw).max(60.0) }
}

/// A row whose label is a check box (on or off); whether it was clicked.
pub fn toggle_row(id: &str, label: &str, on: &mut bool, tip: &str) -> (Row, bool) {
    toggle_row_at(label_width(), id, label, on, tip)
}

fn toggle_row_at(lw: f32, id: &str, label: &str, on: &mut bool, tip: &str) -> (Row, bool) {
    let start = gui::cursor_pos_x();
    let avail = gui::content_region_avail().x;
    let clicked = toggle_chip(id, label, *on, lw - gui::item_spacing().x, tip);
    if clicked {
        *on = !*on;
    }

    gui::same_line_at(start + lw);
    (Row { x: start + lw, width: (avail - lw).max(60.0) }, clicked)
}

pub fn frame_bg() -> [f32; 4] {
    let c = gui::style_color(gui::COL_FRAME_BG);
    [c.x, c.y, c.z, c.w]
}

/// The editor's accent: the colour of its check marks and sliders' grabs.
pub fn accent() -> [f32; 4] {
    let c = gui::style_color(gui::COL_CHECK_MARK);
    [c.x, c.y, c.z, c.w]
}

/// The fill of a lit choice or a main action: a held button's, as the editor's lit buttons are.
fn lit() -> [f32; 4] {
    let c = gui::style_color(gui::COL_BUTTON_ACTIVE);
    [c.x, c.y, c.z, c.w]
}

/// A chip's colours: its fill and its text, lit or not, hovered or held.
pub fn chip_colours(on: bool, hovered: bool, held: bool) -> ([f32; 4], [f32; 4]) {
    let base = frame_bg();
    let fill = match (on, hovered || held) {
        (true, false) => lit(),
        (true, true) => theme::mix(lit(), theme::text(), 0.12),
        (false, false) => base,
        (false, true) => theme::mix(base, theme::text(), 0.12),
    };
    (fill, theme::text())
}

/// Text centred in a box, clipped to it.
pub fn centred_text(dl: gui::DrawList, min: gui::Vec2, max: gui::Vec2, colour: [f32; 4], text: &str) {
    let w = gui::calc_text_width(text);
    let h = gui::text_line_height();
    let x = (min.x + (max.x - min.x - w) * 0.5).max(min.x + 4.0);
    let y = min.y + (max.y - min.y - h) * 0.5;
    dl.push_clip_rect(min, max);
    dl.text(gui::v2(x, y), theme::u32(colour), text);
    dl.pop_clip_rect();
}

/// A toggle: a check box and its label over `width` (all of it clickable, lit under the mouse), as the editor's check boxes look;
/// true when clicked.
pub fn toggle_chip(id: &str, label: &str, on: bool, width: f32, tip: &str) -> bool {
    let h = gui::frame_height();
    let at = gui::cursor_screen_pos();
    let clicked = gui::invisible_button(&format!("##{id}"), gui::v2(width.max(h), h), 0);
    let (hovered, held) = (gui::is_item_hovered(), gui::is_item_active());
    if hovered && !tip.is_empty() {
        gui::set_tooltip(tip);
    }

    let dl = gui::window_draw_list();
    let max = gui::v2(at.x + width.max(h), at.y + h);
    if hovered || held {
        dl.rect_filled(at, max, theme::u32(theme::mix(theme::palette_background(), theme::text(), 0.06)), ROUNDING);
    }

    // The box, the frame's colour as a check box's; its mark in the accent.
    let (b0, b1) = (gui::v2(at.x + 2.0, at.y + 2.0), gui::v2(at.x + h - 2.0, at.y + h - 2.0));
    let (fill, _) = chip_colours(false, hovered, held);
    dl.rect_filled(b0, b1, theme::u32(fill), ROUNDING);
    if on {
        let s = b1.x - b0.x;
        let mark = [
            gui::v2(b0.x + s * 0.22, b0.y + s * 0.52),
            gui::v2(b0.x + s * 0.42, b0.y + s * 0.72),
            gui::v2(b0.x + s * 0.78, b0.y + s * 0.3),
        ];
        dl.polyline(&mark, theme::u32(accent()), false, (s * 0.12).max(1.5));
    }

    dl.push_clip_rect(at, max);
    dl.text(gui::v2(at.x + h + 4.0, at.y + (h - gui::text_line_height()) * 0.5), theme::u32(theme::text()), label);
    dl.pop_clip_rect();
    clicked
}

/// A toggle as a button: a chip over `width`, its label centred, lit while `on` (a mode the viewport is in, as a brush); true when
/// clicked.
pub fn toggle_button(id: &str, label: &str, on: bool, width: f32, tip: &str) -> bool {
    let h = gui::frame_height();
    let at = gui::cursor_screen_pos();
    let clicked = gui::invisible_button(&format!("##{id}"), gui::v2(width.max(h), h), 0);
    let (hovered, held) = (gui::is_item_hovered(), gui::is_item_active());
    if hovered && !tip.is_empty() {
        gui::set_tooltip(tip);
    }

    let max = gui::v2(at.x + width.max(h), at.y + h);
    let (fill, text) = chip_colours(on, hovered, held);
    let dl = gui::window_draw_list();
    dl.rect_filled(at, max, theme::u32(fill), ROUNDING);
    centred_text(dl, at, max, text, label);
    clicked
}

/// Segmented chips: one of `options`, `current` lit (none: none is), over `width`; the one clicked.
pub fn segmented(id: &str, options: &[&str], current: Option<usize>, width: f32) -> Option<usize> {
    segmented_tips(id, options, &[], current, width)
}

/// [`segmented`] with a tooltip per option (`tips[i]`, missing or empty: none; an option's label too long for its chip shows as its
/// tooltip then).
pub fn segmented_tips(id: &str, options: &[&str], tips: &[&str], current: Option<usize>, width: f32) -> Option<usize> {
    let n = options.len().max(1);
    let h = gui::frame_height();
    let w = ((width - GAP * (n - 1) as f32) / n as f32).max(12.0);
    let dl = gui::window_draw_list();
    let mut picked = None;
    gui::push_id(id);
    for (i, label) in options.iter().enumerate() {
        if i > 0 {
            gui::same_line_spacing(GAP);
        }

        let at = gui::cursor_screen_pos();
        if gui::invisible_button(&format!("##s{i}"), gui::v2(w, h), 0) {
            picked = Some(i);
        }

        if gui::is_item_hovered() {
            match tips.get(i).filter(|t| !t.is_empty()) {
                Some(tip) => gui::set_tooltip(tip),
                None if gui::calc_text_width(label) > w - 8.0 => gui::set_tooltip(label),
                None => {}
            }
        }

        let (fill, text) = chip_colours(current == Some(i), gui::is_item_hovered(), gui::is_item_active());
        let max = gui::v2(at.x + w, at.y + h);
        dl.rect_filled(at, max, theme::u32(fill), ROUNDING);
        centred_text(dl, at, max, text, label);
    }

    gui::pop_id();
    picked
}

/// A chip with a colour mark before its label (a ground type), lit when `on`, over `width`; true when clicked.
pub fn colour_chip(id: &str, label: &str, colour: [f32; 4], on: bool, width: f32, tip: &str) -> bool {
    let h = gui::frame_height();
    let at = gui::cursor_screen_pos();
    let clicked = gui::invisible_button(&format!("##{id}"), gui::v2(width.max(h), h), 0);
    let (hovered, held) = (gui::is_item_hovered(), gui::is_item_active());
    if hovered && !tip.is_empty() {
        gui::set_tooltip(tip);
    }

    let dl = gui::window_draw_list();
    let max = gui::v2(at.x + width.max(h), at.y + h);
    let (fill, text) = chip_colours(on, hovered, held);
    dl.rect_filled(at, max, theme::u32(fill), ROUNDING);
    let s = h * 0.45;
    let (m0, m1) = (gui::v2(at.x + 5.0, at.y + (h - s) * 0.5), gui::v2(at.x + 5.0 + s, at.y + (h + s) * 0.5));
    dl.rect_filled(m0, m1, theme::u32(colour), ROUNDING);
    dl.push_clip_rect(at, max);
    dl.text(gui::v2(m1.x + 5.0, at.y + (h - gui::text_line_height()) * 0.5), theme::u32(text), label);
    dl.pop_clip_rect();
    clicked
}

/// A button over a row's (or the line's) width, with a tooltip shown disabled too; true when clicked.
pub fn wide_button(label: &str, width: f32, enabled: bool, tip: &str) -> bool {
    gui::begin_disabled(!enabled);
    let clicked = gui::button_sized(label, gui::v2(width, 0.0));
    gui::end_disabled();
    if !tip.is_empty() && gui::is_item_hovered_allow_disabled() {
        gui::set_tooltip(tip);
    }

    clicked
}

/// [`wide_button`] lit as the main action of its section (Flip, Create).
pub fn primary_button(label: &str, width: f32, enabled: bool, tip: &str) -> bool {
    let c = lit();
    gui::push_style_color(gui::COL_BUTTON, gui::v4(c[0], c[1], c[2], c[3]));
    let clicked = wide_button(label, width, enabled, tip);
    gui::pop_style_color(1);
    clicked
}

/// A clickable texture swatch: the picture (a placeholder while it is being made), a frame lit when selected, a caption under it.
pub fn swatch(id: &str, image: Option<u64>, size: f32, selected: bool, caption: &str, tip: &str) -> bool {
    let caption_h = if caption.is_empty() { 0.0 } else { gui::text_line_height() + 2.0 };
    let at = gui::cursor_screen_pos();
    let clicked = gui::invisible_button(&format!("##{id}"), gui::v2(size, size + caption_h), 0);
    let hovered = gui::is_item_hovered();
    if hovered && !tip.is_empty() {
        gui::set_tooltip(tip);
    }

    let dl = gui::window_draw_list();
    let max = gui::v2(at.x + size, at.y + size);
    match image {
        Some(id) => dl.image(id, at, max, gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), gui::col32(255, 255, 255, 255)),
        None => dl.rect_filled(at, max, theme::u32(frame_bg()), ROUNDING),
    }

    let (frame, thick) = if selected {
        (accent(), 2.5)
    } else if hovered {
        (theme::text(), 1.5)
    } else {
        (theme::mix(frame_bg(), theme::text(), 0.2), 1.0)
    };
    dl.rect(at, max, theme::u32(frame), 3.0, thick);
    if !caption.is_empty() {
        let colour = if selected { accent() } else { theme::dim() };
        centred_text(dl, gui::v2(at.x - GAP, max.y + 1.0), gui::v2(max.x + GAP, max.y + caption_h), colour, caption);
    }

    clicked
}

/// Swatches across a width: their size so that `n` fit with gaps, at most `max`.
pub fn swatch_size(n: usize, width: f32, max: f32) -> f32 {
    ((width - GAP * 2.0 * (n.saturating_sub(1)) as f32) / n.max(1) as f32).min(max)
}

/// The space between swatches on a line.
pub fn swatch_gap() {
    gui::same_line_spacing(GAP * 2.0);
}

/// An icon button of the editor's small-button look, with a tooltip.
pub fn icon_button(icon: &str, id: &str, tip: &str) -> bool {
    icon_button_enabled(icon, id, true, tip)
}

/// An icon button of the editor's small-button look, greyed out unless `enabled`, its tooltip shown disabled too.
pub fn icon_button_enabled(icon: &str, id: &str, enabled: bool, tip: &str) -> bool {
    gui::begin_disabled(!enabled);
    let clicked = gui::small_button(&format!("{icon}##{id}"));
    gui::end_disabled();
    if !tip.is_empty() && gui::is_item_hovered_allow_disabled() {
        gui::set_tooltip(tip);
    }

    clicked
}

/// A section's title (as `gui::separator_text` draws one) with icon buttons at its right: `(icon, id, tooltip, enabled)`; the one
/// clicked.
pub fn section(title: &str, buttons: &[(&str, &str, &str, bool)]) -> Option<usize> {
    let start = gui::cursor_screen_pos();
    let avail = gui::content_region_avail().x;
    let spacing = gui::item_spacing().x;
    let width = buttons.iter().map(|b| gui::button_width(b.0)).sum::<f32>() + spacing * buttons.len().saturating_sub(1) as f32;
    let line = theme::u32(theme::mix(frame_bg(), theme::text(), 0.25));
    let dl = gui::window_draw_list();

    // The title, a short line before it and a line after it up to the buttons.
    gui::set_cursor_screen_pos(gui::v2(start.x + 20.0, start.y));
    gui::align_text_to_frame_padding();
    gui::text(title);
    let (lo, hi) = gui::item_rect();
    let y = (lo.y + hi.y) * 0.5;
    dl.line(gui::v2(start.x, y), gui::v2(start.x + 12.0, y), line, 1.0);
    let end = start.x + avail - width - 8.0;
    if end > hi.x + 8.0 {
        dl.line(gui::v2(hi.x + 8.0, y), gui::v2(end, y), line, 1.0);
    }

    let mut clicked = None;
    for (i, (icon, id, tip, enabled)) in buttons.iter().enumerate() {
        if i == 0 {
            gui::same_line();
            gui::set_cursor_screen_pos(gui::v2(start.x + avail - width, start.y));
        } else {
            gui::same_line();
        }

        gui::begin_disabled(!enabled);
        if gui::button(&format!("{icon}##{id}")) {
            clicked = Some(i);
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(tip);
        }
    }

    clicked
}

/// The title of a tool's part of the Inspector, with a close button at its right; whether it was clicked.
pub fn inspector_header(title: &str, tip: &str) -> bool {
    let close = section(title, &[(crate::icons::X, "closepart", "Close (the Inspector shows the selection again)", true)]).is_some();
    if !tip.is_empty() {
        gui::push_text_wrap_pos(0.0);
        gui::text_disabled(tip);
        gui::pop_text_wrap_pos();
    }

    gui::spacing();
    close
}
