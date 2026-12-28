//! The Scene panel of the Tile tool: the layer tree laid out like TEd's Scene tab (a name, then at the right edge the type's icon, where it is
//! exported, an eye and a cursor arrow, greyed when off), a types' filter by the name filter (what the list and the viewport show), with selection, rename (F2, the right-click menu; a double click makes a layer the working layer and frames anything else), delete, new layer, group, duplicate, export type, and drag and drop to
//! reorder or move into a layer. The eye is OIF_VISIBLE and the cursor arrow OIF_ACTIVE (selectable): `TileDocument::set_flags`. The tree is
//! flattened to the rows that are open and drawn through a list clipper, so a layer with 30,000 instances costs what its visible rows cost.
//! Open layers are remembered by their name path, which survives the index shifts of structural edits (a node id made of the element index
//! would not).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use wce_editor::editor::Editor;
use wce_editor::gui::{self, DrawList, v2};
use wce_editor::scene_tree::{self, Columns, Event, Head, ICON_WIDTH, Place, Row, Rows, Switch, Type, Zone, draw_icon};
use wce_editor::{icons, theme};
use wce_editor_core::document::Document;
use wce_scene::render_scene::SourceRef;
use wce_tile::ted_scene::TedScene;
use wce_tile_editor::tile_document::{TileDocument, elem_of, item_of};

use crate::entity_types::{EXPORT_TYPES, effective_export, export_icon, export_label, own_export, own_file, shows_own_file, type_icon};
use crate::tool::{TileTool, TreeRow, document_id, selected};

/// The icon columns at the right edge: the type, the export, the eye and the cursor arrow.
const ICON_COLUMNS: f32 = 4.0;

/// The variations column of a combined project: the narrowest it can be dragged to.
const VARIATIONS_MIN_WIDTH: f32 = 40.0;

/// The variations column's width: the one dragged to (`TileSettings::scene_variations_width`), else as wide as the variations' names
/// side by side; none without variations.
fn variations_width(e: &Editor, all: &[String]) -> f32 {
    if all.is_empty() {
        return 0.0;
    }

    let set = e.tool_settings::<crate::settings::TileSettings>(crate::settings::SETTINGS_ID).scene_variations_width;
    if set > 0.0 { set.max(VARIATIONS_MIN_WIDTH) } else { (gui::calc_text_width(&all.join(", ")) + 12.0).max(VARIATIONS_MIN_WIDTH) }
}

impl TileTool {
    /// A checkbox per variation of the open combined project: whether it shows (docs/plans/tile_variations.md, Revision 1: the user
    /// works on the tile, the variations shown are a filter of the view). The last one shown can't be unticked. Side by side
    /// (`inline`: the Scene panel's header) or one under the other (a menu).
    /// The variations shown asked for (`shown_pending`): counted down a frame at a time so that "Updating..." is on screen first, then
    /// shown (blocking that frame), the overlay kept for the frame after (what is made again then).
    pub(crate) fn apply_shown_pending(&mut self, e: &mut Editor) {
        self.shown_overlay = self.shown_overlay.saturating_sub(u8::from(self.shown_pending.is_none()));
        let Some((list, frames)) = self.shown_pending.as_mut() else { return };
        if *frames > 0 {
            *frames -= 1;
            return;
        }

        let list = std::mem::take(list);
        self.shown_pending = None;
        self.shown_overlay = 2;
        let Some(id) = document_id(e) else { return };
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if let Err(m) = d.tile_mut().show_variations(&mut e.scene, &list) {
            e.status(&m, false);
        }
    }

    pub(crate) fn shown_variation_items(&mut self, e: &mut Editor) {
        self.shown_variation_checkboxes(e, false);
    }

    fn shown_variation_checkboxes(&mut self, e: &mut Editor, inline: bool) {
        let Some(id) = document_id(e) else { return };
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let all = d.tile().variations().to_vec();
        // What was asked for already, while it waits to be shown (the viewport's "Updating...").
        let shown = self.shown_pending.as_ref().map_or_else(|| d.tile().shown_variations().to_vec(), |(l, _)| l.clone());
        let mut want = None;
        for (i, v) in all.iter().enumerate() {
            if inline && i > 0 {
                gui::same_line();
            }

            let mut on = shown.contains(v);
            let last = on && shown.len() == 1;
            let tip = format!(
                "Shows what {v} has: a filter of the view, not of the tile. An element several variations have is drawn as the first \
                 shown has it.{}",
                if last { "\nThe last one shown: tick another first." } else { "" }
            );
            if inline {
                // A chip sized to its name (the Scene panel's line); the last one shown stays on.
                let width = gui::frame_height() + 10.0 + gui::calc_text_width(v);
                if crate::styled::toggle_chip(&format!("shown_variation{i}"), v, on, width, &tip) && !last {
                    on = !on;
                    want = Some(all.iter().filter(|x| if *x == v { on } else { shown.contains(x) }).cloned().collect::<Vec<_>>());
                }

                continue;
            }

            gui::begin_disabled(last);
            if gui::checkbox(&format!("{v}##shown_variation"), &mut on) {
                want = Some(all.iter().filter(|x| if *x == v { on } else { shown.contains(x) }).cloned().collect::<Vec<_>>());
            }

            gui::end_disabled();
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(&tip);
            }
        }

        // Shown once the viewport has said it is updating (the switch blocks a frame for seconds on a big tile).
        if let Some(list) = want {
            self.shown_pending = Some((list, 2));
        }
    }
}

/// The tree's header: a combined project's variations (their left edge dragged resizes them) before the icon columns.
fn draw_tree_header(tool: &TileTool, e: &mut Editor, all: &[String]) {
    let var_w = variations_width(e, all);
    let cols = [
        ("##h_type", "Type (a prefab's copy: Prefab)", Head::Icon(type_icon("LayerInstance"))),
        ("##h_export", "Export: how the layer is exported (click a layer's to change it)", Head::Icon(export_icon("Normal"))),
        ("##h_eye", "Visible: click a row's to hide or show it", Head::Eye),
        ("##h_act", "Selectable: click a row's to lock it or make it selectable", Head::Cursor),
    ];
    tool.tree.ui.header(&cols, |p0, avail, h, dim| {
        if var_w <= 0.0 {
            return;
        }
        let dl = gui::window_draw_list();
        let x0 = p0.x + avail - ICON_COLUMNS * ICON_WIDTH - var_w;
        dl.push_clip_rect(v2(x0 + 2.0, p0.y), v2(x0 + var_w - 2.0, p0.y + h));
        dl.text(v2(x0 + 4.0, p0.y + (h - gui::text_line_height()) * 0.5), dim, "Variations");
        dl.pop_clip_rect();
        dl.line(v2(x0, p0.y + 3.0), v2(x0, p0.y + h - 3.0), dim, 1.0);

        // The column's left edge: dragged left widens it, right narrows it; a double click fits it to the names again.
        gui::set_cursor_screen_pos(v2(x0 - 4.0, p0.y));
        gui::invisible_button("##varsedge", v2(8.0, h), gui::BUTTON_LEFT);
        if gui::is_item_hovered() || gui::is_item_active() {
            gui::set_mouse_cursor_resize_ew();
            gui::set_tooltip("Drag to resize the variations column; double click: as wide as the names");
        }

        if gui::is_item_hovered() && gui::is_mouse_double_clicked(0) {
            e.update_tool_settings(crate::settings::SETTINGS_ID, |s: &mut crate::settings::TileSettings| s.scene_variations_width = 0.0);
        } else if gui::is_item_active() {
            let dx = gui::io().MouseDelta.x;
            if dx != 0.0 {
                let max = (avail - ICON_COLUMNS * ICON_WIDTH - 80.0).max(VARIATIONS_MIN_WIDTH);
                let w = (var_w - dx).clamp(VARIATIONS_MIN_WIDTH, max);
                e.update_tool_settings(crate::settings::SETTINGS_ID, |s: &mut crate::settings::TileSettings| s.scene_variations_width = w);
            }
        }
    });
}

