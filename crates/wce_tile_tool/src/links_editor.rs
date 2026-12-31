//! Editing the tile's links (Phase 6a of docs/plans/tile_ted_parity.md): the database entry's link targets (what the tile offers at an
//! edge cell) and rules (what a neighbour's cell must or must not be), as the Tile panel's Tile links list and an editor of the picked one.
//! Each change is one undo entry (`TileDocument::set_links`; typing a number is one).

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_editor_core::document::Document;
use wce_formats::tile_entry::{TileLink, TileLinkTarget};
use wce_scene::render_scene::DocumentId;
use wce_tile::battle_map::context::{MapPlacement, PlacedMap};
use wce_tile::battle_map::link_candidates::{Candidate, candidates, pair_ground};
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile_editor::tile_document::{TileDocument, link_rgb};

use crate::styled;
use crate::tool::TileTool;

/// What a field of a link does (its tooltip).
const TARGET_SET_TIP: &str = "The kind of join this tile offers at that cell of its edge (a river, a road, the sea...): a neighbour whose rule asks for it there can be put next to it.";
const RULE_SET_TIP: &str = "The kind of tile (by its link set) the neighbour's cell must be, or must not be.";
const CELL_TIP: &str = "The cell, 128 m: x along +x from 0, y from the +z edge. A rule names a neighbour's cell: x = -1 or the width, y = -1 or the height is just past an edge.";
const TEST_TIP: &str = "Must be: a tile can only be put here if the neighbour's cell is of that link set (a map cell with no neighbour yet passes). Must not be: it is refused when it is.";
const ENTRY_TIP: &str = "For rivers: the game takes the flow of a river tile from the is_entry of its river link on the side it was reached from (the river's flip).";
const BLEND_TIP: &str = "How many pixels of the neighbour's terrain are blended into this tile at that edge.";
const OFFLINE_TIP: &str = "The rule's no_offline_blend flag: no offline blend at that edge.";
const BASE_TIP: &str = "For the export's edge blend: the offset from the link's cell to the cell of this tile where the link set's linking tile is blended in. (1, 0): one cell over, the usual; (0, 0): the link's cell.";

/// The map's largest side and the size of its cells (pixels).
const MAP_SIDE: f32 = 220.0;
const MAP_CELL: (f32, f32) = (9.0, 22.0);

/// How wide the legend must fit to stand beside the map (pixels).
const LEGEND_WIDTH: f32 = 110.0;

