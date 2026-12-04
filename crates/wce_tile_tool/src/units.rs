//! The game's metres in the Tile tool's rows and texts (docs/tools/tile/view_ground_and_minimap.md, *Units*). The tile's scene is TEd's
//! tile frame: on a battle tile a scene unit is two of the game's metres (`Tile::unit`, the tile database's `unit_scale`), and what TEd and
//! the game show is the game's. The tool keeps its values in the scene's units (the brushes, the snapping, the contours, the measures) and
//! shows and takes them in the game's metres: times the unit shown, divided by it typed.

use wce_editor::editor::Editor;
use wce_editor::gui;

use crate::tool::document;

/// The game's metres in a scene unit of the open tile (a battle tile's: 2); 1 without a tile.
pub(crate) fn unit(e: &mut Editor) -> f32 {
    document(e).map_or(1.0, |d| d.tile().unit() as f32)
}

/// A drag row of a length kept in scene units, shown and typed in the game's metres (`speed`, `min`, `max` in metres).
pub(crate) fn drag_m(id: &str, scene: &mut f32, u: f32, speed: f32, min: f32, max: f32, format: &str) -> bool {
    let mut m = *scene * u;
    let changed = gui::drag_float(id, &mut m, speed, min, max, format);
    if changed {
        *scene = m / u;
    }

    changed
}

/// A slider row of a length kept in scene units, shown in the game's metres (`min`, `max` in metres).
pub(crate) fn slider_m(id: &str, scene: &mut f32, u: f32, min: f32, max: f32, format: &str) -> bool {
    let mut m = *scene * u;
    let changed = gui::slider_float(id, &mut m, min, max, format);
    if changed {
        *scene = m / u;
    }

    changed
}
