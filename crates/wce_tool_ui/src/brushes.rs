//! The brush in use and each brush's own settings: Raise, Lower, Smooth, Paint and the rest each keep the radius, strength, falloff, curve,
//! image and the rest they were last used with, instead of sharing one brush. Kept in the tool's settings (`BrushTable`), by the brush's
//! name; scripted (fixed-step) runs neither read nor write them, so that a script's brushes start the same on every machine.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_tile::brush_image::BrushImage;
use wce_tile::falloff::FalloffCurve;
use wce_tile_editor::tile_document::BrushSettings;

use crate::image::BrushAlt;
use crate::settings::{BrushCurve, BrushTable, ImageBrush, SavedBrush};

/// A brush's settings while the editor runs: the brush as a stroke takes it (its curve's table and its picture read), and the curve and
/// image settings it was made from (`None`: not read yet, the shared settings').
#[derive(Clone, Debug)]
struct Slot {
    brush: BrushSettings,
    curve: Option<BrushCurve>,
    image: Option<ImageBrush>,
}

impl Slot {
    fn of(s: &SavedBrush) -> Self {
        Self { brush: s.settings(), curve: Some(s.curve.clone()), image: Some(s.image.clone()) }
    }
}

/// The brush in use, the others' settings, and what is open of them.
#[derive(Debug, Default)]
pub struct Brushes {
    pub brush: BrushSettings,

    /// The curve and image settings of the brush, read from the settings on first use.
    pub(crate) curve: Option<BrushCurve>,
    pub(crate) image: Option<ImageBrush>,

    /// The other brushes' settings by their names, the brush whose settings `brush` is, and those in the settings file.
    slots: HashMap<String, Slot>,
    current: Option<&'static str>,
    read: bool,
    saved: BTreeMap<String, SavedBrush>,

    /// The brush being turned (Alt) or resized (Ctrl + Alt) with the mouse.
    pub(crate) alt: Option<BrushAlt>,

    /// The Brush falloff window, the point dragged in it, and whether its curve is yet to be kept.
    pub falloff_open: bool,
    pub(crate) falloff_drag: Option<usize>,
    pub(crate) falloff_unsaved: bool,
}

impl Brushes {
    pub fn new(brush: BrushSettings) -> Self {
        Self { brush, ..Self::default() }
    }

    /// Brings in the brush `name` (none: no brush is on; the last one stays, which the commands then use), keeping the one in use under its
    /// name first. A brush used for the first time starts as the one before it.
    pub fn switch(&mut self, name: Option<&'static str>) {
        let Some(name) = name.filter(|n| self.current != Some(n)) else { return };
        if let Some(was) = self.current {
            let slot = Slot { brush: self.brush.clone(), curve: self.curve.clone(), image: self.image.clone() };
            self.slots.insert(was.to_owned(), slot);
        }

        self.current = Some(name);
        let Some(slot) = self.slots.get(name).cloned() else { return };

        // The settings a stroke reads that the slot does not hold (the paint brush's mode and filters are the Paint brush's alone).
        let (paint_mode, filter) = (self.brush.paint_mode, self.brush.filter);
        self.brush = BrushSettings { paint_mode, filter, ..slot.brush };
        if let Some(c) = &slot.curve {
            self.brush.curve = c.on.then(|| FalloffCurve::from_points(&c.points).lut());
            self.curve = Some(c.clone());
        }

        if let Some(i) = &slot.image {
            // A saved brush's picture is read when it is first brought in.
            let wanted = i.on && !i.path.is_empty();
            if !wanted {
                self.brush.image = None;
            } else if self.brush.image.as_ref().is_none_or(|have| have.path != i.path) {
                self.brush.image = BrushImage::read(Path::new(&i.path)).ok().map(Arc::new);
            }

            self.brush.image_angle = i.angle;
            self.image = Some(i.clone());
        }
    }

    /// Per frame: the saved brushes read once, the brush of a mode set without [`Self::switch`] brought in, and the brush in use saved when
    /// it changed and nothing is being dragged (a slider, the falloff curve, a stroke).
    pub fn sync<T: BrushTable>(&mut self, e: &mut Editor, name: Option<&'static str>) {
        if e.scripted_input() {
            self.switch(name);
        } else {
            self.sync_saved::<T>(e, name);
        }

        self.sync_curve::<T>(e);
        self.sync_image::<T>(e);
    }