impl TileTool {
    /// The links as a map: the tile's cells, north up as in the list of cells of the entry (y from the +z edge), and the ring of neighbours'
    /// cells round them, where the rules are. The cell clicked, and whether with the right button.
    fn draw_link_map(&self, targets: &[TileLinkTarget], links: &[TileLink], width: i32, height: i32) -> Option<((i32, i32), bool)> {
        let cells = targets.iter().map(|t| (t.x, t.y)).chain(links.iter().map(|l| (l.x, l.y)));
        let (mut x0, mut x1, mut y0, mut y1) = (-1, width, -1, height);
        for (x, y) in cells {
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
        }

        let (nx, ny) = (x1 - x0 + 1, y1 - y0 + 1);
        let side = (MAP_SIDE.min(gui::content_region_avail().x) / nx.max(ny) as f32).floor().clamp(MAP_CELL.0, MAP_CELL.1);
        let origin = gui::cursor_screen_pos();
        let right = origin.x + gui::content_region_avail().x;
        let dl = gui::window_draw_list();
        let picked =
            self.link_pick.and_then(|(t, i)| if t { targets.get(i).map(|t| (t.x, t.y)) } else { links.get(i).map(|l| (l.x, l.y)) });
        let mut clicked = None;
        let (cell_on, cell_off) = (
            theme::u32(theme::mix(theme::palette_background(), theme::text(), 0.18)),
            theme::u32(theme::mix(theme::palette_background(), theme::text(), 0.06)),
        );
        let cross = theme::u32(theme::palette_background());
        for y in y0..=y1 {
            for x in x0..=x1 {
                let lo = gui::v2(origin.x + (x - x0) as f32 * side, origin.y + (y - y0) as f32 * side);
                let hi = gui::v2(lo.x + side - 1.0, lo.y + side - 1.0);
                let on_tile = (0..width).contains(&x) && (0..height).contains(&y);
                dl.rect_filled(lo, hi, if on_tile { cell_on } else { cell_off }, 0.0);

                let here = links_at(targets, links, x, y);
                let rule = here.iter().find(|h| !h.0).map(|h| &links[h.1]);
                let target = here.iter().find(|h| h.0).map(|h| &targets[h.1]);
                if let Some(l) = rule {
                    dl.rect_filled(lo, hi, set_colour(&l.link_set, 235), 0.0);
                    if l.test == "TLT_NOT_EQUALS" {
                        dl.line(lo, hi, cross, 1.5);
                        dl.line(gui::v2(lo.x, hi.y), gui::v2(hi.x, lo.y), cross, 1.5);
                    }
                }

                if let Some(t) = target {
                    if rule.is_none() {
                        dl.rect_filled(lo, hi, set_colour(&t.tile_set, 150), 0.0);
                    }

                    let size = gui::text_line_height().min(side);
                    dl.text_sized(
                        size,
                        gui::v2(lo.x + (side - 1.0 - size) * 0.5, lo.y + (side - 1.0 - size) * 0.5),
                        theme::u32(theme::text()),
                        icons::FLAG,
                    );
                }

                if picked == Some((x, y)) {
                    dl.rect(lo, hi, theme::u32(theme::palette().highlight), 0.0, 2.0);
                }

                gui::set_cursor_screen_pos(lo);
                if gui::invisible_button(&format!("##linkcell{x}_{y}"), gui::v2(side - 1.0, side - 1.0), 0) {
                    clicked = Some(((x, y), false));
                }

                if gui::is_item_hovered() && gui::is_mouse_clicked(1) && !here.is_empty() {
                    clicked = Some(((x, y), true));
                }

                if gui::is_item_hovered() {
                    let mut tip = format!("Cell ({x}, {y})");
                    for &(is_target, i) in &here {
                        tip += &if is_target {
                            format!("\noffers a {} join", targets[i].tile_set)
                        } else {
                            format!("\n{} {}", if links[i].test == "TLT_NOT_EQUALS" { "must not be" } else { "must be" }, links[i].link_set)
                        };
                    }

                    tip += match (here.is_empty(), on_tile) {
                        (true, true) => "\nA click adds a target.",
                        (true, false) => "\nA click adds a rule.",
                        (false, _) => "\nA right click removes it.",
                    };

                    gui::set_tooltip(&tip);
                }
            }
        }

        // The legend beside the map, where there is room for it, else under it.
        let (map_w, map_h) = (nx as f32 * side, ny as f32 * side);
        let beside = right - (origin.x + map_w) >= LEGEND_WIDTH;
        let spacing = 2.0 * gui::item_spacing().x;
        gui::set_cursor_screen_pos(if beside {
            gui::v2(origin.x + map_w + spacing, origin.y)
        } else {
            gui::v2(origin.x, origin.y + map_h + 4.0)
        });
        gui::begin_group();
        let mut sets = links.iter().map(|l| l.link_set.as_str()).chain(targets.iter().map(|t| t.tile_set.as_str())).collect::<Vec<_>>();
        sets.sort_unstable();
        sets.dedup();
        for set in sets {
            let at = gui::cursor_screen_pos();
            let box_side = gui::text_line_height() - 2.0;
            dl.rect_filled(gui::v2(at.x, at.y + 1.0), gui::v2(at.x + box_side, at.y + 1.0 + box_side), set_colour(set, 235), 0.0);
            gui::set_cursor_screen_pos(gui::v2(at.x + box_side + gui::item_spacing().x, at.y));
            let (rules, offers) =
                (links.iter().filter(|l| l.link_set == set).count(), targets.iter().filter(|t| t.tile_set == set).count());
            gui::text(&format!("{set}  {rules}{}", if offers > 0 { format!(" + {offers} {}", icons::FLAG) } else { String::new() }));
        }

        gui::end_group();
        let (_, hi) = gui::item_rect();
        gui::set_cursor_screen_pos(gui::v2(origin.x, hi.y.max(origin.y + if beside { map_h } else { 0.0 }) + 4.0));
        gui::dummy(gui::v2(map_w, 1.0));
        clicked
    }

