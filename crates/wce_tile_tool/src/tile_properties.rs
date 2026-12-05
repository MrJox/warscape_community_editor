//! The Tile panel's tile properties, in its Tile database entry section (Phase 6b of docs/plans/tile_ted_parity.md; TEd's Tile Properties): the database entry's colour, the
//! variation's normal strength, the flags, the mask of valid cells (TEd's subtile grid; its links are edited in Tile links), and the height
//! range (read-only: every save fits it to the heights, as TEd's). Each change is one undo entry (`TileDocument::set_entry_attr`).

use wce_editor::editor::Editor;
use wce_editor::{gui, theme};
use wce_editor_core::document::Document;
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::TileDocument;

use crate::tool::TileTool;

/// The flags of the entry and what each does (their tooltips), with the kit's counts (battle, 626 entries).
const FLAGS: [(&str, &str, &str); 4] = [
    (
        "random_rotatable",
        "Random rotatable",
        "The map fill may turn the tile by 90, 180 or 270 degrees. Off for tiles that must keep their orientation (the wonders, Hadrian's wall, Rome: 8 of the kit's 626).",
    ),
    (
        "encampable",
        "Encampable",
        "An army may set up its encampment on it (the kit's 9: plains, marsh and dunes of 2 x 2 and 2 x 3 cells). The game reads it; not traced further.",
    ),
    (
        "scalable",
        "Scalable",
        "The kit's 10: the encampments, a few custom and settlement tiles. The game reads it; what it does was not traced.",
    ),
    ("requires_infield_lodding", "Infield lodding", "TEd turns it on for a new tile (583 of the kit's 626 have it). Not traced."),
];

const HAS_SEA_TIP: &str = "The tile has the sea at 0 m round it: the minimap, the radar, the coast and the water level draw it, and a custom battle map of the tile (To mod pack) has it. The editor's own (kept in tile.wce, not in TEd's files). Unticked, the tile set says: the coastal sets' tiles (sea*, river_mouth*, *_ports) have it.";

const NORMAL_TIP: &str = "The strength of the tile's exported normal map (the export bakes tile_normal from the heights with it; TEd's slider, 0.01 .. 50; the kit: 1, 2 or 0.25). The editor's view does not use it.";
const COLOUR_TIP: &str = "The tile's colour in the battle maps' pictures (a map paints a cell with it to ask for this tile): it must differ from every other tile's.";
const MASK_TIP: &str = "The tile's valid cells (TEd's subtile grid): a click turns a cell on or off. The map fill only puts the tile where its valid cells fit, and only those count as the tile's (an irregular tile: a coast, a wonder). All on: no mask.";

