//! The viewport's Preview chip: all of how the unit is shown. What the men play, how many stand there and who they are, their mount, the
//! field of view, the LOD, the sun, the ground or sea, and what is shown of the selected part.

use wce_editor::chips::{begin_chip_popup, chip, end_chip_popup};
use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, item_picker_of};
use wce_editor::{gui, icons, styled, theme};
use wce_editor_core::camera_controller::CameraMode;
use wce_foundation::math::Float3;
use wce_render::unit_animation::{UnitInstance, UnitModel};
use wce_render::unit_assembly::Pins;

use super::{UNIT_TOOL_ID, UnitSettings, UnitTool, file_name};

/// The most men shown.
pub(super) const MOST_MEN: u64 = 16;

/// The popup's fields.
pub(super) const WIDTH: f32 = 380.0;

/// Between two men, metres, where the tables have no spacing.
const GAP: f32 = 1.1;

/// How far the camera is from one man, metres, at the default field of view: a man or a rider, up to this high or long.
pub(super) const ONE_MAN: f32 = 2.9;
const MAN_SIZE: f32 = 2.4;

/// What a man and what he holds or rides reach around the spot he stands on, metres: to a side, and up.
const REACH: f32 = 2.5;
const TALL: f32 = 4.0;

/// The preview's field of view, vertical, degrees: what the Assembly Kit's Variant Editor starts with (docs/re/variant_editor.md), and the
/// least and the most.
const FOV: f32 = 60.0;
const FOVS: (f32, f32) = (10.0, 120.0);

/// The nearest the near plane comes, metres.
const NEAREST: f32 = 0.05;

/// The near plane for an eye `away` from what is looked at (both in the scene's units): nothing of it is cut, and as far as that allows.
fn near_for(away: f32, units: f32) -> f32 {
    (away * 0.25).max(NEAREST / units)
}

/// How far a point is from a box; 0 inside it.
fn distance_to(p: Float3, (lo, hi): (Float3, Float3)) -> f32 {
    let out = |v: f32, lo: f32, hi: f32| (lo - v).max(v - hi).max(0.0);
    out(p.x, lo.x, hi.x).hypot(out(p.y, lo.y, hi.y)).hypot(out(p.z, lo.z, hi.z))
}

/// How many times as far the camera is for as much in the picture as at the default field of view.
pub(super) fn farther(fov_y: f32) -> f32 {
    (FOV.to_radians() * 0.5).tan() / (fov_y * 0.5).tan().max(1e-3)
}

/// The orbit camera as a change of the field of view found it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lens {
    /// Degrees.
    fov: f32,
    yaw: f32,
    pitch: f32,
    away: f32,
    target: Float3,
}

impl Lens {
    /// How far the camera is at another field of view for what it looks at to keep its size.
    fn away_at(&self, fov: f32) -> f32 {
        self.away * farther(fov.to_radians()) / farther(self.fov.to_radians())
    }
}

/// The men side by side in a rank: a few in one, more in ranks behind.
fn per_rank(men: usize) -> usize {
    if men <= 5 { men.max(1) } else { (men as f32 * 2.0).sqrt().ceil() as usize }
}

/// Where man `k` of `men` stands (x, z), in files and ranks: the ranks centred, each behind the one before and seen between its men.
fn stand(k: usize, men: usize) -> (f32, f32) {
    let across = per_rank(men);
    let (rank, file) = (k / across, k % across);
    let there = across.min(men - rank * across);
    let aside = if rank % 2 == 1 && there == across { 0.5 } else { 0.0 };
    (file as f32 - (there as f32 - 1.0) * 0.5 + aside, -(rank as f32))
}

impl UnitTool {
    /// Between two men side by side, and between two ranks, metres: the unit's own in close formation (`unit_spacings`); what no unit wears
    /// stands clear of the next by its size.
    pub(super) fn gap(&self) -> [f32; 2] {
        if self.models.first().is_some_and(|m| m.alone) {
            let [wide, _, long] = self.size;
            return [(wide * 1.6).max(GAP), (long * 1.4).max(GAP)];
        }

        let own = self.catalog.as_ref().and_then(|c| c.land_units.get(&self.unit)).map_or([0.0; 2], |l| l.spacing);
        own.map(|v| if v > 0.01 { v } else { GAP })
    }

