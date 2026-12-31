//! The Wardrobe panel: every part the game's definitions hold in slots of the selected slot's name, to try on and keep. It follows the
//! selection (a slot, or a node in one); the slot can be picked in the panel too.

use std::collections::BTreeMap;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, item_picker_of};
use wce_editor::{gui, styled, theme};
use wce_formats::variant_mesh::{Alternative, Node, NodePath, VariantMesh, VariantMeshFile};
use wce_render::unit_assembly::SlotPin;
use wce_vfs::normalize;

use super::slot_bar::slot_of;
use super::{UnitTool, document, file_name, thumbs, tried_file};
use crate::document::Structural;
use crate::wardrobe::Kind;

pub(super) const TITLE: &str = "Wardrobe";

/// The slots of a definition's own meshes, as the panel lists them: their places and names, each below the slot it is in.
fn slots_of(tree: &VariantMeshFile) -> Vec<(NodePath, String)> {
    fn below(mesh: &VariantMesh, path: &mut NodePath, within: &str, out: &mut Vec<(NodePath, String)>) {
        for (i, slot) in mesh.slots.iter().enumerate() {
            path.push(i);
            let name = if within.is_empty() { slot.name.clone() } else { format!("{within} > {}", slot.name) };
            out.push((path.clone(), name.clone()));
            for (k, a) in slot.alternatives.iter().enumerate() {
                if let Alternative::Mesh(m) = a {
                    path.push(k);
                    below(m, path, &name, out);
                    path.pop();
                }
            }

            path.pop();
        }
    }

    let mut out = vec![];
    below(&tree.root, &mut vec![], "", &mut out);
    out
}

fn key_of(path: &NodePath) -> String {
    path.iter().map(ToString::to_string).collect::<Vec<_>>().join("/")
}

impl UnitTool {
    pub(super) fn draw_wardrobe_panel(&mut self, e: &mut Editor) {
        if self.timeline.dock != 0 {
            gui::set_next_window_dock_id(self.timeline.dock, gui::COND_FIRST_USE_EVER);
        }

        gui::set_next_window_size(gui::v2(420.0, 480.0), gui::COND_FIRST_USE_EVER);
        if !gui::begin(TITLE, None, 0) {
            gui::end();
            return;
        }

        if let Some(tree) = document(e).map(|d| d.tree()) {
            let at = self.selected.as_ref().and_then(slot_of);
            let slot = at.and_then(|p| match tree.node(&p) {
                Some(Node::Slot(s)) => Some((p, s)),
                _ => None,
            });
            let r = styled::row("Slot", "The slot whose parts are listed: the selected one.");
            let shown = slot.as_ref().map_or("Pick a slot", |(_, s)| s.name.as_str());
            let items = || slots_of(&tree).into_iter().map(|(p, name)| Item { key: key_of(&p), name }).collect::<Vec<_>>().into();
            if let Some(key) = item_picker_of(&mut self.preview_filters, "wardrobe_slot", shown, items, r.width) {
                self.selected = super::parse_path(&key);
            }

            if let Some((path, slot)) = slot {
                self.draw_wardrobe(e, &path, &slot.name, slot.element);
            }
        } else {
            gui::text_disabled("No definition is open.");
        }

        gui::end();
    }

    /// The wardrobe: every part slots of this name hold in the game's definitions, by kind, most worn first. A click tries one on (the
    /// preview only); Keep writes it into the slot, Put back shows the slot's own parts again.
    fn draw_wardrobe(&mut self, e: &mut Editor, path: &NodePath, name: &str, elem: usize) {
        let Some(wardrobe) = self.wardrobe.clone() else {
            gui::text_disabled("Reading the game's definitions...");
            return;
        };

        let parts = wardrobe.parts(name);
        if parts.is_empty() {
            gui::push_text_wrap_pos(0.0);
            gui::text_disabled(&format!(
                "No slot named '{name}' holds a part in the game's definitions. A name the game uses (the button by the name lists them) \
                 shows its parts here."
            ));
            gui::pop_text_wrap_pos();
            return;
        }

        // The part on trial, and what to do with it.
        if let Some(tried) = self.pins.tries.get(path).map(|a| tried_file(a).to_owned()) {
            gui::push_text_wrap_pos(0.0);
            gui::text_colored(
                theme::palette().highlight,
                &format!("{} Trying on {}: the file changes only when you keep it.", wce_editor::icons::EYE, file_name(&tried)),
            );
            gui::pop_text_wrap_pos();
            let raw = parts.iter().find(|p| p.file == normalize(&tried)).map(|p| p.raw.clone());
            let mut keep = None;
            gui::begin_disabled(crate::viewer_only(e.game().key));
            if gui::button(&format!("{} Keep", wce_editor::icons::CHECK)) {
                keep = Some(false);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Add it to the slot's alternatives, as the definition it comes from has it (tints, decals and slots with it).",
                );
            }

            gui::same_line();
            if gui::button("Keep it alone") {
                keep = Some(true);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The slot's own alternatives go and every soldier wears this part.");
            }

            gui::end_disabled();
            gui::same_line();
            if gui::button(&format!("{} Put back", wce_editor::icons::UNDO_2)) {
                self.pins.tries.remove(path);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The slot shows its own parts again; nothing was changed.");
            }

            if let (Some(only), Some(raw)) = (keep, raw) {
                self.keep_tried(e, path, elem, raw, &tried, only);
            }
        }