/// The variations popup of a layer's, group's or folder's row: one checkbox per variation, and "as its parent's".
fn variations_menu(all: &[String], set: &[String], own: bool, targets: &[usize], actions: &mut Vec<RowAction>) {
    for v in all {
        let mut on = set.contains(v);
        // The last one ticked stays ticked: a row of no variation is not one of the tile's.
        let last = on && set.len() == 1;
        gui::begin_disabled(last);
        if gui::checkbox(v, &mut on) {
            let list = all.iter().filter(|x| if *x == v { on } else { set.contains(x) }).cloned().collect::<Vec<_>>();
            if !list.is_empty() {
                actions.push(RowAction::SetVariations(targets.to_vec(), Some(list)));
            }
        }

        gui::end_disabled();
        if last && gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("The last one ticked: tick another first.");
        }
    }

    if own && gui::menu_item("As its parent's", None, false, true) {
        actions.push(RowAction::SetVariations(targets.to_vec(), None));
    }
}

/// Elements below a deleted layer: ask first.
const CONFIRM_DELETE_ABOVE: usize = 200;

fn parent_layer(sc: &TedScene, e: usize) -> Option<usize> {
    let mut p = sc.doc().elements()[e].parent;
    while let Some(q) = p {
        if sc.is_layer(q) {
            return Some(q);
        }

        p = sc.doc().elements()[q].parent;
    }

    None
}

/// What an element is directly in, for a drop next to it: its layer, or its holder (`wce_tile::parents`: a deployment zone, a siege AI
/// node or edge, a capture location).
fn parent_container(sc: &TedScene, e: usize) -> Option<usize> {
    let els = sc.doc().elements();
    std::iter::successors(els[e].parent, |&q| els[q].parent)
        .find(|&q| sc.is_layer(q) || wce_tile::parents::child_kind(sc.type_of(q)).is_some())
}

/// A layer's name path as the tree keys it (`root/<name>#<ordinal among the siblings of that name>/...`, see `rebuild_tree`): it survives the
/// index shifts of structural edits.
pub(crate) fn layer_key(sc: &TedScene, layer: usize) -> Option<String> {
    let mut chain = vec![layer];
    let mut p = parent_layer(sc, layer);
    while let Some(l) = p {
        chain.push(l);
        p = parent_layer(sc, l);
    }

    chain.reverse();
    if Some(chain[0]) != sc.scene_graph() {
        return None;
    }

    let mut key = "root".to_owned();
    for w in chain.windows(2) {
        let (parent, child) = (w[0], w[1]);
        let nm = label_of(sc, child);
        let ordinal = sc.children(parent).into_iter().take_while(|&k| k != child).filter(|&k| label_of(sc, k) == nm).count();
        key = format!("{key}/{nm}#{ordinal}");
    }

    Some(key)
}

/// The layer with a name path (`layer_key`), if there still is one.
pub(crate) fn layer_by_key(sc: &TedScene, key: &str) -> Option<usize> {
    let mut parts = key.split('/');
    if parts.next() != Some("root") {
        return None;
    }

    let mut at = sc.scene_graph()?;
    for part in parts {
        let (nm, ordinal) = part.rsplit_once('#')?;
        let ordinal = ordinal.parse::<usize>().ok()?;
        at = sc.children(at).into_iter().filter(|&k| label_of(sc, k) == nm).nth(ordinal).filter(|&k| sc.is_layer(k))?;
    }

    Some(at)
}

/// Whether an element opens in the tree to show what it holds: a layer (or a group), or a holder (`wce_tile::parents`), whose shapes are
/// items of their own.
fn opens(sc: &TedScene, e: usize) -> bool {
    sc.is_layer(e) || sc.type_of(e) == wce_tile::variations::FOLDER || wce_tile::parents::child_kind(sc.type_of(e)).is_some()
}

/// [`label_of`] without a copy where the name needs no decoding (plain UTF-8 without entities): the tree reads the label of every item of
/// an open layer, thousands in a big one.
fn label_cow<'a>(sc: &'a TedScene, e: usize) -> Cow<'a, str> {
    let doc = sc.doc();
    let raw = doc.find_attr(e, "name").map_or(&[][..], |a| doc.attr_raw(e, a));
    if sc.type_of(e) != wce_tile::variations::FOLDER && !raw.contains(&b'&') {
        if raw.is_empty() {
            return Cow::Borrowed(sc.type_of(e));
        }

        if let Ok(name) = std::str::from_utf8(raw) {
            return Cow::Borrowed(name);
        }
    }

    Cow::Owned(label_of(sc, e))
}

/// The name shown for an element: its name, else its type; a variation folder by its variations.
fn label_of(sc: &TedScene, e: usize) -> String {
    if sc.type_of(e) == wce_tile::variations::FOLDER {
        return format!("Only in {}", sc.doc().get(e, wce_tile::variations::VARIATIONS_ATTR).unwrap_or_default().replace(',', ", "));
    }

    let n = sc.name(e);
    if n.is_empty() { sc.type_of(e).to_owned() } else { n }
}

