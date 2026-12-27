//! The image brush (TEd's ImageBrush, Load Brush): a picture's brightness as the height and paint brushes' weight
//! (`wce_tile::brush_image`), turned by an angle or at random at every step. Kept in the tool's settings (`BrushTable::image`).

use std::path::Path;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, theme};
use wce_foundation::math::Float3;
use wce_scene::render_scene::{Overlay, overlay_colour};
use wce_tile::brush_image::BrushImage;

use crate::Brushes;
use crate::placing::{ALT_TURN_DEG_PER_PX, alt_scale_factor, stepped_turn};
use crate::settings::{BrushTable, ImageBrush};

/// A terrain brush being turned or resized with the mouse while Alt is held: where its outline stays, the mouse's x, and the turn and the
/// radius when that was taken; `resize`: Ctrl too.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BrushAlt {
    at: Float3,
    mouse_x: f32,
    angle: f32,
    radius: f32,
    resize: bool,

    /// The turn so far (degrees, not wrapped): the dial's pie.
    turned: f32,
}

/// The rotate gizmo's colours while a ring is dragged (ImGuizmo's defaults, which the editor keeps: ROTATION_USING_FILL / _BORDER).
const DIAL_FILL: [f32; 4] = [1.0, 0.5, 0.062, 0.5];
const DIAL_BORDER: [f32; 4] = [1.0, 0.5, 0.062, 1.0];

/// What turning and resizing a brush with the mouse goes by.
pub struct AltAdjust {
    /// A brush is on.
    pub on: bool,

    /// The ground under the cursor, if any.
    pub cursor: Option<Float3>,

    /// The least and most radius, as the brush keeps it, and the metres in one of its units.
    pub radius: (f32, f32),
    pub unit: f32,

    /// Shift's steps of the turn (degrees).
    pub angle_step: f32,
}

impl Brushes {
    /// The image brush setting, read from the settings the first time.
    pub fn image<T: BrushTable>(&mut self, e: &Editor) -> ImageBrush {
        self.image.get_or_insert_with(|| std::mem::take(e.tool_settings::<T>(T::ID).image())).clone()
    }

    /// A new image brush setting: its picture read (when it is another) and put into the brush, and the setting kept. The message says
    /// what is wrong with the picture.
    ///
    /// # Errors
    ///
    /// The picture does not read.
    pub fn set_image<T: BrushTable>(&mut self, e: &mut Editor, b: ImageBrush) -> Result<(), String> {
        let mut result = Ok(());
        self.brush.image = if !b.on || b.path.is_empty() {
            None
        } else if let Some(same) = self.brush.image.clone().filter(|i| i.path == b.path) {
            Some(same)
        } else {
            BrushImage::read(Path::new(&b.path)).map(Arc::new).map_err(|why| result = Err(why)).ok()
        };

        self.brush.image_angle = b.angle;
        self.image = Some(b.clone());
        e.update_tool_settings(T::ID, |s: &mut T| *s.image() = b);
        result
    }

    /// Puts the saved image brush into the brush once.
    pub(crate) fn sync_image<T: BrushTable>(&mut self, e: &Editor) {
        if self.image.is_none() {
            let b = self.image::<T>(e);
            self.brush.image_angle = b.angle;
            if b.on && !b.path.is_empty() {
                self.brush.image = BrushImage::read(Path::new(&b.path)).ok().map(Arc::new);
            }
        }
    }

    /// Where the brush's outline is drawn: where Alt went down while it is turned or resized, else at the cursor.
    pub fn centre(&self, cursor: Float3) -> Float3 {
        self.alt.map_or(cursor, |b| b.at)
    }