    /// The link set names offered (the kit's tile sets, read once per kit), with `current` in them.
    fn link_set_names(&mut self, d: &TileDocument, current: &str) -> Vec<String> {
        let root = d.project().entry.as_ref().and_then(|en| en.raw_root()).unwrap_or_default();
        if self.link_sets.as_ref().is_none_or(|(r, _)| *r != root) {
            self.link_sets = Some((root.clone(), wce_tile::link_checks::kit_tile_sets(&root)));
        }

        let mut names = self.link_sets.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
        if !current.is_empty() && !names.iter().any(|n| n == current) {
            names.insert(0, current.to_owned());
        }

        names
    }

    /// The links list (a click picks one and looks at its cell) and the editor of the picked one, with adding and removing.
    pub(crate) fn draw_link_editor(&mut self, e: &mut Editor, id: DocumentId) -> Option<(i32, i32)> {
        let d = e.docs.find_as_mut::<TileDocument>(id)?;
        let entry = d.project().entry.as_ref()?;
        let (mut targets, mut links) = (entry.link_targets(), entry.links());
        let width = entry.width() as i32;
        let height = entry.height() as i32;
        let mut look = None;
        let mut changed: Option<&str> = None;
        let mut gesture = 0u64;

        // The map: a click picks what a cell has, or adds to an empty one; a right click removes.
        if let Some(((x, y), remove)) = self.draw_link_map(&targets, &links, width, height) {
            let here = links_at(&targets, &links, x, y);
            if remove {
                let picked = self.link_pick.filter(|p| here.contains(p));
                if let Some((is_target, i)) = picked.or(here.first().copied()) {
                    if is_target {
                        targets.remove(i);
                    } else {
                        links.remove(i);
                    }

                    self.link_pick = None;
                    changed = Some(if is_target { "Remove a link target" } else { "Remove a link rule" });
                }
            } else if here.is_empty() {
                let on_tile = (0..width).contains(&x) && (0..height).contains(&y);
                if on_tile {
                    let tile_set = self
                        .link_pick
                        .filter(|p| p.0)
                        .and_then(|p| targets.get(p.1))
                        .map_or_else(|| entry.tile_set(), |t| t.tile_set.clone());
                    targets.push(TileLinkTarget { elem: 0, serialise_version: 1, tile_set, x, y });
                    self.link_pick = Some((true, targets.len() - 1));
                    changed = Some("Add a link target");
                } else {
                    // As the one picked, or the last: a tile's rules are mostly alike.
                    let like = self.link_pick.filter(|p| !p.0).and_then(|p| links.get(p.1)).or(links.last()).cloned();
                    let new = like.unwrap_or_else(|| TileLink {
                        elem: 0,
                        serialise_version: 1,
                        link_set: entry.tile_set(),
                        x,
                        y,
                        base_x: 1,
                        base_y: 0,
                        is_entry: false,
                        blend_size: 64,
                        no_offline_blend: false,
                        test: "TLT_EQUALS".to_owned(),
                        has_blend_quad: true,
                    });
                    links.push(TileLink { elem: 0, x, y, ..new });
                    self.link_pick = Some((false, links.len() - 1));
                    changed = Some("Add a link rule");
                }
            } else {
                // Again on a cell with several: the next one.
                let at = self.link_pick.and_then(|p| here.iter().position(|h| *h == p)).map_or(0, |i| (i + 1) % here.len());
                self.link_pick = Some(here[at]);
            }

            if !remove {
                look = Some((x, y));
            }
        }

        // The picked one.
        let pick = self.link_pick.filter(|&(t, i)| if t { i < targets.len() } else { i < links.len() });
        if pick.is_none() {
            gui::text_disabled("Click a cell to add or edit its link; right click removes it.");
        }

        if let Some((is_target, i)) = pick {
            gui::separator();
            let (x, y) = if is_target { (targets[i].x, targets[i].y) } else { (links[i].x, links[i].y) };
            let here = links_at(&targets, &links, x, y).len();
            if here > 1 {
                gui::text_disabled(&format!("{here} links in this cell: click it again for the next."));
            }

            // A number typed: its gesture, so that typing it is one undo entry.
            let int_field = |id: &str, v: &mut i32, width: f32, g: &mut u64, key: u64| -> bool {
                gui::set_next_item_width(width);
                let c = gui::input_int(id, v);
                if c {
                    *g = key;
                }

                c
            };

            // Two numbers on a row, half its width each.
            let pair = |label: &str, tip: &str, ids: [&str; 2], v: [&mut i32; 2], g: &mut u64, keys: [u64; 2]| -> bool {
                let r = styled::inspector_row(label, tip);
                let half = (r.width - gui::item_spacing().x) * 0.5;
                let [a, b] = v;
                let ca = int_field(ids[0], a, half, g, keys[0]);
                gui::same_line();
                ca | int_field(ids[1], b, half, g, keys[1])
            };

            if is_target {
                let t = &mut targets[i];
                let names = self.link_set_names(d, &t.tile_set);
                let r = styled::inspector_row("Tile set", TARGET_SET_TIP);
                if let Some(n) = set_combo("##lt", &t.tile_set, &names, r.width) {
                    t.tile_set = n;
                    changed = Some("Change a link target");
                }

                if pair("Cell (x, y)", CELL_TIP, ["##ltx", "##lty"], [&mut t.x, &mut t.y], &mut gesture, [0x10, 0x11]) {
                    changed = Some("Move a link target");
                }
            } else {
                let l = &mut links[i];
                let names = self.link_set_names(d, &l.link_set);
                let r = styled::inspector_row("Link set", RULE_SET_TIP);
                if let Some(n) = set_combo("##lr", &l.link_set, &names, r.width) {
                    l.link_set = n;
                    changed = Some("Change a link rule");
                }

                let r = styled::inspector_row("Test", TEST_TIP);
                let current = usize::from(l.test == "TLT_NOT_EQUALS");
                if let Some(k) = styled::segmented("lrtest", &["Must be", "Must not be"], Some(current), r.width) {
                    l.test = if k == 1 { "TLT_NOT_EQUALS" } else { "TLT_EQUALS" }.to_owned();
                    changed = Some("Change a link rule");
                }

                if pair("Cell (x, y)", CELL_TIP, ["##lrx", "##lry"], [&mut l.x, &mut l.y], &mut gesture, [0x20, 0x21]) {
                    changed = Some("Move a link rule");
                }

                let mut blend = l.blend_size as i32;
                let r = styled::inspector_row("Blend size (px)", BLEND_TIP);
                if int_field("##lrb", &mut blend, r.width, &mut gesture, 0x22) {
                    l.blend_size = blend.clamp(0, 4096) as u32;
                    changed = Some("Change a link rule");
                }

                if styled::inspector_toggle_row("lre", "Is entry", &mut l.is_entry, ENTRY_TIP).1 {
                    changed = Some("Change a link rule");
                }

                gui::new_line();
                if styled::inspector_toggle_row("lro", "No offline blend", &mut l.no_offline_blend, OFFLINE_TIP).1 {
                    changed = Some("Change a link rule");
                }

                gui::new_line();
                if pair("Base (x, y)", BASE_TIP, ["##lrbx", "##lrby"], [&mut l.base_x, &mut l.base_y], &mut gesture, [0x23, 0x24]) {
                    changed = Some("Change a link rule");
                }
            }
        }

        if let Some(name) = changed {
            let g = if gesture != 0 { gesture ^ (u64::from(id) << 8) } else { 0 };
            if let Err(err) = d.set_links(name, targets, links, g) {
                self.status = err;
            }

            self.link_typing |= gesture != 0;
        }

        // A number typed is one undo entry: the merging ends when the field is left.
        if self.link_typing && !gui::is_any_item_active() {
            self.link_typing = false;
            d.history_mut().break_merge();
        }

        look
    }
}

