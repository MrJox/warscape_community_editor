//! The Tile panel's tile properties, in its Tile database entry section (Phase 6b of docs/plans/tile_ted_parity.md; TEd's Tile Properties): the database entry's colour, the
//! variation's normal strength, the flags, the mask of valid cells (TEd's subtile grid; its links are edited in Tile links), and the height
//! range (read-only: every save fits it to the heights, as TEd's). Each change is one undo entry (`TileDocument::set_entry_attr`).

use wce_editor::editor::Editor;
use wce_editor::{gui, theme};
use wce_editor_core::document::Document;
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::TileDocument;

use crate::styled;
use crate::tool::TileTool;

/// The flags of the entry and what each does (their tooltips).
const FLAGS: [(&str, &str, &str); 4] = [
    (
        "random_rotatable",
        "Random rotatable",
        "The map fill may turn the tile by 90, 180 or 270 degrees. Off for tiles that must keep their orientation.",
    ),
    ("encampable", "Encampable", "An army may set up its encampment on the tile."),
    ("scalable", "Scalable", "The entry's scalable flag."),
    ("requires_infield_lodding", "Infield lodding", "The entry's requires_infield_lodding flag; TEd turns it on for a new tile."),
];

const STABLE_TIP: &str = "The trees, props, decals and effects generated from the ground change only near an edit: painting, an exclusion area or a biome no longer \
    moves them all over the tile. The editor's exports have them as shown. Off: laid exactly as BOB lays them, which is also what a tile saved \
    for the Assembly Kit gets. Turning it on or off lays the whole tile's again.";
const HAS_SEA_TIP: &str = "The tile has the sea at 0 m round it: the minimap, the radar, the coast and the water level draw it. Unticked: \
                           on when the tile set is coastal (sea*, river_mouth*, *_ports).";

const NORMAL_TIP: &str =
    "The strength of the normal map the export bakes from the tile's heights (0.01 to 50). The editor's view does not use it.";
const COLOUR_TIP: &str = "The tile's colour in the battle maps' pictures (a map paints a cell with it to ask for this tile): it must differ from every other tile's.";
const MASK_TIP: &str = "The tile's valid cells (TEd's subtile grid): a click turns a cell on or off. The map fill only puts the tile where its valid cells fit. All on: no mask.";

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
        let stable = wce_tile::vegetation::seeds(d.tile().tscene()).map(|s| s.stable);
        let mask = entry.tile_attr("mask").unwrap_or_default();

        // Under the variations' table: it is this variation's.
        let mut edits: Vec<(bool, &str, String, u64)> = vec![];
        gui::spacing();
        let r = styled::inspector_row("Normal strength", NORMAL_TIP);
        gui::set_next_item_width(r.width);
        if gui::drag_float("##normalstrength", &mut normal, 0.01, 0.01, 50.0, "%.2f") {
            edits.push((true, "normal_strength", format!("{:.6}", normal.clamp(0.01, 50.0)), 0x12));
        }

        let r = styled::inspector_row("Colour", COLOUR_TIP);
        gui::set_next_item_width(r.width);
        if gui::color_edit3("##tilecolour", &mut colour, 0) {
            for (a, c) in ["red", "green", "blue"].into_iter().zip(colour) {
                edits.push((false, a, format!("{:.6}", (c * 255.0).round().clamp(0.0, 255.0)), 0x11));
            }
        }

        gui::spacing();
        let cells = if mask.len() == w * h { mask.bytes().map(|c| c == b'1').collect::<Vec<_>>() } else { vec![true; w * h] };
        let side = (240.0 / w.max(h) as f32).clamp(4.0, 18.0);
        let origin = gui::cursor_screen_pos();
        let window_right = origin.x + gui::content_region_avail().x;
        let dl = gui::window_draw_list();
        let mut toggled = None;
        let off = theme::u32(theme::mix(theme::palette_background(), theme::text(), 0.15));
        for y in 0..h {
            for x in 0..w {
                let lo = gui::v2(origin.x + x as f32 * side, origin.y + y as f32 * side);
                let hi = gui::v2(lo.x + side - 1.0, lo.y + side - 1.0);
                let on = cells[y * w + x];
                let col = if on { theme::u32(theme::palette().highlight) } else { off };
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
        let chip_w = gui::content_region_avail().x;
        for (i, (a, label, tip)) in FLAGS.iter().enumerate() {
            if styled::toggle_chip(a, label, flags[i], chip_w, tip) {
                edits.push((false, a, if flags[i] { "false" } else { "true" }.to_owned(), 0));
            }
        }

        // The tile's own, not the entry's (`tile.wce`'s root): unticked, its tile set says.
        let tip = if sea_by_set { format!("{HAS_SEA_TIP} This tile has it by its tile set.") } else { HAS_SEA_TIP.to_owned() };
        let sea_clicked = styled::toggle_chip("wce_has_sea", "Has sea", has_sea, chip_w, &tip);
        if sea_clicked {
            has_sea = !has_sea;
        }

        // The scene's own too (`<Vegetation>`): only a tile with seeds generates any.
        let stable_clicked =
            stable.is_some_and(|on| styled::toggle_chip("wce_stable_vegetation", "Stable vegetation", on, chip_w, STABLE_TIP));

        gui::end_group();
        let (_, hi) = gui::item_rect();
        gui::set_cursor_screen_pos(gui::v2(origin.x, hi.y.max(origin.y + if beside { grid_h } else { 0.0 }) + 4.0));
        gui::dummy(gui::v2(grid_w, 1.0));

        // Under the cells, a row as Normal strength and Colour above.
        let r = styled::inspector_row(
            "Ground",
            "The ground's colour over the valid cells, at this opacity (north up, as the cells); 0 hides it.",
        );
        gui::set_next_item_width(r.width);
        gui::slider_float("##maskground", &mut self.cells_ground, 0.0, 1.0, "%.2f");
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

        if stable_clicked {
            d.set_stable_vegetation(stable == Some(false));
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
