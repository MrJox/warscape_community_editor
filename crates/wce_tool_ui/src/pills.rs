//! The tools' own pills of chips over the viewport, and the chips that choose a value (a climate, a season, a kind of weather).

use wce_editor::chips::{begin_chip_popup, chip, end_chip_popup};
use wce_editor::editor::Editor;
use wce_editor::{gui, theme};

/// A pill at `at` with the chips `draw` draws in a line; `width` becomes the pill's.
pub fn pill(id: &str, at: gui::Vec2, width: &mut f32, draw: impl FnOnce()) {
    gui::set_cursor_screen_pos(at);
    gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
    if gui::begin_pill(id) {
        draw();
    }

    gui::end_child();
    let (lo, hi) = gui::item_rect();
    *width = hi.x - lo.x;
    gui::pop_style_color(1);
}

/// Where a pill `width` wide goes at the top left of the image (`origin`, `size`): beside the compass, or under it when the image is too
/// narrow for both.
pub fn top_left(e: &Editor, origin: gui::Vec2, size: gui::Vec2, width: f32) -> gui::Vec2 {
    let compass_left = origin.x + size.x * 0.5 - (size.x - 16.0).min(360.0) * 0.5;
    let beside = !e.viewport.show_compass || origin.x + 8.0 + width + 8.0 <= compass_left;
    gui::v2(origin.x + 8.0, origin.y + if beside { 6.0 } else { 58.0 })
}

/// A value a chip's popup lists; `tip` says why it is not enabled, or is marked.
pub struct ChipValue {
    pub label: String,
    pub current: bool,
    pub enabled: bool,
    pub tip: &'static str,
}

/// A chip that opens a popup under it, begun when this is true: end it with `chips::end_chip_popup`. `name` makes the ids.
pub fn popup_chip(on: bool, icon: &str, name: &str, tip: &str) -> bool {
    let popup = format!("chip{name}");
    if chip(on, icon, &format!("button{name}"), tip) {
        gui::open_popup(&popup);
    }

    gui::same_line_touching();
    begin_chip_popup(&popup)
}

/// The values in a chip's popup under their `title`; the one picked.
pub fn value_rows(title: &str, values: &[ChipValue]) -> Option<usize> {
    let mut picked = None;
    gui::text_disabled(title);
    for (k, v) in values.iter().enumerate() {
        gui::begin_disabled(!v.enabled);
        if gui::selectable(&v.label, v.current, 0) {
            picked = Some(k);
        }

        if !v.tip.is_empty() && gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(v.tip);
        }

        gui::end_disabled();
    }

    picked
}

/// A chip that chooses a value: its popup lists `values` under `title`. The one picked.
pub fn value_chip(on: bool, icon: &str, name: &str, tip: &str, title: &str, values: impl FnOnce() -> Vec<ChipValue>) -> Option<usize> {
    if !popup_chip(on, icon, name, tip) {
        return None;
    }

    let picked = value_rows(title, &values());
    end_chip_popup();
    picked
}