impl TileTool {
    pub(crate) fn rebuild_tree(&mut self, d: &TileDocument) {
        wce_foundation::wce_prof!("tile.tree.rebuild");
        self.tree.rows.clear();
        self.tree.filter_seen = self.tree.filter.clone();
        let hidden = &d.tile().display().hidden_types;
        self.tree.hidden_seen = Some(hidden.iter().cloned().collect());
        self.tree.prefab_seen = self.prefab_version;
        let sc = d.tile().tscene();
        let Some(g) = sc.scene_graph() else { return };

        // With a filter: only the elements that match or hold a match, their layers open.
        let filter = self.tree.filter.trim().to_lowercase();
        let mut opened = HashSet::new();
        let keep = (!filter.is_empty()).then(|| {
            let mut keep = HashSet::new();
            mark_matches(d, g, &filter, &mut keep, &mut opened);
            keep.insert(g);
            keep
        });

        let mut stack = vec![(g, 0usize, "root".to_owned())];

        // Depth first, children in order: the stack holds them reversed.
        while let Some((e, depth, key)) = stack.pop() {
            // A copy of a prefab opens like a group: a click on one of its items opens the copy for overrides (`select_whole_prefabs`).
            let layer = sc.is_layer(e);
            let branch = opens(sc, e);
            let mut kids = if branch { d.tile().tree_children(e) } else { vec![] };
            let all_kids = kids.clone();
            if let Some(keep) = &keep {
                kids.retain(|k| keep.contains(k));
            }

            // The types turned off at the top are not listed (layers and groups always are).
            kids.retain(|&k| sc.is_layer(k) || !hidden.contains(sc.type_of(k)));

            let open = branch && !kids.is_empty() && (opened.contains(&e) || self.row_open(&key));
            let row = TreeRow { elem: e, depth, key: String::new(), layer, branch, open, kids: kids.len() };
            if !open {
                self.tree.rows.push(TreeRow { key, ..row });
                continue;
            }

            // The keys count every child, shown or not: a filtered row keeps the key it has unfiltered. The children shown are those of
            // all of them in the same order, so one walk pairs them (a search of the shown ones per child was quadratic in a big layer).
            // Only a row that opens has a key (the open state is all it is for): the items of a big layer cost their label only, read
            // from the file's text where it needs no decoding.
            let mut seen: HashMap<Cow<str>, usize> = HashMap::new();
            let mut children = Vec::with_capacity(kids.len());
            let mut shown = kids.iter().peekable();
            for k in all_kids {
                // A borrowed label's clone is a reference; only a decoded one is copied.
                let nm = label_cow(sc, k);
                let count = seen.entry(nm.clone()).or_default();
                let ordinal = *count;
                *count += 1;
                if shown.next_if_eq(&&k).is_some() {
                    let child_key = if opens(sc, k) { format!("{key}/{nm}#{ordinal}") } else { String::new() };
                    children.push((k, depth + 1, child_key));
                }
            }

            // Layers first, then the rest, each in the file's order (the keys above count the file's order, so they don't change).
            children.sort_by_key(|&(k, _, _)| sc.type_of(k) != "LayerInstance");
            self.tree.rows.push(TreeRow { key, ..row });
            stack.extend(children.into_iter().rev());
        }

        self.tree.doc = d.id();
        self.tree.version = Some(d.tile().structure_version());
        self.tree.open_version_seen = Some(self.tree.open_version);
    }

    /// Deletes the selection (layers with everything in them), asking first when a layer holds a lot.
    pub(crate) fn request_delete(&mut self, e: &mut Editor) {
        let sel = selected(e);
        let Some(d) = crate::tool::document(e) else { return };
        if sel.is_empty() {
            return;
        }

        let sc = d.tile().tscene();
        let weight = sel.iter().map(|&el| sc.doc().subtree_size(el)).sum::<usize>();
        if weight > CONFIRM_DELETE_ABOVE && sel.iter().any(|&el| sc.is_layer(el)) {
            self.delete_confirm = true;
            self.delete_weight = weight;
            return;
        }

        d.remove_items(&sel);
        self.status = "deleted".to_owned();
    }

    pub(crate) fn begin_rename(&mut self, d: &TileDocument, elem: usize) {
        self.tree.ui.begin_rename(item_of(elem), d.tile().tscene().name(elem));
    }

    /// Opens the layers above an element picked elsewhere (the viewport) and asks for its row to be scrolled into view. An element inside a
    /// group that the tree does not expand is shown through the group's row.
    pub(crate) fn reveal(&mut self, d: &TileDocument, elem: usize) {
        let sc = d.tile().tscene();

        // The layers above (nearest first; the file nests a `children` element between a layer and its contents, so the tree's parent of an
        // element is the nearest layer above it), and the row: the element itself, or the ancestor that is a child of the nearest layer.
        // (A holder opens too: a shape picked in the viewport is shown in it.)
        let tile = d.tile();
        let up = |e: usize| std::iter::successors(tile.tree_parent(e), |&q| tile.tree_parent(q)).find(|&q| opens(sc, q));

        let mut layers = vec![];
        let mut p = up(elem);
        while let Some(l) = p {
            layers.push(l);
            p = up(l);
        }

        let Some(&nearest) = layers.first() else { return };
        let kids = tile.tree_children(nearest);
        let mut row = elem;
        while !kids.contains(&row) {
            let Some(up) = tile.tree_parent(row) else { return };
            row = up;
        }

        // Their keys as rebuild_tree makes them, from the scene graph down.
        layers.reverse();
        let Some(first) = layers.iter().position(|&l| Some(l) == sc.scene_graph()) else { return };
        let mut key = "root".to_owned();
        self.set_row_open(&key, true);
        for w in layers[first..].windows(2) {
            let (layer, child) = (w[0], w[1]);
            let nm = label_of(sc, child);
            let ordinal = tile.tree_children(layer).into_iter().take_while(|&k| k != child).filter(|&k| label_of(sc, k) == nm).count();
            key = format!("{key}/{nm}#{ordinal}");
            self.set_row_open(&key, true);
        }

        self.tree.open_version += 1;
        self.tree.ui.scroll_to = Some(item_of(row));
    }

    /// Whether the row of this key is open (by the user, or by a reveal): the root is unless closed, a layer only once opened.
    fn row_open(&self, key: &str) -> bool {
        if key == "root" { !self.tree.root_closed } else { self.tree.open.contains(key) }
    }

    /// Opens or closes the row of this key (rebuilt with the next `open_version`).
    pub(crate) fn set_row_open(&mut self, key: &str, open: bool) {
        if key == "root" {
            self.tree.root_closed = !open;
        } else if open {
            self.tree.open.insert(key.to_owned());
        } else {
            self.tree.open.remove(key);
        }
    }

    /// The open-state key of an element: the name path of the layers above it (see `rebuild_tree`).
    pub(crate) fn tree_key_of(&self, elem: usize) -> String {
        self.tree.rows.iter().find(|r| r.elem == elem).map(|r| r.key.clone()).unwrap_or_default()
    }
}

/// Marks the elements under `e` that match the filter (name or type, lower-cased) or hold one; true when `e` is marked.
/// The rows a filter keeps: the elements that match, everything below them (`keep`), and the layers above them, which open (`open`; a
/// match opens too, to show what it holds; below it, rows open as the user left them).
fn mark_matches(d: &TileDocument, e: usize, filter: &str, keep: &mut HashSet<usize>, open: &mut HashSet<usize>) -> bool {
    let sc = d.tile().tscene();
    if label_of(sc, e).to_lowercase().contains(filter) || sc.type_of(e).to_lowercase().contains(filter) {
        let mut stack = vec![e];
        while let Some(x) = stack.pop() {
            keep.insert(x);
            if opens(sc, x) {
                stack.extend(d.tile().tree_children(x));
            }
        }

        open.insert(e);
        return true;
    }

    let mut any = false;
    if opens(sc, e) {
        for k in d.tile().tree_children(e) {
            any |= mark_matches(d, k, filter, keep, open);
        }
    }

    if any {
        keep.insert(e);
        open.insert(e);
    }

    any
}

