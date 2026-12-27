//! The ground views (docs/tools/tile/view_ground_and_minimap.md): what the ground shows, picked from a chip at the top right of the
//! viewport, as the weather chips at its top left: the view (`TerrainLook::view`: the colour or a debug view of the tile's maps), the water
//! depth view's tools, the water, the sea, the procedural trees, the grass and the automatic no-go areas. The Minimap has a chip of its own
//! with the same views and its own (minimap_panel.rs). The blended ground switch, what the ground shows (or why the plain tiled texture is
//! used) and the game shaders that did not load are in the popup too (the Tile panel had a Ground section for them). The climate and season
//! are not here: the climate and season chips at the top left set them (weather_panel.rs), for the ground and the weather at once. The
//! climate is not stored in the tile (a map's climate map says it), so it is a setting; a wrong guess looks different, not broken.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::terrain_bake::TerrainView;
use wce_tile_editor::tile_document::TileDocument;

pub(crate) use wce_editor::chips::{begin_chip_popup, chip};

use crate::tool::{PAINT_WATER_TIP, TileTool, WATER_VIEW_TIP, document_id, on_screen, set_near_leaves, set_sea_state};

/// The views of the ground the viewport and the minimap share: the view, its name, what it shows.
pub(crate) const GROUND_VIEWS: [(TerrainView, &str, &str); 5] = [
    (TerrainView::Colour, "Colour", "The ground's colour: the tile's blend map mixed from the climate's textures, by the game's shaders."),
    (TerrainView::BlendGroups, "Blend groups", "TEd's debug view of the blend map: each texture group in a colour of its own."),
    (
        TerrainView::GroundTypes,
        "Ground types",
        "The ground type map as stored (ground_type_map.png): what the units walk on. The Ground brush shows it while it paints.",
    ),
    (TerrainView::Protection, "Protection", "The protection map (protection_map.dds): where nothing is placed by the map's generation."),
    (TerrainView::WaterDepth, "Water depth", WATER_VIEW_TIP),
];

pub(crate) const AUTO_NOGO_TIP: &str = "The no-go areas the export adds by itself (BOB's terrain_outlines.xml): the ground steeper than the units can \
climb (30 degrees) in the final heights, less the go regions, as the game gets them. Worked out from the tile as it is (stage B's heights), \
again once it has not changed for a moment after an edit.";

/// A view's name.
pub(crate) fn view_name(view: TerrainView) -> &'static str {
    GROUND_VIEWS.iter().find(|v| v.0 == view).map_or("Colour", |v| v.1)
}

/// The views as radio buttons, `current` marked; the one clicked.
pub(crate) fn view_items(current: Option<TerrainView>, id: &str) -> Option<TerrainView> {
    let mut picked = None;
    for (view, name, tip) in GROUND_VIEWS {
        if gui::radio_button(&format!("{name}##{id}"), current == Some(view)) && current != Some(view) {
            picked = Some(view);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }
    }

    picked
}

impl TileTool {
    /// The ground views' chip at the top right of the viewport (`top` down from its edge); its popup.
    pub(crate) fn draw_ground_chip(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2, top: f32) {
        let Some(id) = document_id(e) else { return };
        let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
        let (look, nogo) = (d.tile().terrain_look().clone(), d.tile().display().show_auto_nogo);
        let view = if look.blended { view_name(look.view) } else { "Plain tiled texture (blend off)" };
        let tip = format!(
            "Ground: {view}{}\nClick: the ground's view, the water, the vegetation, contour lines and the checks",
            if nogo { ", automatic no-go areas" } else { "" },
        );

        gui::set_cursor_screen_pos(gui::v2(origin.x + size.x - self.ground_chip_width - 8.0, origin.y + top));
        gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
        if gui::begin_pill("##groundchip") {
            if chip(!look.blended || look.view != TerrainView::Colour || nogo, icons::LAYERS, "groundviews", &tip) {
                gui::open_popup("groundviews");
            }

            if begin_chip_popup("groundviews") {
                self.draw_ground_popup(e, id);
                wce_editor::chips::end_chip_popup();
            }
        }

        gui::end_child();
        let (lo, hi) = gui::item_rect();
        self.ground_chip_width = hi.x - lo.x;
        gui::pop_style_color(1);
    }

    /// The popup: the view (the blend, the views), the water depth view's tools, the water, the vegetation and the
    /// checks, laid out as the other chips' popups.
    fn draw_ground_popup(&mut self, e: &mut Editor, id: DocumentId) {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        let mut look = d.tile().terrain_look().clone();
        let mut changed = false;
        gui::text_disabled("Ground");

        gui::separator_text("View");
        if gui::checkbox("Blended ground##ground", &mut look.blended) {
            changed = true;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The tile's blend map mixed from the climate's textures, by the game's terrain shaders. Off: a plain tiled texture.",
            );
        }

        // A view needs the blend: picking one turns it on (as `tile_ground_view`).
        if let Some(v) = view_items(look.blended.then_some(look.view), "groundview") {
            (look.view, look.blended) = (v, true);
            changed = true;
        }

