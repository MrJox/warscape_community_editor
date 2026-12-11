//! The Tile panel's *Changes since saved* (`wce_tile_editor::tile_document::changes`): what the tile changed since its last save, the
//! elements and the ground's regions, each picked to look at it and put back as it was saved; and the text `tile_changes` logs.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_tile::changes::Kind;
use wce_tile_editor::tile_document::TileDocument;
use wce_tile_editor::tile_document::changes::{ChangeItem, ChangesReport, ChangesView, GROUND_COLOUR, GroundChange, MapKind, kind_colour};

use crate::styled;
use crate::tool::TileTool;

/// The section's tooltip.
const TIP: &str = "What the tile changed since it was last saved: elements added, removed, moved or edited, and the regions of the \
    heights, ground textures and ground types that differ, marked in the viewport while this is open. Revert puts one back as it was \
    saved; Undo takes that back.";

/// A long value is cut to this many characters in a tooltip.
const VALUE_CHARS: usize = 80;

enum Act {
    Look(usize),
    Revert(usize),
}

fn short(v: Option<&str>) -> String {
    match v {
        None => "(none)".to_owned(),
        Some(v) if v.chars().count() > VALUE_CHARS => format!("{}...", v.chars().take(VALUE_CHARS).collect::<String>()),
        Some(v) => v.to_owned(),
    }
}

/// An element's line in the list and the log.
#[must_use]
pub(crate) fn item_line(it: &ChangeItem) -> String {
    let what = if it.name.is_empty() { it.type_.clone() } else { format!("{} '{}'", it.type_, it.name) };
    let held = if it.count > 1 { format!(" (with {} inside)", it.count - 1) } else { String::new() };
    let layer = if it.layer.is_empty() { String::new() } else { format!("  in {}", it.layer) };
    let mut values: Vec<&str> = it.attrs.iter().map(|c| c.name.as_str()).collect();
    if it.contents {
        values.push("contents");
    }

    if it.variations {
        values.push("values per variation");
    }

    let values = if values.is_empty() { String::new() } else { format!(": {}", values.join(", ")) };
    let kind = match (it.kind, it.inside, it.parent_known()) {
        (Kind::Moved, Some(_), true) => "grouped",
        (Kind::Moved, Some(_), false) => "ungrouped",
        (k, _, _) => k.label(),
    };
    format!("{kind} {what}{held}{values}{layer}")
}

/// A ground region's line, in the game's metres (`u`: in a scene unit, `units.rs`).
#[must_use]
pub(crate) fn ground_line(g: &GroundChange, u: f32) -> String {
    let [x0, z0, x1, z1] = g.rect_m.map(|v| v * u);
    let size = format!("{:.0} x {:.0} m at ({:.0}, {:.0})", x1 - x0, z1 - z0, (x0 + x1) * 0.5, (z0 + z1) * 0.5);
    match g.map {
        MapKind::Height => format!("{}: {size}, up to {:.2} m", g.map.label(), g.amount * u),
        _ => format!("{}: {size}, {:.0} % of it", g.map.label(), g.amount * 100.0),
    }
}

/// The summary line: how many of each.
#[must_use]
pub(crate) fn summary_line(r: &ChangesReport) -> String {
    let [a, rm, c, m, o] = r.counts();
    let mut parts = vec![];
    for (n, what) in [(a, "added"), (rm, "removed"), (c, "changed"), (m, "moved"), (o, "reordered")] {
        if n > 0 {
            parts.push(format!("{n} {what}"));
        }
    }

    let followers = r.items.iter().filter(|i| i.heights_only).count();
    if followers > 0 {
        parts.push(format!("{followers} of them only following the ground"));
    }

    if !r.ground.is_empty() {
        parts.push(format!("{} ground region(s)", r.ground.len()));
    }

    if parts.is_empty() {
        return "Nothing differs from the saved tile".to_owned();
    }

    format!(
        "{} (against {}, {:.2} s)",
        parts.join(", "),
        r.saved.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        r.seconds
    )
}