pub fn draw_layers_panel(tool: &mut TileTool, e: &mut Editor) {
    gui::set_next_window_size(v2(380.0, 600.0), gui::COND_FIRST_USE_EVER);

    // A tile just opened: the Scene tree in front, to edit it (a few frames: a dock layout being applied takes the focus back).
    if tool.scene_focus_frames > 0 {
        tool.scene_focus_frames -= 1;
        gui::set_next_window_focus();
    }

    // The arrow keys are the tree's (`step_tree_selection`): Dear ImGui's keyboard navigation would walk them over the panel's widgets
    // instead (the filter box took the keyboard).
    if !gui::begin("Scene", None, gui::WINDOW_NO_NAV_INPUTS) {
        gui::end();
        return;
    }

    let Some(id) = document_id(e) else {
        gui::text_disabled("No tile open.");
        gui::end();
        return;
    };

    tool.prefab_library(e);
    let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
    if d.tile().tscene().scene_graph().is_none() {
        gui::text_disabled("This tile has no SCENE_GRAPH.");
        gui::end();
        return;
    }

    // A selection made elsewhere (the viewport): open the tree down to it and scroll it into view. The tree's own clicks mark what they
    // selected as followed already.
    let first = selected(e).first().copied();
    if first != tool.tree.synced {
        tool.tree.synced = first;
        if let Some(el) = first {
            tool.reveal(d, el);
        }
    }

    let hidden_now = d.tile().display().hidden_types.iter().cloned().collect::<Vec<_>>();
    if tool.tree.doc != id
        || tool.tree.version != Some(d.tile().structure_version())
        || tool.tree.open_version_seen != Some(tool.tree.open_version)
        || tool.tree.filter != tool.tree.filter_seen
        || tool.tree.hidden_seen.as_ref() != Some(&hidden_now)
        || tool.tree.prefab_seen != tool.prefab_version
    {
        tool.rebuild_tree(d);
    }

    // The working layer, where new items go.
    {
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let working = tool.working_layer_of(d);
        if working.is_none() && tool.working_layer.as_ref().is_some_and(|(doc, _)| *doc == id) {
            tool.working_layer = None;
            tool.status = "the working layer is gone: new items go to the root".to_owned();
        }

        gui::align_text_to_frame_padding();
        gui::text_colored(theme::palette().highlight, wce_editor::icons::SQUARE_PEN);
        gui::same_line();
        let stage = tool.stage_group(d);
        match working {
            Some(l) if Some(l) == stage => gui::text(&format!("Working layer: the prefab ({})", d.tile().tscene().name(l))),
            Some(l) => {
                gui::text(&format!("Working layer: {}", TileTool::layer_label(d, l)));
                gui::same_line();
                if gui::small_button(&format!("{}##clearworking", wce_editor::icons::X)) {
                    tool.working_layer = None;
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(if stage.is_some() {
                        "Clear the working layer: new items go to the prefab"
                    } else {
                        "Clear the working layer: new items go to the root"
                    });
                }
            }

            None => gui::text_disabled("Working layer: the root (right click a layer to set one)"),
        }
    }

    // The name filter, and the types' at its right.
    if let Some(d) = e.docs.find_as_mut::<TileDocument>(id) {
        let hidden = d.tile().display().hidden_types.len();
        let types = || {
            let t = d.tile();
            let hidden = &t.display().hidden_types;
            t.type_counts()
                .iter()
                .map(|(ty, n)| Type {
                    key: ty.clone(),
                    icon: type_icon(ty),
                    name: crate::entity_types::type_name(ty).to_owned(),
                    tip: ty.clone(),
                    count: *n as usize,
                    shown: !hidden.contains(ty),
                })
                .collect()
        };
        let change = scene_tree::filters(&mut tool.tree.filter, "Filter by name or type", hidden, types);
        if !change.is_empty() {
            let t = d.tile_mut();
            for (ty, on) in change {
                if on {
                    t.display_mut().hidden_types.remove(&ty);
                } else {
                    t.display_mut().hidden_types.insert(ty);
                }
            }
            t.display_changed();
        }
    }

    // ---- the tree, under its header; a combined project's variations shown above it
    let all = e.docs.find_as::<TileDocument>(id).map(|d| d.tile().variations().to_vec()).unwrap_or_default();
    if !all.is_empty() {
        gui::align_text_to_frame_padding();
        gui::text_disabled("Show");
        gui::same_line();
        tool.shown_variation_checkboxes(e, true);
    }

    draw_tree_header(tool, e, &all);

    // The tree's own keys (Up / Down below): Dear ImGui's keyboard navigation would only move its own cursor over the rows.
    if gui::begin_child("scenetree", v2(0.0, 0.0), gui::CHILD_BORDERS, gui::WINDOW_NO_NAV_INPUTS) {
        draw_tree(tool, e, id);
    }

    gui::end_child();
    step_tree_selection(tool, e, id);

    // A layer created by a button or a menu: its name goes into edit mode as soon as the selection has caught up with the hint (the new
    // layer itself: the layer it was made in can still be the one selected).
    if let Some(layer) = tool.tree.begin_rename_next {
        let sel = selected(e);
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let sc = d.tile().tscene();
        if sel == [layer] && sc.is_layer(layer) && sc.type_of(layer) != "SCENE_GRAPH" {
            tool.begin_rename(d, layer);

            // Open its ancestors so the row is visible.
            let mut p = parent_layer(sc, layer);
            while let Some(l) = p {
                let key = tool.tree_key_of(l);
                tool.set_row_open(&key, true);
                p = parent_layer(sc, l);
            }

            tool.tree.open_version += 1;
            tool.tree.begin_rename_next = None;
        } else {
            tool.tree.rename_wait += 1;
            if tool.tree.rename_wait > 5 {
                tool.tree.begin_rename_next = None;
            }
        }
    } else {
        tool.tree.rename_wait = 0;
    }

    // ---- delete confirmation
    if tool.delete_confirm {
        gui::open_popup("Delete layers?");
        tool.delete_confirm = false;
    }

    if gui::begin_popup_modal("Delete layers?", None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
        gui::text(&format!("The selection holds {} elements. Delete it?", tool.delete_weight));
        if gui::button(&format!("{}  Delete", icons::TRASH_2)) {
            let sel = selected(e);
            e.docs.find_as_mut::<TileDocument>(id).expect("a tile").remove_items(&sel);
            tool.status = "deleted".to_owned();
            gui::close_current_popup();
        }

        gui::same_line();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, true) {
            gui::close_current_popup();
        }

        gui::end_popup();
    }

    tool.draw_save_prefab_popup(e);
    gui::end();
}