    fn sync_saved<T: BrushTable>(&mut self, e: &mut Editor, name: Option<&'static str>) {
        if !self.read {
            self.read = true;
            let saved = std::mem::take(e.tool_settings::<T>(T::ID).brushes());
            for (name, b) in &saved {
                self.slots.entry(name.clone()).or_insert_with(|| Slot::of(b));
            }

            self.saved = saved;
            // A brush switched to before they were read: its saved settings now.
            let was = self.current.take();
            self.switch(was);
        }

        self.switch(name);
        let busy = self.falloff_unsaved || self.alt.is_some() || gui::is_any_item_active() || gui::is_mouse_down(0);
        let Some(name) = self.current.filter(|_| !busy) else { return };
        let (curve, image) = (self.curve::<T>(e), self.image::<T>(e));
        let now = SavedBrush::of(&self.brush, &curve, &image);
        if self.saved.get(name) != Some(&now) {
            self.saved.insert(name.to_owned(), now.clone());
            e.update_tool_settings(T::ID, |s: &mut T| {
                s.brushes().insert(name.to_owned(), now);
            });
        }
    }
}

/// Shift held with a sculpt brush smooths, as in TEd: the mode becomes the smoothing one until Shift is released, then the one it was comes
/// back.
#[derive(Clone, Copy, Debug)]
pub struct ShiftSmooth<M>(Option<M>);

impl<M> Default for ShiftSmooth<M> {
    fn default() -> Self {
        Self(None)
    }
}

impl<M: Copy + PartialEq> ShiftSmooth<M> {
    /// Whether the keys ask for it: not while typing, nor with Ctrl (Ctrl + Shift + a click is the straight stroke) or Alt (the image
    /// brush's steps).
    pub fn held() -> bool {
        let io = gui::io();
        io.KeyShift && !io.KeyCtrl && !io.KeyAlt && !io.WantTextInput
    }

    /// The mode to go to, if any; `sculpts`: `mode` is a sculpt brush.
    pub fn step(&mut self, held: bool, mode: M, sculpts: bool, smooth: M) -> Option<M> {
        match self.0 {
            None if held && sculpts && mode != smooth => {
                self.0 = Some(mode);
                Some(smooth)
            }

            // Another brush picked meanwhile stays.
            Some(was) if !held => {
                self.0 = None;
                (mode == smooth).then_some(was)
            }

            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_brush_keeps_its_own_settings() {
        let mut t = Brushes::default();
        t.switch(Some("raise"));
        t.brush.radius_m = 30.0;
        t.brush.strength = 12.0;

        // A brush used for the first time starts as the one before it, then goes its own way.
        t.switch(Some("smooth"));
        assert_eq!(t.brush.radius_m, 30.0);
        t.brush.radius_m = 50.0;
        t.brush.smooth_strength = 0.9;

        t.switch(Some("raise"));
        assert_eq!((t.brush.radius_m, t.brush.strength), (30.0, 12.0));

        // No brush keeps the last one (the commands use it), and the same brush again changes nothing.
        t.switch(None);
        t.brush.radius_m = 31.0;
        t.switch(Some("raise"));
        assert_eq!(t.brush.radius_m, 31.0);

        t.switch(Some("smooth"));
        assert_eq!((t.brush.radius_m, t.brush.smooth_strength), (50.0, 0.9));
    }

    #[test]
    fn a_saved_brush_comes_back_with_its_curve_and_the_paint_mode_stays() {
        let mut t = Brushes::default();
        let curve = BrushCurve { on: true, points: vec![[0.0, 1.0], [1.0, 0.0]] };
        let saved = SavedBrush { radius_m: 77.0, curve: curve.clone(), ..SavedBrush::default() };
        t.slots.insert("flatten".to_owned(), Slot::of(&saved));
        t.brush.paint_mode = wce_tile::blend_field::PaintMode::Rock;
        t.switch(Some("flatten"));
        assert_eq!(t.brush.radius_m, 77.0);
        assert!(t.brush.curve.is_some());
        assert_eq!(t.curve, Some(curve));
        assert_eq!(t.brush.paint_mode, wce_tile::blend_field::PaintMode::Rock);
    }
}