/// What a cell holds: `(is a target, index)`, targets first.
fn links_at(targets: &[TileLinkTarget], links: &[TileLink], x: i32, y: i32) -> Vec<(bool, usize)> {
    let t = targets.iter().enumerate().filter(|(_, t)| (t.x, t.y) == (x, y)).map(|(i, _)| (true, i));
    let l = links.iter().enumerate().filter(|(_, l)| (l.x, l.y) == (x, y)).map(|(i, _)| (false, i));
    t.chain(l).collect()
}

/// A link set's colour for the panel.
fn set_colour(set: &str, alpha: u8) -> u32 {
    let [r, g, b] = link_rgb(set).map(|c| (c * 255.0).round() as u8);
    gui::col32(r, g, b, alpha)
}

/// A combo of link set names over `width`; the picked one when it changed.
fn set_combo(label: &str, current: &str, names: &[String], width: f32) -> Option<String> {
    let mut out = None;
    gui::set_next_item_width(width);
    if gui::begin_combo(label, current) {
        for n in names {
            if gui::selectable(n, n == current, 0) && n != current {
                out = Some(n.clone());
            }
        }

        gui::end_combo();
    }

    out
}

/// Which side of the open tile a candidate of size `bw` x `bh` (turned) is on (the entry's cells: y counts from the +z edge).
fn side_of(c: &Candidate, (bw, bh): (i32, i32), w: i32, h: i32) -> &'static str {
    if c.x + bw <= 0 {
        "-x side"
    } else if c.x >= w {
        "+x side"
    } else if c.y + bh <= 0 {
        "+z side"
    } else if c.y >= h {
        "-z side"
    } else {
        "inside"
    }
}