        // By kind, and words.
        let mut counts: BTreeMap<Kind, usize> = BTreeMap::new();
        for p in parts {
            *counts.entry(p.kind).or_default() += 1;
        }

        let kind = self.wardrobe_kind.filter(|k| counts.contains_key(k));
        let label = |k: Option<Kind>| match k {
            None => format!("All ({})", parts.len()),
            Some(k) => format!("{} ({})", k.label(), counts.get(&k).copied().unwrap_or_default()),
        };
        let items: Vec<String> =
            std::iter::once(label(None)).chain(Kind::ALL.iter().filter(|k| counts.contains_key(k)).map(|k| label(Some(*k)))).collect();
        gui::set_next_item_width(180.0);
        if let Some(picked) = self.combo("##wardrobe_kind", "What the parts are, by their file names.", &label(kind), &items) {
            self.wardrobe_kind = Kind::ALL.iter().copied().find(|k| label(Some(*k)) == picked);
        }

        gui::same_line();
        let filter = self.combo_filters.entry("wardrobe#filter".to_owned()).or_default();
        gui::set_next_item_width(-1.0);
        gui::input_text("##wardrobe_filter", Some("filter: words in any order"), filter, 128, 0);
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let shown: Vec<&crate::wardrobe::Part> =
            parts.iter().filter(|p| kind.is_none_or(|k| p.kind == k) && wce_editor::pickers::matches(&p.file, &words)).collect();
        gui::push_text_wrap_pos(0.0);
        gui::text_disabled(&format!(
            "{} of the {} parts slots named '{name}' hold in the game, most worn first. A click tries one on.",
            shown.len(),
            parts.len()
        ));
        gui::pop_text_wrap_pos();

        let tried = self.pins.tries.get(path).map(|a| normalize(tried_file(a)));
        let cells: Vec<(thumbs::Thing, String, bool)> = shown
            .iter()
            .map(|p| {
                let thing = match p.alternative {
                    Alternative::Mesh(_) => thumbs::Thing::Model(p.file.clone()),
                    Alternative::Reference { .. } => thumbs::Thing::Definition(p.file.clone()),
                };
                (thing, format!("{} ({})", file_name(&p.file), p.count), tried.as_deref() == Some(p.file.as_str()))
            })
            .collect();
        match self.grid(e, &cells, "wardrobe") {
            Some(thumbs::Picked::Click(i)) if tried.as_deref() == Some(shown[i].file.as_str()) => {
                self.pins.tries.remove(path);
            }

            Some(thumbs::Picked::Click(i)) => {
                self.pins.tries.insert(path.clone(), shown[i].alternative.clone());
            }

            // Tried on too, or there would be nothing to look at.
            Some(thumbs::Picked::Lods(i)) => {
                self.pins.tries.insert(path.clone(), shown[i].alternative.clone());
                let models = Self::models_of(e, &cells[i].0);
                e.open_lods(&models);
            }

            None => {}
        }
    }

    /// The part on trial written into the slot (with `only`, in place of its own alternatives), and shown there.
    pub(super) fn keep_tried(&mut self, e: &mut Editor, path: &NodePath, elem: usize, raw: String, file: &str, only: bool) {
        let Some(d) = document(e) else { return };
        match d.structural(&Structural::Wear { raw, name: file_name(file).to_owned(), only }, elem) {
            Ok(_) => {
                let tree = d.tree();
                self.pins.tries.remove(path);
                // Pins name places, and with `only` the slot's places changed.
                if only {
                    self.pins.slots.retain(|p, _| !p.starts_with(path));
                }

                if let Some(Node::Slot(slot)) = tree.node(path) {
                    self.pins.slots.insert(path.clone(), SlotPin::Alternative(slot.alternatives.len().saturating_sub(1)));
                }
            }

            Err(error) => e.status(&error, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slots_are_listed_below_one_another() {
        let file = br#"<VARIANT_MESH><SLOT name="head"><VARIANT_MESH model="a"/><VARIANT_MESH model="b"><SLOT name="crest"/></VARIANT_MESH></SLOT><SLOT name="legs"/></VARIANT_MESH>"#;
        let slots = slots_of(&VariantMeshFile::parse(file.to_vec()).expect("parses"));
        let slots: Vec<(String, &str)> = slots.iter().map(|(p, n)| (key_of(p), n.as_str())).collect();
        assert_eq!(slots, [("0".to_owned(), "head"), ("0/1/0".to_owned(), "head > crest"), ("1".to_owned(), "legs")]);
    }
}
