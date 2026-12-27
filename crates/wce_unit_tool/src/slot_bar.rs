//! The slot's settings, under the tree in the Structure panel: those of the selected slot, or of the slot the selected node is in. Its name,
//! what its part hangs from (the body, a weapon bone the animations move, a point of the model above it; picked from a list or typed, with
//! a warning for one nothing there has), and how often it is filled.

use wce_editor::editor::Editor;
use wce_editor::pickers::{matches, pick_button};
use wce_editor::{gui, icons, styled, theme};
use wce_formats::variant_mesh::{Node, NodePath, Slot, VariantMeshFile};
use wce_render::unit_assembly::attachment_points;

use super::{UnitTool, document, file_name, gesture, number, parent_model};
use crate::problems::weapon_points;

const DIFFERENT: &str = "use_different_attach_point_parts";

/// The slot of a node: itself, or the one it is an alternative of. `None` for the root.
pub(super) fn slot_of(path: &NodePath) -> Option<NodePath> {
    let len = if path.len() % 2 == 1 { path.len() } else { path.len().checked_sub(1)? };
    Some(path[..len].to_vec())
}

/// The points an `attach_point` names: a ship's may name several, by commas.
fn points_of(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

/// A list of points with one more, or without it.
fn toggled(value: &str, point: &str) -> String {
    let mut points = points_of(value);
    match points.iter().position(|p| p.eq_ignore_ascii_case(point)) {
        Some(k) => {
            points.remove(k);
        }
        None => points.push(point.to_owned()),
    }

    points.join(",")
}

/// What a slot of the open file can hang from.
#[derive(Clone, Default)]
pub(super) struct Points {
    /// The model above it, and the points of its own.
    model: Option<String>,
    of_model: Vec<String>,
}

impl UnitTool {
    fn points_above(&mut self, e: &Editor, tree: &VariantMeshFile, path: &NodePath) -> Points {
        let model = parent_model(tree, path);
        if self.points.model != model {
            let read = |p: &str| e.vfs().and_then(|v| v.read(p).ok());
            let of_model = model.as_deref().map(|m| attachment_points(&read, m)).unwrap_or_default();
            self.points = Points { model, of_model };
        }

        self.points.clone()
    }

    fn slot_shown<'a>(&self, tree: &'a VariantMeshFile) -> Option<(NodePath, &'a Slot)> {
        let path = slot_of(self.selected.as_ref()?)?;
        match tree.node(&path) {
            Some(Node::Slot(slot)) => Some((path, slot)),
            _ => None,
        }
    }

    /// Several points: a ship's slots, and any that has them already.
    fn many_points(&self, slot: &Slot) -> bool {
        self.ship.on || slot.attach_point.as_deref().is_some_and(|a| a.contains(','))
    }

    /// The height the bar takes under the tree.
    pub(super) fn slot_bar_height(&self, tree: &VariantMeshFile) -> f32 {
        let Some((_, slot)) = self.slot_shown(tree) else { return 0.0 };
        let rows = if self.many_points(slot) { 4.0 } else { 3.0 };
        rows * gui::frame_height_with_spacing() + gui::item_spacing().y + 1.0
    }

    pub(super) fn draw_slot_bar(&mut self, e: &mut Editor, tree: &VariantMeshFile) {
        let Some((path, slot)) = self.slot_shown(tree) else { return };
        let slot = slot.clone();
        let three_kingdoms = e.game().key == "three_kingdoms";
        self.slot_name(e, &slot, three_kingdoms);
        self.slot_point(e, tree, &path, &slot, three_kingdoms);
        let elem = slot.element;
        let Some(d) = document(e) else { return };
        if self.many_points(&slot) {
            let mut each = d.xml().get(elem, DIFFERENT).is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
            if gui::checkbox("Another part on each point", &mut each) {
                if each {
                    d.set_value(elem, DIFFERENT, "true", 0);
                } else {
                    d.remove_value(elem, DIFFERENT);
                }
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("With several points: one of the slot's parts is picked for each of them. Off: the same part on all.");
            }
        }

        // How often it is filled.
        let given = d.xml().get(elem, "probability").is_some();
        let r = styled::row("Filled", "How often the slot has a part at all: in how many of 100 men.");
        gui::set_next_item_width(r.width - gui::button_width(icons::UNDO_2) - gui::item_spacing().x);
        let mut chance = slot.probability.map_or(if given { 0.0 } else { 100.0 }, |p| p * 100.0);
        if gui::slider_float("##slotchance", &mut chance, 0.0, 100.0, if given { "%.0f %%" } else { "always" }) {
            d.set_value(elem, "probability", &number(chance.round() / 100.0), gesture(elem, "probability"));
        }

        if gui::is_item_deactivated_after_edit() {
            d.break_merge();
        }

        gui::same_line();
        if styled::icon_button_enabled(icons::UNDO_2, "slotalways", given, "Always filled.") {
            d.remove_value(elem, "probability");
        }
    }

    fn slot_name(&mut self, e: &mut Editor, slot: &Slot, three_kingdoms: bool) {
        let elem = slot.element;
        let said = match (crate::slot_kinds::meaning(three_kingdoms, &slot.name), crate::slot_kinds::near_miss(three_kingdoms, &slot.name))
        {
            (Some(m), _) => Some((icons::INFO, theme::palette().highlight, m)),
            (None, Some(like)) => Some((
                icons::TRIANGLE_ALERT,
                theme::warning(),
                format!("Nearly '{like}', which the game looks up by name: this name it won't find."),
            )),
            (None, None) => None,
        };
        let tip = if three_kingdoms {
            "What the slot holds. The game looks up weapon_1 to weapon_6."
        } else {
            "What the slot holds: any name. The game looks up shield and weapon_1 to weapon_4, and a ship piece's _dm<state>."
        };
        let r = styled::row("Slot", tip);
        let space = gui::item_spacing().x;
        let note = if said.is_some() { gui::text_line_height() + space } else { 0.0 };
        gui::set_next_item_width(r.width - gui::button_width("...") - space - note);
        let mut name = slot.name.clone();
        if let Some(d) = document(e) {
            if gui::input_text(&format!("##slotname{elem}"), None, &mut name, 128, 0) {
                d.set_value(elem, "name", &name, gesture(elem, "name"));
            }

            if gui::is_item_deactivated_after_edit() {
                d.break_merge();
            }
        }

        gui::same_line();
        let names: Vec<String> =
            self.kinds.as_ref().map(|k| k.names().into_iter().map(|(n, c)| format!("{n}  ({c})")).collect()).unwrap_or_default();
        let filter = self.combo_filters.entry("slot_name#pick".to_owned()).or_default();
        let tip = "The names the game's slots have (how many), most used first.";
        if let Some(p) = pick_button(&format!("names{elem}"), tip, filter, &slot.name, &names)
            && let Some(d) = document(e)
        {
            d.set_value(elem, "name", p.rsplit_once("  (").map_or(p.as_str(), |(n, _)| n), 0);
        }

        if let Some((icon, colour, text)) = said {
            gui::same_line();
            gui::text_colored(colour, icon);
            if gui::is_item_hovered() {
                gui::set_tooltip(&text);
            }
        }
    }

    /// What the slot's part hangs from: a button that says it, and the list it opens.
    fn slot_point(&mut self, e: &mut Editor, tree: &VariantMeshFile, path: &NodePath, slot: &Slot, three_kingdoms: bool) {
        const POPUP: &str = "slotpoints";
        let elem = slot.element;
        let points = self.points_above(e, tree, path);
        let bones = weapon_points(three_kingdoms);
        let value = slot.attach_point.clone().unwrap_or_default();
        let known = |p: &str| bones.iter().any(|b| b.eq_ignore_ascii_case(p)) || points.of_model.iter().any(|b| b.eq_ignore_ascii_case(p));
        let lost: Vec<String> = points_of(&value).into_iter().filter(|p| !known(p)).collect();

        let r = styled::row("Hangs from", "The body, a weapon bone that the animations move, or a point of the model above the slot.");
        let warn = !lost.is_empty();
        if warn {
            gui::align_text_to_frame_padding();
            gui::text_colored(theme::warning(), icons::TRIANGLE_ALERT);
            if gui::is_item_hovered() {
                gui::set_tooltip(&format!(
                    "{}: neither a weapon bone nor a point of the model above. The part may not show.",
                    lost.join(", ")
                ));
            }

            gui::same_line();
        }

        let width = r.width - if warn { gui::text_line_height() + gui::item_spacing().x } else { 0.0 };
        let shown = if value.trim().is_empty() { if self.ship.on { "The ship" } else { "The body" }.to_owned() } else { value.clone() };
        if styled::wide_button(&format!("{}##slotpoint", super::thumbs::fit(&shown, width - 16.0)), width, true, &shown) {
            self.point_typed.clear();
            gui::open_popup(POPUP);
        }

        if !gui::begin_popup(POPUP) {
            return;
        }

        let many = self.many_points(slot);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(320.0);
        let enter = gui::input_text(
            "##pointtyped",
            Some("search, or type a point's name"),
            &mut self.point_typed,
            128,
            gui::INPUT_ENTER_RETURNS_TRUE,
        );
        let typed = self.point_typed.trim().to_owned();
        let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
        let current = points_of(&value);
        let mut pick: Option<String> = None;
        let mut entry = |point: &str| {
            let on = current.iter().any(|p| p.eq_ignore_ascii_case(point));
            if many {
                let mut ticked = on;
                if gui::checkbox(point, &mut ticked) {
                    pick = Some(toggled(&value, point));
                }
            } else if gui::selectable(point, on, 0) {
                pick = Some(point.to_owned());
            }
        };
        if gui::begin_child("##pointlist", gui::v2(320.0, 260.0), gui::CHILD_BORDERS, 0) {
            let bones: Vec<&&str> = bones.iter().filter(|b| matches(b, &words)).collect();
            if !bones.is_empty() {
                gui::text_disabled("Weapon bones, moved by the animations");
                bones.iter().for_each(|b| entry(b));
            }

            let own: Vec<&String> = points.of_model.iter().filter(|p| matches(p, &words)).collect();
            if !own.is_empty() {
                gui::text_disabled(&format!("Points of {}", points.model.as_deref().map_or("the model above", file_name)));
                own.iter().for_each(|p| entry(p));
            }
        }

        let mut body = false;
        if words.is_empty() {
            gui::separator();
            body = gui::selectable(
                if self.ship.on { "The ship, at its own place" } else { "The body: it bends with it" },
                value.trim().is_empty(),
                0,
            );
        } else if !known(&typed) {
            gui::separator();
            let used = gui::selectable(&format!("{} Use '{typed}'", icons::TRIANGLE_ALERT), false, 0);
            if gui::is_item_hovered() {
                gui::set_tooltip("Nothing above the slot has a point of that name: the part may not show.");
            }

            if used {
                pick = Some(if many { toggled(&value, &typed) } else { typed.clone() });
            }
        }

        gui::end_child();
        if enter && !typed.is_empty() {
            pick = Some(if many { toggled(&value, &typed) } else { typed });
            gui::close_current_popup();
        }

        if let Some(d) = document(e) {
            match pick {
                Some(p) if !p.is_empty() => d.set_value(elem, "attach_point", &p, 0),
                Some(_) => d.remove_value(elem, "attach_point"),
                None if body => d.remove_value(elem, "attach_point"),
                None => {}
            }
        }

        gui::end_popup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_is_in_the_slot_above_it() {
        assert_eq!(slot_of(&vec![]), None);
        assert_eq!(slot_of(&vec![2]), Some(vec![2]));
        assert_eq!(slot_of(&vec![2, 1]), Some(vec![2]));
        assert_eq!(slot_of(&vec![2, 1, 0]), Some(vec![2, 1, 0]));
        assert_eq!(slot_of(&vec![2, 1, 0, 3]), Some(vec![2, 1, 0]));
    }

    #[test]
    fn points_are_added_to_a_list_and_taken_out() {
        assert_eq!(points_of(" a, b,,c "), ["a", "b", "c"]);
        assert_eq!(toggled("a,b", "c"), "a,b,c");
        assert_eq!(toggled("a,b,c", "B"), "a,c");
        assert_eq!(toggled("a", "a"), "");
    }
}