/// A layer's export types (TEd's "Export" property), the current one ticked; the escalation ones when the game has them.
fn export_menu(sc: &TedScene, layer: usize, escalation: bool, actions: &mut Vec<RowAction>) {
    let now = own_export(sc, layer);
    for (kind, label) in EXPORT_TYPES.into_iter().filter(|(kind, _)| escalation || !kind.starts_with("Escalation") || now == *kind) {
        if gui::menu_item(&format!("{}  {label}", export_icon(kind)), None, now == kind, true) {
            actions.push(RowAction::ExportType(layer, format!("LayerExportType_{kind}")));
        }
    }
}

/// A prefab action asked from a row's menu.
enum PrefabAction {
    OpenInTool(usize),
    Unpack(usize),
    SaveForKit(usize),
    Save(usize),
}

/// What a row asked for this frame, applied once the rows are drawn (the edits move element indices).
enum RowAction {
    SetFlags(Vec<usize>, &'static str, bool),
    AddLayer(usize, String),
    GroupIntoLayer(Vec<usize>),
    Group(Vec<usize>),
    Ungroup(Vec<usize>),
    SetWorking(Option<usize>),
    Prefab(PrefabAction),
    MoveInto(Vec<usize>, usize),
    Rename(usize),
    DuplicateLayer(usize),
    Delete,
    ExportType(usize, String),
    SetVariations(Vec<usize>, Option<Vec<String>>),
    VariationFolder(Vec<usize>, Vec<String>),
    SplitVariation(Vec<usize>, String),
    CommitRename(usize, String),
    Focus,
    Open(String, bool),
}

/// The arrow keys over the tree (`scene_tree::Tree::keys`).
fn step_tree_selection(tool: &mut TileTool, e: &mut Editor, id: wce_scene::render_scene::DocumentId) {
    let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
    let rows = TileRows {
        d,
        rows: &tool.tree.rows,
        sel_all: &[],
        all: vec![],
        var_w: 0.0,
        working: None,
        stage: None,
        prefabs: None,
        prefab_tool: false,
        escalation: false,
        overrides: std::cell::RefCell::new(&mut tool.override_rows.1),
        actions: vec![],
    };
    match tool.tree.ui.keys(&rows, &mut e.selection) {
        Some(Event::Open(i, open)) => {
            let key = tool.tree.rows[i].key.clone();
            tool.set_row_open(&key, open);
            tool.tree.open_version += 1;
        }
        Some(_) => {
            tool.tree.picked = true;
            tool.tree.synced = selected(e).first().copied();
        }
        None => {}
    }
}

/// The tile's scene as the shared tree (`wce_editor::scene_tree`) lists it.
struct TileRows<'a> {
    d: &'a TileDocument,
    rows: &'a [TreeRow],
    sel_all: &'a [usize],

    /// The variations of a combined project, and how wide their column is.
    all: Vec<String>,
    var_w: f32,
    working: Option<usize>,
    stage: Option<usize>,
    prefabs: Option<std::sync::Arc<wce_tile::prefabs::PrefabLibrary>>,
    prefab_tool: bool,
    escalation: bool,
    overrides: std::cell::RefCell<&'a mut HashMap<usize, HashSet<usize>>>,
    actions: Vec<RowAction>,
}

impl TileRows<'_> {
    fn in_stage(&self, l: usize) -> bool {
        self.stage.is_none_or(|g| l == g || self.d.tile().tscene().is_descendant(l, g))
    }

    fn can_work(&self, l: usize) -> bool {
        TileTool::can_work_in(self.stage, self.d.tile().tscene(), l)
    }

    fn prefab_of(&self, el: usize) -> Option<String> {
        self.d.prefab_key(el).and_then(|k| self.prefabs.as_ref().and_then(|l| l.get(&k).map(|p| p.key.clone())))
    }

    fn is_graph(&self, i: usize) -> bool {
        self.d.tile().tscene().type_of(self.rows[i].elem) == "SCENE_GRAPH"
    }

    /// What a click on a row's switch is of: the selection when the row is in it, else the row.
    fn targets(&self, el: usize) -> Vec<usize> {
        if self.sel_all.contains(&el) { self.sel_all.to_vec() } else { vec![el] }
    }

    /// The layer a drop goes into, and the element it goes in front of.
    fn dropped(&self, i: usize, zone: Zone) -> Option<(usize, Option<usize>)> {
        let (row, sc) = (&self.rows[i], self.d.tile().tscene());
        let el = row.elem;
        let (layer, before) = match zone {
            Zone::Into => (Some(el), None),
            Zone::Before => (parent_container(sc, el), Some(el)),
            // An open layer: "after" it means its first child position, which is "into" at the front.
            Zone::After if row.branch && row.open && row.kids != 0 => (Some(el), sc.children(el).first().copied()),
            // In front of the next sibling.
            Zone::After => {
                let layer = parent_container(sc, el);
                let sibs = layer.map(|l| sc.children(l)).unwrap_or_default();
                (layer, sibs.iter().position(|&s| s == el).and_then(|k| sibs.get(k + 1).copied()))
            }
        };
        // On a prefab's stage, nothing goes outside the prefab.
        layer.filter(|&l| self.in_stage(l)).map(|l| (l, before))
    }
}

