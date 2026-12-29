//! Random rotation, scale and height of the buildings being placed (the Inspector's *Random placement*), for rocks and the like not to all
//! look the same. Each copy's are picked before it is placed, so the preview shows them and they can still be changed by hand;
//! once it is placed the next one's are picked.

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_editor_core::inspector::Inspector;
use wce_tile_editor::tile_document::{Draft, TileDocument};

use crate::settings::{PlaceRandom, SETTINGS_ID, TileSettings};
use crate::tool::{Placing, TileTool, document};
use crate::veg_brush::Random;

const BUILDING: &str = "BUILDING_INSTANCE";

/// Whether a building's scale does something: with the non-vanilla features (twdll's building scale), or exported as a prop.
fn takes_scale(e: &mut Editor, draft: &Draft) -> bool {
    let attr = |name: &str| draft.attrs.get(name).map(String::as_str);
    e.settings().non_vanilla_features()
        || wce_tile::export_as_prop::exports_as_prop(attr(wce_tile::export_as_prop::EXPORT_AS_PROP_ATTR), attr("capture_location"))
}

impl PlaceRandom {
    /// A turn in degrees, when it picks one.
    fn pick_yaw(&self, random: &mut Random) -> Option<f32> {
        self.rotation.then(|| random.unit() * 360.0)
    }

    /// A scale, when it picks one.
    fn pick_scale(&self, random: &mut Random) -> Option<f32> {
        let (lo, hi) = (self.scale_range.0.min(self.scale_range.1), self.scale_range.0.max(self.scale_range.1));
        self.scale.then(|| lo + random.unit() * (hi - lo))
    }

    /// The share of its height it is sunk by, when it picks one.
    fn pick_depth(&self, random: &mut Random) -> Option<f32> {
        let (lo, hi) = (self.height_range.0.min(self.height_range.1), self.height_range.0.max(self.height_range.1));
        self.height.then(|| lo + random.unit() * (hi - lo))
    }
}

impl TileTool {
    /// The settings, read the first time.
    pub(crate) fn place_random(&mut self, e: &Editor) -> PlaceRandom {
        *self.place_random.get_or_insert_with(|| e.tool_settings::<TileSettings>(SETTINGS_ID).place_random)
    }

    /// Changes the settings; the building being placed follows: what was turned on is picked, what was turned off goes back to its default.
    pub(crate) fn set_place_random(&mut self, e: &mut Editor, now: PlaceRandom) {
        let before = self.place_random(e);
        self.place_random = Some(now);
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.place_random = now);
        if !self.placing_building() {
            return;
        }

        if let Some(d) = &mut self.draft {
            if before.rotation && !now.rotation {
                d.yaw = 0.0;
            }

            if before.scale && !now.scale {
                d.attrs.remove("scale");
            }

            if before.height && !now.height {
                d.rise = 0.0;
            }
        }