/// The text `tile_changes` logs: the summary, then each change on a line (numbered as `tile_changes_revert` takes them).
#[must_use]
pub(crate) fn report_text(r: &ChangesReport, u: f32) -> String {
    let mut out = summary_line(r);
    for (k, it) in r.items.iter().enumerate() {
        out += &format!("\n  {k}: {}{}", item_line(it), if it.heights_only { " (heights only)" } else { "" });
        for a in it.attrs.iter().take(4) {
            out += &format!("\n      {}: {} -> {}", a.name, short(a.old.as_deref()), short(a.new.as_deref()));
        }
    }

    for (k, g) in r.ground.iter().enumerate() {
        out += &format!("\n  {}: {}", r.items.len() + k, ground_line(g, u));
    }

    for n in &r.notes {
        out += &format!("\n  not compared: {n}");
    }

    out
}

impl TileTool {
    /// Changes since saved: listed while the section is open (the document compares the tile meanwhile, and marks them).
    pub(crate) fn draw_changes_section(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let view = d.changes_view();
        let title = match &view {
            ChangesView::Ready(r) if !r.items.is_empty() || !r.ground.is_empty() => {
                format!("{}  Changes since saved ({})###changes", icons::HISTORY, r.items.len() + r.ground.len())
            }

            ChangesView::None => "Changes since saved (none)###changes".to_owned(),
            _ => "Changes since saved###changes".to_owned(),
        };
        if std::mem::take(&mut self.changes_reveal) {
            gui::set_next_item_open(true, gui::COND_ALWAYS);
        }

        let open = gui::collapsing_header(&title, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip(TIP);
        }

        self.changes_open = open;
        if !open {
            return;
        }

        let report = match view {
            ChangesView::None => {
                gui::text_disabled("The tile is as it was saved.");
                return;
            }

            ChangesView::Failed(why) => {
                gui::text_colored(theme::warning(), &format!("Could not compare with the saved tile: {why}"));
                return;
            }

            ChangesView::Working(None) => {
                gui::text_disabled("Comparing with the saved tile...");
                return;
            }

            ChangesView::Working(Some(r)) => {
                gui::text_disabled("Comparing again (the list is from before the latest edits)...");
                (r, false)
            }

            ChangesView::Ready(r) => (r, true),
        };
        let (r, current) = report;
        gui::text_wrapped(&summary_line(&r));
        for n in &r.notes {
            gui::text_disabled(&format!("Not compared: {n}"));
        }

        // What only followed the ground goes back with the ground's regions: listed on request.
        let followers = r.items.iter().filter(|i| i.heights_only).count();
        if followers > 0 {
            let label = format!("Show the {followers} that only followed the ground");
            let width = gui::frame_height() + 10.0 + gui::calc_text_width(&label);
            if styled::toggle_chip(
                "changes_followers",
                &label,
                self.changes_followers,
                width,
                "Elements whose heights alone changed: they moved up or down with the ground under them. Reverting the ground's \
                 region puts the landscape ones back with it.",
            ) {
                self.changes_followers = !self.changes_followers;
            }
        }

        let picked = d.tile().changes_picked();
        let mut act = None;
        let shown: Vec<usize> = (0..r.items.len())
            .filter(|&k| self.changes_followers || !r.items[k].heights_only)
            .chain(r.items.len()..r.items.len() + r.ground.len())
            .collect();
        let rows = shown.len();
        let height = (rows as f32 * gui::frame_height_with_spacing() + 8.0).min(320.0);
        if rows > 0 && gui::begin_child("##changes_list", gui::v2(0.0, height), 0, 0) {
            gui::clipped(rows, |row| {
                let k = shown[row];
                let (colour, line, revertible) = match r.items.get(k) {
                    Some(it) => (kind_colour(it.kind), item_line(it), TileDocument::change_revertible(it)),
                    None => (GROUND_COLOUR, ground_line(&r.ground[k - r.items.len()], self.scene_unit), Ok(())),
                };
                gui::begin_disabled(!current || revertible.is_err());
                if gui::small_button(&format!("{}##chg{k}", icons::UNDO_2)) {
                    act = Some(Act::Revert(k));
                }

                gui::end_disabled();
                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(match &revertible {
                        Ok(()) if current => "Revert: puts it back as it was saved (one undo entry).",
                        Ok(()) => "Revert: available once the comparison with the latest edits is done.",
                        Err(why) => why,
                    });
                }

                gui::same_line();
                // The kind's icon in the colour its post has in the viewport (the list is their key).
                gui::text_colored([colour[0], colour[1], colour[2], 1.0], kind_icon(r.items.get(k)));
                gui::same_line();
                if gui::selectable(&format!("{line}##chgrow{k}"), picked == Some(k), 0) {
                    act = Some(Act::Look(k));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(&row_tip(r.items.get(k)));
                }
            });
        }