impl Rows for TileRows<'_> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, i: usize) -> u64 {
        item_of(self.rows[i].elem)
    }

    fn find(&self, key: u64) -> Option<usize> {
        let el = elem_of(key)?;
        self.rows.iter().position(|r| r.elem == el)
    }

    fn source(&self, i: usize) -> Option<SourceRef> {
        Some(self.d.ref_of(self.rows[i].elem))
    }

    fn row(&self, i: usize) -> Row<'_> {
        let (row, d) = (&self.rows[i], self.d);
        let el = row.elem;
        let t = d.tile();
        let sc = t.tscene();
        let mut overrides = self.overrides.borrow_mut();

        // In a prefab reference: an item that overrides the prefab's values (in the warning colour, "override"), and the reference or a
        // group in it holding some (how many).
        let reference = if d.is_prefab_reference(el) { Some(el) } else { d.reference_above(el).map(|(r, _)| r) };
        let (overridden, holds) = match reference {
            Some(r) => {
                let items = overrides.entry(r).or_insert_with(|| {
                    wce_foundation::wce_prof!("tile.tree.overrides");
                    d.overridden_items(r).into_iter().collect()
                });
                let els = sc.doc().elements();
                let below = items
                    .iter()
                    .filter(|&&i| {
                        i != el
                            && std::iter::successors(els.get(i).and_then(|x| x.parent), |&p| els.get(p).and_then(|x| x.parent))
                                .any(|p| p == el)
                    })
                    .count();
                (items.contains(&el), below)
            }

            None => (false, 0),
        };

        let mut label = label_cow(sc, el);
        if row.branch && row.kids != 0 {
            label = Cow::Owned(format!("{label}  ({})", row.kids));
        }
        if overridden {
            label = Cow::Owned(format!("{} {label}  (override)", icons::TRIANGLE_ALERT));
        }

        // A prefab's copy is one: its type, its icon.
        let ty = sc.type_of(el);
        let (icon, tip) = match self.prefab_of(el) {
            Some(k) => (crate::prefab_panel::PREFAB_ICON, format!("Prefab {k}")),
            None => (type_icon(ty), ty.to_owned()),
        };
        Row {
            depth: row.depth,
            branch: row.branch,
            open: row.open,
            kids: row.kids,
            label,
            colour: overridden.then(theme::warning),
            // The working layer: a pen before its name.
            mark: (Some(el) == self.working).then(|| (icons::SQUARE_PEN, theme::palette().highlight)),
            note: (holds != 0).then(|| (format!("{} {holds}", icons::TRIANGLE_ALERT), theme::warning())),
            icon,
            tip,
            shown: Switch { own: t.own_flag(el, "OIF_VISIBLE"), whole: t.shown(el) },
            selectable: Switch { own: t.own_flag(el, "OIF_ACTIVE"), whole: t.selectable(el) },
        }
    }

    fn dragged(&self) -> Option<&'static str> {
        Some("TILE_ELEMS")
    }

    /// The row, or the whole selection when the row is part of it.
    fn drag(&self, i: usize) -> Vec<i32> {
        self.targets(self.rows[i].elem).into_iter().map(|x| x as i32).collect()
    }

    fn draggable(&self, i: usize) -> bool {
        !self.is_graph(i)
    }

    fn drop_zone(&self, i: usize, zone: Zone) -> Option<Zone> {
        Some(if self.is_graph(i) { Zone::Into } else { zone })
    }

    fn columns(&self) -> Columns {
        Columns { before: self.var_w, middle: ICON_WIDTH }
    }

    /// The variations, and where it is exported.
    fn draw_columns(&mut self, i: usize, at: Place, dl: DrawList) {
        let (p0, avail, row_h, el) = (at.at, at.width, at.height, self.rows[i].elem);
        let cy = p0.y + row_h * 0.5;
        let sc = self.d.tile().tscene();
        let (all, var_w, escalation) = (self.all.clone(), self.var_w, self.escalation);

        // A combined project's variations: the element's (its own bright, inherited dimmed); a click on a layer's, a group's or a
        // folder's changes them.
        if !all.is_empty() {
            let x0 = p0.x + avail - ICON_COLUMNS * ICON_WIDTH - var_w;
            let doc = sc.doc();
            let set = wce_tile::variations::effective(doc, el, &all);
            let own = wce_tile::variations::own_variations(doc, el).is_some();
            let carries = wce_tile::variations::edit::can_carry(sc, el);
            gui::set_cursor_screen_pos(v2(x0, p0.y));
            if gui::invisible_button("##vars", v2(var_w, row_h), gui::BUTTON_LEFT) && carries {
                gui::open_popup("varmenu");
            }

            let text = if set.len() == all.len() { "all".to_owned() } else { set.join(", ") };
            if gui::is_item_hovered() {
                let whose = if own { "its own" } else { "as its parent's" };
                let click = if carries { "\nClick to change them" } else { "\nAn instance belongs where its folder does" };
                gui::set_tooltip(&format!("Variations: {} ({whose}){click}", set.join(", ")));
            }

            let col = if own { theme::text() } else { theme::mix(theme::text(), theme::palette_background(), 0.5) };
            dl.push_clip_rect(v2(x0 + 2.0, p0.y), v2(x0 + var_w - 4.0, p0.y + row_h));
            dl.text(v2(x0 + 4.0, cy - gui::text_line_height() * 0.5), theme::u32(col), &text);
            dl.pop_clip_rect();
            if gui::begin_popup("varmenu") {
                let targets = self.targets(el);
                variations_menu(&all, &set, own, &targets, &mut self.actions);
                gui::end_popup();
            }
        }

        let (export, decided_by) = effective_export(sc, el);
        let own = sc.type_of(el) == "LayerInstance";
        // A Three Kingdoms tile's other object files are shown in layers that are not exported, but written back all the same.
        let back = match export.as_str() {
            "Off" if own => shows_own_file(sc, el)
                .then(|| "Moved and removed objects go back into the files they are from; added ones are not exported".to_owned()),
            "Off" => own_file(sc, el).map(|file| format!("Goes back into its own file, {file}")),
            _ => None,
        };
        gui::set_cursor_screen_pos(v2(p0.x + avail - 3.0 * ICON_WIDTH, p0.y));
        if gui::invisible_button("##export", v2(ICON_WIDTH, row_h), gui::BUTTON_LEFT) && own {
            gui::open_popup("exportmenu");
        }

        if gui::is_item_hovered() {
            let by = match decided_by {
                Some(l) if l == el => " (this layer)".to_owned(),
                Some(l) => format!(" (layer {})", label_of(sc, l)),
                None => String::new(),
            };

            let click = if own { "\nClick to change it" } else { "" };
            let what = back.clone().unwrap_or_else(|| format!("{}{by}", export_label(&export)));
            gui::set_tooltip(&format!("{what}{click}"));
        }

        if gui::begin_popup("exportmenu") {
            export_menu(sc, el, escalation, &mut self.actions);
            gui::end_popup();
        }

        let inherited = decided_by != Some(el);
        let base = if export == "Off" && back.is_none() { theme::error() } else { theme::text() };
        let ecol = if inherited { theme::mix(base, theme::palette_background(), 0.45) } else { base };
        let mark = export_icon(if back.is_some() { "Normal" } else { &export });
        draw_icon(dl, v2(p0.x + avail - 2.5 * ICON_WIDTH, cy), mark, theme::u32(ecol));
    }

    fn menu(&mut self, i: usize) {
        let row = &self.rows[i];
        let el = row.elem;
        let t = self.d.tile();
        let sc = t.tscene();
        let (own_vis, own_act) = (t.own_flag(el, "OIF_VISIBLE"), t.own_flag(el, "OIF_ACTIVE"));
        let (sel_all, all, is_graph, escalation) = (self.sel_all.to_vec(), self.all.clone(), self.is_graph(i), self.escalation);
        let sel = &sel_all;
        if row.layer && gui::menu_item(&format!("{}  New layer inside", icons::PLUS), None, false, true) {
            self.actions.push(RowAction::AddLayer(el, row.key.clone()));
        }

        if !sel.is_empty()
            && gui::menu_item(&format!("{}  Group", icons::GROUP), wce_editor::shortcuts::label("tile.group").as_deref(), false, true)
        {
            self.actions.push(RowAction::Group(sel.clone()));
        }

        let has_group = sel.iter().any(|&s| matches!(sc.type_of(s), "UserInstanceGroup" | "INSTANCE_GROUP"));
        if has_group
            && gui::menu_item(&format!("{}  Ungroup", icons::UNGROUP), wce_editor::shortcuts::label("tile.ungroup").as_deref(), false, true)
        {
            self.actions.push(RowAction::Ungroup(sel.clone()));
        }

        if !sel.is_empty() {
            if gui::menu_item(&format!("{}  Group into a new layer", icons::LAYERS), None, false, true) {
                self.actions.push(RowAction::GroupIntoLayer(sel.clone()));
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Moves the selected items into a new layer and starts renaming it.");
            }
        }

        // Prefabs: a copy is edited, unpacked; a plain instance group is saved as one.
        match self.prefab_of(el).is_some().then_some(()) {
            Some(_) => {
                if self.prefab_tool && gui::menu_item("Open in Prefab tool", None, false, true) {
                    self.actions.push(RowAction::Prefab(PrefabAction::OpenInTool(el)));
                }

                if gui::menu_item("Unpack prefab", None, false, true) {
                    self.actions.push(RowAction::Prefab(PrefabAction::Unpack(el)));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Makes this copy of the prefab a plain group, no longer tied to the prefab.");
                }

                if gui::menu_item("Save prefab for Assembly Kit", None, false, true) {
                    self.actions.push(RowAction::Prefab(PrefabAction::SaveForKit(el)));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Writes the prefab as TEd reads it (no ground) into an Assembly Kit's art/prefabs.");
                }
            }

            None if sc.type_of(el) == "UserInstanceGroup" => {
                if gui::menu_item("Save as prefab...", None, false, true) {
                    self.actions.push(RowAction::Prefab(PrefabAction::Save(el)));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Writes the group as a new prefab; the group becomes a reference to it.");
                }
            }

            None => {}
        }

        if self.can_work(el) {
            if Some(el) == self.working {
                if Some(el) != self.stage && gui::menu_item("Clear the working layer", None, false, true) {
                    self.actions.push(RowAction::SetWorking(None));
                }
            } else {
                if gui::menu_item("Set as the working layer", None, false, true) {
                    self.actions.push(RowAction::SetWorking(Some(el)));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Makes it the working layer: new items go into it.");
                }
            }
        }

        // A combined project's: the selection into a folder of some variations, or split for one.
        if !all.is_empty() && !sel.is_empty() && !is_graph {
            if gui::begin_menu("Move to a variation folder") {
                for v in &all {
                    if gui::menu_item(&format!("Only in {v}"), None, false, true) {
                        self.actions.push(RowAction::VariationFolder(sel.clone(), vec![v.clone()]));
                    }
                }

                if all.len() > 2 {
                    gui::separator();
                    for v in &all {
                        if gui::menu_item(&format!("In all but {v}"), None, false, true) {
                            let others = all.iter().filter(|x| *x != v).cloned().collect::<Vec<_>>();
                            self.actions.push(RowAction::VariationFolder(sel.clone(), others));
                        }
                    }
                }

                gui::end_menu();
            }

            if gui::begin_menu("Split for a variation") {
                for v in &all {
                    if gui::menu_item(v, None, false, true) {
                        self.actions.push(RowAction::SplitVariation(sel.clone(), v.clone()));
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(&format!(
                            "Copies the selection into a folder for {v} and puts the originals in one for the other variations:\nwhat you change in the copies then is {v}'s only."
                        ));
                    }
                }

                gui::end_menu();
            }
        }

        // Into a layer, or a holder (`wce_tile::parents`): what goes only inside a holder goes into one alone.
        let holder = wce_tile::parents::child_kind(sc.type_of(el)).is_some();
        let fits = sel.iter().all(|&s| wce_tile::parents::fits(sc.type_of(s), sc.type_of(el)).is_ok());
        if (row.layer || holder) && self.in_stage(el) && !sel.is_empty() && !sel.contains(&el) {
            if gui::menu_item("Move selection here", None, false, fits) {
                self.actions.push(RowAction::MoveInto(sel.clone(), el));
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(if fits {
                    "Moves the selected items into this one."
                } else {
                    "Moves the selected items into this one; some of them can't go in it."
                });
            }
        }

        gui::separator();
        if !is_graph {
            if gui::menu_item(&format!("{}  Rename", icons::PENCIL), wce_editor::shortcuts::label("tile.rename").as_deref(), false, true) {
                self.actions.push(RowAction::Rename(el));
            }

            if row.layer && gui::menu_item(&format!("{}  Duplicate", icons::COPY), None, false, true) {
                self.actions.push(RowAction::DuplicateLayer(el));
            }

            if gui::menu_item(&format!("{}  Delete", icons::TRASH_2), wce_editor::shortcuts::label("tile.delete").as_deref(), false, true) {
                self.actions.push(RowAction::Delete);
            }
        }

        gui::separator();
        let targets = self.targets(el);
        let (vis_icon, vis_label) = if own_vis { (icons::EYE_OFF, "Hide") } else { (icons::EYE, "Show") };
        if gui::menu_item(&format!("{vis_icon}  {vis_label}"), None, false, true) {
            self.actions.push(RowAction::SetFlags(targets.clone(), "OIF_VISIBLE", !own_vis));
        }

        if gui::menu_item(if own_act { "Lock" } else { "Unlock" }, None, false, true) {
            self.actions.push(RowAction::SetFlags(targets, "OIF_ACTIVE", !own_act));
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(if own_act { "Locks it: it can no longer be selected." } else { "Unlocks it: it can be selected again." });
        }

        if sc.type_of(el) == "LayerInstance" && gui::begin_menu("Export") {
            export_menu(sc, el, escalation, &mut self.actions);
            gui::end_menu();
        }
    }
}

