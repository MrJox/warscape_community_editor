//! The Layers panel for a `.twui.xml` layout (`TwuiDocument`): the hierarchy as a tree, the structure buttons the binary layouts have
//! (Add, Duplicate, Delete, Up, Down, In, Out), drag and drop (the middle of a row: inside; its top or bottom edge: before or after),
//! double-click to rename. Every change is a tree edit of `wce_ui_model::twui`, one undo step.

use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::theme;
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_ui_model::twui::TreeNode;

use crate::twui_document::TwuiDocument;

/// A component being renamed: its GUID, the text, frames since it started.
pub(crate) type Rename = Option<(String, String, u8)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Before,
    After,
    Inside,
}

#[derive(Default)]
struct Frame {
    sel: Option<String>,
    select: Option<String>,
    rename_start: Option<String>,
    rename_commit: Option<(String, String)>,
    menu: Option<(String, &'static str)>,
    drop: Option<(String, String, Place)>,
}

/// The `.twui.xml` document the UI tool has open, if it has one.
pub(crate) fn twui_doc_id(e: &Editor) -> Option<DocumentId> {
    e.docs.of_tool("ui").filter(|&i| e.docs.find_as::<TwuiDocument>(i).is_some())
}

/// The selected component's GUID.
pub(crate) fn selected_guid(e: &Editor, id: DocumentId) -> Option<String> {
    let d = e.docs.find_as::<TwuiDocument>(id)?;
    let item = e.selection.items().iter().find(|s| s.doc == id)?.item;
    d.guid_of_item(item)
}

pub(crate) fn select_guid(e: &mut Editor, id: DocumentId, guid: &str) {
    e.selection.set(SourceRef { doc: id, item: TwuiDocument::item_of(guid) });
}

/// The parent and the siblings of a node, in a tree.
fn family<'a>(t: &'a TreeNode, guid: &str) -> Option<(&'a TreeNode, usize)> {
    if let Some(i) = t.children.iter().position(|c| c.guid == guid) {
        return Some((t, i));
    }

    t.children.iter().find_map(|c| family(c, guid))
}

/// Runs a structure command on the selected component: `add`, `dup`, `del`, `up`, `down`, `in`, `out`. The result is the GUID to select.
pub(crate) fn run(e: &mut Editor, id: DocumentId, what: &str, name: &str) -> Result<(), String> {
    let sel = selected_guid(e, id);
    let Some(d) = e.docs.find_as_mut::<TwuiDocument>(id) else { return Err("no .twui.xml layout is open".to_owned()) };
    let tree = d.tree().ok_or("the layout has no hierarchy")?;
    let target = sel.clone().unwrap_or_else(|| tree.guid.clone());
    let fam = family(&tree, &target);
    let r = match what {
        "add" => d.add_child(&target, name),
        "dup" => d.duplicate(&target),
        "del" => d.delete(&target),
        "up" | "down" => {
            let (p, i) = fam.ok_or("the root does not move")?;
            let before = if what == "up" {
                if i == 0 {
                    return Ok(());
                }
                Some(p.children[i - 1].guid.clone())
            } else {
                if i + 1 >= p.children.len() {
                    return Ok(());
                }
                p.children.get(i + 2).map(|c| c.guid.clone())
            };
            d.move_node(&target, &p.guid.clone(), before.as_deref())
        }
        "in" => {
            let (p, i) = fam.ok_or("the root does not move")?;
            if i == 0 {
                return Err("no sibling above to move into".to_owned());
            }

            d.move_node(&target, &p.children[i - 1].guid.clone(), None)
        }
        "out" => {
            let (p, _) = fam.ok_or("the root does not move")?;
            let (gp, pi) = family(&tree, &p.guid).ok_or("already at the top")?;
            let after = gp.children.get(pi + 1).map(|c| c.guid.clone());
            d.move_node(&target, &gp.guid.clone(), after.as_deref())
        }
        _ => return Err(format!("unknown command {what}")),
    }?;

    match r {
        Some(g) => select_guid(e, id, &g),
        None => e.selection.clear(),
    }

    Ok(())
}