    /// Per frame with a terrain brush: Alt held keeps its outline where it was when Alt went down and turns the image brush with the mouse
    /// (left / right, 0.5 degree a pixel; Shift: by the rotate step), as Alt turns what is placed; with Ctrl too it grows (right) or shrinks
    /// (left) the radius (x2 per 200 pixels; Shift: by the gizmo's scale snap). Letting Alt go keeps the change (the image brush's turn
    /// into the settings). What to say while it goes on.
    pub fn alt_adjust<T: BrushTable>(&mut self, e: &mut Editor, by: &AltAdjust) -> Option<String> {
        let io = gui::io();
        let active = by.on && io.KeyAlt && (e.viewport.hovered || self.alt.is_some());
        if !active {
            if self.alt.take().is_some()
                && let Some(mut b) = self.image.clone()
                && b.angle != self.brush.image_angle
            {
                b.angle = self.brush.image_angle;
                let _ = self.set_image::<T>(e, b);
            }

            return None;
        }

        // Alt with the mouse is not a trip to the menu bar.
        gui::cancel_alt_menu_toggle();
        let (x, resize) = (io.MousePos.x, io.KeyCtrl);
        let turning = self.brush.image.is_some() && !self.image.as_ref().is_some_and(|b| b.random_angle);
        let state = match self.alt {
            // Ctrl pressed or let go while Alt is held: the other change starts from here.
            Some(b) if b.resize == resize => b,
            was => {
                let at = was.map(|b| b.at).or(by.cursor)?;
                BrushAlt { at, mouse_x: x, angle: self.brush.image_angle, radius: self.brush.radius_m, resize, turned: 0.0 }
            }
        };

        self.alt = Some(state);
        let density = io.DisplayFramebufferScale.x.max(1e-3);
        let dx = (x - state.mouse_x) / density;
        Some(if resize {
            let f = alt_scale_factor(dx, io.KeyShift.then_some(e.viewport.snap_scale));
            self.brush.radius_m = (state.radius * f).clamp(by.radius.0, by.radius.1);
            format!("radius {:.1} m (Ctrl + Alt + mouse; Shift: steps of {})", self.brush.radius_m * by.unit, e.viewport.snap_scale)
        } else if turning {
            let turned = stepped_turn(state.angle + dx * ALT_TURN_DEG_PER_PX, io.KeyShift, by.angle_step);
            self.brush.image_angle = turned.rem_euclid(360.0);
            if let Some(b) = &mut self.alt {
                b.turned = turned - state.angle;
            }

            if let Some(b) = &mut self.image {
                b.angle = self.brush.image_angle;
            }

            format!("turn {:.0} deg (Alt + mouse; Shift: steps of {} deg)", self.brush.image_angle, by.angle_step)
        } else {
            "Alt + mouse turns an image brush with a fixed turn; Ctrl + Alt + mouse resizes the brush".to_owned()
        })
    }

    /// While Alt turns the image brush: the rotate gizmo's dial over the ground at the brush, as it shows when a placed item is turned (a
    /// pie from the turn Alt went down with to the turn now, its border, and the turn in degrees and radians beside it).
    /// `axes`: the view's units in one of the radius's along the picture's x and y.
    pub fn draw_turn(&self, e: &Editor, origin: gui::Vec2, axes: (f32, f32)) {
        self.draw_turn_projected(origin, axes, |p| e.viewport.project(p));
    }