    /// How many times a man's size one of those shown is: a Mûmak is seen from farther.
    fn grown(&self) -> f32 {
        (self.size[1].max(self.size[2]) / MAN_SIZE).max(1.0)
    }

    /// Other men were loaded: how big they are; the camera goes back or near when that is another size.
    pub(super) fn measure_men(&mut self) {
        let was = self.grown();
        let points = self.models.first().map(|m| m.skeletons(0.0)).unwrap_or_default().into_iter().flat_map(|(_, s)| s.points);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in points {
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
            }
        }

        // Its height is over the ground.
        self.size = if lo[0] <= hi[0] { [hi[0] - lo[0], hi[1], hi[2] - lo[2]] } else { [0.0; 3] };
        self.reframe |= (self.grown() / was - 1.0).abs() > 0.05;
    }

    /// Where soldier `k` stands (the scene's x and z).
    pub(super) fn place_of(&self, k: usize, units: f32) -> Float3 {
        let (x, z) = stand(k, self.models.len().max(1));
        let [across, deep] = self.gap();
        Float3::new(x * across, 0.0, z * deep) * (1.0 / units)
    }

    pub(super) fn set_men(&mut self, men: u64) {
        let men = men.clamp(1, MOST_MEN);
        if men != self.men {
            self.men = men;
            self.reframe = true;
        }
    }

    /// Other men: none of those shown now.
    pub(super) fn shuffle(&mut self) {
        self.seed = self.seed.wrapping_add(self.men);
    }

    /// Once the men asked for stand there: the camera back, or near, so that they all are in the picture; it keeps its direction.
    pub(super) fn frame_men(&mut self, e: &mut Editor) {
        if !self.reframe || self.models_for.as_ref().is_none_or(|w| w.count != self.men) {
            return;
        }

        self.reframe = false;
        let units = e.scene.game_units.max(1e-3);
        let men = self.models.len().max(1);
        let ranks = men.div_ceil(per_rank(men)) as f32;
        let (wide, deep) = ((per_rank(men) - 1) as f32 * self.gap()[0], (ranks - 1.0) * self.gap()[1]);
        let camera = e.viewport.camera();
        let d = camera.eye - camera.target;
        let away = d.x.hypot(d.y).hypot(d.z).max(1e-3);
        let (yaw, pitch) = (d.x.atan2(-d.z), (d.y / away).clamp(-1.0, 1.0).asin());
        let target = Float3::new(0.0, self.grown(), -deep * 0.5) * (1.0 / units);
        e.viewport.controller().set_orbit(
            yaw,
            pitch,
            (ONE_MAN * self.grown() + wide * 0.8 + deep * 0.6) * farther(camera.fov_y) / units,
            target,
        );
    }

    /// The near plane kept in front of what is looked at: the game's battle camera has it 1 m from the eye on this stage, which cuts into a man seen from
    /// closer. From a few metres off it is the game's.
    pub(super) fn come_close(&self, e: &mut Editor) {
        let units = e.scene.game_units.max(1e-3);
        let span = if self.ship.on {
            self.ship.span
        } else {
            let grown = self.grown();
            let (side, up) = (REACH * grown / units, TALL * grown / units);
            (0..self.models.len()).map(|k| self.place_of(k, units)).fold(None, |s: Option<(Float3, Float3)>, p| {
                let (lo, hi) = (p - Float3::new(side, 0.0, side), p + Float3::new(side, up, side));
                Some(s.map_or((lo, hi), |(a, b)| {
                    (Float3::new(a.x.min(lo.x), 0.0, a.z.min(lo.z)), Float3::new(b.x.max(hi.x), up, b.z.max(hi.z)))
                }))
            })
        };
        let near = span.map(|s| near_for(distance_to(e.viewport.camera().eye, s), units));
        e.viewport.set_close_up(near);
    }

    pub(super) fn preview_chip(&mut self, e: &mut Editor) {
        let whom = if self.ship.on {
            self.ship.unit.clone().unwrap_or_else(|| "its pieces alone".to_owned())
        } else if self.models.first().is_some_and(|m| m.alone) {
            format!("its own skeleton, {}", self.skeleton())
        } else {
            format!("{}, {}", self.unit_name(&self.unit), self.faction_name(&self.faction))
        };
        let mut how = if self.worn_how.is_empty() || self.ship.on { String::new() } else { format!("\nThe file: {}", self.worn_how) };
        let entry = self.catalog.as_ref().and_then(|c| c.entry(&self.unit, &self.faction));
        if let Some(beside) = entry.and_then(|u| u.man.as_ref()).map(|m| &m.beside).filter(|b| !b.is_empty()) {
            how.push_str(&format!("\nWith {beside}, not shown"));
        }
        let changed = self.men > 1 || self.pinned() > 0 || self.hide_mount || self.hide_rider || self.settings.fov.is_some();
        let changed = changed
            || self.settings.lod.is_some()
            || self.settings.no_ground
            || self.sun_moved()
            || (self.ship.on && self.view.wind.is_some());
        let changed = changed || (self.settings.skeleton && !self.ship.on);
        let tip = format!("Shown on {whom}{how}\nClick: men, skeleton, field of view, LOD, sun, ground");
        if chip(changed, icons::USERS, "unitpreview", &tip) {
            gui::open_popup("unitchippreview");
        }

        if !begin_chip_popup("unitchippreview") {
            return;
        }

        gui::text_disabled("preview");
        gui::dummy(gui::v2(WIDTH, 0.0));
        if self.ship.on {
            self.preview_ship(e);
        } else {
            self.preview_men();
            self.preview_mount();
            self.preview_skeleton(e);
        }

        gui::separator();
        self.preview_lens(e);
        self.preview_lod(e);
        self.preview_sun();
        self.preview_ground(e);
        self.preview_motion(e);
        self.preview_selection();
        end_chip_popup();
    }

    fn pinned(&self) -> usize {
        let p = &self.pins;
        p.slots.len() + p.tints.len() + p.decals.len() + p.tints_in.len() + p.decals_in.len()
    }

    fn preview_ship(&mut self, e: &mut Editor) {
        if !self.ship.afloat {
            gui::text_disabled("A ship's part, on its own");
            return;
        }

        let Some(c) = self.catalog.clone() else { return };
        let none = "None: the pieces alone";
        let r = styled::row("Ship of", "The naval unit whose oars and weapons are on it.");
        let shown = self.ship.unit.clone().unwrap_or_else(|| none.to_owned());
        let items = || {
            let units = c.naval().into_iter().map(|u| Item { key: u.to_owned(), name: u.to_owned() });
            std::iter::once(Item { key: String::new(), name: none.to_owned() }).chain(units).collect()
        };
        if let Some(unit) = item_picker_of(&mut self.preview_filters, "ship_unit", &shown, items, r.width) {
            self.set_ship_unit(e, (!unit.is_empty()).then_some(unit));
        }

        if let Some(host) = &self.ship.host {
            gui::text_disabled(&format!("A part, shown on {}", file_name(host)));
        } else if self.ship.guessed {
            gui::text_disabled("No unit has this file: the ship named most like it");
        }
    }

    fn preview_ground(&mut self, e: &mut Editor) {
        if self.ship.on && !self.ship.afloat {
            return;
        }

        let mut shown = !self.settings.no_ground;
        if gui::checkbox(if self.ship.on { "Sea" } else { "Ground" }, &mut shown) {
            self.show_ground(e, shown);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(if self.ship.on { "The sea, at the ship's waterline." } else { "The ground the men stand on." });
        }
    }

    /// A ship's motion, and its oars' while it moves.
    fn preview_motion(&mut self, e: &mut Editor) {
        if !self.ship.on || !self.ship_can_move() {
            return;
        }

        let (mut moving, mut rowing) = (!self.settings.ship_still, !self.settings.oars_still);
        let mut changed = gui::checkbox("Motion", &mut moving);
        if gui::is_item_hovered() {
            gui::set_tooltip("The ship rides the waves, its sails, ropes and flags in the wind; off: all held still.");
        }

        if self.ship_has_oars() {
            gui::same_line();
            gui::begin_disabled(!moving);
            changed |= gui::checkbox("Oars", &mut rowing);
            gui::end_disabled();
            if gui::is_item_hovered() {
                gui::set_tooltip("The oars row; off: they are held still.");
            }
        }

        if changed {
            self.move_ships(e, moving, rowing);
        }

        self.preview_wind(moving);
    }

    /// Where the wind in the sails comes from.
    fn preview_wind(&mut self, moving: bool) {
        gui::begin_disabled(!moving);
        let tip = "Where the wind in the sails comes from, for this preview only: they do as on a ship of the game that heads so to it. Against the bow they hang.";
        let r = styled::row("Wind from", tip);
        gui::set_next_item_width(r.width - gui::button_width(icons::UNDO_2) - gui::item_spacing().x);
        let mut from = self.wind_from();
        if gui::slider_float("##unitwindfrom", &mut from, 0.0, 359.9, "%.0f\u{b0}") {
            self.view.wind = Some(from);
        }

        gui::same_line();
        if styled::icon_button_enabled(icons::UNDO_2, "unitwindback", moving && self.view.wind.is_some(), "The game's: from astern.") {
            self.view.wind = None;
        }

        gui::end_disabled();
    }

    /// The preview's field of view, in place of the battle camera's.
    fn preview_lens(&mut self, e: &mut Editor) {
        let tip = "How wide the camera sees: what it looks at keeps its size, what is around it widens or narrows. The Assembly Kit's Variant Editor starts at 60\u{b0}, the game's battle camera has 65\u{b0}.";
        let r = styled::row("Field of view", tip);
        let reset = gui::button_width(icons::UNDO_2);
        gui::set_next_item_width(r.width - reset - gui::item_spacing().x);
        let mut fov = self.fov();
        let from = self.lens_now(e);
        let moved = gui::slider_float("##preview_fov", &mut fov, FOVS.0, FOVS.1, "%.0f\u{b0}");
        if gui::is_item_activated() {
            self.lens_from = Some(from);
        }

        if moved {
            self.settings.fov = Some(fov.round());
            self.widen(e, self.lens_from.unwrap_or(from));
        }

        let done = gui::is_item_deactivated_after_edit();
        gui::same_line();
        gui::begin_disabled(self.settings.fov.is_none());
        let back = styled::icon_button(icons::UNDO_2, "preview_fov_back", "The Variant Editor's 60\u{b0} again.");
        gui::end_disabled();
        if done || back {
            let fov = self.settings.fov.filter(|_| !back);
            self.set_fov(e, fov);
        }
    }

    /// Degrees.
    pub(super) fn fov(&self) -> f32 {
        self.settings.fov.unwrap_or(FOV).clamp(FOVS.0, FOVS.1)
    }

    /// `None`: the Variant Editor's.
    pub(super) fn set_fov(&mut self, e: &mut Editor, fov: Option<f32>) {
        let fov = fov.filter(|f| *f != FOV);
        let from = self.lens_now(e);
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| s.fov = fov);
        self.settings = e.tool_settings(UNIT_TOOL_ID);
        if self.fov() != from.fov {
            self.widen(e, from);
        }
    }

    fn lens_now(&self, e: &Editor) -> Lens {
        let (yaw, pitch, away, target) = Self::orbit_of(e);
        Lens { fov: self.fov(), yaw, pitch, away, target }
    }

    /// The field of view put on the camera. An orbit camera goes nearer or farther with it, so that what it looks at keeps its size and only
    /// the perspective changes: from where it stands, a narrower lens would be a zoom. The other cameras look at nothing in particular and
    /// stay where they are.
    fn widen(&mut self, e: &mut Editor, from: Lens) {
        let fov = self.fov();
        e.viewport.set_fov(Some(fov.to_radians()));
        if e.viewport.mode() == CameraMode::Orbit {
            e.viewport.controller().set_orbit(from.yaw, from.pitch, from.away_at(fov), from.target);
        }
    }

    /// Whether a figure of a soldier is drawn, or what it holds (`held`): a mount only under a man who rides it in what he plays, and not
    /// when it is hidden. What wears the open definition always is: over a mount's, the man can be hidden, with the men it carries (a
    /// howdah's are props of the mount's clip).
    pub(super) fn draws(&self, model: &UnitModel, mount: bool, held: bool) -> bool {
        if self.dressed_mount {
            return !self.hide_rider || (mount && !held);
        }

        !mount || (model.plays_mounted() && !self.hide_mount)
    }

    /// [`Self::draws`] for what the model has in the scene.
    pub(super) fn draws_instance(&self, model: &UnitModel, instance: &UnitInstance) -> bool {
        self.draws(model, instance.mount, instance.sources.iter().all(Option::is_none))
    }

    /// The switch of the rider over a mount's definition, or of the mount under a man's: that one only while what they play has them ride.
    fn preview_mount(&mut self) {
        if self.dressed_mount {
            let mut shown = !self.hide_rider;
            if gui::checkbox("Rider", &mut shown) {
                self.hide_rider = !shown;
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The men on the mount; hidden, it moves as it does under them.");
            }

            return;
        }

        if !self.models.first().is_some_and(UnitModel::plays_mounted) {
            return;
        }

        let mut shown = !self.hide_mount;
        if gui::checkbox("Mount", &mut shown) {
            self.hide_mount = !shown;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("The mount under the men; hidden, they keep riding without it.");
        }
    }

    fn preview_men(&mut self) {
        let r = styled::row("Men", "How many stand there, each as the game might make him: other heads, helmets and colours.");
        let shuffle = gui::button_width(icons::SHUFFLE);
        gui::set_next_item_width(r.width - shuffle - gui::item_spacing().x);
        let mut men = i32::try_from(self.men).unwrap_or(1);
        if gui::slider_int("##preview_men", &mut men, 1, MOST_MEN as i32) {
            self.set_men(u64::try_from(men).unwrap_or(1));
        }

        gui::same_line();
        if styled::icon_button(icons::SHUFFLE, "preview_shuffle", "Other men.") {
            self.shuffle();
        }
    }

    fn preview_selection(&mut self) {
        gui::separator();
        gui::checkbox("Always wear the selected part", &mut self.show_selection);
        if gui::is_item_hovered() {
            gui::set_tooltip("Every man wears what is selected in the Structure panel, instead of one of its alternatives.");
        }

        let pinned = self.pinned();
        if pinned > 0 && gui::button(&format!("{}  Let go of {pinned} pinned", icons::PIN_OFF)) {
            self.pins = Pins::default();
        }

        if pinned > 0 && gui::is_item_hovered() {
            gui::set_tooltip("The slots, tints and decals held in the Inspector are picked for each man again.");
        }
    }

    /// What has to be known of the preview, said under the chips: that it is still being read, or that nobody wears the file.
    pub(super) fn preview_notes(&self) -> Vec<(String, [f32; 4])> {
        let mut said = vec![];
        if !self.status.is_empty() {
            said.push((self.status.clone(), theme::text()));
        } else if !self.ship.on && self.worn_how.starts_with("alone") {
            said.push(("shown alone: this unit doesn't wear the file".to_owned(), theme::text()));
        }

        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_looked_at_keeps_its_size_at_any_field_of_view() {
        let from = Lens { fov: 60.0, yaw: 0.0, pitch: 0.0, away: 2.0, target: Float3::new(0.0, 0.0, 0.0) };
        let shown = |fov: f32| from.away_at(fov) * (fov.to_radians() * 0.5).tan();
        for fov in [FOVS.0, 35.0, 60.0, 90.0, FOVS.1] {
            assert!((shown(fov) - shown(60.0)).abs() < 1e-4, "{fov}");
        }

        assert_eq!(from.away_at(60.0), 2.0);
    }

    #[test]
    fn a_few_men_stand_in_one_rank_and_many_in_ranks_apart() {
        assert_eq!(stand(0, 1), (0.0, 0.0));
        assert_eq!([0, 1, 2].map(|k| stand(k, 3)), [(-1.0, 0.0), (0.0, 0.0), (1.0, 0.0)]);
        for men in 1..=MOST_MEN as usize {
            let places: Vec<(f32, f32)> = (0..men).map(|k| stand(k, men)).collect();
            for (i, a) in places.iter().enumerate() {
                assert!(places[..i].iter().all(|b| (a.0 - b.0).hypot(a.1 - b.1) >= 1.0), "{men} men: two in one place");
            }
        }

        assert_eq!((per_rank(16), per_rank(6)), (6, 4));
    }

    #[test]
    fn the_near_plane_is_always_before_what_is_looked_at() {
        let span = (Float3::new(-1.0, 0.0, -1.0), Float3::new(1.0, 2.0, 1.0));
        assert_eq!(distance_to(Float3::new(0.5, 1.0, 0.0), span), 0.0);
        assert_eq!(distance_to(Float3::new(4.0, 6.0, 0.0), span), 5.0);
        assert_eq!(near_for(0.0, 2.0), NEAREST / 2.0);
        for away in [0.1, 1.0, 3.0, 50.0_f32] {
            assert!(near_for(away, 2.0) < away);
        }
    }
}
