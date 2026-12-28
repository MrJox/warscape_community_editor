//! What is placed turned and sized with the mouse before the click, and the chips of how it stands (docs/tools/tile, *Placing*).

use wce_editor::{chips, gui, theme};

/// The turn of Alt + mouse, in degrees per pixel the mouse goes left or right.
pub const ALT_TURN_DEG_PER_PX: f32 = 0.5;

/// The pixels Ctrl + Alt + the mouse goes right to double the scale (left: halve it).
const ALT_SCALE_PX_PER_DOUBLE: f32 = 200.0;

/// The scale factor of Ctrl + Alt + the mouse `dx` pixels to the right (density-free); with `step` (Shift, the gizmo's scale snap) in
/// whole steps of it, never 0.
pub fn alt_scale_factor(dx: f32, step: Option<f32>) -> f32 {
    let f = (dx / ALT_SCALE_PX_PER_DOUBLE).exp2();
    match step.filter(|s| *s > 0.0) {
        Some(s) => ((f / s).round() * s).max(s),
        None => f,
    }
}

/// A turn in degrees, with Shift in whole steps.
pub fn stepped_turn(deg: f32, shift: bool, step: f32) -> f32 {
    if shift && step > 0.0 { (deg / step).round() * step } else { deg }
}

/// What the mouse does to a thing being placed while Alt is held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AltChange {
    /// Its turn (degrees, not wrapped).
    Turn(f32),

    /// Its size times this of what it was when Ctrl + Alt went down.
    Scale(f32),
}

/// A thing being placed that Alt turns, or Ctrl + Alt sizes: from where the mouse was and the turn it had when that began.
#[derive(Clone, Copy, Debug)]
pub struct AltPlacing {
    mouse_x: f32,
    yaw: f32,
    pub scaling: bool,
}

impl AltPlacing {
    /// The keys went down with the mouse at `x`.
    pub fn new(x: f32, yaw: f32, scaling: bool) -> Self {
        Self { mouse_x: x, yaw, scaling }
    }

    /// With the mouse at `x` (pixels of the screen); the steps are Shift's.
    pub fn change(&self, x: f32, density: f32, shift: bool, angle_step: f32, scale_step: f32) -> AltChange {
        let dx = x - self.mouse_x;
        if self.scaling {
            return AltChange::Scale(alt_scale_factor(dx / density.max(1e-3), shift.then_some(scale_step)));
        }

        AltChange::Turn(stepped_turn(self.yaw + dx * ALT_TURN_DEG_PER_PX, shift, angle_step))
    }
}

/// What to say of a change.
pub fn alt_status(change: AltChange, angle_step: f32, scale_step: f32) -> String {
    match change {
        AltChange::Turn(deg) => {
            format!("turn {:.1} deg (Alt + mouse; Shift: steps of {angle_step} deg; click places it here)", deg.rem_euclid(360.0))
        }
        AltChange::Scale(f) => format!("scale x{f:.2} (Ctrl + Alt + mouse; Shift: steps of {scale_step}; click places it here)"),
    }
}

/// A chip of the placing's pill: lit or not, its icon, id and tip.
pub struct PlaceChip {
    pub on: bool,
    pub icon: &'static str,
    pub id: &'static str,
    pub tip: &'static str,
}

/// The chips at the top right of the viewport while something is placed, in groups; `width` is the pill's, from the frame before. The id of
/// the one clicked.
pub fn placement_pill(origin: gui::Vec2, size: gui::Vec2, top: f32, width: &mut f32, groups: &[Vec<PlaceChip>]) -> Option<&'static str> {
    gui::set_cursor_screen_pos(gui::v2(origin.x + size.x - *width - 8.0, origin.y + top));
    gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
    let mut picked = None;
    if gui::begin_pill("##placechips") {
        for (k, group) in groups.iter().filter(|g| !g.is_empty()).enumerate() {
            if k != 0 {
                chips::chip_separator();
            }

            for c in group {
                if chips::chip(c.on, c.icon, c.id, c.tip) {
                    picked = Some(c.id);
                }

                gui::same_line_touching();
            }
        }

        gui::new_line();
    }

    gui::end_child();
    let (lo, hi) = gui::item_rect();
    *width = hi.x - lo.x;
    gui::pop_style_color(1);
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_turns_and_sizes_from_where_the_mouse_was() {
        let t = AltPlacing::new(100.0, 30.0, false);
        assert_eq!(t.change(140.0, 1.0, false, 15.0, 0.1), AltChange::Turn(50.0));
        assert_eq!(t.change(140.0, 1.0, true, 15.0, 0.1), AltChange::Turn(45.0));
        let s = AltPlacing::new(100.0, 0.0, true);
        assert_eq!(s.change(300.0, 1.0, false, 15.0, 0.1), AltChange::Scale(2.0));
        assert_eq!(s.change(500.0, 2.0, false, 15.0, 0.1), AltChange::Scale(2.0));
        assert_eq!(s.change(-1e5, 1.0, true, 15.0, 0.25), AltChange::Scale(0.25));
    }
}
