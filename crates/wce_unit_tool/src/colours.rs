//! The viewport's Colours chip: the faction whose colours the soldiers wear, and the unit's own colours in their place
//! (`unit_variants_colours`), edited there. A change shows on the soldiers at once and is written to the project's table when the picker is
//! let go. Most units have one row for any faction: they are shown in a real one's colours, the last picked or the game's default.

use wce_editor::chips::{begin_chip_popup, chip, end_chip_popup};
use wce_editor::editor::Editor;
use wce_editor::pickers::{Item, item_picker_of};
use wce_editor::{gui, icons, styled};
use wce_render::unit_catalog::{NO_COLOURS, UnitCatalog, colour_group};

use super::{LooksEdit, UNIT_TOOL_ID, UnitSettings, UnitTool, colours_key, default_unit};

const WIDTH: f32 = 320.0;

/// The colours shown: primary, secondary and tertiary as the tables have them (sRGB, 0..1).
#[derive(Clone, Debug, Default)]
pub(super) struct Colours {
    /// They are the unit's own.
    own: bool,
    rgb: [[f32; 3]; 3],

    /// Being changed: not in the tables yet.
    editing: bool,
}

/// The colour spaces of the tables and of what the shaders multiply (`UnitCatalog::colours`).
fn to_srgb(linear: f32) -> f32 {
    if linear <= 0.003_130_8 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
}

fn to_linear(srgb: f32) -> f32 {
    if srgb <= 0.040_45 { srgb / 12.92 } else { ((srgb + 0.055) / 1.055).powf(2.4) }
}

/// A faction for a unit that is any faction's: the game's default, else the first that has colours.
pub(super) fn usual_faction(c: &UnitCatalog, game: &str) -> String {
    let default = default_unit(game).1;
    if c.colours.contains_key(default) {
        return default.to_owned();
    }

    c.colours.iter().filter(|(_, colours)| **colours != NO_COLOURS).map(|(f, _)| f).min().cloned().unwrap_or_default()
}

impl UnitTool {
    /// A unit opened as any faction's gets a real one.
    pub(super) fn settle_faction(&mut self, e: &Editor) {
        if !self.faction.is_empty() {
            return;
        }

        if let Some(c) = &self.catalog {
            let last = Some(&self.settings.faction).filter(|f| c.colours.contains_key(*f)).cloned();
            self.faction = last.unwrap_or_else(|| usual_faction(c, e.game().key));
        }
    }

