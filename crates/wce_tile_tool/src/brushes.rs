//! The Tile tool's terrain brushes: the shared ones (`wce_tool_ui`) by the tool's modes.

use wce_editor::editor::Editor;
use wce_tool_ui::image::AltAdjust;

use crate::settings::TileSettings;
use crate::tool::{TileMode, TileTool};

impl TileTool {
    /// Per frame with a terrain brush: Alt + mouse turns its picture, Ctrl + Alt + mouse resizes it.
    pub(crate) fn alt_adjust_brush(&mut self, e: &mut Editor) {
        let by = AltAdjust {
            on: self.mode != TileMode::Select,
            cursor: self.terrain_hit.then_some(self.cursor),
            radius: (1.0, 120.0),
            unit: self.scene_unit,
            angle_step: self.angle_step,
        };
        if let Some(said) = self.brushes.alt_adjust::<TileSettings>(e, &by) {
            self.status = said;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_but_select_has_its_brush() {
        for (i, name) in crate::tool::MODE_NAMES.iter().enumerate() {
            let m = TileMode::from_index(i);
            assert_eq!(m.brush_name(), (i != 0).then_some(*name));
            let paints = matches!(m, TileMode::Select | TileMode::Paint | TileMode::Ground | TileMode::SmoothTextures);
            assert_eq!(m.sculpt().is_none(), paints, "{name}");
            assert!(m.sculpt().is_none_or(|b| TileMode::of_sculpt(b) == m), "{name}");
        }
    }

    #[test]
    fn select_keeps_the_last_brush() {
        let mut t = TileTool::default();
        t.set_mode(TileMode::Raise);
        t.brushes.brush.radius_m = 30.0;
        t.set_mode(TileMode::Smooth);
        t.brushes.brush.radius_m = 50.0;
        t.set_mode(TileMode::Select);
        assert_eq!(t.brushes.brush.radius_m, 50.0);
        t.set_mode(TileMode::Raise);
        assert_eq!(t.brushes.brush.radius_m, 30.0);
    }

    #[test]
    fn shift_held_with_a_sculpt_brush_smooths_until_it_is_released() {
        let mut t = TileTool::default();
        t.set_mode(TileMode::Terrace);
        t.brushes.brush.radius_m = 20.0;
        t.shift_smooth_held(true);
        assert_eq!(t.mode, TileMode::Smooth, "Shift held: Smooth");
        t.brushes.brush.radius_m = 60.0;
        t.shift_smooth_held(true);
        assert_eq!(t.mode, TileMode::Smooth, "held on: still Smooth");
        t.shift_smooth_held(false);
        assert_eq!((t.mode, t.brushes.brush.radius_m), (TileMode::Terrace, 20.0), "released: the brush back, with its settings");

        // Smooth's own settings were kept for the next time.
        t.shift_smooth_held(true);
        assert_eq!(t.brushes.brush.radius_m, 60.0);
        t.shift_smooth_held(false);

        // Not with a paint brush, nor in Select; another brush picked meanwhile stays.
        for m in [TileMode::Paint, TileMode::Ground, TileMode::Select, TileMode::Smooth] {
            t.set_mode(m);
            t.shift_smooth_held(true);
            assert_eq!(t.mode, m);
            t.shift_smooth_held(false);
        }

        t.set_mode(TileMode::Raise);
        t.shift_smooth_held(true);
        t.set_mode(TileMode::Flatten);
        t.shift_smooth_held(false);
        assert_eq!(t.mode, TileMode::Flatten);
    }
}