        // Only what changed is picked again.
        let picks = PlaceRandom {
            rotation: now.rotation && !before.rotation,
            scale: now.scale && (!before.scale || now.scale_range != before.scale_range),
            height: now.height && (!before.height || now.height_range != before.height_range),
            ..now
        };
        self.pick_with(e, picks);
        self.keep_draft();
    }

    pub(crate) fn placing_building(&self) -> bool {
        matches!(self.placing, Some(Placing::Draft)) && self.draft.as_ref().is_some_and(|d| d.kind == BUILDING)
    }

    /// Picks the turn and the scale of the building placed next.
    pub(crate) fn pick_placing(&mut self, e: &mut Editor) {
        if self.placing_building() {
            let picks = self.place_random(e);
            self.pick_with(e, picks);
        }
    }

    fn pick_with(&mut self, e: &mut Editor, picks: PlaceRandom) {
        let Some(mut draft) = self.draft.take() else { return };
        if self.randomize(e, picks, &mut draft) {
            // Held with Alt: from its new turn and scale.
            self.alt_turn = None;
            if let Some(r) = &mut self.raising {
                r.start_again(draft.rise);
            }
        }

        self.draft = Some(draft);
    }

    /// Turns, scales and sinks a building's draft at random as the settings say; whether it changed.
    fn randomize(&mut self, e: &mut Editor, picks: PlaceRandom, draft: &mut Draft) -> bool {
        let yaw = picks.pick_yaw(&mut self.random);
        let scale = if takes_scale(e, draft) { picks.pick_scale(&mut self.random) } else { None };
        if let Some(yaw) = yaw {
            draft.yaw = yaw;
        }

        if let (Some(scale), Some(d)) = (scale, document(e)) {
            d.set_draft_scale(draft, [scale; 3]);
        }

        // By a share of its height as it is placed, so that a small one does not go under.
        let depth = picks.pick_depth(&mut self.random);
        if let Some(depth) = depth {
            let scaled = takes_scale(e, draft);
            let high = document(e).map_or(0.0, |d| {
                let scale = d.draft_scale(draft).filter(|_| scaled).map_or(1.0, |s| s[1].abs());
                d.tile().building_height(&draft.key).unwrap_or(0.0) * scale
            });
            draft.rise = (-depth * high * 100.0).round() / 100.0;
        }

        yaw.is_some() || scale.is_some() || depth.is_some()
    }

    /// A new building's text, as the settings turn and scale it, and its height over the ground (one dropped from the list).
    pub(crate) fn random_building_text(&mut self, e: &mut Editor, key: &str) -> Option<(Vec<u8>, f32)> {
        let mut draft = Draft::new(BUILDING, key);
        let picks = self.place_random(e);
        self.randomize(e, picks, &mut draft);
        document(e).and_then(|d: &mut TileDocument| d.draft_text(&draft)).map(|t| (t, draft.rise))
    }

    /// The Inspector's rows, while a building is placed.
    pub(crate) fn inspect_place_random(&mut self, e: &mut Editor, ins: &mut dyn Inspector) {
        if !self.placing_building() {
            return;
        }

        let mut now = self.place_random(e);
        let before = now;
        ins.section("Random placement");
        ins.hint("Each building placed is turned at random (also one dropped from the list). The preview shows the next one's turn.");
        ins.edit_bool("wce_random_rotation", "Random rotation", &mut now.rotation);
        if self.draft.as_ref().is_some_and(|d| takes_scale(e, d)) {
            ins.hint("Each building placed gets a scale at random between two. The mod packs must bring twdll's building scale.");
            ins.edit_bool("wce_random_scale", "Random scale", &mut now.scale);
            if now.scale {
                crate::biomes_panel::size_row(
                    "place_random_scale",
                    "Scales",
                    "The scales a building gets, smallest to largest (times the model's)",
                    &mut now.scale_range,
                );
            }
        } else {
            gui::text_disabled("Random scale: needs the non-vanilla features");
            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "The game scales no building by itself: turn on the non-vanilla features in the settings (twdll's building scale).",
                );
            }
        }

        ins.hint("Each building placed is sunk into the ground at random, by a share of its height: 0 as placed, 0.5 half buried.");
        ins.edit_bool("wce_random_height", "Random height", &mut now.height);
        if now.height {
            crate::biomes_panel::depth_row(
                "place_random_height",
                "Depths",
                "The shares of its height a building is sunk by, least to most",
                &mut now.height_range,
            );
        }

        if now != before {
            self.set_place_random(e, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_only_what_is_on_and_within_the_range() {
        let mut random = Random::new();
        let off = PlaceRandom::default();
        assert_eq!((off.pick_yaw(&mut random), off.pick_scale(&mut random)), (None, None), "off by default");
        assert_eq!(off.pick_depth(&mut random), None);
        // A range the wrong way round counts as well.
        let on = PlaceRandom { rotation: true, scale: true, scale_range: (1.5, 0.5), height: true, height_range: (0.6, 0.2) };
        assert!((0..200).all(|_| (0.2..=0.6).contains(&on.pick_depth(&mut random).unwrap())));
        let picks = (0..200).map(|_| (on.pick_yaw(&mut random).unwrap(), on.pick_scale(&mut random).unwrap())).collect::<Vec<_>>();
        assert!(picks.iter().all(|&(y, s)| (0.0..360.0).contains(&y) && (0.5..=1.5).contains(&s)));
        assert!(picks.iter().any(|p| p.0 > 270.0) && picks.iter().any(|p| p.0 < 90.0), "all the way round");
        assert!(picks.iter().any(|p| p.1 > 1.25) && picks.iter().any(|p| p.1 < 0.75), "the whole range");
    }
}