impl TileTool {
    /// Inside the Tile database entry section.
    pub(crate) fn draw_tile_properties(&mut self, e: &mut Editor, id: DocumentId) {
        // The minimap's ground colour over the valid cells (baked by the minimap when it is not).
        let ground = if self.cells_ground > 0.0 && e.docs.find_as::<TileDocument>(id).is_some_and(|d| d.project().has_entry()) {
            self.minimap.colour_picture(e, id)
        } else {
            None
        };
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let Some(entry) = d.project().entry.as_ref() else {
            gui::text_disabled("no tile database entry: no properties");
            return;
        };

        let (w, h) = (entry.width() as usize, entry.height() as usize);
        let num = |v: Option<String>, def: f32| v.and_then(|s| s.trim().parse::<f32>().ok()).unwrap_or(def);
        let mut colour = ["red", "green", "blue"].map(|a| num(entry.tile_attr(a), 0.0) / 255.0);
        let v = d.project().variation.unwrap_or(0);
        let mut normal = num(entry.variation_attr(v, "normal_strength"), 1.0);
        let flags = FLAGS.map(|(a, ..)| entry.tile_attr(a).is_some_and(|x| x == "true"));
        let (mut has_sea, sea_by_set) = (d.tile().has_sea_set(), d.tile().has_sea() && !d.tile().has_sea_set());
        let mask = entry.tile_attr("mask").unwrap_or_default();

        // Under the variations' table: it is this variation's.
        let mut edits: Vec<(bool, &str, String, u64)> = vec![];
        gui::spacing();
        gui::row_tip("Normal strength", NORMAL_TIP);
        gui::set_next_item_width(-1.0);
        if gui::drag_float("##normalstrength", &mut normal, 0.01, 0.01, 50.0, "%.2f") {
            edits.push((true, "normal_strength", format!("{:.6}", normal.clamp(0.01, 50.0)), 0x12));
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(NORMAL_TIP);
        }

        gui::row_tip("Colour", COLOUR_TIP);
        gui::set_next_item_width(-1.0);
        if gui::color_edit3("##tilecolour", &mut colour, 0) {
            for (a, c) in ["red", "green", "blue"].into_iter().zip(colour) {
                edits.push((false, a, format!("{:.6}", (c * 255.0).round().clamp(0.0, 255.0)), 0x11));
            }
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(COLOUR_TIP);
        }

        gui::spacing();
        let cells = if mask.len() == w * h { mask.bytes().map(|c| c == b'1').collect::<Vec<_>>() } else { vec![true; w * h] };
        let side = (240.0 / w.max(h) as f32).clamp(4.0, 18.0);
        let origin = gui::cursor_screen_pos();
        let window_right = origin.x + gui::content_region_avail().x;
        let dl = gui::window_draw_list();
        let mut toggled = None;
        for y in 0..h {
            for x in 0..w {
                let lo = gui::v2(origin.x + x as f32 * side, origin.y + y as f32 * side);
                let hi = gui::v2(lo.x + side - 1.0, lo.y + side - 1.0);
                let on = cells[y * w + x];
                let col = if on { theme::u32(theme::palette().highlight) } else { gui::col32(60, 60, 60, 255) };
                dl.rect_filled(lo, hi, col, 0.0);
                gui::set_cursor_screen_pos(lo);
                if gui::invisible_button(&format!("##mask{x}_{y}"), gui::v2(side - 1.0, side - 1.0), 0) {
                    toggled = Some(y * w + x);
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(&format!(
                        "Cell ({x}, {y}): {}.
{MASK_TIP}",
                        if on { "valid" } else { "not the tile's" }
                    ));
                }
            }
        }

        // The picture covers the bordered tile, rows along +z: the tile's part of it, north up.
        if let Some((tex, [x0, z0, pw, ph])) = ground {
            let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
            let (ex, ez) = (d.tile().extent_x(), d.tile().extent_z());
            let uv = |x: f64, z: f64| gui::v2(((x - x0) / pw) as f32, ((z - z0) / ph) as f32);
            let hi = gui::v2(origin.x + w as f32 * side - 1.0, origin.y + h as f32 * side - 1.0);
            dl.image(
                tex,
                origin,
                hi,
                uv(0.0, ez),
                uv(ex, 0.0),
                gui::col32(255, 255, 255, (self.cells_ground.clamp(0.0, 1.0) * 255.0).round() as u8),
            );
        }

        // The rest beside the cells, where there is room for it, else under them.
        const BESIDE: f32 = 150.0;
        let (grid_w, grid_h) = (w as f32 * side, h as f32 * side);
        let room = window_right - (origin.x + grid_w) - 2.0 * gui::item_spacing().x;
        let beside = room >= BESIDE;
        let at = if beside {
            gui::v2(origin.x + grid_w + 2.0 * gui::item_spacing().x, origin.y)
        } else {
            gui::v2(origin.x, origin.y + grid_h + 4.0)
        };
        gui::set_cursor_screen_pos(at);
        gui::begin_group();
        for (i, (a, label, tip)) in FLAGS.iter().enumerate() {
            let mut on = flags[i];
            if gui::checkbox(&format!("{label}##{a}"), &mut on) {
                edits.push((false, a, if on { "true" } else { "false" }.to_owned(), 0));
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(tip);
            }
        }

        // The tile's own, not the entry's (`tile.wce`'s root): unticked, its tile set says.
        let sea_clicked = gui::checkbox("Has sea##wce_has_sea", &mut has_sea);
        if gui::is_item_hovered() {
            let tip = if sea_by_set { format!("{HAS_SEA_TIP}\n\nThis tile has it by its tile set.") } else { HAS_SEA_TIP.to_owned() };
            gui::set_tooltip(&tip);
        }

        gui::set_next_item_width(-1.0);
        gui::slider_float("##maskground", &mut self.cells_ground, 0.0, 1.0, "Ground %.2f");
        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The ground's colour over the valid cells, at this opacity (the Minimap's colour view: north up, as the cells); 0 hides it.",
            );
        }

        gui::end_group();
        let (_, hi) = gui::item_rect();
        gui::set_cursor_screen_pos(gui::v2(origin.x, hi.y.max(origin.y + if beside { grid_h } else { 0.0 }) + 4.0));
        gui::dummy(gui::v2(grid_w, 1.0));
        if let Some(i) = toggled {
            let mut c = cells.clone();
            c[i] = !c[i];
            let text = if c.iter().all(|&b| b) { String::new() } else { c.iter().map(|&b| if b { '1' } else { '0' }).collect() };
            edits.push((false, "mask", text, 0));
        }

        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        if sea_clicked {
            d.set_has_sea(has_sea);
        }

        for (variation, attr, value, g) in edits {
            self.prop_typing |= g != 0;
            let g = if g != 0 { g ^ (u64::from(id) << 8) } else { 0 };
            if let Err(err) = d.set_entry_attr(variation, attr, &value, g) {
                self.status = err;
            }
        }

        // A drag of the colour or the strength is one undo entry: the merging ends when it is let go.
        if self.prop_typing && !gui::is_any_item_active() {
            self.prop_typing = false;
            d.history_mut().break_merge();
        }
    }
}
