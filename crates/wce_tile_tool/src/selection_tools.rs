//! Selection tools (Phase 5g of docs/plans/tile_ted_parity.md): box select (TEd's Frustum selection: a left drag in Select mode, or B then a
//! drag in any mode; Shift adds, Ctrl takes away), selecting by the primary's type or key, everything, the inverse, and selections saved by name for the session.

use wce_editor::box_select::{Area, Step, boxed};
use wce_editor::editor::Editor;
use wce_editor::{gui, icons};
use wce_editor_core::document::Document;
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_tile_editor::tile_document::{TileDocument, item_of};

use crate::tool::{TileTool, document, document_id, on_screen, primary, selected};

/// A selection saved by name: the tile's elements as they were numbered then (an edit of the tile's structure since makes it stale).
#[derive(Clone, Debug)]
pub(crate) struct SavedSelection {
    pub name: String,
    pub doc: DocumentId,
    pub elems: Vec<usize>,
    pub structure: u64,
}

/// Replaces the selection with these elements of the open tile.
pub(crate) fn set_selection(e: &mut Editor, elems: &[usize]) {
    let Some(id) = document_id(e) else { return };
    e.selection.clear();
    for &el in elems {
        e.selection.add(SourceRef { doc: id, item: item_of(el) });
    }
}

impl TileTool {
    /// The shown, selectable instances of the open tile with `keep`.
    fn instances_where(e: &Editor, keep: impl Fn(&TileDocument, usize) -> bool) -> Vec<usize> {
        let Some(d) = document_id(e).and_then(|id| e.docs.find_as::<TileDocument>(id)) else { return vec![] };
        let t = d.tile();
        t.instances().iter().copied().filter(|&el| t.shown(el) && t.selectable(el) && keep(d, el)).collect()
    }

    /// Selects every instance of the primary's type (`same_key`: and key).
    pub(crate) fn select_like_primary(&mut self, e: &mut Editor, same_key: bool) {
        let Some(p) = primary(e) else { return };
        let Some(d) = document(e) else { return };
        let sc = d.tile().tscene();
        let (ty, key) = (sc.type_of(p).to_owned(), sc.get(p, "key"));
        let found = Self::instances_where(e, |d, el| {
            let sc = d.tile().tscene();
            sc.type_of(el) == ty && (!same_key || sc.get(el, "key") == key)
        });
        set_selection(e, &found);
        self.status = format!("{} selected", found.len());
    }

    pub(crate) fn select_everything(&mut self, e: &mut Editor) {
        let found = Self::instances_where(e, |_, _| true);
        set_selection(e, &found);
        self.status = format!("{} selected", found.len());
    }

    /// Selects the shown, selectable instances that are not selected.
    pub(crate) fn invert_selection(&mut self, e: &mut Editor) {
        let now = selected(e);
        let found = Self::instances_where(e, |_, el| !now.contains(&el));
        set_selection(e, &found);
        self.status = format!("{} selected", found.len());
    }

    /// Saves the selection under a name (one of that name is replaced).
    pub(crate) fn save_selection(&mut self, e: &mut Editor, name: &str) -> bool {
        let elems = selected(e);
        let Some(d) = document(e) else { return false };
        if elems.is_empty() {
            self.status = "nothing selected to save".to_owned();
            return false;
        }

        let s = SavedSelection { name: name.to_owned(), doc: d.id(), elems, structure: d.tile().structure_version() };
        self.saved_selections.retain(|x| !(x.doc == s.doc && x.name == name));
        self.saved_selections.push(s);
        self.status = format!("selection '{name}' saved");
        true
    }