    pub(super) fn set_faction(&mut self, e: &mut Editor, faction: &str) {
        faction.clone_into(&mut self.faction);
        self.colours.editing = false;
        let (path, unit) = (self.preview_path.clone(), self.unit.clone());
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| {
            faction.clone_into(&mut s.faction);
            s.preview.insert(path, (unit, faction.to_owned()));
        });
        self.settings = e.tool_settings(UNIT_TOOL_ID);
    }

    /// Per frame: the colours of the tables, or those being changed on the soldiers, written once the picker is let go.
    pub(super) fn update_colours(&mut self, e: &mut Editor) {
        if !self.colours.editing {
            // While the tables are read again what was written stays shown.
            let Some(c) = &self.catalog else { return };
            let shown = if self.ship.on { None } else { c.entry(&self.unit, &self.faction) };
            let own = |u: &str, f: &str| c.unit_colours.contains_key(&(u.to_owned(), f.to_owned(), "soldier".to_owned()));
            self.colours.own = shown.is_some_and(|u| own(&u.name, &self.faction) || own(&u.name, ""));
            let worn = shown.and_then(|u| c.colours_of(u, &self.faction)).or_else(|| c.colours.get(&self.faction).copied());
            let worn = worn.unwrap_or([[1.0; 3]; 4]);
            self.colours.rgb = std::array::from_fn(|k| worn[k].map(to_srgb));
            return;
        }

        let worn = colour_group(self.colours.rgb.map(|c| c.map(to_linear)));
        for m in &mut self.models {
            m.faction_colours = worn;
        }

        // Written when it is let go, and once the tables read again after the last change are there.
        if !gui::is_any_item_active() && self.catalog.is_some() {
            self.colours.editing = false;
            let rgb = self.colours.rgb;
            self.change_colours(e, Some(rgb));
        }
    }

    fn change_colours(&mut self, e: &mut Editor, own: Option<[[f32; 3]; 3]>) {
        if let Err(error) = self.edit_looks(e, vec![LooksEdit::Colours(own)]) {
            e.status(&error, true);
        }
    }

    /// If the project, not the game, gives the unit its own colours for the faction.
    fn own_colours_of_project(&mut self, e: &Editor) -> bool {
        if self.ensure_looks(e).is_err() {
            return false;
        }

        let name = self.catalog.as_ref().and_then(|c| c.entry(&self.unit, &self.faction)).map(|u| u.name.clone());
        let (Some(name), Some(looks)) = (name, &self.looks) else { return false };
        looks.table("unit_variants_colours").changed(&colours_key(&name, &self.faction))
    }

    pub(super) fn colours_chip(&mut self, e: &mut Editor) {
        let whose = if self.colours.own { "the unit's own" } else { "the faction's" };
        let tip = format!("Colours: {whose}, {}\nClick to choose a faction.", self.faction_name(&self.faction));
        if chip(self.colours.own, icons::PALETTE, "unitcolours", &tip) {
            gui::open_popup("unitchipcolours");
        }

        if !begin_chip_popup("unitchipcolours") {
            return;
        }

        gui::text_disabled("colours");
        gui::dummy(gui::v2(WIDTH, 0.0));
        let r = styled::row("Faction", "Whose colours and definition of the unit are shown.");
        let (names, catalog) = (self.names.clone(), self.catalog.clone());
        let shown = self.faction_name(&self.faction);
        let items = || {
            let factions = catalog.iter().flat_map(|c| c.colours.iter()).filter(|(_, colours)| **colours != NO_COLOURS);
            let mut items: Vec<Item> = factions
                .map(|(key, _)| {
                    let name = names.factions.get(key).filter(|n| !n.trim().is_empty()).unwrap_or(key);
                    Item { key: key.clone(), name: name.clone() }
                })
                .collect();
            items.sort_by(|a, b| (a.name.to_lowercase(), &a.key).cmp(&(b.name.to_lowercase(), &b.key)));
            items.into()
        };
        if let Some(faction) = item_picker_of(&mut self.preview_filters, "colour_faction", &shown, items, r.width) {
            self.set_faction(e, &faction);
        }

        let editable = !crate::viewer_only(e.game().key);
        if editable && !self.ship.on {
            self.own_colours(e);
        }

        let own = self.colours.own;
        for (k, name) in ["Primary", "Secondary", "Tertiary"].iter().enumerate() {
            let tip = if !editable {
                crate::VIEWER_ONLY
            } else if own {
                "The unit's own: written to the project's unit_variants_colours."
            } else {
                "The faction's."
            };
            let r = styled::row(name, tip);
            gui::set_next_item_width(r.width);
            gui::begin_disabled(!own || !editable);
            if gui::color_edit3(&format!("##unitcolour{k}"), &mut self.colours.rgb[k], 0) {
                self.colours.editing = true;
            }

            gui::end_disabled();
            if !editable && gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(crate::VIEWER_ONLY);
            } else if !own && !self.ship.on && gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip("Tick the unit's own colours to change them.");
            }
        }

        end_chip_popup();
    }

    /// The switch between the faction's colours and the unit's own.
    fn own_colours(&mut self, e: &mut Editor) {
        let read = self.catalog.is_some();
        let there = self.catalog.as_ref().is_some_and(|c| c.entry(&self.unit, &self.faction).is_some());
        let of_game = self.colours.own && there && !self.own_colours_of_project(e);
        let mut own = self.colours.own;
        gui::begin_disabled(!there || of_game);
        let clicked = gui::checkbox("The unit's own colours", &mut own);
        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(match (there, of_game) {
                _ if !read => "The unit tables are being read.",
                (false, _) => "The unit has no unit_variants row to give colours to.",
                (_, true) => "The game gives this unit colours of its own for the faction: change them below.",
                _ => "Its soldiers wear these instead of the faction's colours; off, the game's are back.",
            });
        }

        if clicked {
            let rgb = self.colours.rgb;
            self.colours.own = own;
            self.change_colours(e, own.then_some(rgb));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_colours_come_back_from_the_shaders() {
        for byte in 0..=255u8 {
            let c = f32::from(byte) / 255.0;
            assert!((to_srgb(to_linear(c)) - c).abs() < 0.5 / 255.0, "{byte}");
        }
    }

    #[test]
    fn a_unit_of_any_faction_gets_one_with_colours() {
        let mut c = UnitCatalog::default();
        assert_eq!(usual_faction(&c, "attila"), "");
        c.colours.insert("a_none".to_owned(), NO_COLOURS);
        c.colours.insert("b_some".to_owned(), [[0.5; 3]; 4]);
        assert_eq!(usual_faction(&c, "attila"), "b_some");
        c.colours.insert(default_unit("attila").1.to_owned(), [[0.1; 3]; 4]);
        assert_eq!(usual_faction(&c, "attila"), default_unit("attila").1);
    }
}
