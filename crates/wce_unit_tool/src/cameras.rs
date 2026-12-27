//! The camera's views of the unit, in the viewport's camera chip: what to look at (all of him, his upper body, head or feet, the selected
//! part) and from which side, each fitted to who stands there or to the ship; and the user's own views, saved by name in the settings
//! (`[tools.unit] views`) in metres, so that they serve any unit.

use serde::{Deserialize, Serialize};
use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled};
use wce_foundation::math::Float3;

use super::figures::Span;
use super::{UNIT_TOOL_ID, UnitSettings, UnitTool, preview};

/// The width of the choices.
const WIDTH: f32 = 340.0;

/// How much of the picture's height what is looked at takes.
const FILL: f32 = 0.92;

/// The least that is framed, metres: a buckle isn't looked at from inside.
const LEAST: f32 = 0.08;

/// How many frames a part that was just picked may take to be worn.
const FRAMES_TO_DRESS: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Whole,
    Upper,
    Head,
    Feet,
    Selected,
}

impl Part {
    const ALL: [(Part, &str, &str); 5] = [
        (Part::Whole, "Whole", "All of him, or of the ship."),
        (Part::Upper, "Upper", "From the hips up."),
        (Part::Head, "Head", "His head and what is on it."),
        (Part::Feet, "Feet", "From the knees down."),
        (Part::Selected, "Selected", "The part selected in Structure."),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Front,
    Quarter,
    Left,
    Right,
    Back,
    Above,
}

impl Side {
    const ALL: [(Side, &str, &str); 6] = [
        (Side::Front, "Front", "Face to face."),
        (Side::Quarter, "3/4", "From before him, a little to a side."),
        (Side::Left, "Left", "His left side."),
        (Side::Right, "Right", "His right side."),
        (Side::Back, "Back", "From behind."),
        (Side::Above, "Above", "From above."),
    ];

    /// The camera's yaw and pitch; the soldiers face +z.
    fn angles(self) -> (f32, f32) {
        use std::f32::consts::{FRAC_PI_2, PI};
        match self {
            Side::Front => (PI, 0.05),
            Side::Quarter => (PI + 0.6, 0.15),
            Side::Left => (PI + FRAC_PI_2, 0.05),
            Side::Right => (PI - FRAC_PI_2, 0.05),
            Side::Back => (0.0, 0.05),
            Side::Above => (PI, 1.3),
        }
    }

    /// If the camera is on this side; one near the ground is kept somewhat above it, so its height may differ.
    fn is_at(self, yaw: f32, pitch: f32) -> bool {
        use std::f32::consts::{PI, TAU};
        let (y, p) = self.angles();
        ((yaw - y + PI).rem_euclid(TAU) - PI).abs() < 0.01 && (pitch - p).abs() < 0.3
    }
}

/// A view saved by the user: where the camera looks (metres), from which side, and how far off it is at the preview's usual field of view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SavedView {
    pub name: String,
    target: [f32; 3],
    yaw: f32,
    pitch: f32,
    away: f32,
}

/// A sphere to look at, metres: its middle and radius.
type Sphere = (Float3, f32);

/// What of a man standing with his head's joint at `head` and his feet at the height `feet` is looked at.
fn of_man(part: Part, head: Float3, feet: f32) -> Sphere {
    let tall = (head.y - feet).max(0.3);
    let at = |height: f32| Float3::new(head.x, feet + tall * height, head.z);
    match part {
        Part::Head => (at(1.05), tall * 0.14),
        Part::Upper => (at(0.82), tall * 0.36),
        Part::Feet => (at(0.14), tall * 0.22),
        Part::Whole | Part::Selected => (at(0.55), tall * 0.62),
    }
}

/// How far the camera is for a sphere to fill the picture's height.
fn away_for(radius: f32, fov_y: f32) -> f32 {
    radius.max(LEAST) / (fov_y * 0.5).sin().max(1e-3) / FILL
}

