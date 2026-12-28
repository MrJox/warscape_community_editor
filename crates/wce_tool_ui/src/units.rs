//! Rows of lengths kept in another unit than the game's metres: `u` is the metres in one of theirs.

use wce_editor::gui;

/// A drag row of a length kept in scene units, shown and typed in the game's metres (`speed`, `min`, `max` in metres).
pub fn drag_m(id: &str, scene: &mut f32, u: f32, speed: f32, min: f32, max: f32, format: &str) -> bool {
    let mut m = *scene * u;
    let changed = gui::drag_float(id, &mut m, speed, min, max, format);
    if changed {
        *scene = m / u;
    }

    changed
}

/// A slider row of a length kept in scene units, shown in the game's metres (`min`, `max` in metres).
pub fn slider_m(id: &str, scene: &mut f32, u: f32, min: f32, max: f32, format: &str) -> bool {
    let mut m = *scene * u;
    let changed = gui::slider_float(id, &mut m, min, max, format);
    if changed {
        *scene = m / u;
    }

    changed
}