    /// Draw the dial with the same projection as the brush outline on a tile in context.
    pub fn draw_turn_projected(&self, origin: gui::Vec2, axes: (f32, f32), project: impl Fn(Float3) -> Option<(f32, f32)>) {
        let Some(b) = self.alt.filter(|b| !b.resize && self.brush.image.is_some()) else { return };
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        let screen = |p: Float3| project(p).map(|(x, y)| gui::v2(origin.x + x / density, origin.y + y / density));
        let Some(centre) = screen(b.at) else { return };

        // The image's own axis turns with it (`BrushImage::at`): (cos, sin) of the turn over x, z.
        const SEGMENTS: usize = 48;
        let r = self.brush.radius_m * 0.8;
        let mut pie = vec![centre];
        for i in 0..=SEGMENTS {
            let a = (b.angle + b.turned * i as f32 / SEGMENTS as f32).to_radians();
            match screen(Float3::new(b.at.x + a.cos() * r * axes.0, b.at.y, b.at.z + a.sin() * r * axes.1)) {
                Some(p) => pie.push(p),
                None => return,
            }
        }

        let dl = gui::window_draw_list();
        if b.turned.abs() > 1e-3 {
            dl.concave_poly_filled(&pie, theme::u32(DIAL_FILL));
        }

        dl.polyline(&pie, theme::u32(DIAL_BORDER), true, 2.0);
        let text = format!("Y : {:5.2} deg {:5.2} rad", b.turned, b.turned.to_radians());
        let at = pie[1];
        dl.text(gui::v2(at.x + 15.0, at.y + 15.0), theme::u32([0.0, 0.0, 0.0, 1.0]), &text);
        dl.text(gui::v2(at.x + 14.0, at.y + 14.0), theme::u32(theme::text()), &text);
    }

    /// A step of a stroke with the image brush: a new turn when it turns at random.
    /// `chance`: 0..1, new at every call.
    pub fn turn_by_chance(&mut self, chance: impl FnOnce() -> f32) {
        if self.brush.image.is_some() && self.image.as_ref().is_some_and(|b| b.random_angle) {
            self.brush.image_angle = chance() * 360.0;
        }
    }
}

/// An image brush as the strokes lay it: the square its picture spans (dim) and the outline of where it weighs a quarter or more (marching
/// squares on a 48 x 48 grid), turned by `angle` (radians); `on_ground`: the point of the view at an offset from the brush's centre.
pub fn image_outline(image: &BrushImage, r: f64, angle: f64, on_ground: &dyn Fn(f64, f64) -> Float3, o: &mut Overlay) {
    const N: usize = 48;
    const LEVEL: f64 = 0.25;

    // The square, turned as the picture is (`BrushImage::at` turns the offset the other way to sample).
    let (s, c) = angle.sin_cos();
    let corner = |u: f64, v: f64| on_ground(u * r * c - v * r * s, u * r * s + v * r * c);
    let dim = overlay_colour(1.0, 0.85, 0.2, 0.35);
    let corners = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
    for i in 0..4 {
        o.line(corners[i], corners[(i + 1) % 4], dim);
    }

    // The weights on a grid over the square (world offsets), then the level's crossings cell by cell.
    let step = 2.0 * r / N as f64;
    let at = |i: usize, j: usize| (-r + i as f64 * step, -r + j as f64 * step);
    let w = (0..=N).flat_map(|j| (0..=N).map(move |i| (i, j))).map(|(i, j)| {
        let (dx, dz) = at(i, j);
        image.at(dx, dz, r, angle)
    });
    let w = w.collect::<Vec<_>>();
    let val = |i: usize, j: usize| w[j * (N + 1) + i];
    let gold = overlay_colour(1.0, 0.85, 0.2, 1.0);
    for j in 0..N {
        for i in 0..N {
            // The cell's corners in order round it, and where the level crosses each edge.
            let k = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let mut crossings = Vec::with_capacity(4);
            for e in 0..4 {
                let (a, b) = (k[e], k[(e + 1) % 4]);
                let (va, vb) = (val(a.0, a.1), val(b.0, b.1));
                if (va >= LEVEL) != (vb >= LEVEL) {
                    let f = (LEVEL - va) / (vb - va);
                    let (pa, pb) = (at(a.0, a.1), at(b.0, b.1));
                    crossings.push((pa.0 + (pb.0 - pa.0) * f, pa.1 + (pb.1 - pa.1) * f));
                }
            }

            // Two crossings: one line; four (a saddle): two, paired along the cell's edges.
            for pair in crossings.chunks_exact(2) {
                o.line(on_ground(pair[0].0, pair[0].1), on_ground(pair[1].0, pair[1].1), gold);
            }
        }
    }
}
