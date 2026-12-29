//! The sculpt brushes: the ones there are, the chip that picks one in the viewport's mode strip, and their settings in the Inspector.

use std::path::Path;

use wce_editor::editor::Editor;
use wce_editor::{chips, file_dialogs, gui, icons, styled};

use crate::Brushes;
use crate::settings::BrushTable;
use crate::units;

/// A brush that shapes the heights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SculptBrush {
    Raise,
    Lower,
    Smooth,
    Flatten,
    Level,
    Noise,
    Stamp,
    Terrace,
    Pinch,
}

/// What the chip says of its brushes besides their own tips.
pub const SCULPT_NOTE: &str = "; Shift held: Smooth; Ctrl + Shift + click: a straight stroke from the last";

impl SculptBrush {
    /// In the order they are listed.
    pub const ALL: [Self; 9] =
        [Self::Raise, Self::Lower, Self::Smooth, Self::Flatten, Self::Level, Self::Noise, Self::Stamp, Self::Terrace, Self::Pinch];

    /// Its name in the settings and the scripts.
    pub fn name(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::Smooth => "smooth",
            Self::Flatten => "flatten",
            Self::Level => "level",
            Self::Noise => "noise",
            Self::Stamp => "stamp",
            Self::Terrace => "terrace",
            Self::Pinch => "pinch",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == name)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Raise => "Raise",
            Self::Lower => "Lower",
            Self::Smooth => "Smooth",
            Self::Flatten => "Flatten",
            Self::Level => "Level",
            Self::Noise => "Noise",
            Self::Stamp => "Stamp",
            Self::Terrace => "Terrace",
            Self::Pinch => "Pinch",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Raise => icons::ARROW_BIG_UP,
            Self::Lower => icons::ARROW_BIG_DOWN,
            Self::Smooth => icons::WAVES,
            Self::Flatten => icons::MINUS,
            Self::Level => icons::RULER,
            Self::Noise => icons::MOUNTAIN,
            Self::Stamp => icons::IMAGE,
            Self::Terrace => icons::SIGNAL_HIGH,
            Self::Pinch => icons::CHEVRONS_RIGHT_LEFT,
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Self::Raise => "Raise the terrain",
            Self::Lower => "Lower the terrain",
            Self::Smooth => "Smooth the terrain: the heights under the brush move towards their average around (wider with a wider brush)",
            Self::Flatten => "Flatten the terrain to a height",
            Self::Level => "Level the terrain",
            Self::Noise => "Roughen the terrain with noise: the same pattern wherever the brush goes, deeper the longer you paint",
            Self::Stamp => {
                "Stamp a shape into the terrain, one click at a time: the image brush's picture (else the brush's falloff) raised to the \
                 stamp's height"
            }
            Self::Terrace => {
                "Step the terrain into terraces: the ground under the brush goes towards a staircase of treads a step apart (vineyards, \
                 terraced fields, a stepped town), more the longer you paint"
            }
            Self::Pinch => {
                "Pinch the terrain towards the stroke's line: a ridge or a gully under it narrows and its sides steepen (sharp crests, \
                 riverbanks, gullies); its Crease raises or cuts along the line; Ctrl spreads instead"
            }
        }
    }
}

/// A brush in a chip's list.
pub struct BrushItem {
    pub icon: &'static str,
    pub label: &'static str,
    pub tip: &'static str,
    pub on: bool,

    /// Its shortcut's id.
    pub key: &'static str,
}

/// A chip of brushes in the viewport's mode strip, which opens them to the right; lit, with the brush's icon, while one of its brushes is
/// on. `keys`: where the shortcuts are in the settings. The one clicked (the one that is on: back to selecting).
pub fn brush_chip(name: &str, icon: &str, items: &[BrushItem], note: &str, keys: &str) -> Option<usize> {
    let current = items.iter().find(|i| i.on);
    let tip = match current {
        Some(i) => format!("{name}: {}\nIts settings are in the Inspector; Esc goes back to selecting{note}. Click: another brush", i.tip),
        None => format!("{name}: click for its brushes"),
    };
    let id = format!("modes{name}");
    if chips::chip(current.is_some(), current.map_or(icon, |i| i.icon), &id, &tip) {
        gui::open_popup(&id);
    }

    // The brushes open to the right of the strip; pinned, they stay there while you paint.
    let (lo, hi) = gui::item_rect();
    let mut picked = None;
    if chips::begin_chip_popup_at(&id, gui::v2(hi.x + 6.0, lo.y), gui::v2(0.0, 0.0)) {
        gui::text_disabled(name);
        for (k, i) in items.iter().enumerate() {
            if gui::selectable(&format!("{}  {}", i.icon, i.label), i.on, 0) {
                picked = Some(k);
            }

            if gui::is_item_hovered() {
                // Its shortcut, when one is set (Settings > Shortcuts).
                let key = wce_editor::shortcuts::label(i.key)
                    .map_or_else(|| format!("no key (Settings > Shortcuts, {keys})"), |k| format!("key {k}"));
                gui::set_tooltip(&format!("{}\nIts settings are in the Inspector; Esc goes back to selecting; {key}", i.tip));
            }
        }

        chips::end_chip_popup();
    }

    picked
}

