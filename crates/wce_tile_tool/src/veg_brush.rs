//! The vegetation brush: while a tree is being placed, Brush (a chip beside the placement ones) paints them instead of placing one per click.
//! A dab tries points at random in the circle and keeps one when it is at least `spacing` from every tree (the tile's and the stroke's) and
//! `clearance` from the other things' footprints (their models' bounds); `fill` says how many it tries for the room there is. The stroke's
//! trees are previewed while it lasts and put into the working layer at its end, one undo entry. Ctrl + drag takes the manual trees in the
//! circle away (one entry too). The settings are in the Inspector while the brush is on, kept in the Tile settings.

use std::collections::{BTreeSet, HashSet};

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_editor_core::inspector::Inspector;
use wce_foundation::math::{Double3, Float3};
use wce_render::renderer::SurfaceGrid;
use wce_scene::render_scene::{DocumentId, EntityId, Kind};
use wce_tile_editor::tile_document::brush::Footprint;
use wce_tile_editor::tile_document::{TileDocument, elem_of, turned, with_root_attr};

use crate::settings::{SETTINGS_ID, SurfaceMode, TileSettings, VegBrush};
use crate::tool::{TileTool, document};

/// A painted tree: where (world metres), its key, scale and turn (degrees), and the normal of what it stands on when that is not the terrain
/// (Entity: Above).
#[derive(Clone, Debug, PartialEq)]
pub struct Planted {
    pub at: Float3,
    pub key: String,
    pub scale: f32,
    pub yaw: f32,
    pub normal: Option<Float3>,
}

/// One stroke of the brush.
#[derive(Default)]
pub struct Stroke {
    pub erase: bool,
    pub planted: Vec<Planted>,
    pub erased: BTreeSet<usize>,

    /// The tile's footprints when the stroke began.
    pub footprints: Vec<Footprint>,
    last: Option<Float3>,
}

/// A small random sequence (xorshift), seeded from the clock.
pub struct Random(u64);

impl Random {
    pub fn new() -> Self {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x9e37_79b9, |d| d.as_nanos() as u64);
        Self(seed | 1)
    }

    /// In [0, 1).
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

impl Default for Random {
    fn default() -> Self {
        Self::new()
    }
}

impl TileTool {
    /// The brush's settings, read from the settings the first time.
    pub(crate) fn veg_brush(&mut self, e: &Editor) -> VegBrush {
        *self.veg.get_or_insert_with(|| e.tool_settings::<TileSettings>(SETTINGS_ID).veg_brush)
    }