impl TileTool {
    /// The tiles that can follow the open tile at its joins (`wce_tile::battle_map::link_candidates`), found on asking and worked out
    /// again after an edit; a click shows one next to the tile in the map context.
    pub(crate) fn draw_link_candidates(&mut self, e: &mut Editor, id: DocumentId) {
        if !gui::tree_node("Tiles that can follow") {
            return;
        }

        let Some(d) = e.docs.find_as::<TileDocument>(id) else {
            gui::tree_pop();
            return;
        };

        // The whole tile database: the kit's, or (a game whose kit has no tiles) the packs' in the map context's tree.
        let (version, raw) = (d.history().version(), self.context.raw_of(d));
        let fresh = self.link_candidates.as_ref().is_some_and(|c| c.0 == (id, version));
        if !fresh
            && styled::wide_button(
                &format!("{} Find tiles that can follow", icons::SEARCH),
                gui::content_region_avail().x,
                true,
                "Finds every tile of the kit's database, at every turn and place along this tile's edges, whose links agree with this \
                 tile's and that takes one of its joins.",
            )
        {
            self.prepare_neighbours(e);
            let raw = e.docs.find_as::<TileDocument>(id).and_then(|d| self.context.raw_of(d)).or(raw);
            match raw.as_deref().map(|r| crate::context_panel::database(&mut self.context, r)) {
                Some(Ok(db)) => {
                    let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
                    if let Some(entry) = d.project().entry.as_ref() {
                        let open = db.tile_from_entry(entry);
                        let found = candidates(&db, &open);
                        self.link_candidates = Some(((id, version), open, found, db));
                    }
                }

                Some(Err(err)) => self.status = err,
                None => self.status = "the tile is not in an assembly kit".to_owned(),
            }
        }

        let Some((stamp, open, found, db)) = self.link_candidates.clone() else {
            gui::tree_pop();
            return;
        };

        if stamp.0 != id {
            gui::tree_pop();
            return;
        }

        if stamp.1 != version {
            gui::text_disabled("The links changed since: find them again.");
        }

        let mut show = None;
        for (ti, t) in open.link_targets.iter().enumerate() {
            let set = t.set.map(|s| db.sets[s].name.clone()).unwrap_or_default();
            let here = found.iter().filter(|c| c.joins.contains(&ti)).collect::<Vec<_>>();
            if gui::tree_node(&format!("{set} at ({}, {}): {} placement(s)##join{ti}", t.x, t.y, here.len())) {
                for (k, c) in here.iter().enumerate() {
                    let tile = &db.tiles[c.tile];
                    let name =
                        tile.location.rsplit(['\\', '/']).take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
                    let turn = match c.rotation {
                        0x20 => 90,
                        0x40 => 180,
                        0x80 => 270,
                        _ => 0,
                    };
                    let size = if matches!(c.rotation, 0x20 | 0x80) { (tile.height, tile.width) } else { (tile.width, tile.height) };
                    let label = format!(
                        "{name}, turned {turn}, on the {} at ({}, {})##cand{ti}_{k}",
                        side_of(c, size, open.width, open.height),
                        c.x,
                        c.y
                    );
                    if gui::selectable(&label, false, 0) {
                        show = Some((*c).clone());
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip("Shows it next to this tile in the Map context (its first variation)");
                    }
                }

                gui::tree_pop();
            }
        }

        gui::tree_pop();
        if let Some(c) = show {
            self.preview_candidate(e, id, &open, &db, &c);
        }
    }