/// The least and most of a tool's brush settings, in the game's metres.
#[derive(Clone, Copy, Debug)]
pub struct Ranges {
    /// The metres in one of the units the brush keeps its lengths in.
    pub unit: f32,

    /// The same for its lengths along the ground (the radius, the noise's features).
    pub across: f32,
    pub radius: (f32, f32),

    /// Metres a second.
    pub strength: (f32, f32),
    pub noise: (f32, f32),

    /// The most a stamp raises or lowers.
    pub stamp: f32,
    pub terrace: (f32, f32),

    /// How fast the heights change while dragged: metres a pixel.
    pub drag: f32,
}

impl Brushes {
    pub fn radius_row(&mut self, of: &Ranges) {
        let row = styled::row("Radius", "The brush's reach from its middle, metres (an image brush spans a square this far each way)");
        gui::set_next_item_width(row.width);
        units::slider_m("##radius", &mut self.brush.radius_m, of.across, of.radius.0, of.radius.1, "%.1f m");
    }

    /// The Smooth brushes' strength (the heights' and the ground textures').
    pub fn smooth_row(&mut self) {
        let row = styled::row(
            "Strength",
            "How fast the brush smooths: how far towards the average around each pass goes (0.6: a quarter of the way every frame, \
             1: 40 %). The average reaches an eighth of the radius each way, so a wider brush evens out wider bumps.",
        );
        gui::set_next_item_width(row.width);
        gui::slider_float("##smooth_strength", &mut self.brush.smooth_strength, 0.05, 1.0, "%.2f");
    }

    /// A sculpt brush's strength and what is its alone.
    pub fn sculpt_rows(&mut self, kind: SculptBrush, of: &Ranges) {
        let u = of.unit;
        let b = &mut self.brush;
        if kind == SculptBrush::Smooth {
            return self.smooth_row();
        }

        let row = styled::row("Strength", "How fast the brush works: metres a second at its middle");
        gui::set_next_item_width(row.width);
        units::slider_m("##strength", &mut b.strength, u, of.strength.0, of.strength.1, "%.1f m/s");
        match kind {
            SculptBrush::Flatten => {
                let row = styled::row("Height", "The height the brush flattens to, metres");
                gui::set_next_item_width(row.width);
                units::drag_m("##flatten", &mut b.flatten_height, u, of.drag, -1.0e6, 1.0e6, "%.2f m");
            }

            SculptBrush::Stamp => {
                let row = styled::row(
                    "Height",
                    "What a click adds at the brush's middle (negative: a hollow); the rest follows the brush's shape: the image brush's \
                     picture when it is on, else the falloff.",
                );
                gui::set_next_item_width(row.width);
                units::drag_m("##stamp_height", &mut b.stamp_height_m, u, of.drag, -of.stamp, of.stamp, "%.2f m");
            }

            SculptBrush::Terrace => {
                let row = styled::row("Step", "How high each terrace is: the treads are this many metres apart in height.");
                gui::set_next_item_width(row.width);
                units::drag_m("##terrace_step", &mut b.terrace_step_m, u, of.drag * 0.5, of.terrace.0, of.terrace.1, "%.2f m");
                let row = styled::row(
                    "Sharpness",
                    "1: flat treads and upright risers; lower, each riser slopes over more of the step; 0: a gentle wave through the steps.",
                );
                gui::set_next_item_width(row.width);
                gui::slider_float("##terrace_sharpness", &mut b.terrace_sharpness, 0.0, 1.0, "%.2f");
            }

            SculptBrush::Pinch => {
                let row = styled::row(
                    "Crease",
                    "Along the stroke's line, as a share of the strength: positive raises a ridge, negative cuts a gully, 0 only pinches. \
                     Ctrl spreads instead, the crease the other way.",
                );
                gui::set_next_item_width(row.width);
                gui::slider_float("##pinch_crease", &mut b.pinch_crease, -1.0, 1.0, "%.2f");
            }

            SculptBrush::Noise => {
                let row = styled::row(
                    "Feature size",
                    "How far apart the noise's bumps are: small for rough, stony ground, large for rolling hills. The strength is metres a \
                     second at the brush's middle.",
                );
                gui::set_next_item_width(row.width);
                units::slider_m("##noise_scale", &mut b.noise_scale_m, of.across, of.noise.0, of.noise.1, "%.0f m");
            }

            _ => {}
        }
    }

