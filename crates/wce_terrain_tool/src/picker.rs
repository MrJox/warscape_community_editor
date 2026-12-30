//! What the panels that edit a map's cells share: the filtered list a tile, a variation or a palette entry is chosen from, the cell
//! layers' names, and the rectangles of cells.

use wce_editor::gui;
use wce_terrain::LayerRole;

/// The most entries a list shows (the filter narrows it).
const LIST_MAX: usize = 400;

/// A colour before what follows it on the line.
pub fn swatch(c: [u8; 4]) {
    let pos = gui::cursor_screen_pos();
    gui::window_draw_list().rect_filled(pos, gui::v2(pos.x + 14.0, pos.y + 14.0), gui::col32(c[0], c[1], c[2], 255), 2.0);
    gui::dummy(gui::v2(18.0, 14.0));
    gui::same_line();
}

/// The height of a list that takes what is left of its panel: `after` is what is drawn under it. Never under `least`: a panel too short
/// for that scrolls.
pub fn list_height(least: f32, after: f32) -> f32 {
    (gui::content_region_avail().y - after).floor().max(least)
}

/// A list with a filter over it.
#[derive(Default)]
pub struct Picker {
    filter: String,
    /// Where the list ended this frame, and the height of what was drawn under it in the last one.
    bottom: f32,
    after: f32,
}

impl Picker {
    /// Draws the filter (`hint` in it while empty) and the entries it leaves: each its name and, a palette's, its colour as a swatch;
    /// `current` says which is chosen now. The list takes the height the panel has left, `least` pixels at the fewest;
    /// [`Self::end`] is called once what goes under it is drawn. The entry clicked.
    pub fn draw<'a>(
        &mut self,
        id: &str,
        hint: &str,
        least: f32,
        entries: impl Iterator<Item = (&'a str, Option<[u8; 4]>)>,
        current: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        gui::set_next_item_width(-1.0);
        gui::input_text(&format!("##filter {id}"), Some(hint), &mut self.filter, 128, 0);
        let needle = self.filter.to_lowercase();
        let found: Vec<(usize, (&str, Option<[u8; 4]>))> =
            entries.enumerate().filter(|(_, (n, _))| needle.is_empty() || n.to_lowercase().contains(&needle)).collect();
        let mut picked = None;
        if gui::begin_child(&format!("{id} list"), gui::v2(0.0, list_height(least, self.after)), 1, 0) {
            for &(i, (name, colour)) in found.iter().take(LIST_MAX) {
                gui::push_id_int(i as i32);
                if let Some(c) = colour {
                    swatch(c);
                }

                if gui::selectable(name, current(i), 0) {
                    picked = Some(i);
                }

                gui::pop_id();
            }

            if found.len() > LIST_MAX {
                gui::text_disabled(&format!("{} more: narrow the filter", found.len() - LIST_MAX));
            }
        }

        gui::end_child();
        self.bottom = gui::cursor_screen_pos().y;
        picked
    }

    /// All that goes under the list is drawn: the list leaves that much room.
    pub fn end(&mut self) {
        self.after = gui::cursor_screen_pos().y - self.bottom;
    }
}

/// A cell layer's name in the panels.
pub fn role_name(role: &LayerRole) -> String {
    match role {
        LayerRole::TileMap => "tile map".to_owned(),
        LayerRole::Climate => "climates".to_owned(),
        LayerRole::Culture => "cultures".to_owned(),
        LayerRole::Snow(s) if s.is_empty() => "snow".to_owned(),
        LayerRole::Snow(s) => format!("snow ({s})"),
        LayerRole::SeasonMask(s) => format!("season mask ({s})"),
        LayerRole::Layout => "layout".to_owned(),
        LayerRole::NoGo => "no-go map".to_owned(),
        LayerRole::Trees => "trees".to_owned(),
    }
}

/// Whether two rectangles of cells (left, top, right, bottom; the ends past them) share a cell.
pub fn overlap(a: [i64; 4], b: [i64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