/// The tree's rows, and what was done to them.
fn draw_tree(tool: &mut TileTool, e: &mut Editor, id: wce_scene::render_scene::DocumentId) {
    let window_hovered = gui::is_window_hovered_with_children();
    let sel_all = selected(e);
    let escalation = e.game().features.escalation;

    // A prefab is edited in the Prefab tool (not from its own stage).
    let prefab_tool = tool.profile == crate::tool::Profile::Tile && e.with_tool::<crate::prefab_tool::PrefabTool, _>(|_, _| ()).is_some();

    // The override marks are found again after an edit (or a new library).
    let marks_key = (id, e.docs.find_as::<TileDocument>(id).expect("a tile").history().version(), tool.prefab_version);
    if tool.override_rows.0 != marks_key {
        tool.override_rows = (marks_key, HashMap::new());
    }

    let mut pending_drop: Option<(Vec<usize>, usize, Option<usize>)> = None;
    let mut actions;
    let activate;
    {
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let all = d.tile().variations().to_vec();
        let mut rows = TileRows {
            d,
            rows: &tool.tree.rows,
            sel_all: &sel_all,
            var_w: variations_width(e, &all),
            all,
            working: tool.working_layer_of(d),
            stage: tool.stage_group(d),
            prefabs: tool.prefabs.clone(),
            prefab_tool,
            escalation,
            overrides: std::cell::RefCell::new(&mut tool.override_rows.1),
            actions: vec![],
        };
        let events = tool.tree.ui.draw(&mut rows, &mut e.selection);
        activate = events.contains(&Event::Picked);
        actions = std::mem::take(&mut rows.actions);
        for event in events {
            let el = |i: usize| rows.rows[i].elem;
            match event {
                Event::Picked => tool.tree.picked = true,

                // As in TEd: a double click on a layer makes it the working layer, on anything else frames it in the viewport (F2 and the
                // right-click menu rename).
                Event::DoubleClicked(i) => {
                    actions.push(if rows.can_work(el(i)) { RowAction::SetWorking(Some(el(i))) } else { RowAction::Focus });
                }
                Event::Open(i, open) => actions.push(RowAction::Open(rows.rows[i].key.clone(), open)),
                Event::Show(i, on) => actions.push(RowAction::SetFlags(rows.targets(el(i)), "OIF_VISIBLE", on)),
                Event::Unlock(i, on) => actions.push(RowAction::SetFlags(rows.targets(el(i)), "OIF_ACTIVE", on)),
                Event::Rename(i, name) => actions.push(RowAction::CommitRename(el(i), name)),
                Event::Drop { payload, onto, zone } => {
                    let items = payload.iter().filter_map(|&x| usize::try_from(x).ok()).collect();
                    pending_drop = rows.dropped(onto, zone).map(|(layer, before)| (items, layer, before));
                }
            }
        }
    }

    // A click on a row: the tree does not scroll to what it selected itself.
    if activate {
        tool.leave_for_selection(e);
        tool.tree.synced = selected(e).first().copied();
    }

    // Keys while the pointer is over the tree.
    if window_hovered && !gui::io().WantTextInput {
        let sel = selected(e);
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        if wce_editor::shortcuts::pressed("tile.rename", false) && sel.len() == 1 && d.tile().tscene().type_of(sel[0]) != "SCENE_GRAPH" {
            actions.push(RowAction::Rename(sel[0]));
        }
    }

    // A double-clicked item: the viewport frames it (the click selected it).
    if actions.iter().any(|a| matches!(a, RowAction::Focus)) {
        e.focus_selection();
    }

    let mut prefab_actions = vec![];
    for action in actions {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        match action {
            RowAction::SetFlags(targets, flag, on) => {
                d.set_flags(&targets, flag, on);
            }

            RowAction::AddLayer(layer, key) => match d.add_layer(Some(layer), "New layer") {
                Ok(new_layer) => {
                    tool.tree.open.insert(key);
                    tool.tree.open_version += 1;
                    tool.tree.begin_rename_next = Some(new_layer);
                    tool.status = "layer added".to_owned();
                }

                Err(err) => tool.status = err,
            },

            RowAction::GroupIntoLayer(sel) => match d.group_items(&sel, "New layer") {
                Ok(new_layer) => {
                    tool.status = "grouped into a new layer".to_owned();
                    tool.tree.begin_rename_next = Some(new_layer);
                }

                Err(err) => tool.status = err,
            },

            RowAction::Group(sel) => {
                let into = tool.new_items_layer(d);
                tool.status = into
                    .ok_or_else(|| "this tile has no scene graph".to_owned())
                    .and_then(|into| d.group_instances(&sel, into, ""))
                    .map_or_else(|err| err, |_| "grouped".to_owned());
            }

            RowAction::Ungroup(sel) => {
                let into = tool.new_items_layer(d);
                tool.status = into
                    .ok_or_else(|| "this tile has no scene graph".to_owned())
                    .and_then(|into| d.ungroup(&sel, into))
                    .map_or_else(|err| err, |freed| format!("ungrouped: {} items", freed.len()));
            }

            RowAction::SetWorking(layer) => tool.status = tool.set_working_layer(d, layer).unwrap_or_else(|err| err),

            RowAction::Focus => {}

            RowAction::Prefab(p) => prefab_actions.push(p),

            RowAction::MoveInto(sel, layer) => {
                let name = d.tile().tscene().name(layer);
                tool.status = match d.move_items(&sel, layer, None) {
                    Ok(()) => format!("moved into {name}"),
                    Err(err) => err,
                };
            }

            RowAction::Rename(el) => tool.begin_rename(d, el),
            RowAction::DuplicateLayer(el) => {
                if let Err(err) = d.duplicate_layer(el) {
                    tool.status = err;
                }
            }

            RowAction::Delete => tool.request_delete(e),
            RowAction::ExportType(el, value) => {
                d.set_attribute(el, "export_type", &value);
            }

            RowAction::SetVariations(targets, list) => {
                tool.status = d.set_variations(&targets, list.as_deref()).map_or_else(|err| err, |()| "variations set".to_owned());
            }

            RowAction::VariationFolder(sel, list) => {
                tool.status =
                    d.to_variation_folder(&sel, &list).map_or_else(|err| err, |_| format!("moved into a folder for {}", list.join(", ")));
            }

            RowAction::SplitVariation(sel, v) => {
                tool.status =
                    d.split_for_variation(&sel, &v).map_or_else(|err| err, |c| format!("split for {v}: {} copies, selected", c.len()));
            }

            RowAction::CommitRename(el, name) => {
                // The working layer is kept by its name path: renamed, it is keyed again.
                let was_working = tool.working_layer_of(d) == Some(el);
                d.rename(el, &name);
                if was_working {
                    let _ = tool.set_working_layer(d, Some(el));
                }
            }

            RowAction::Open(key, open) => {
                tool.set_row_open(&key, open);
                tool.tree.open_version += 1;
            }
        }
    }

    // The prefab actions need the editor (the library, the selection).
    for p in prefab_actions {
        let result = match p {
            PrefabAction::OpenInTool(el) => tool.open_in_prefab_tool(e, el),
            PrefabAction::Unpack(el) => tool.unpack_prefab(e, el),
            PrefabAction::SaveForKit(el) => {
                let key = e.docs.find_as::<TileDocument>(id).and_then(|d| tool.prefab_of(d, el));
                match key {
                    Some(k) => tool.save_prefab_for_kit_ask(e, &k),
                    None => Err("not a copy of a prefab".to_owned()),
                }
            }
            PrefabAction::Save(el) => {
                let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
                tool.request_save_prefab(d, el);
                Ok(String::new())
            }
        };

        tool.status = result.unwrap_or_else(|err| err);
    }

    if let Some((elems, layer, before)) = pending_drop {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        tool.status = match d.move_items(&elems, layer, before) {
            Ok(()) => "moved".to_owned(),
            Err(err) => err,
        };
    }
}