        if rows > 0 {
            gui::end_child();
        }

        match act {
            Some(Act::Look(k)) => self.look_at_change(e, id, &r, k),
            Some(Act::Revert(k)) => {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                self.status = d.revert_change(k).unwrap_or_else(|why| format!("could not revert it: {why}"));
            }

            None => {}
        }
    }

    /// The list's item `k` picked: marked bigger, selected and framed when it is in the scene, else the camera goes to where it was.
    fn look_at_change(&mut self, e: &mut Editor, id: DocumentId, r: &ChangesReport, k: usize) {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        d.pick_change(Some(k));
        let live = r.items.get(k).filter(|it| it.kind != Kind::Removed && !it.settings).and_then(|it| d.change_element(it));
        if let Some(el) = live {
            e.selection.set(SourceRef { doc: id, item: wce_tile_editor::tile_document::item_of(el) });
            let _ = wce_editor_core::command_registry::CommandRegistry::run(e, "focus");
            return;
        }

        let at = match r.items.get(k) {
            Some(it) => it.was.or(it.at),
            None => r.ground.get(k - r.items.len()).map(|g| [(g.rect_m[0] + g.rect_m[2]) * 0.5, (g.rect_m[1] + g.rect_m[3]) * 0.5]),
        };
        if let Some([x, z]) = at {
            let y = d.tile().terrain_height(x, z);
            e.viewport.controller().move_pivot(wce_foundation::math::Float3::new(x, y, z));
        }
    }
}

/// A row's icon: what happened to it (a ground region: the ground).
fn kind_icon(it: Option<&ChangeItem>) -> &'static str {
    let Some(it) = it else { return icons::MOUNTAIN };
    match (it.kind, it.inside, it.parent_known()) {
        (Kind::Added, ..) => icons::PLUS,
        (Kind::Removed, ..) => icons::MINUS,
        (Kind::Changed, ..) => icons::PENCIL,
        (Kind::Moved, Some(_), true) => icons::GROUP,
        (Kind::Moved, Some(_), false) => icons::UNGROUP,
        (Kind::Moved, ..) => icons::MOVE,
        (Kind::Reordered, ..) => icons::REPEAT,
    }
}

/// A row's tooltip: its values as saved and now.
fn row_tip(it: Option<&ChangeItem>) -> String {
    let Some(it) = it else { return "Click: the camera goes to it. Revert: its pixels as saved.".to_owned() };
    let mut out = String::new();
    for a in &it.attrs {
        out += &format!("{}: {} -> {}\n", a.name, short(a.old.as_deref()), short(a.new.as_deref()));
    }

    if it.contents {
        out += "what is inside it differs (points, its own elements)\n";
    }

    if it.variations {
        out += "its values per variation differ\n";
    }

    match (it.kind, it.inside, it.parent_known()) {
        (Kind::Reordered, ..) => {
            out += "In its layer still, out of its saved order: Revert puts it back in front of the one it was before.\n";
        }

        (Kind::Moved, Some(_), true) => out += "Moved into a group made since: Revert puts it back where it was.\n",
        (Kind::Moved, Some(_), false) => out += "Moved out of a group removed since: reverting the group puts it back.\n",
        _ => {}
    }

    out += match it.kind {
        Kind::Removed => "Click: the camera goes to where it was.",
        _ if it.settings => "A setting of the tile, not in the scene.",
        _ => "Click: selects it and frames it in the viewport.",
    };
    out
}