    /// Selects a saved selection of the open tile; false when it is gone or stale (the tile's structure changed since).
    pub(crate) fn restore_selection(&mut self, e: &mut Editor, name: &str) -> bool {
        let Some(d) = document(e) else { return false };
        let (id, structure) = (d.id(), d.tile().structure_version());
        let Some(s) = self.saved_selections.iter().find(|s| s.doc == id && s.name == name).cloned() else { return false };
        if s.structure != structure {
            self.status = format!("selection '{name}' is out of date (things were added or removed since)");
            return false;
        }

        set_selection(e, &s.elems);
        self.status = format!("selection '{name}': {} item(s)", s.elems.len());
        true
    }

    /// The selection menu's "Select" submenu.
    pub(crate) fn select_menu(&mut self, e: &mut Editor) {
        let some = primary(e).is_some();
        if !gui::begin_menu("Select") {
            return;
        }

        if gui::menu_item("Box select", wce_editor::shortcuts::label("tile.box_select").as_deref(), false, true) {
            self.box_select.arm();
            self.status = "box select: drag a rectangle (Shift adds, Ctrl takes away; Esc cancels)".to_owned();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "Then drag a rectangle in the viewport: what is inside is selected (Shift adds, Ctrl takes away; Esc cancels).",
            );
        }

        if gui::menu_item("All of this type", None, false, some) {
            self.select_like_primary(e, false);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Selects every shown, selectable instance of the selected item's type.");
        }

        if gui::menu_item("All with this key", None, false, some) {
            self.select_like_primary(e, true);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Selects every shown, selectable instance of the selected item's type and key.");
        }

        if gui::menu_item("Everything", None, false, true) {
            self.select_everything(e);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Selects every shown, selectable instance.");
        }

        if gui::menu_item("Invert", None, false, true) {
            self.invert_selection(e);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Selects the shown, selectable instances that are not selected, and only those.");
        }

        gui::separator();
        let id = document_id(e);
        let names = self.saved_selections.iter().filter(|s| Some(s.doc) == id).map(|s| s.name.clone()).collect::<Vec<_>>();
        for n in names {
            if gui::menu_item(&format!("{}  {n}", icons::HISTORY), None, false, true) {
                self.restore_selection(e, &n);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Selects this saved selection again.");
            }
        }

        gui::set_next_item_width(140.0);
        let enter = gui::input_text("##selname", Some("name"), &mut self.selection_name, 64, gui::INPUT_ENTER_RETURNS_TRUE);
        if gui::is_item_hovered() {
            gui::set_tooltip("The saved selection's name; Enter saves it.");
        }

        gui::same_line();
        let save = crate::styled::icon_button(
            icons::SAVE,
            "saveselection",
            "Saves the selection under the name on the left, for this session; adding or removing things in the tile makes it out of date.",
        );
        if (save || enter) && !self.selection_name.trim().is_empty() {
            let n = self.selection_name.trim().to_owned();
            self.save_selection(e, &n);
            self.selection_name.clear();
        }

        gui::end_menu();
    }

    /// The box select's mouse (armed by B). True while it has the mouse.
    pub(crate) fn box_select_input(&mut self, e: &mut Editor, kind: wce_editor::tool::ViewportEventKind, x: i32, y: i32) -> bool {
        match self.box_select.input(kind, x, y) {
            Step::Passed => false,
            Step::Taken => true,
            Step::Done(area) => {
                self.select_boxed(e, area);
                true
            }
        }
    }

    fn select_boxed(&mut self, e: &mut Editor, area: Area) {
        let inside = Self::instances_where(e, |d, el| on_screen(e, d.tile().world_position(el)).is_some_and(|at| area.contains(at)));
        let io = gui::io();
        let now = boxed(selected(e), inside, io.KeyShift, io.KeyCtrl);
        set_selection(e, &now);
        self.status = format!("{} selected", now.len());
    }

    /// A left drag's selection box (`Tool::box_drag`, Select mode): drawn as the B box is, selecting on the release.
    pub(crate) fn drag_box(&mut self, e: &mut Editor, from: (i32, i32), to: (i32, i32), done: bool) {
        if let Some(area) = self.box_select.drag(from, to, done) {
            self.select_boxed(e, area);
        }
    }
}