    pub(crate) fn set_veg_brush(&mut self, e: &mut Editor, b: VegBrush) {
        self.veg = Some(b);
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.veg_brush = b);
    }

    /// Whether a tree is being placed with the brush on.
    pub(crate) fn painting_trees(&mut self, e: &Editor) -> bool {
        self.placing == Some(crate::tool::Placing::Draft)
            && self.draft.as_ref().is_some_and(|d| d.kind == "VEGETATION_INSTANCE")
            && self.veg_brush(e).on
    }

    /// A stroke begins at the mouse (`erase`: Ctrl held).
    pub(crate) fn begin_stroke(&mut self, e: &mut Editor, erase: bool) {
        let Some(d) = document(e) else { return };
        self.gesture = Some(crate::gesture::Gesture::VegStroke(Stroke { erase, footprints: d.footprints(), ..Default::default() }));
        self.dab(e);
    }

    /// A dab at the mouse, when it moved far enough from the last one (a quarter of the radius).
    pub(crate) fn dab(&mut self, e: &mut Editor) {
        let b = self.veg_brush(e);
        let at = self.cursor;
        let Some(stroke) = self.veg_stroke() else { return };
        if stroke.last.is_some_and(|l| (l.x - at.x).hypot(l.z - at.z) < b.radius * 0.25) {
            return;
        }

        // Entity: Above: on whatever is topmost at each point (the trees left out), seen straight down over the circle.
        let below =
            if !stroke.erase && self.placement_modes(e).0 == SurfaceMode::Entity { self.surfaces_in_circle(e, at, b.radius) } else { None };
        let set = self.set_in_use(e);
        // The field alone (the draft and the random numbers are read and drawn from with the stroke held).
        let Some(crate::gesture::Gesture::VegStroke(stroke)) = &mut self.gesture else { return };

        stroke.last = Some(at);
        let r2 = b.radius * b.radius;
        if stroke.erase {
            for f in stroke.footprints.iter().filter(|f| f.tree && (f.x - at.x).powi(2) + (f.z - at.z).powi(2) <= r2) {
                stroke.erased.insert(f.elem);
            }

            stroke.planted.retain(|p| (p.at.x - at.x).powi(2) + (p.at.z - at.z).powi(2) > r2);
            return;
        }

        let Some(d) = document(e) else { return };
        let key = self.draft.as_ref().map(|d| d.key.clone()).unwrap_or_default();
        if set.as_ref().is_some_and(|s| s.entries.is_empty()) {
            return;
        }

        let spacing = b.spacing.max(0.25);

        // As many tries as trees would fit at that spacing, times the fill.
        let tries = ((std::f32::consts::PI * r2 / (spacing * spacing)) * b.fill.clamp(0.0, 1.0)).ceil().min(256.0) as usize;
        let near = stroke
            .footprints
            .iter()
            .filter(|f| (f.x - at.x).hypot(f.z - at.z) <= b.radius + f.radius + b.clearance.max(spacing))
            .copied()
            .collect::<Vec<_>>();
        for _ in 0..tries {
            let (a, r) = (self.random.unit() * std::f32::consts::TAU, b.radius * self.random.unit().sqrt());
            let (x, z) = (at.x + a.cos() * r, at.z + a.sin() * r);

            // On a thing (not the terrain), the things' clearance does not count: it stands on one.
            let on = below.as_ref().and_then(|(grid, terrain)| grid.hit(x, z).filter(|h| h.entity != 0 && !terrain.contains(&h.entity)));
            let free = near.iter().all(|f| {
                let dist = (f.x - x).hypot(f.z - z);
                if f.tree { dist >= spacing } else { on.is_some() || dist >= f.radius + b.clearance }
            }) && stroke.planted.iter().all(|p| (p.at.x - x).hypot(p.at.z - z) >= spacing);
            if !free {
                continue;
            }

            // A set's tree is picked by the weights, with its own scale range if it has one.
            let picked = set.as_ref().and_then(|s| s.pick(self.random.unit()));
            let key = picked.map_or_else(|| key.clone(), |en| en.key.clone());
            let (lo, hi) = picked.and_then(|en| en.scale).unwrap_or((b.scale_min, b.scale_max));
            let scale = lo + (hi - lo).max(0.0) * self.random.unit();
            let yaw = if b.random_yaw { self.random.unit() * 360.0 } else { 0.0 };
            let (y, normal) =
                on.map_or_else(|| (d.tile().terrain_height(x, z), None), |h| (h.point.y - d.tile().context_lift(x, z), Some(h.normal)));
            stroke.planted.push(Planted { at: Float3::new(x, y, z), key, scale, yaw, normal });
        }
    }

    /// The text of a painted tree (at the origin): the draft's tree with its key, scale and turn.
    fn planted_text(&self, d: &wce_tile_editor::tile_document::TileDocument, p: &Planted) -> Option<Vec<u8>> {
        let mut draft = self.draft.clone()?;
        draft.key.clone_from(&p.key);
        draft.yaw = 0.0;
        let text = d.draft_text(&draft)?;
        let text = with_root_attr(&text, "scale", &wce_tile::ted_scene::format_number(f64::from(p.scale)));
        // Tilted (Follow surface) to what it stands on at its own point: the mouse has moved on since.
        let normal = p.normal.map_or_else(
            || crate::placement_modes::terrain_normal(d, p.at.x, p.at.z),
            |n| Double3::new(f64::from(n.x), f64::from(n.y), f64::from(n.z)),
        );
        Some(turned(&self.apply_placement_modes_on(text, Some(normal)), p.yaw))
    }

    /// The topmost surfaces over the brush's circle (Entity: Above), the trees left out, and which of the entities there are the terrain.
    fn surfaces_in_circle(&self, e: &mut Editor, at: Float3, radius: f32) -> Option<(SurfaceGrid, HashSet<EntityId>)> {
        let doc = crate::tool::document_id(e)?;
        let trees = self.veg_stroke()?.footprints.iter().filter(|f| f.tree).map(|f| f.elem).collect::<HashSet<_>>();
        let size = radius * 2.0 + 1.0;

        // About 10 cm a pixel.
        let res = ((size / 0.1).ceil() as u32).clamp(64, 512);
        let skip =
            |en: &wce_scene::render_scene::Entity| en.source.doc == doc && elem_of(en.source.item).is_some_and(|el| trees.contains(&el));
        let grid = wce_editor::viewport::surfaces_below(e, at, size, res, &skip)?;
        let terrain = grid
            .ids
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .filter(|&id| e.scene.find(id).is_some_and(|en| en.kind() == Kind::Terrain))
            .collect();
        Some((grid, terrain))
    }

    /// The stroke ends: its trees go into the working layer (one undo entry), or the trees it took away go.
    pub(crate) fn end_stroke_veg(&mut self, e: &mut Editor) -> String {
        if self.veg_stroke().is_none() {
            return String::new();
        }

        self.end_gesture(e, crate::gesture::End::Confirm);
        self.status.clone()
    }

    /// Puts a finished stroke's trees into tile `id` (the stroke's, which may no longer be the one shown), or takes away those it erased.
    pub(crate) fn commit_veg_stroke(&mut self, e: &mut Editor, id: DocumentId, stroke: Stroke) -> String {
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return String::new() };
        if stroke.erase {
            let elems = stroke.erased.into_iter().collect::<Vec<_>>();
            let n = elems.len();
            if n != 0 {
                d.remove_items(&elems);

                // What was selected may be gone, and the rest moved: nothing is.
                if e.selection.items().iter().any(|s| s.doc == id) {
                    e.selection.clear();
                }
            }

            return format!("{n} tree(s) taken away");
        }

        let items = stroke.planted.iter().filter_map(|p| self.planted_text(d, p).map(|t| (t, p.at))).collect::<Vec<_>>();
        let Some(into) = self.new_items_layer(d) else { return "this tile has no scene graph".to_owned() };
        match d.add_painted(&format!("Paint {} tree(s)", items.len()), into, &items) {
            Ok(added) => format!("{} tree(s) painted", added.len()),
            Err(err) => err,
        }
    }

    /// The preview of the stroke's trees: one group of them around the origin (the preview puts landscape ones on the terrain).
    pub(crate) fn stroke_preview(&self, e: &mut Editor) -> Option<Vec<u8>> {
        let stroke = self.veg_stroke()?;
        let d = document(e)?;
        let unit = d.tile().unit();
        let landscape = self.modes.unwrap_or_default().0 == SurfaceMode::Landscape;
        let mut out =
            b"<UserInstanceGroup name=\"stroke\" position=\"vector(0,0,0)\" orientation=\"euler(0,0,0)\">\n    <children>\n".to_vec();
        for p in &stroke.planted {
            let Some(text) = self.planted_text(d, p) else { continue };
            // Landscape ones are put on the terrain by the preview; the others are at their height.
            let y = if landscape { 0.0 } else { f64::from(p.at.y) * unit };
            let pos = format!("vector({},{},{})", f64::from(p.at.x) * unit, y, f64::from(p.at.z) * unit);
            let text = with_root_attr(&text, "position", &pos);
            for line in text.split_inclusive(|&c| c == b'\n') {
                out.extend_from_slice(b"        ");
                out.extend_from_slice(line);
            }
        }

        out.extend_from_slice(b"    </children>\n</UserInstanceGroup>\n");
        Some(out)
    }

    /// The trees the erasing stroke takes, for the overlay.
    pub(crate) fn erased_points(&self, d: &wce_tile_editor::tile_document::TileDocument) -> Vec<Float3> {
        let Some(s) = self.veg_stroke().filter(|s| s.erase) else { return vec![] };
        s.erased.iter().map(|&el| d.tile().world_position(el)).collect()
    }

    /// The brush's settings in the Inspector (while it is on).
    pub(crate) fn inspect_veg_brush(&mut self, e: &mut Editor, ins: &mut dyn Inspector) {
        let mut b = self.veg_brush(e);
        let before = b;
        if let Some(d) = document(e) {
            ins.begin(wce_editor_core::document::Document::id(d), u64::MAX - 13);
        }

        ins.section("Vegetation brush");
        if gui::is_item_hovered() {
            gui::set_tooltip("Drag to plant trees; Ctrl + drag takes them away.");
        }

        // Lengths in the game's metres (the brush keeps the scene's units: `units.rs`).
        let u = self.scene_unit;
        let metres = |ins: &mut dyn Inspector, id: &str, label: &str, v: &mut f32, lo: f32, hi: f32| {
            let mut m = *v * u;
            if ins.edit_slider(id, label, &mut m, lo, hi) {
                *v = m / u;
            }
        };
        ins.hint("The brush circle's radius, in metres.");
        metres(&mut *ins, "veg_radius", "Radius (m)", &mut b.radius, 2.0, 200.0);
        ins.hint("The least distance between two trees, in metres (the tile's trees count too).");
        metres(&mut *ins, "veg_spacing", "Spacing (m)", &mut b.spacing, 1.0, 80.0);
        ins.hint("The least distance from the other things' footprints (buildings, rocks...), in metres.");
        metres(&mut *ins, "veg_clearance", "Clearance (m)", &mut b.clearance, 0.0, 40.0);
        ins.hint("How much of the room the spacing leaves is planted: 1 tries as many trees as would fit.");
        ins.edit_slider("veg_fill", "Fill", &mut b.fill, 0.0, 1.0);
        ins.hint("The smallest scale a tree gets: each is scaled at random between these (a vegetation set's own range wins).");
        ins.edit_slider("veg_scale_min", "Scale from", &mut b.scale_min, 0.1, 3.0);
        ins.hint("The largest scale a tree gets.");
        ins.edit_slider("veg_scale_max", "Scale to", &mut b.scale_max, 0.1, 3.0);
        ins.hint("Each tree turned at random; off: all face the same way.");
        ins.edit_bool("veg_yaw", "Random turn", &mut b.random_yaw);
        if b != before {
            self.set_veg_brush(e, b);
        }
    }
}