        note(d.tile().terrain_note());

        let water_view = look.blended && look.view == TerrainView::WaterDepth;
        if changed {
            d.tile_mut().set_terrain_look(&mut e.scene, look);
        }

        // The water depth view: the water ground types painted from the depth.
        if water_view {
            gui::separator_text("Water depth");
            gui::set_next_item_width(120.0);
            gui::drag_float("Shallow from (m)##water", &mut self.water_shallow_m, 0.05, 0.0, 20.0, "%.2f");
            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Water shallower than this is left unpainted (the water at a river's banks, which lies under the ground or barely over it).",
                );
            }

            gui::set_next_item_width(120.0);
            gui::drag_float("Deep from (m)##water", &mut self.water_deep_m, 0.05, 0.0, 50.0, "%.2f");
            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Water at least this deep is painted deep water (units cannot cross it); shallower water is shallow water (units wade).",
                );
            }

            self.water_deep_m = self.water_deep_m.max(self.water_shallow_m);
            if crate::styled::wide_button(&format!("{} Paint water ground types", icons::BRUSH), 0.0, true, PAINT_WATER_TIP) {
                let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
                self.status = match d.paint_water_ground_types(self.water_shallow_m, self.water_deep_m) {
                    Ok(n) => format!("{n} ground type pixel(s) painted from the water depth"),
                    Err(why) => why,
                };
            }
        }

        self.draw_ground_layers(e, id);
    }

    /// The water, the sea, the procedural trees, the grass and the automatic no-go areas.
    fn draw_ground_layers(&mut self, e: &mut Editor, id: DocumentId) {
        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        gui::separator_text("Water");
        let mut water = d.tile().display().show_water;
        if gui::checkbox("Rivers##ground", &mut water) {
            d.tile_mut().display_mut().show_water = water;
            d.tile_mut().display_changed();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Draws the tile's rivers.");
        }

        note(d.tile().water_note());
        let mut sea = d.tile().display().show_sea;
        if gui::checkbox("Sea at 0 m##ground", &mut sea) {
            self.set_show_sea(e, id, sea);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Draws the sea at height 0, as on a coastal map. Kept in the settings.");
        }

        // The battle's wind picks the sea's waves and whitecaps.
        if let Some(r) = e.renderer() {
            let states = r.sea_states();
            if !states.is_empty() {
                let mut k = states.iter().position(|s| *s == r.settings.sea_state).unwrap_or(0) as i32;
                gui::set_next_item_width(170.0);
                if gui::combo("Sea state (battle wind)##ground", &mut k, &states.iter().map(String::as_str).collect::<Vec<_>>()) {
                    let key = states[k as usize].clone();
                    set_sea_state(e, &key);
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("The battle wind whose waves and whitecaps the sea shows. Kept in the settings.");
                }
            }
        }

        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");

        // The procedural trees, generated by the editor as BOB would for the ground's climate (the packed lists are not drawn).
        gui::separator_text("Vegetation");
        let unavailable = d.tile().trees_unavailable();
        let mut trees = d.tile().display().show_trees;
        if gui::checkbox("Trees##ground", &mut trees) {
            d.tile_mut().display_mut().show_trees = trees;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The procedural trees, generated as BOB would from the tile as it is (its seeds, heights, saved blend map, exclusion polygons and static trees) for the ground's climate. The static trees are the tile's own instances, drawn either way.",
            );
        }

        if trees && unavailable.is_none() {
            gui::same_line();
            if crate::styled::icon_button(
                icons::REFRESH_CW,
                "regentrees",
                "Generates the procedural trees again from the tile as it is now (after editing seeds, exclusions...).",
            ) {
                d.tile_mut().reload_tree_list();
            }

            gui::same_line();
            gui::text_disabled(&d.tile().tree_category().unwrap_or_default());
        }

        if let Some(text) = d.tile().trees_note().filter(|_| trees && unavailable.is_some()) {
            note(&text);
        }

        // A mod's leaf shaders may cut the leaves near the camera (The Dawnless Days' do): only then is there something to turn off.
        if let Some(r) = e.renderer()
            && r.cuts_near_leaves()
        {
            let mut off = r.settings.near_leaves;
            if gui::checkbox("Disable leaf culling##ground", &mut off) {
                set_near_leaves(e, off);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "A loaded mod's shaders leave out the leaves of the trees near the camera. On: the editor draws them; the game still leaves them out. Kept in the settings.",
                );
            }
        }

        let d = e.docs.find_as_mut::<TileDocument>(id).expect("a tile");
        let mut grass = d.tile().display().show_grass;
        if gui::checkbox("Grass##ground", &mut grass) {
            d.tile_mut().display_mut().show_grass = grass;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The grass near the camera, generated as BOB would from the tile as it is (its seed, the saved blend map, the kit's max_grass.xml).",
            );
        }

        let unavailable = d.tile().grass_unavailable();
        if grass && unavailable.is_none() {
            gui::same_line();
            if crate::styled::icon_button(
                icons::REFRESH_CW,
                "regengrass",
                "Generates the grass again from the tile as it is now (after editing its seed or the painting).",
            ) {
                d.tile_mut().reload_grass();
            }
        }

        if let Some(text) = d.tile_mut().grass_note().filter(|_| grass && unavailable.is_some()) {
            note(&text);
        }

        gui::separator_text("Heights");
        let mut contours = d.tile().display().contours;
        if gui::checkbox("Contour lines##ground", &mut contours) {
            d.tile_mut().display_mut().contours = contours;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(CONTOURS_TIP);
        }

        if contours {
            gui::same_line();
            // The step in the game's metres (the tile keeps the scene's units).
            let u = d.tile().unit() as f32;
            let mut every = d.tile().display().contour_interval_m;
            gui::set_next_item_width(90.0);
            if crate::units::drag_m("every##contours", &mut every, u, 0.1, 1.0, 200.0, "%.1f m") {
                d.tile_mut().display_mut().contour_interval_m = every.clamp(0.5, 100.0);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("How far apart in height the lines are; every fifth is stronger and labelled with its height.");
            }
        }

        gui::separator_text("Checks");
        let mut nogo = d.tile().display().show_auto_nogo;
        if gui::checkbox("Automatic no-go areas##ground", &mut nogo) {
            d.tile_mut().display_mut().show_auto_nogo = nogo;
            d.tile_mut().display_changed();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(AUTO_NOGO_TIP);
        }

        if nogo {
            gui::same_line();
            match d.tile().auto_nogos() {
                Some(n) => gui::text_disabled(&format!("{} area(s)", n.len())),
                None => gui::text_disabled("being worked out"),
            }
        }

        let mut sight = d.tile().display().show_sight;
        if gui::checkbox("Line of sight##ground", &mut sight) {
            d.tile_mut().display_mut().show_sight = sight;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(crate::sight_ui::SIGHT_TIP);
        }

        if sight {
            gui::same_line();
            let points = d.tile().type_counts().get(wce_tile::new_instances::SIGHT_POINT).copied().unwrap_or(0);
            gui::text_disabled(&match points {
                0 => "no sight point (Create > Sight point)".to_owned(),
                n => format!("{n} sight point(s)"),
            });
        }
    }
}