    /// The brush's shape: an image as the brush, else the falloff slider or the curve of the Brush falloff window.
    pub fn shape_rows<T: BrushTable>(&mut self, e: &mut Editor) {
        let dialog = format!("{}.image_brush", T::ID);
        let mut curve = self.curve::<T>(e);
        let mut image = self.image::<T>(e);
        let (image_before, mut load_image, mut curve_changed) = (image.clone(), false, false);
        gui::separator_text("Shape");
        let (row, _) = styled::toggle_row(
            "imagebrush",
            "Image",
            &mut image.on,
            "A picture's brightness as the brush's weight (TEd's Load Brush; its brushes are in the Assembly Kit's \
             editor_working_data/EditorBrushes), stretched over the square the radius spans",
        );
        if image.on {
            let name = Path::new(&image.path).file_name().map_or_else(|| "none".to_owned(), |n| n.to_string_lossy().into_owned());
            let load = format!("{}  Load...", icons::FOLDER_OPEN);
            let load_w = gui::button_width(&load);
            gui::text(&name);
            if gui::is_item_hovered() && !image.path.is_empty() {
                gui::set_tooltip(&image.path);
            }

            gui::same_line_at(row.x + row.width - load_w);
            load_image = gui::button(&load);
            let row = styled::row("Turn", "The picture's turn: an angle, or a new one at random at every step of a stroke");
            let current = usize::from(image.random_angle);
            if let Some(i) = styled::segmented("turnkind", &["Fixed", "Random"], Some(current), row.width) {
                image.random_angle = i == 1;
            }

            if !image.random_angle {
                row.next_line();
                gui::set_next_item_width(row.width);
                gui::slider_float("##angle", &mut image.angle, 0.0, 360.0, "%.0f deg");
            }
        } else {
            gui::text_disabled("off: the falloff below");
            let (row, clicked) =
                styled::toggle_row("curve", "Curve", &mut curve.on, "The falloff as a curve drawn in the Brush falloff window");
            curve_changed = clicked;
            let label = if self.falloff_open { "Close the curve editor" } else { "Edit the curve..." };
            if styled::wide_button(label, row.width, true, "Opens the Brush falloff window, where the curve is drawn") {
                self.falloff_open = !self.falloff_open;
            }

            if !curve.on {
                let row = styled::row("Falloff", "0: a hard edge; 1: a soft bell from the middle to the edge");
                gui::set_next_item_width(row.width);
                gui::slider_float("##falloff", &mut self.brush.falloff, 0.0, 1.0, "%.2f");
            }
        }

        if curve_changed {
            self.set_curve::<T>(e, curve, true);
        }

        if load_image {
            let filters = [("Grey image (PNG, DDS)".to_owned(), "*.png *.dds".to_owned()), ("All files".to_owned(), "*.*".to_owned())];
            let start = if image.path.is_empty() { ted_brushes_folder(e) } else { Path::new(&image.path).to_path_buf() };
            file_dialogs::ask_file(&dialog, false, &start, &filters);
        }

        // The picture chosen (the dialog answers in a later frame).
        if let Some(p) = file_dialogs::answer(&dialog) {
            image.path = p.display().to_string();
        }

        if image != image_before
            && let Err(why) = self.set_image::<T>(e, image)
        {
            e.status(&format!("image brush: {why}"), true);
        }
    }
}

/// TEd's brushes (the first Assembly Kit's editor_working_data/EditorBrushes), where Load... starts without a picture yet.
fn ted_brushes_folder(e: &Editor) -> std::path::PathBuf {
    e.settings_ref()
        .assembly_kit_dirs()
        .into_iter()
        .map(|k| k.join("editor_working_data").join("EditorBrushes"))
        .find(|p| p.is_dir())
        .unwrap_or_default()
}