/// The Layers panel's body for a `.twui.xml` layout (the window is begun by the caller).
pub(crate) fn layers(rename: &mut Rename, e: &mut Editor, id: DocumentId) {
    let sel = selected_guid(e, id);
    if rename.as_ref().is_some_and(|r| Some(&r.0) != sel.as_ref()) {
        *rename = None;
    }

    let has = sel.is_some();
    let mut todo: Option<&str> = None;
    let button = |label: &str, tip: &str, todo: &mut Option<&str>, what: &'static str, enabled: bool| {
        gui::begin_disabled(!enabled);
        if gui::small_button(label) {
            *todo = Some(what);
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(tip);
        }
    };

    button(
        "Add",
        "Add a new component inside the selected one (or inside the root): a hierarchy node and its component with one state",
        &mut todo,
        "add",
        true,
    );
    gui::same_line();
    button("Duplicate", "Copy the selected component and everything inside it right after it, with new GUIDs", &mut todo, "dup", has);
    gui::same_line();
    button("Delete", "Remove the selected component, everything inside it and their components", &mut todo, "del", has);
    button("Up", "Earlier among its siblings", &mut todo, "up", has);
    gui::same_line();
    button("Down", "Later among its siblings", &mut todo, "down", has);
    gui::same_line();
    button("In", "Make it a child of the sibling just above it", &mut todo, "in", has);
    gui::same_line();
    button("Out", "Make it a sibling of its parent, right after it", &mut todo, "out", has);
    if let Some(what) = todo {
        match run(e, id, what, "new_component") {
            Ok(()) if what == "add" => {
                if let Some(g) = selected_guid(e, id) {
                    *rename = Some((g, "new_component".to_owned(), 0));
                }
            }

            Ok(()) => {}
            Err(m) => e.status(&m, true),
        }
    }

    gui::separator();
    let Some(d) = e.docs.find_as::<TwuiDocument>(id) else { return };
    let version = d.version().map_or_else(|| "?".to_owned(), |v| v.to_string());
    gui::text_disabled(&format!(".twui.xml, version {version}"));
    let Some(tree) = d.tree() else {
        gui::text_disabled("The layout has no hierarchy.");
        return;
    };

    let mut f = Frame { sel, ..Default::default() };
    row(rename, &mut f, &tree, true);
    gui::separator();
    gui::text_wrapped(
        "Drag a row onto another: the middle makes it a child, the top or bottom edge puts it before or after. Double-click renames. Right-click for more.",
    );

    if let Some(g) = f.select {
        select_guid(e, id, &g);
    }

    if let Some(g) = f.rename_start {
        let name = e.docs.find_as::<TwuiDocument>(id).and_then(|d| d.describe_guid(&g)).unwrap_or_default();
        select_guid(e, id, &g);
        *rename = Some((g, name, 0));
    }

    let mut result = Ok(());
    if let Some((g, name)) = f.rename_commit.take() {
        *rename = None;
        if let Some(d) = e.docs.find_as_mut::<TwuiDocument>(id) {
            result = d.rename(&g, &name).map(|_| ());
        }
    }

    if let Some((g, what)) = f.menu {
        select_guid(e, id, &g);
        if what == "rename" {
            let name = e.docs.find_as::<TwuiDocument>(id).and_then(|d| d.describe_guid(&g)).unwrap_or_default();
            *rename = Some((g, name, 0));
        } else {
            result = run(e, id, what, "new_component");
        }
    }

    if let Some((src, dst, place)) = f.drop {
        result = drop(e, id, &tree, &src, &dst, place);
    }

    if let Err(m) = result {
        e.status(&m, true);
    }
}

/// Where a row dropped on another goes: the parent, and its child to stand before (none: last).
fn target_of<'a>(tree: &'a TreeNode, src: &str, dst: &'a str, place: Place) -> Result<(&'a str, Option<&'a str>), String> {
    if place == Place::Inside {
        return Ok((dst, None));
    }

    let (p, i) = family(tree, dst).ok_or("nothing goes beside the root")?;
    let next = if place == Place::Before { i } else { i + 1 };
    // Dropped on the bottom edge of the row above it: the child after itself, its own place.
    let next = if p.children.get(next).is_some_and(|c| c.guid == src) { next + 1 } else { next };
    Ok((&p.guid, p.children.get(next).map(|c| c.guid.as_str())))
}

/// A row dropped on another.
fn drop(e: &mut Editor, id: DocumentId, tree: &TreeNode, src: &str, dst: &str, place: Place) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }

    let Some(d) = e.docs.find_as_mut::<TwuiDocument>(id) else { return Ok(()) };
    let (parent, before) = target_of(tree, src, dst, place)?;
    if let Some(g) = d.move_node(src, parent, before)? {
        select_guid(e, id, &g);
    }

    Ok(())
}

