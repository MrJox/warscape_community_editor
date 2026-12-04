//! Each tile's viewport settings (docs/tools/tile/view_ground_and_minimap.md, *Viewport settings per tile*): what the ground views, Areas
//! and building technology chips show (the ground's view, the water, sea and sea state, the trees and grass, the checks, the contour lines,
//! the polygons and their look, the technology overlays) are kept in the settings by the tile (`[tools.tile] views`, by its folder, as its
//! weather is), and come back when the tile is opened again. A tile never seen opens as the last one was left (the global settings).
//! Scripted runs leave them alone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::terrain_bake::TerrainView;
use wce_tile_editor::tile_document::{PolygonLook, TechScope, TechSettings, TileDocument};

use crate::settings::{SETTINGS_ID, TileSettings};
use crate::tool::TileTool;

/// The ground's views by name, as kept.
const VIEWS: [(TerrainView, &str); 5] = [
    (TerrainView::Colour, "colour"),
    (TerrainView::BlendGroups, "blend_groups"),
    (TerrainView::GroundTypes, "ground_types"),
    (TerrainView::Protection, "protection"),
    (TerrainView::WaterDepth, "water_depth"),
];

/// A tile's viewport settings, as kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TileView {
    /// The ground views chip.
    pub view: String,
    pub blended: bool,
    pub show_water: bool,
    pub show_sea: bool,
    pub sea_state: String,
    pub show_trees: bool,
    pub show_grass: bool,
    pub show_auto_nogo: bool,
    pub show_sight: bool,
    pub contours: bool,
    pub contour_interval_m: f32,

    /// The Areas chip.
    pub show_polygons: bool,
    pub polygon_over_buildings: bool,
    pub polygon_fill: f32,
    pub polygon_outline: f32,
    pub polygon_type_fill: BTreeMap<String, f32>,

    /// The building technology chip.
    pub tech_kinds: u32,
    pub tech_selected: bool,
    pub tech_distance: f32,
    pub tech_xray: bool,
    pub tech_fill: f32,
    pub tech_highest: bool,
    pub tech_detect: bool,
}

impl Default for TileView {
    fn default() -> Self {
        let (look, tech) = (PolygonLook::default(), TechSettings::default());
        Self {
            view: "colour".to_owned(),
            blended: true,
            show_water: true,
            show_sea: false,
            sea_state: String::new(),
            show_trees: true,
            show_grass: true,
            show_auto_nogo: false,
            show_sight: true,
            contours: false,
            contour_interval_m: 5.0,
            show_polygons: true,
            polygon_over_buildings: false,
            polygon_fill: look.fill,
            polygon_outline: look.outline,
            polygon_type_fill: look.type_fill,
            tech_kinds: tech.kinds,
            tech_selected: tech.scope == TechScope::Selected,
            tech_distance: tech.distance,
            tech_xray: tech.xray,
            tech_fill: tech.fill,
            tech_highest: tech.highest,
            tech_detect: tech.detect,
        }
    }
}

/// What the tool remembers of the tile in view: its key and its settings as last kept (or found).
#[derive(Default)]
pub(crate) struct ViewMemory {
    tile: String,
    kept: Option<TileView>,
}

