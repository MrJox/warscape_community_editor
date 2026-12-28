//! The game's metres in the Tile tool's rows and texts (docs/tools/tile/view_ground_and_minimap.md, *Units*). The tile's scene is TEd's
//! tile frame: on a battle tile a scene unit is two of the game's metres (`Tile::unit`, the tile database's `unit_scale`), and what TEd and
//! the game show is the game's. The tool keeps its values in the scene's units (the brushes, the snapping, the contours, the measures) and
//! shows and takes them in the game's metres: times the unit shown, divided by it typed.

use wce_editor::editor::Editor;
pub(crate) use wce_tool_ui::units::{drag_m, slider_m};

use crate::tool::document;

/// The game's metres in a scene unit of the open tile (a battle tile's: 2); 1 without a tile.
pub(crate) fn unit(e: &mut Editor) -> f32 {
    document(e).map_or(1.0, |d| d.tile().unit() as f32)
}