    /// Script: finds the candidates (as "Find tiles that can follow"); their count per join of the open tile.
    pub(crate) fn find_link_candidates(&mut self, e: &mut Editor, id: DocumentId) -> Result<Vec<usize>, String> {
        self.prepare_neighbours(e);
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile")?;
        let version = d.history().version();
        let raw = self.context.raw_of(d).ok_or("the tile is not in an assembly kit")?;
        let db = crate::context_panel::database(&mut self.context, &raw)?;
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile")?;
        let entry = d.project().entry.as_ref().ok_or("no tile database entry")?;
        let open = db.tile_from_entry(entry);
        let found = candidates(&db, &open);
        let counts = (0..open.link_targets.len()).map(|ti| found.iter().filter(|c| c.joins.contains(&ti)).count()).collect();
        self.link_candidates = Some(((id, version), open, found, db));
        Ok(counts)
    }

    /// Script: shows the `k`-th candidate of join `join` in the map context.
    pub(crate) fn show_link_candidate(&mut self, e: &mut Editor, id: DocumentId, join: usize, k: usize) -> Result<String, String> {
        let (_, open, found, db) = self.link_candidates.clone().ok_or("no candidates found yet")?;
        let c = found.iter().filter(|c| c.joins.contains(&join)).nth(k).cloned().ok_or("no such candidate")?;
        self.preview_candidate(e, id, &open, &db, &c);
        Ok(db.tiles[c.tile].location.clone())
    }

    /// Shows a candidate next to the open tile in the map context: a map of the two alone.
    fn preview_candidate(
        &mut self,
        e: &mut Editor,
        id: DocumentId,
        open: &wce_tile::battle_map::tile_db::Tile,
        db: &TileDatabase,
        c: &Candidate,
    ) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let info = &d.project().info;
        let t = &db.tiles[c.tile];
        let (bw, bh) = if matches!(c.rotation, 0x20 | 0x80) { (t.height, t.width) } else { (t.width, t.height) };

        // The two on a map that holds both, a cell of margin around.
        let (x0, y0) = (c.x.min(0) - 1, c.y.min(0) - 1);
        let (x1, y1) = ((c.x + bw).max(open.width) + 1, (c.y + bh).max(open.height) + 1);
        let placements = vec![
            MapPlacement {
                location: info.location.as_str().into(),
                variation: info.variation.as_str().into(),
                x: -x0,
                y: -y0,
                w: open.width,
                h: open.height,
                rotation: 0x10,
                flipped: false,
                climate: 0,
                any_variation: false,
                mask: None,
            },
            MapPlacement {
                location: t.location.as_str().into(),
                variation: t.variations.first().map(|v| v.location.as_str().into()).unwrap_or_default(),
                x: c.x - x0,
                y: c.y - y0,
                w: t.width,
                h: t.height,
                rotation: c.rotation,
                flipped: false,
                climate: 0,
                any_variation: false,
                mask: None,
            },
        ];
        // A flat LF: the ground they stand on.
        let ground = pair_ground(db, [open, t]);
        let level =
            ((ground + wce_tile::battle_map::context::VERTICAL_OFFSET) / wce_tile::battle_map::context::LF_HEIGHT * 65535.0).round() as u16;
        let lf = wce_tile::battle_map::context::LfField::new(1, 1, vec![level]);
        let map = PlacedMap {
            name: format!("link candidate {}", t.location),
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
            placements,
            lf: Some(lf),
            sea_lf: None,
            unknown: vec![],
            climates: db.climates.iter().map(|c| c.name.clone()).collect(),
            ..Default::default()
        };

        self.context.show_map(e, id, map, 0);
        self.status = format!("{} shown next to the tile in the Map context", t.location);
    }
}
