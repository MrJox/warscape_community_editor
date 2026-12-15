//! Tile > Import height map...: a picture's brightness as the tile's heights (`TileDocument::import_height_map`), stretched over the whole
//! height map, black and white at the heights given, replacing the heights or added to them.

use std::path::Path;

use wce_editor::editor::Editor;
use wce_editor::file_dialogs;
use wce_editor::{gui, icons, theme};
use wce_tile_editor::tile_document::TileDocument;

use crate::styled;
use crate::tool::{TileTool, document};

/// What the dialog holds while it is open.
#[derive(Clone, Debug)]
pub(crate) struct HeightImportDialog {
    path: String,
    low: f32,
    high: f32,
    add: bool,
    /// The picture is a map, its top edge the tile's north (Gaea's and World Machine's); off: its rows as height_map_0.png stores them
    /// (from the south edge up).
    north_up: bool,
    error: String,
}

impl TileTool {
    /// Opens the dialog on the next frame, black and white at the tile's lowest and highest heights now.
    pub fn open_height_import_dialog(&mut self, e: &mut Editor) {
        let (low, high) = document(e).and_then(|d: &mut TileDocument| d.height_span()).unwrap_or((0.0, 50.0));
        self.height_import = Some(HeightImportDialog { path: String::new(), low, high, add: false, north_up: true, error: String::new() });
        self.height_import_open = true;
    }

    pub(crate) fn draw_height_import_dialog(&mut self, e: &mut Editor) {
        const TITLE: &str = "Import height map";
        const WIDTH: f32 = 440.0;
        if std::mem::take(&mut self.height_import_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(mut d) = self.height_import.take() else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::dummy(gui::v2(WIDTH, 0.0));
        gui::text_disabled("A picture's brightness as the tile's heights, stretched over the whole height map.");
        let r = styled::row("Picture", "The picture's path on disk: grey or colour PNG (8 or 16 bit), or DDS.");
        let browse_w = gui::button_width(&format!("{}  Browse", icons::FOLDER_OPEN)) + gui::item_spacing().x;
        gui::set_next_item_width((r.width - browse_w).max(60.0));
        gui::input_text("##heightfile", Some("PNG or DDS"), &mut d.path, 1024, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip("The picture's path on disk: grey or colour PNG (8 or 16 bit), or DDS.");
        }

        gui::same_line();
        let browse = gui::button(&format!("{}  Browse##heightfile", icons::FOLDER_OPEN));
        if gui::is_item_hovered() {
            gui::set_tooltip("Choose the picture.");
        }

        if browse {
            let filters = [("Picture (PNG, DDS)".to_owned(), "*.png *.dds".to_owned()), ("All files".to_owned(), "*.*".to_owned())];
            file_dialogs::ask_file("height_import.picture", false, Path::new(&d.path), &filters);
        }

        if let Some(p) = file_dialogs::answer("height_import.picture") {
            d.path = p.display().to_string();
        }

        // In the game's metres (the dialog keeps the scene's units: `units.rs`).
        let u = self.scene_unit;
        let r = styled::row("Black", "The height of the picture's black, in metres (it starts at the tile's lowest point).");
        gui::set_next_item_width(r.width);
        crate::units::drag_m("##heightblack", &mut d.low, u, 0.1, -20_000.0, 20_000.0, "%.2f m");
        let r = styled::row("White", "The height of the picture's white (it starts at the tile's highest point); greys fall between.");
        gui::set_next_item_width(r.width);
        crate::units::drag_m("##heightwhite", &mut d.high, u, 0.1, -20_000.0, 20_000.0, "%.2f m");
        styled::toggle_row(
            "heightadd",
            "Add to the heights",
            &mut d.add,
            "On: the picture's heights are added to the tile's (black and white as offsets). Off: they replace them.",
        );
        gui::new_line();
        styled::toggle_row(
            "heightnorth",
            "Top edge is north",
            &mut d.north_up,
            "On: the picture's top edge is the tile's north, as Gaea and World Machine export maps. Off: its rows as a tile's \
             height_map_0.png stores them, from the south edge up.",
        );
        gui::new_line();
        if !d.error.is_empty() {
            gui::text_colored(theme::error(), &d.error);
        }

        gui::separator();
        let import = gui::button(&format!("{}  Import", icons::DOWNLOAD));
        if gui::is_item_hovered() {
            gui::set_tooltip("Sets the tile's heights from the picture, in one undo step.");
        }

        gui::same_line();
        let cancel = gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, true);
        if import {
            let result = document(e)
                .ok_or_else(|| "no tile open".to_owned())
                .and_then(|t| t.import_height_map(Path::new(&d.path), d.low, d.high, d.add, d.north_up));
            match result {
                Ok(n) => {
                    e.status(&format!("height map imported: {n} samples changed (one undo step)"), false);
                    gui::close_current_popup();
                    gui::end_popup();
                    return;
                }

                Err(err) => d.error = err,
            }
        }

        if cancel {
            gui::close_current_popup();
        } else {
            self.height_import = Some(d);
        }

        gui::end_popup();
    }
}
