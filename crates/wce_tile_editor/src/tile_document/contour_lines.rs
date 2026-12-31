//! Contour lines on the ground (docs/tools/tile/view_ground_and_minimap.md, *Contour lines*): the heights' lines every
//! `TileDisplay::contour_interval_m`, every fifth stronger and labelled (the labels drawn by the tool, `contour_labels`), worked out from
//! the height map (`wce_tile::contours`) once the heights settle (not during a stroke), drawn by an overlay entity of the tile's layer; the
//! minimap draws the same lines.

use std::sync::Arc;

use wce_foundation::log;
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{LayerId, Overlay, Payload, RenderScene, overlay_colour};
use wce_tile::contours::{Contour, contours, label_points};

use super::{TERRAIN, Tile};

/// Every how many levels a line is a major one (stronger, labelled).
pub const MAJOR_EVERY: u32 = 5;

/// How far apart a major line's labels are, metres.
const LABEL_SPACING_M: f32 = 120.0;

/// How far above the ground the lines are drawn, metres (over the drawn terrain between the height map's samples).
const LIFT_M: f32 = 0.35;

/// The lines' colours: a major line, a minor one.
const MAJOR: [f32; 4] = [1.0, 0.93, 0.7, 0.95];
const MINOR: [f32; 4] = [1.0, 0.93, 0.7, 0.45];

/// The contour lines worked out, with what they were worked out for.
#[derive(Default)]
pub(crate) struct ContourState {
    /// The height map's version and the interval (its bits) the lines are of.
    key: Option<((usize, u64), u32, bool)>,
    lines: Option<Arc<Vec<Contour>>>,

    /// Where the major lines are labelled: the point (x, ground height, z) and the height.
    labels: Arc<Vec<(Float3, f64)>>,
    entity: wce_scene::render_scene::EntityId,
}

impl Tile {
    /// The contour lines worked out (none while neither the ground nor the minimap shows them, or not worked out yet).
    pub fn contour_lines(&self) -> Option<&Arc<Vec<Contour>>> {
        self.contours.lines.as_ref().filter(|_| self.display.contours || self.display.contours_minimap)
    }

    /// Where the major contour lines are labelled, and their heights.
    pub fn contour_labels(&self) -> Arc<Vec<(Float3, f64)>> {
        if self.display.contours { self.contours.labels.clone() } else { Arc::default() }
    }

    /// The tile's layer was cleared: the lines' entity with it.
    pub(crate) fn contours_layer_cleared(&mut self) {
        self.contours.entity = 0;
        self.contours.key = None;
    }

    /// Works the lines out again when the heights or the interval changed, and draws them on the ground while its switch is on (neither
    /// it nor the minimap: takes them away).
    pub(crate) fn update_contours(&mut self, scene: &mut RenderScene, layer: LayerId) {
        if !self.display.contours && !self.display.contours_minimap {
            if self.contours.entity != 0 {
                scene.remove(self.contours.entity);
            }

            self.contours = ContourState::default();
            return;
        }

        let interval = self.display.contour_interval_m.max(0.1);
        let Some(hf) = self.project.height.as_ref() else { return };
        let key = (hf.version(), interval.to_bits(), self.display.contours);
        if self.contours.key == Some(key) {
            return;
        }

        let t0 = std::time::Instant::now();
        let p = &self.project;
        let (mpp_x, mpp_z, border, unit) = (p.mpp_x(), p.mpp_z(), p.border_m(), p.unit_scale);

        // A sample every 2 m or so: finer adds segments, not lines.
        let stride = (2.0 / mpp_x.min(mpp_z)).round().max(1.0) as u32;
        let lines = contours(
            hf.width(),
            hf.height(),
            |x, y| hf.metres(x, y) / unit,
            |x, y| [(x * mpp_x - border) as f32, (y * mpp_z - border) as f32],
            f64::from(interval),
            MAJOR_EVERY,
            stride,
        );

        if self.contours.entity != 0 {
            scene.remove(self.contours.entity);
            self.contours.entity = 0;
        }

        let mut o = Overlay { pickable: false, depth_test: true, ..Default::default() };
        let at = |p: [f32; 2]| Float3::new(p[0], self.terrain_height(p[0], p[1]) + LIFT_M, p[1]);
        let mut labels = vec![];
        let mut segments = 0;
        for c in &lines {
            let [r, g, b, a] = if c.major { MAJOR } else { MINOR };
            let colour = overlay_colour(r, g, b, a);
            for [p0, p1] in &c.segments {
                o.line(at(*p0), at(*p1), colour);
            }

            segments += c.segments.len();
            if c.major {
                labels.extend(label_points(c, LABEL_SPACING_M).into_iter().map(|p| (at(p), c.level)));
            }
        }

        if !o.lines.is_empty() && self.display.contours {
            self.contours.entity = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(self.shown_overlay(o)), self.source(TERRAIN));
        }

        log::info(format!(
            "contour lines every {interval} m: {} levels, {segments} segments in {:.2} s",
            lines.len(),
            t0.elapsed().as_secs_f32()
        ));
        self.contours =
            ContourState { key: Some(key), lines: Some(Arc::new(lines)), labels: Arc::new(labels), entity: self.contours.entity };
    }
}
