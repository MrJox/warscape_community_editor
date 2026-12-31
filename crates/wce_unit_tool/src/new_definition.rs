//! File > New definition: a variant mesh definition in the project's loose folder, empty or a copy of another, opened at once on the unit
//! that is previewed. No unit wears it until its row says so ("The unit's looks" in the Inspector) or another definition references it.

use wce_editor::editor::Editor;
use wce_editor::pickers::{pick_button, search_combo};
use wce_editor::{gui, icons, styled, theme};

use super::{UnitTool, default_unit, file_name};
use crate::library::{DEFINITIONS, ENDING};

const TITLE: &str = "New definition";
const WIDTH: f32 = 460.0;

/// A definition with nothing in it: slots are added in the Structure panel.
const EMPTY: &[u8] = b"<VARIANT_MESH>\r\n</VARIANT_MESH>\r\n";

#[derive(Clone, Debug, Default)]
pub(super) struct NewDefinition {
    name: String,
    folder: String,

    /// The definition it is a copy of; none: it starts empty.
    from: Option<String>,

    /// To be opened by the next frame drawn.
    appearing: bool,
    error: String,
}

/// A name as a file's: lower case, with `_` for what a path should not have; without the ending when it was typed too.
fn file_stem(name: &str) -> String {
    let name = name.trim().to_lowercase();
    let name = name.strip_suffix(ENDING).unwrap_or(&name);
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') { c } else { '_' }).collect()
}

impl UnitTool {
    /// Opens the dialog, on a copy of `from` when there is one.
    pub(super) fn ask_new_definition(&mut self, from: Option<&str>) {
        let folder = from.and_then(|p| p.rsplit_once('/')).map_or_else(|| DEFINITIONS.to_owned(), |(f, _)| format!("{f}/"));
        let name = from.map_or_else(String::new, |p| format!("{}_new", file_name(p).trim_end_matches(ENDING)));
        self.new_definition = Some(NewDefinition { name, folder, from: from.map(str::to_owned), appearing: true, error: String::new() });
    }

    /// Writes the definition into the project and opens it. Returns its path.
    pub(super) fn create_definition(&mut self, e: &mut Editor, name: &str, folder: &str, from: Option<&str>) -> Result<String, String> {
        crate::require_editable(e.game().key)?;
        let stem = file_stem(name);
        if stem.trim_matches(['_', '.']).is_empty() {
            return Err("it needs a name".to_owned());
        }

        let path = wce_vfs::normalize(&format!("{folder}/{stem}{ENDING}"));
        if !path.starts_with("variantmeshes/") || path.contains("/../") {
            return Err(format!("{path}: the game reads definitions from variantmeshes only"));
        }

        let vfs = e.vfs().cloned().ok_or("the game packs are not mounted")?;
        let to = e.loose_dir().join(&path);
        if vfs.owner(&path).is_some() || to.exists() {
            return Err(format!("there is a definition named {stem} in that folder"));
        }

        let bytes = match from {
            Some(from) => vfs.read(from).map_err(|error| format!("{from}: {error}"))?,
            None => EMPTY.to_vec(),
        };
        super::card::write_new(&to, bytes).map_err(|error| format!("{path}: {error}"))?;
        e.loose_changed(&path);
        self.listings = None;
        let (unit, faction) = if self.unit.is_empty() {
            let (unit, faction) = default_unit(e.game().key);
            (unit.to_owned(), faction.to_owned())
        } else {
            (self.unit.clone(), self.faction.clone())
        };
        self.pending_preview = Some((path.clone(), unit, faction));
        e.open_path_from(self, &path, true, true)?;
        Ok(path)
    }

    pub(super) fn draw_new_definition(&mut self, e: &mut Editor) {
        let Some(mut d) = self.new_definition.take() else { return };
        if std::mem::take(&mut d.appearing) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        gui::dummy(gui::v2(WIDTH, 0.0));
        let r = styled::row("Name", "The file's name, in lower case. Enter creates it.");
        gui::set_next_item_width(r.width);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        let mut create = gui::input_text("##definition_name", Some("no spaces"), &mut d.name, 128, gui::INPUT_ENTER_RETURNS_TRUE);
        let definitions = self.listings(e).definitions.clone();
        let r = styled::row("Start from", "An empty definition, or a copy of another one with all that is in it.");
        let options = ["Empty", "A copy"];
        if let Some(k) = styled::segmented("definition_from", &options, Some(usize::from(d.from.is_some())), r.width) {
            d.from = (k == 1).then(|| Self::open_path(e).unwrap_or_else(|| definitions.first().cloned().unwrap_or_default()));
        }

        if let Some(from) = d.from.clone() {
            let r = styled::row("Copy of", &from);
            let pick = gui::button_width("...");
            let filter = self.combo_filters.entry("definition#copy".to_owned()).or_default();
            if let Some(other) = pick_button("definition_copy", "Another definition to copy.", filter, &from, &definitions) {
                d.from = Some(other);
            }

            gui::same_line();
            gui::text(&shortened(file_name(&from).trim_end_matches(ENDING), r.width - pick));
        }

        let folders = self.library.as_ref().map_or_else(|| vec![DEFINITIONS.to_owned()], |l| l.folders());
        let r = styled::row("Folder", "A unit's or a character's own definition goes in variantmeshdefinitions; a part where its kind is.");
        gui::set_next_item_width(r.width);
        let filter = self.combo_filters.entry("definition#folder".to_owned()).or_default();
        if let Some(folder) = search_combo("##definition_folder", "", filter, &d.folder, &folders) {
            d.folder = folder;
        }

        if !d.error.is_empty() {
            gui::text_colored(theme::error(), &d.error);
        }

        gui::separator();
        let named = !d.name.trim().is_empty();
        let mut close = false;
        gui::begin_disabled(!named);
        create |= gui::button(&format!("{}  Create", icons::FILE_PLUS));
        gui::end_disabled();
        if gui::is_item_hovered() {
            gui::set_tooltip("Writes the definition into the project and opens it.");
        }

        gui::same_line();
        close |= gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false);
        if create && named {
            match self.create_definition(e, &d.name, &d.folder, d.from.as_deref()) {
                Ok(path) => {
                    e.status(&format!("{path} is in the project"), false);
                    close = true;
                }

                Err(error) => d.error = error,
            }
        }

        if close {
            gui::close_current_popup();
        } else {
            self.new_definition = Some(d);
        }

        gui::end_popup();
    }
}

fn shortened(name: &str, width: f32) -> String {
    super::thumbs::fit(name, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Source, Structural, VmdDocument};

    #[test]
    fn a_name_makes_a_file_name() {
        assert_eq!(file_stem(" My Guards "), "my_guards");
        assert_eq!(file_stem("a/b\\c.VariantMeshDefinition"), "a_b_c");
        assert_eq!(file_stem("orc-2.b"), "orc-2.b");
    }

    #[test]
    fn an_empty_definition_takes_a_slot() {
        let mut d = VmdDocument::new(Source::default(), EMPTY.to_vec(), Default::default()).unwrap();
        assert!(!d.repaired());
        let root = d.tree().root.element;
        d.structural(&Structural::AddSlot("head".into()), root).unwrap();
        assert_eq!(d.tree().root.slots[0].name, "head");
    }
}