fn row(rename: &mut Rename, f: &mut Frame, n: &TreeNode, is_root: bool) {
    gui::push_id(&n.guid);
    let leaf = n.children.is_empty();
    let mut flags = gui::TREE_OPEN_ON_ARROW | gui::TREE_SPAN_AVAIL_WIDTH;
    if leaf {
        flags |= gui::TREE_LEAF | gui::TREE_NO_PUSH_ON_OPEN;
    } else if n.depth < 3 {
        flags |= gui::TREE_DEFAULT_OPEN;
    }

    if f.sel.as_deref() == Some(n.guid.as_str()) {
        flags |= gui::TREE_SELECTED;
    }

    let mut open = false;
    if let Some((g, text, age)) = rename.as_mut().filter(|r| r.0 == n.guid) {
        if *age == 0 {
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(-1.0);
        let enter = gui::input_text("##rename", None, text, 128, gui::INPUT_ENTER_RETURNS_TRUE | gui::INPUT_AUTO_SELECT_ALL);
        let active = gui::is_item_active();
        *age = age.saturating_add(1);
        if enter || gui::is_item_deactivated_after_edit() {
            f.rename_commit = Some((g.clone(), text.clone()));
        } else if gui::is_key_pressed(gui::KEY_ESCAPE, false) || (*age > 2 && !active) {
            *rename = None;
        }
    } else {
        open = gui::tree_node_ex(&n.name, flags);
        if gui::is_item_clicked() && !gui::is_item_toggled_open() {
            f.select = Some(n.guid.clone());
        }

        if gui::is_item_hovered() && gui::is_mouse_double_clicked(0) && !gui::is_item_toggled_open() && !is_root {
            f.rename_start = Some(n.guid.clone());
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(&n.guid);
        }

        // Out of sight, only its place in the tree counts.
        let seen = gui::is_item_visible();
        if seen && gui::begin_popup_context_item("##twui_menu") {
            for (label, what, ok) in
                [("Add child", "add", true), ("Duplicate", "dup", !is_root), ("Delete", "del", !is_root), ("Rename", "rename", !is_root)]
            {
                if gui::menu_item(label, None, false, ok) {
                    f.menu = Some((n.guid.clone(), what));
                }
            }

            gui::end_popup();
        }

        if !is_root && (seen || gui::is_item_active()) && gui::begin_drag_drop_source() {
            gui::set_drag_drop_payload("TWUILAYER", &[0]);
            gui::text(&n.name);
            gui::end_drag_drop_source();
            DRAGGED.with(|d| *d.borrow_mut() = Some(n.guid.clone()));
        }

        if seen && gui::begin_drag_drop_target() {
            if let Some((_, delivered)) = gui::accept_drag_drop_payload("TWUILAYER") {
                let (mn, mx) = gui::item_rect();
                let h = mx.y - mn.y;
                let y = gui::mouse_pos().y;
                let place = if is_root || (y >= mn.y + h * 0.25 && y <= mx.y - h * 0.25) {
                    Place::Inside
                } else if y < mn.y + h * 0.25 {
                    Place::Before
                } else {
                    Place::After
                };

                let dl = gui::window_draw_list();
                let col = theme::u32(theme::palette().highlight);
                match place {
                    Place::Before => dl.line(v2(mn.x, mn.y), v2(mx.x, mn.y), col, 2.0),
                    Place::After => dl.line(v2(mn.x, mx.y), v2(mx.x, mx.y), col, 2.0),
                    Place::Inside => dl.rect(mn, mx, col, 0.0, 2.0),
                }

                if delivered && let Some(src) = DRAGGED.with(|d| d.borrow_mut().take()) {
                    f.drop = Some((src, n.guid.clone(), place));
                }
            }

            gui::end_drag_drop_target();
        }
    }

    if open && !leaf {
        for c in &n.children {
            row(rename, f, c, false);
        }

        gui::tree_pop();
    }

    gui::pop_id();
}

thread_local! {
    /// The GUID being dragged (the drag payload is bytes; a GUID is kept here instead).
    static DRAGGED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(guid: &str) -> TreeNode {
        TreeNode { elem: 0, guid: guid.to_owned(), name: guid.to_lowercase(), depth: 1, children: vec![] }
    }

    #[test]
    fn where_a_dropped_row_goes() {
        let tree = TreeNode { children: ["A", "B", "C", "D"].map(leaf).into(), depth: 0, ..leaf("R") };
        assert_eq!(target_of(&tree, "C", "A", Place::Before), Ok(("R", Some("A"))));
        assert_eq!(target_of(&tree, "A", "C", Place::After), Ok(("R", Some("D"))));
        assert_eq!(target_of(&tree, "A", "D", Place::After), Ok(("R", None)));
        assert_eq!(target_of(&tree, "A", "D", Place::Inside), Ok(("D", None)));
        assert!(target_of(&tree, "C", "R", Place::After).is_err());

        // On the bottom edge of the row above it: its own place.
        assert_eq!(target_of(&tree, "C", "B", Place::After), Ok(("R", Some("D"))));
    }
}