/// A row with a list of choices, each with its tip; the one clicked. Without one that holds now, the camera was moved by hand.
fn drop_down<T: Copy + PartialEq>(label: &str, tip: &str, choices: &[(T, &str, &str)], now: Option<T>) -> Option<T> {
    let r = styled::row(label, tip);
    gui::set_next_item_width(r.width);
    let shown = choices.iter().find(|c| Some(c.0) == now).map_or("Free", |c| c.1);
    if !gui::begin_combo(&format!("##unit{label}"), shown) {
        return None;
    }

    let mut pick = None;
    for (value, name, tip) in choices {
        if gui::selectable(name, Some(*value) == now, 0) {
            pick = Some(*value);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }
    }

    gui::end_combo();
    pick
}

impl UnitTool {
    /// The yaw, pitch and distance of the camera, and what it looks at.
    pub(super) fn orbit_of(e: &Editor) -> (f32, f32, f32, Float3) {
        let camera = e.viewport.camera();
        let d = camera.eye - camera.target;
        let away = d.x.hypot(d.y).hypot(d.z).max(1e-3);
        (d.x.atan2(-d.z), (d.y / away).clamp(-1.0, 1.0).asin(), away, camera.target)
    }

    /// What a part of what stands there spans (metres). `None`: it isn't there.
    fn part_at(&mut self, e: &Editor, part: Part) -> Option<Sphere> {
        let units = e.scene.game_units.max(1e-3);
        let around = |(lo, hi): (Float3, Float3)| {
            let d = (hi - lo) * (units * 0.5);
            ((lo + hi) * (units * 0.5), d.x.hypot(d.y).hypot(d.z))
        };
        if part == Part::Selected {
            return self.selected_span(e).map(around);
        }

        if self.ship.on {
            return self.ship.span.map(around);
        }

        // One in the middle of the first rank.
        let k = self.models.len().min(5) / 2;
        if part == Part::Whole {
            let mut span = Span::default();
            for (world, instance) in self.posed.iter().map(|p| (p.world, p.instance.clone())).collect::<Vec<_>>() {
                for p in instance.parts.iter() {
                    span.add(self.geometry_of(e, &p.model).as_deref(), p, &world, &instance.palette, &instance.bones);
                }
            }

            return span.bounds().map(around);
        }

        let model = self.models.get(k)?;
        // The man, or the mount when he is hidden.
        let (_, man) = model.skeletons(self.time).into_iter().find(|(mount, _)| self.draws(model, *mount, false))?;
        let head = Self::head_bone(&man.skeleton.bones).and_then(|b| man.points.get(b)).copied()?;
        let feet = man.points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        Some(of_man(part, head + self.place_of(k, 1.0), feet))
    }

    /// What the parts of the selected node span, as drawn (scene units).
    fn selected_span(&mut self, e: &Editor) -> Option<(Float3, Float3)> {
        let selected = self.selected.clone()?;
        if self.ship.on {
            return self.ship_node_span(e, &selected);
        }

        let mut span = Span::default();
        let posed = std::mem::take(&mut self.posed);
        for p in posed.iter().filter(|p| p.soldier == posed[0].soldier) {
            for (k, part) in p.instance.parts.iter().enumerate() {
                if self.node_of(p, k).is_some_and(|n| n.starts_with(&selected)) {
                    span.add(self.geometry_of(e, &part.model).as_deref(), part, &p.world, &p.instance.palette, &p.instance.bones);
                }
            }
        }

        self.posed = posed;
        span.bounds()
    }

    /// The camera on a part, from the side it is on. False: the part isn't there.
    pub(super) fn look_at(&mut self, e: &mut Editor, part: Part) -> bool {
        let Some((middle, radius)) = self.part_at(e, part) else { return false };
        let units = e.scene.game_units.max(1e-3);
        let (yaw, pitch, ..) = Self::orbit_of(e);
        let away = away_for(radius, e.viewport.camera().fov_y);
        let target = middle * (1.0 / units);
        e.viewport.controller().set_orbit(yaw, pitch, away / units, target);
        self.looked = Some((part, target));
        true
    }

    /// Asks for the camera on the selected part; with none, on all that stands there. What was just picked is put on first.
    pub(super) fn frame_selected(&mut self) {
        self.framing = FRAMES_TO_DRESS;
    }