/// A contour label's backing and text over the viewport (the same in every theme: they stand on the ground's picture).
const CONTOUR_LABEL_BG: u32 = gui::col32(0, 0, 0, 130);
const CONTOUR_LABEL_TEXT: u32 = gui::col32(255, 238, 180, 255);

/// The major contour lines' heights over the viewport where they are labelled (`Tile::contour_labels`), those within reach of the camera.
pub(crate) fn draw_contour_labels(e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
    // Within this many scene units of the camera (2.4 km on a battle tile).
    const REACH_M: f32 = 1200.0;
    let Some(d) = crate::tool::document(e) else { return };
    let (labels, u) = (d.tile().contour_labels(), d.tile().unit());
    if labels.is_empty() {
        return;
    }

    let eye = e.viewport.camera().eye;
    let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
    let dl = gui::window_draw_list();
    dl.push_clip_rect(origin, gui::v2(origin.x + size.x, origin.y + size.y));
    for (p, level) in labels.iter() {
        if (p.x - eye.x).hypot(p.z - eye.z).hypot(p.y - eye.y) > REACH_M {
            continue;
        }

        let Some((x, y)) = on_screen(e, *p) else { continue };
        // In the game's metres.
        let level = level * u;
        let text = if level.fract().abs() < 1e-6 { format!("{level:.0} m") } else { format!("{level:.1} m") };
        let w = gui::calc_text_size(&text);
        let at = gui::v2(origin.x + x / density - w.x * 0.5, origin.y + y / density - w.y * 0.5);
        dl.rect_filled(gui::v2(at.x - 3.0, at.y - 1.0), gui::v2(at.x + w.x + 3.0, at.y + w.y + 1.0), CONTOUR_LABEL_BG, 3.0);
        dl.text(at, CONTOUR_LABEL_TEXT, &text);
    }

    dl.pop_clip_rect();
}

/// The contour lines' tooltip (the ground views and the minimap).
pub(crate) const CONTOURS_TIP: &str = "Lines along the ground at every height a step apart (the step beside it, 10 m by default), every \
fifth stronger and labelled with its height, as on a map: the slopes' steepness at a glance (lines close together: steep). Worked out \
again once a stroke ends.";

/// A note under a section of the popup (what is shown, or why not), wrapped at the popup's usual width.
fn note(text: &str) {
    if text.is_empty() {
        return;
    }

    gui::push_text_wrap_pos(gui::cursor_pos_x() + 320.0);
    gui::text_disabled(text);
    gui::pop_text_wrap_pos();
}

/// A battle season's name.
pub(crate) fn season_name(season: &str) -> &'static str {
    match season {
        "sp" => "spring",
        "ha" => "harvest",
        "au" => "autumn",
        "wi" => "winter",
        _ => "summer",
    }
}
