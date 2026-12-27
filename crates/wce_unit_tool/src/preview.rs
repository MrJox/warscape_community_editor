//! The viewport's Preview chip: whom the open definition is shown on (the unit and its faction), how many men stand there and who they are,
//! and what is shown of the selected part. What they play, their skeleton, the LOD and the light have chips of their own beside it.

use wce_editor::chips::{begin_chip_popup, chip, end_chip_popup};
use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, item_picker_of};
use wce_editor::{gui, icons, styled, theme};
use wce_foundation::math::Float3;
use wce_render::unit_assembly::Pins;
use wce_render::unit_catalog::variant_path;

use super::{UnitTool, file_name};

/// The most men shown.
pub(super) const MOST_MEN: u64 = 16;

/// The popup's fields.
const WIDTH: f32 = 340.0;

/// Between two men, metres: on foot, and riding.
const GAP: f32 = 1.1;
const RIDING_GAP: f32 = 2.2;

/// How far the camera is from one man, metres.
const ONE_MAN: f32 = 4.5;

/// What a man and what he holds or rides reach around the spot he stands on, metres: to a side, and up.
const REACH: f32 = 2.5;
const TALL: f32 = 4.0;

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

/// The men side by side in a rank: a few in one, more in ranks behind.
fn per_rank(men: usize) -> usize {
    if men <= 5 { men.max(1) } else { (men as f32 * 2.0).sqrt().ceil() as usize }
}

/// Where man `k` of `men` stands (x, z), in gaps: the ranks centred, each behind the one before and seen between its men.
fn stand(k: usize, men: usize) -> (f32, f32) {
    let across = per_rank(men);
    let (rank, file) = (k / across, k % across);
    let there = across.min(men - rank * across);
    let aside = if rank % 2 == 1 && there == across { 0.5 } else { 0.0 };
    (file as f32 - (there as f32 - 1.0) * 0.5 + aside, -1.4 * rank as f32)
}

impl UnitTool {
    fn gap(&self) -> f32 {
        if self.models.first().is_some_and(|m| m.mount.is_some()) { RIDING_GAP } else { GAP }
    }

    /// Where soldier `k` stands (the scene's x and z).
    pub(super) fn place_of(&self, k: usize, units: f32) -> Float3 {
        let (x, z) = stand(k, self.models.len().max(1));
        Float3::new(x, 0.0, z) * (self.gap() / units)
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
        let (wide, deep) = ((per_rank(men) - 1) as f32 * self.gap(), (ranks - 1.0) * 1.4 * self.gap());
        let camera = e.viewport.camera();
        let d = camera.eye - camera.target;
        let away = d.x.hypot(d.y).hypot(d.z).max(1e-3);
        let (yaw, pitch) = (d.x.atan2(-d.z), (d.y / away).clamp(-1.0, 1.0).asin());
        let target = Float3::new(0.0, 1.0, -deep * 0.5) * (1.0 / units);
        e.viewport.controller().set_orbit(yaw, pitch, (ONE_MAN + wide * 0.8 + deep * 0.6) / units, target);
    }

    /// The near plane kept in front of what is looked at: the game's battle camera has it 1 m from the eye on this stage, which cuts into a man seen from
    /// closer. From a few metres off it is the game's.
    pub(super) fn come_close(&self, e: &mut Editor) {
        let units = e.scene.game_units.max(1e-3);
        let span = if self.ship.on {
            self.ship.span
        } else {
            let (side, up) = (REACH / units, TALL / units);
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
        } else {
            format!("{}, {}", self.unit_name(&self.unit), self.faction_name(&self.faction))
        };
        let how = if self.worn_how.is_empty() || self.ship.on { String::new() } else { format!("\nThe file: {}", self.worn_how) };
        let changed = self.isolate || self.men > 1 || self.pinned() > 0;
        if chip(changed, icons::USERS, "unitpreview", &format!("Shown on {whom}{how}\nClick: another unit or faction, more men")) {
            gui::open_popup("unitchippreview");
        }

        if !begin_chip_popup("unitchippreview") {
            return;
        }

        gui::text_disabled("shown on");
        gui::dummy(gui::v2(WIDTH, 0.0));
        if self.ship.on {
            self.preview_ship(e);
        } else {
            self.preview_unit(e);
            self.preview_men();
        }

        self.preview_selection();
        end_chip_popup();
    }

    fn pinned(&self) -> usize {
        self.pins.slots.len() + self.pins.tints.len() + self.pins.decals.len()
    }

    fn preview_ship(&mut self, e: &mut Editor) {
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

    fn preview_unit(&mut self, e: &mut Editor) {
        let Some(c) = self.catalog.clone() else {
            gui::text_disabled("Reading the units...");
            return;
        };
        let path = self.preview_path.clone();
        let (unit, faction) = (self.unit.clone(), self.faction.clone());
        let r = styled::row("Unit", "Who wears the definition: gives the skeleton, the animations, the mount and the size.");
        let shown = self.unit_name(&unit);
        let names = self.names.clone();
        let named = |key: &str, of: &std::collections::HashMap<String, String>| Item {
            key: key.to_owned(),
            name: of.get(key).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| key.to_owned()),
        };

        // Those that wear it first, then the rest by name.
        let items = || {
            let mut own: Vec<Item> = vec![];
            let mut rest: Vec<Item> = vec![];
            let wear: std::collections::HashSet<&str> =
                c.entries.iter().filter(|u| variant_path(&u.variant) == path).map(|u| u.unit.as_str()).collect();
            for u in c.units() {
                if wear.contains(u) { &mut own } else { &mut rest }.push(named(u, &names.units));
            }

            own.sort_by_cached_key(|i| i.name.to_lowercase());
            rest.sort_by_cached_key(|i| i.name.to_lowercase());
            own.extend(rest);
            own.into()
        };
        if let Some(u) = item_picker_of(&mut self.preview_filters, "preview_unit", &shown, items, r.width) {
            self.set_preview(e, &path, u, faction.clone());
        }

        let r = styled::row("Faction", "Whose colours they wear, and which of the unit's looks when it has several.");
        let shown = self.faction_name(&faction);
        let items = || {
            let mut items: Vec<Item> = c.colours.keys().map(|k| named(k, &names.factions)).collect();
            items.sort_by_cached_key(|i| i.name.to_lowercase());
            items.into()
        };
        if let Some(f) = item_picker_of(&mut self.preview_filters, "preview_faction", &shown, items, r.width) {
            let unit = self.unit.clone();
            self.set_preview(e, &path, unit, f);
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
        gui::checkbox("Only the selected part", &mut self.isolate);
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