impl TileTool {
    /// Each frame: a tile come into view gets its kept settings back; a change of the one in view is kept (not while a mouse button is
    /// down, so that a slider's drag is written once).
    /// Scripted (fixed-step) runs neither read nor write them, so that a script's tiles look the same on every machine (as the brushes).
    pub(crate) fn update_view_memory(&mut self, e: &mut Editor, id: DocumentId) {
        if e.scripted_input() {
            return;
        }

        let Some(key) = e.docs.find_as::<TileDocument>(id).map(wce_editor_core::document::Document::source_key) else { return };
        if key != self.view_memory.tile {
            let kept = e.tool_settings::<TileSettings>(SETTINGS_ID).views.get(&key).cloned();
            if let Some(v) = &kept {
                self.apply_view(e, id, v);
            }

            self.view_memory = ViewMemory { tile: key, kept: kept.or_else(|| self.capture_view(e, id)) };
            return;
        }

        if gui::is_mouse_down(0) || gui::is_mouse_down(1) {
            return;
        }

        let now = self.capture_view(e, id);
        if now.is_some() && now != self.view_memory.kept {
            let v = now.clone().expect("a view");
            e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
                s.views.insert(key, v);
            });
            self.view_memory.kept = now;
        }
    }

    /// The tile's viewport settings as they are.
    fn capture_view(&mut self, e: &mut Editor, id: DocumentId) -> Option<TileView> {
        let polygon = self.polygon_look(e).clone();
        let sea_state = e.renderer().map(|r| r.settings.sea_state.clone()).unwrap_or_default();
        let d = e.docs.find_as::<TileDocument>(id)?;
        let t = d.tile();
        let v = t.display();

        // The ground types brush shows its view for a while: the view before it is the tile's.
        let look =
            self.view_before_ground.as_ref().filter(|(doc, _)| *doc == id).map_or_else(|| t.terrain_look().clone(), |(_, l)| l.clone());
        let tech = &v.tech;
        Some(TileView {
            view: VIEWS.iter().find(|(w, _)| *w == look.view).map_or("colour", |(_, n)| n).to_owned(),
            blended: look.blended,
            show_water: v.show_water,
            show_sea: v.show_sea,
            sea_state,
            show_trees: v.show_trees,
            show_grass: v.show_grass,
            show_auto_nogo: v.show_auto_nogo,
            show_sight: v.show_sight,
            contours: v.contours,
            contour_interval_m: v.contour_interval_m,
            show_polygons: v.show_polygons,
            polygon_over_buildings: v.polygon_over_buildings,
            polygon_fill: polygon.fill,
            polygon_outline: polygon.outline,
            polygon_type_fill: polygon.type_fill,
            tech_kinds: tech.kinds,
            tech_selected: tech.scope == TechScope::Selected,
            tech_distance: tech.distance,
            tech_xray: tech.xray,
            tech_fill: tech.fill,
            tech_highest: tech.highest,
            tech_detect: tech.detect,
        })
    }

    /// Puts a tile's kept viewport settings back.
    fn apply_view(&mut self, e: &mut Editor, id: DocumentId, k: &TileView) {
        // The polygons' look is the tool's (it hands it to the tile in view); the sea and its state are the editor's too.
        self.areas = Some(PolygonLook { fill: k.polygon_fill, outline: k.polygon_outline, type_fill: k.polygon_type_fill.clone() });
        let show_sea = e.docs.find_as::<TileDocument>(id).is_some_and(|d| d.tile().display().show_sea);
        if show_sea != k.show_sea {
            self.set_show_sea(e, id, k.show_sea);
        }

        if !k.sea_state.is_empty() && e.renderer().is_some_and(|r| r.settings.sea_state != k.sea_state) {
            crate::tool::set_sea_state(e, &k.sea_state);
        }

        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let t = d.tile_mut();
        let mut look = t.terrain_look().clone();
        look.view = VIEWS.iter().find(|(_, n)| *n == k.view).map_or(TerrainView::Colour, |(w, _)| *w);
        look.blended = k.blended;
        if *t.terrain_look() != look {
            t.set_terrain_look(&mut e.scene, look);
        }

        let v = t.display_mut();
        (v.show_water, v.show_trees, v.show_grass, v.show_auto_nogo, v.show_sight) =
            (k.show_water, k.show_trees, k.show_grass, k.show_auto_nogo, k.show_sight);
        (v.contours, v.contour_interval_m) = (k.contours, k.contour_interval_m);
        (v.show_polygons, v.polygon_over_buildings) = (k.show_polygons, k.polygon_over_buildings);
        v.tech = TechSettings {
            kinds: k.tech_kinds,
            scope: if k.tech_selected { TechScope::Selected } else { TechScope::All },
            distance: k.tech_distance,
            xray: k.tech_xray,
            fill: k.tech_fill,
            highest: k.tech_highest,
            detect: k.tech_detect,
        };
        t.display_changed();
        t.polygons_shown_changed();
        t.tech_changed();
    }
}