    /// Per frame, once they are dressed and posed: what [`Self::frame_selected`] asked for.
    pub(super) fn frame_asked(&mut self, e: &mut Editor) {
        if self.framing == 0 {
            return;
        }

        self.framing -= 1;
        let part = if self.selected.as_ref().is_some_and(|p| !p.is_empty()) { Part::Selected } else { Part::Whole };
        if self.look_at(e, part) {
            self.framing = 0;
        } else if self.framing == 0 {
            e.status("the selected part isn't shown now", true);
        }
    }

    /// The camera on what it looks at, from a side.
    pub(super) fn look_from(e: &mut Editor, side: Side) {
        let (.., away, target) = Self::orbit_of(e);
        let (yaw, pitch) = side.angles();
        e.viewport.controller().set_orbit(yaw, pitch, away, target);
    }

    fn store_views(&mut self, e: &mut Editor, change: impl FnOnce(&mut Vec<SavedView>)) {
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| change(&mut s.views));
        self.settings = e.tool_settings(UNIT_TOOL_ID);
    }

    /// The camera saved under a name; a view of that name is replaced.
    pub(super) fn save_view(&mut self, e: &mut Editor, name: &str) {
        let units = e.scene.game_units.max(1e-3);
        let (yaw, pitch, away, target) = Self::orbit_of(e);
        let t = target * units;
        let away = away * units / preview::farther(e.viewport.camera().fov_y);
        let view = SavedView { name: name.to_owned(), target: [t.x, t.y, t.z], yaw, pitch, away };
        self.store_views(e, |views| match views.iter_mut().find(|v| v.name == view.name) {
            Some(old) => *old = view,
            None => views.push(view),
        });
    }

    pub(super) fn go_to_view(&self, e: &mut Editor, name: &str) -> bool {
        let Some(v) = self.settings.views.iter().find(|v| v.name == name) else { return false };
        let units = e.scene.game_units.max(1e-3);
        let away = v.away * preview::farther(e.viewport.camera().fov_y) / units;
        let target = Float3::new(v.target[0], v.target[1], v.target[2]) * (1.0 / units);
        e.viewport.controller().set_orbit(v.yaw, v.pitch, away, target);
        true
    }

    pub(super) fn forget_view(&mut self, e: &mut Editor, name: &str) {
        self.store_views(e, |views| views.retain(|v| v.name != name));
    }

    /// The tool's part of the viewport's camera chip.
    pub(super) fn draw_cameras(&mut self, e: &mut Editor) {
        gui::separator_text("Views of the unit");
        gui::dummy(gui::v2(WIDTH, 0.0));
        let (yaw, pitch, _, target) = Self::orbit_of(e);

        // Shown while the camera is still where the choice put it.
        let looked = self.looked.filter(|(_, at)| {
            let d = *at - target;
            d.x.hypot(d.y).hypot(d.z) * e.scene.game_units < 0.01
        });
        let parts: Vec<(Part, &str, &str)> = Part::ALL
            .into_iter()
            .filter(|(p, ..)| match p {
                Part::Whole => true,
                Part::Selected => self.selected.is_some(),
                _ => !self.ship.on,
            })
            .collect();
        if let Some(part) = drop_down("Look at", "What fills the picture; the camera stays on its side.", &parts, looked.map(|l| l.0))
            && !self.look_at(e, part)
        {
            e.status("nothing of that is shown", true);
        }

        let side = Side::ALL.iter().map(|s| s.0).find(|s| s.is_at(yaw, pitch));
        if let Some(side) = drop_down("From", "The side the camera is on; it keeps looking at the same.", &Side::ALL, side) {
            Self::look_from(e, side);
        }

        gui::separator_text("My views");
        let r = styled::row("View", "A view saved below, for any unit.");
        let picked = self.settings.views.iter().any(|v| v.name == self.view_picked);
        gui::set_next_item_width(r.width - gui::button_width(icons::TRASH_2) - gui::item_spacing().x);
        gui::begin_disabled(self.settings.views.is_empty());
        let none = if self.settings.views.is_empty() { "none saved yet" } else { "Pick a view" };
        let mut go = None;
        if gui::begin_combo("##unitviews", if picked { &self.view_picked } else { none }) {
            for (i, v) in self.settings.views.iter().enumerate() {
                if gui::selectable(&format!("{}##unitview{i}", v.name), v.name == self.view_picked, 0) {
                    go = Some(v.name.clone());
                }
            }

            gui::end_combo();
        }

        gui::end_disabled();
        gui::same_line();
        let forget = styled::icon_button_enabled(icons::TRASH_2, "unitforgetview", picked, "Forgets this view.");

        gui::set_next_item_width(WIDTH - gui::button_width(icons::SAVE) - gui::item_spacing().x);
        let enter = gui::input_text("##unitviewname", Some("name this view"), &mut self.view_name, 64, gui::INPUT_ENTER_RETURNS_TRUE);
        gui::same_line();
        let named = !self.view_name.trim().is_empty();
        let tip = "Saves where the camera is, for any unit; a view of that name is replaced.";
        let save = styled::icon_button_enabled(icons::SAVE, "unitsaveview", named, tip);
        if (save || enter) && named {
            let name = std::mem::take(&mut self.view_name);
            name.trim().clone_into(&mut self.view_picked);
            self.save_view(e, name.trim());
        }

        if let Some(name) = go {
            self.go_to_view(e, &name);
            self.view_picked = name;
        } else if forget {
            let name = std::mem::take(&mut self.view_picked);
            self.forget_view(e, &name);
        }
    }

    /// `unit_camera`: views by their labels, in turn, or `save`, `go` and `forget` with a name.
    pub(super) fn camera_command(&mut self, e: &mut Editor, args: &[String]) -> Result<String, String> {
        if let [what, name] = args
            && matches!(what.as_str(), "save" | "go" | "forget")
        {
            match what.as_str() {
                "save" => self.save_view(e, name),
                "forget" => self.forget_view(e, name),
                _ if self.go_to_view(e, name) => {}
                _ => return Err(format!("no view {name}")),
            }

            return Ok(self.settings.views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "));
        }

        for word in args {
            if let Some((part, ..)) = Part::ALL.iter().find(|p| p.1.eq_ignore_ascii_case(word)) {
                if !self.look_at(e, *part) {
                    return Err(format!("{word}: nothing of that is shown"));
                }
            } else if let Some((side, ..)) = Side::ALL.iter().find(|s| s.1.eq_ignore_ascii_case(word)) {
                Self::look_from(e, *side);
            } else {
                return Err(
                    "usage: unit_camera <whole|upper|head|feet|selected|front|3/4|left|right|back|above>... | save|go|forget <name>"
                        .to_owned(),
                );
            }
        }

        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mans_parts_are_where_he_has_them() {
        let head = Float3::new(1.0, 1.6, 0.0);
        let (top, reach) = of_man(Part::Head, head, 0.0);
        assert!(top.y > 1.6 && reach < 0.3 && top.x == 1.0);
        let (feet, reach) = of_man(Part::Feet, head, 0.0);
        assert!(feet.y - reach < 0.0 && feet.y + reach < 0.7);
        let (whole, reach) = of_man(Part::Whole, head, 0.0);
        assert!(whole.y - reach < 0.0 && whole.y + reach > 1.75);
    }

    #[test]
    fn a_side_is_known_whole_turns_away() {
        use std::f32::consts::{PI, TAU};
        assert!(Side::Front.is_at(-PI, 0.05) && Side::Back.is_at(TAU, 0.05) && !Side::Left.is_at(PI, 0.05));
        for (k, (side, ..)) in Side::ALL.iter().enumerate() {
            let (yaw, pitch) = side.angles();
            assert_eq!(Side::ALL.iter().position(|s| s.0.is_at(yaw, pitch)), Some(k));
            assert_eq!(Side::ALL.iter().position(|s| s.0.is_at(yaw, pitch + 0.1)), Some(k));
        }
    }

    #[test]
    fn a_narrower_lens_stands_farther_off() {
        assert!(away_for(1.0, 0.5) > away_for(1.0, 1.0));
        assert_eq!(away_for(0.0, 1.0), away_for(LEAST, 1.0));
    }
}
