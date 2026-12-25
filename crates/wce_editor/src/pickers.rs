//! Pickers the tools share: a combo with a filter over a long list (units, factions, slots, files of the packs).

use std::collections::HashMap;

pub use wce_game_lists::Item;

use crate::gui;

/// Whether `item` has every word of `filter` (lower case, space separated) in it, any case.
pub fn matches(item: &str, words: &[String]) -> bool {
    let item = item.to_lowercase();
    words.iter().all(|w| item.contains(w.as_str()))
}

/// A combo listing `items` with a filter box at its top (the words of `filter`, in any order and case): the item picked, if one was.
/// `value` is what it shows closed, and the item marked in the list.
pub fn search_combo<S: AsRef<str>>(label: &str, tip: &str, filter: &mut String, value: &str, items: &[S]) -> Option<String> {
    let mut picked = None;
    let open = gui::begin_combo(label, value);
    if !tip.is_empty() && gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }

    if open {
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::input_text(&format!("##{label}_filter"), Some("filter"), filter, 128, 0);
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let shown: Vec<&str> = items.iter().map(AsRef::as_ref).filter(|i| matches(i, &words)).collect();
        gui::clipped(shown.len(), |k| {
            if gui::selectable(shown[k], shown[k] == value, 0) {
                picked = Some(shown[k].to_owned());
            }
        });

        gui::end_combo();
    }

    picked
}

/// A small button that opens a filtered list of `items` (the long lists a combo is too narrow for: files of the packs): the item picked.
pub fn pick_button<S: AsRef<str>>(id: &str, tip: &str, filter: &mut String, current: &str, items: &[S]) -> Option<String> {
    let popup = format!("##pick_popup{id}");
    if gui::small_button(&format!("...##{id}")) {
        gui::open_popup(&popup);
    }

    if !tip.is_empty() && gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }

    let mut picked = None;
    if gui::begin_popup(&popup) {
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(560.0);
        gui::input_text(&format!("##{id}_filter"), Some("filter: words in any order"), filter, 128, 0);
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let shown: Vec<&str> = items.iter().map(AsRef::as_ref).filter(|i| matches(i, &words)).collect();
        gui::text_colored(crate::theme::dim(), &format!("{} of {}", shown.len(), items.len()));
        if gui::begin_child(&format!("##{id}_list"), gui::v2(560.0, 320.0), 0, 0) {
            gui::clipped(shown.len(), |k| {
                if gui::selectable(shown[k], shown[k].eq_ignore_ascii_case(current), 0) {
                    picked = Some(shown[k].to_owned());
                    gui::close_current_popup();
                }
            });
        }

        gui::end_child();
        gui::end_popup();
    }

    picked
}

/// The filters typed into the pickers, by picker id (kept between frames).
#[derive(Default)]
pub struct Filters(HashMap<String, String>);

impl Filters {
    /// The filter of the picker `id`.
    pub fn get_mut(&mut self, id: &str) -> &mut String {
        self.0.entry(id.to_owned()).or_default()
    }
}

/// A combo of `items` (the game's lists: `wce_game_lists`) showing `shown` while closed; open, a filter on top narrows it (names and
/// keys). The item picked, if any.
pub fn item_picker(filters: &mut Filters, id: &str, shown: &str, items: &[Item], width: f32) -> Option<String> {
    item_picker_of(filters, id, shown, || items.into(), width)
}

/// [`item_picker`] of a list put together only while it is open.
pub fn item_picker_of<'a>(
    filters: &mut Filters,
    id: &str,
    shown: &str,
    items: impl FnOnce() -> std::borrow::Cow<'a, [Item]>,
    width: f32,
) -> Option<String> {
    let mut picked = None;
    gui::set_next_item_width(width);
    if gui::begin_combo(&format!("##{id}"), shown) {
        let items = items();
        let filter = filters.get_mut(id);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(-1.0);
        gui::input_text(&format!("##{id}_filter"), Some("type to search"), filter, 128, 0);
        let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let shown_items: Vec<&Item> = items.iter().filter(|i| matches(&format!("{} {}", i.name, i.key), &words)).collect();
        if shown_items.is_empty() {
            gui::text_disabled(if items.is_empty() { "Loading..." } else { "Nothing matches" });
        }

        gui::clipped(shown_items.len(), |k| {
            let i = shown_items[k];
            let label = if i.name == i.key { i.key.clone() } else { format!("{}  ({})", i.name, i.key) };
            if gui::selectable(&format!("{label}##{k}"), i.key == shown, 0) {
                picked = Some(i.key.clone());
            }
        });
        gui::end_combo();
    }

    picked
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn every_word_in_any_order_and_case() {
        let words = |f: &str| f.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
        assert!(matches("att_rom_Legio_comitatenses", &words("COMIT rom")));
        assert!(!matches("att_rom_legio", &words("rom horse")));
        assert!(matches("anything", &words("")));
    }
}
