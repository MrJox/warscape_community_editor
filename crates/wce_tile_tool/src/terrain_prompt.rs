//! The question when a launch or an export meets a tile whose height map was made at another density than its entry's: stage B refuses
//! it, so the tile would reach the game without terrain. The dialog says so and offers the fix (the entry's `raw_data_tri_density` set to
//! the one the map fits, `TileDocument::fix_map_density`), then goes on with what was asked.

use std::path::PathBuf;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_tile_editor::tile_document::TileDocument;

use crate::tool::{TileTool, document, document_id};

/// What was asked when the dialog opened, done once the density is set.
#[derive(Clone, Debug)]
pub(crate) enum Then {
    Launch,
    Pack(crate::pack_export::PackExport, Vec<String>),
    Exported(PathBuf),
}

impl Then {
    fn label(&self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Pack(..) => "export to the mod pack",
            Self::Exported(_) => "export",
        }
    }
}

/// The question: the problem, the density the map fits (none: it must be resized), what to do next.
#[derive(Clone, Debug)]
pub(crate) struct TerrainPrompt {
    problem: String,
    fits: Option<u32>,
    then: Then,
}

impl TileTool {
    /// Whether the open tile's terrain can't be compiled (its height map at another density than its entry's): then the dialog opens,
    /// `then` to be done after the fix.
    pub(crate) fn terrain_blocked(&mut self, e: &mut Editor, then: Then) -> bool {
        let Some(d) = document(e) else { return false };
        let Some(problem) = d.project().height_map_size_problem() else { return false };
        let p = d.project();
        let fits = p.height_size().and_then(|h| wce_tile::tile_project::fitting_density((p.info.cells_x, p.info.cells_y), h));
        self.terrain_prompt = Some(TerrainPrompt { problem, fits, then });
        self.terrain_prompt_open = true;
        true
    }

    pub(crate) fn draw_terrain_prompt(&mut self, e: &mut Editor) {
        /// Where the texts wrap, pixels from their start.
        const WRAP: f32 = 540.0;
        const TITLE: &str = "Terrain can't be compiled";
        if std::mem::take(&mut self.terrain_prompt_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(p) = self.terrain_prompt.clone() else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::push_text_wrap_pos(gui::cursor_pos_x() + WRAP);
        gui::text_colored(theme::error(), &format!("{}  {}", icons::TRIANGLE_ALERT, p.problem));
        gui::spacing();
        gui::text_disabled(&format!(
            "Without its terrain the tile would reach the game flat and empty, so the {} stops here.",
            p.then.label()
        ));
        gui::pop_text_wrap_pos();
        gui::separator();

        let mut fix = None;
        if let Some(d) = p.fits {
            if gui::button(&format!("{}  Set the density to {d} and {}", icons::RULER, p.then.label())) {
                fix = Some(true);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Writes the density the height map was made at into the tile's entry (the old one kept as .bak), then goes on.",
                );
            }

            gui::same_line();
            if gui::button(&format!("{}  Set the density to {d} only", icons::RULER)) {
                fix = Some(false);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Writes the density into the tile's entry (the old one kept as .bak) and stops there.");
            }

            gui::same_line();
        } else {
            gui::text_disabled("No density the kit's builder takes fits the map: resize the height map.");
        }

        let cancel = gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, true);
        if fix.is_some() || cancel {
            self.terrain_prompt = None;
            gui::close_current_popup();
        }

        gui::end_popup();
        let Some(go_on) = fix else { return };
        let Some(id) = document_id(e) else { return };
        let r = e.docs.find_as_mut::<TileDocument>(id).map(TileDocument::fix_map_density);
        match r {
            Some(Ok(msg)) => {
                wce_foundation::log::info(&msg);
                e.status(&msg, false);
            }

            Some(Err(m)) => {
                e.status(&format!("density not set: {m}"), true);
                return;
            }

            None => return,
        }

        if !go_on {
            return;
        }

        match p.then {
            Then::Launch => {
                let msg = self.launch_in_game(e, false, false, true).unwrap_or_else(|m| format!("launch failed: {m}"));
                e.status(&msg, false);
            }

            Then::Pack(export, gone) => {
                if let Err(m) = self.start_pack_export(e, &export, &gone, None) {
                    e.status(&format!("export failed: {m}"), false);
                }
            }

            Then::Exported(out) => {
                let msg = self.save_exported(e, &out, None).unwrap_or_else(|m| format!("export failed: {m}"));
                e.status(&msg, false);
            }
        }
    }
}
