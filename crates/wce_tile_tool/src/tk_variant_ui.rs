//! The Tile panel's *Settlement variant* section (Three Kingdoms): the game's prefabs hold their objects once per variant (tower level,
//! building level, density, season ...), tagged, and an extracted tile has those of one. The choice is kept in the settings
//! (`[tools.tile] tk_variant`) and applies when a tile is extracted; *Extract again* extracts the open one anew.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons};
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::TileDocument;
use wce_tile_io::attila::decompile::{TK_DEFAULT_VARIANT, TK_UNFORTIFIED, TK_WALLED};
use wce_tile_io::attila::game_data::{SLOTS_DEFAULT, SLOTS_EMPTY};

use crate::settings::{SETTINGS_ID, TileSettings};
use crate::styled;
use crate::tool::TileTool;

/// One thing a settlement varies in.
struct Category {
    label: &'static str,
    tip: &'static str,

    /// Its values: as the game's files name them (their tag tables), and as they are shown.
    values: &'static [(&'static str, &'static str)],
}

impl Category {
    fn has(&self, value: &str) -> bool {
        self.values.iter().any(|(v, _)| *v == value)
    }
}

const CATEGORIES: [Category; 9] = [
    Category {
        label: "Density",
        tip: "How closely it is built",
        values: &[("settlement_density_low", "Low"), ("settlement_density_medium", "Medium"), ("settlement_density_high", "High")],
    },
    Category {
        label: "Building level",
        tip: "The level its buildings are shown at",
        values: &[
            ("building_level_1", "1"),
            ("building_level_2", "2"),
            ("building_level_3", "3"),
            ("building_level_4", "4"),
            ("building_level_5", "5"),
        ],
    },
    Category {
        label: "Tower level",
        tip: "The level its towers are shown at",
        values: &[("settlement_tower_level_1", "1"), ("settlement_tower_level_2", "2"), ("settlement_tower_level_3", "3")],
    },
    Category {
        label: "State",
        tip: "Whether it stands, was razed or was abandoned",
        values: &[("settlement_state_intact", "Intact"), ("settlement_state_razed", "Razed"), ("settlement_state_abandoned", "Abandoned")],
    },
    Category {
        label: "Siege escalation",
        tip: "How far its siege has gone",
        values: &[("settlement_escalation_level_1", "1"), ("settlement_escalation_level_2", "2"), ("settlement_escalation_level_3", "3")],
    },
    Category {
        label: "Season",
        tip: "The season its props are of",
        values: &[("sp", "Spring"), ("su", "Summer"), ("au", "Autumn"), ("wi", "Winter")],
    },
    Category {
        label: "Climate",
        tip: "The climate its props are of",
        values: &[
            ("arid", "Arid"),
            ("arid_fertile", "Arid, fertile"),
            ("cold", "Cold"),
            ("nanman", "Nanman"),
            ("subtropical", "Subtropical"),
            ("temperate", "Temperate"),
            ("tropical", "Tropical"),
        ],
    },
    // Not a tag (`wce_tile_io::attila::game_data::SLOT_SETS`).
    Category {
        label: "Slot buildings",
        tip: "What stands on its building slots: one of the game's sets for custom battles, or nothing",
        values: &[("balanced_01", "Set 1"), ("balanced_02", "Set 2"), ("balanced_03", "Set 3"), (SLOTS_EMPTY, "Empty")],
    },
    // Not a tag either.
    Category {
        label: "Walls",
        tip: "Whether its wall pieces are there",
        values: &[(TK_WALLED, "Walled"), (TK_UNFORTIFIED, "Unfortified")],
    },
];

/// The decompile's default, with the set its building slots are filled with and its walls.
fn default_variant() -> Vec<String> {
    TK_DEFAULT_VARIANT.into_iter().chain([SLOTS_DEFAULT, TK_WALLED]).map(str::to_owned).collect()
}

/// The variant in effect: the settings' (one value per category), else the default.
pub fn current(e: &Editor) -> Vec<String> {
    let s = e.tool_settings::<TileSettings>(SETTINGS_ID).tk_variant;
    if s.is_empty() { default_variant() } else { s }
}

/// A variant from value names, one per category (the later wins), the default's for the categories not named.
///
/// # Errors
///
/// A name is no category's value.
pub fn variant_of(names: &[String]) -> Result<Vec<String>, String> {
    let mut out = default_variant();
    for n in names {
        let Some(c) = CATEGORIES.iter().find(|c| c.has(n)) else {
            let all = CATEGORIES.iter().flat_map(|c| c.values).map(|(v, _)| *v).collect::<Vec<_>>();
            return Err(format!("{n}: no such value ({})", all.join(", ")));
        };

        out.retain(|v| !c.has(v));
        out.push(n.clone());
    }

    Ok(out)
}

impl TileTool {
    /// The Settlement variant section, for a tile extracted from Three Kingdoms' packs.
    pub(crate) fn draw_tk_variant(&mut self, e: &mut Editor, id: DocumentId) {
        if e.game().key != wce_vfs::GameProfile::THREE_KINGDOMS.key {
            return;
        }

        let Some(dir) = e.docs.find_as::<TileDocument>(id).map(|d| d.project().dir.clone()) else { return };
        let Some(folder) = wce_tile_io::attila::workflow::tile_folder(&dir) else { return };
        gui::separator();
        let open = gui::collapsing_header("Settlement variant", 0);
        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The game's files hold a settlement's buildings and props once per variant; an extracted tile has those of one",
            );
        }

        if !open {
            return;
        }

        let default = default_variant();
        let mut variant = current(e);
        let mut picked = None;
        for c in &CATEGORIES {
            let row = styled::row(c.label, c.tip);
            // A choice kept from before a category existed names none of its values: the default's shows.
            let of = |names: &[String]| c.values.iter().find(|(v, _)| names.iter().any(|n| n == v));
            let shown = of(&variant).or_else(|| of(&default));
            gui::set_next_item_width(row.width);
            if gui::begin_combo(&format!("##tk_variant_{}", c.label), shown.map_or("", |(_, name)| name)) {
                for v in c.values {
                    if gui::selectable(v.1, Some(v) == shown, 0) {
                        picked = Some((c, v.0));
                    }
                }

                gui::end_combo();
            }
        }

        if let Some((c, value)) = picked {
            variant.retain(|v| !c.has(v));
            variant.push(value.to_owned());
            e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.tk_variant = variant);
        }

        let tip = "Extracts the tile in this variant, over its project: asks first, as the project's edits are lost";
        if styled::wide_button(&format!("{}  Extract again...", icons::PACKAGE), gui::content_region_avail().x, true, tip) {
            let msg = self.extract_again(e, &folder);
            e.status(&msg, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_from_names() {
        let v = variant_of(&["settlement_tower_level_1".to_owned(), "wi".to_owned()]).unwrap();
        assert!(v.contains(&"settlement_tower_level_1".to_owned()) && !v.contains(&"settlement_tower_level_3".to_owned()));
        assert!(v.contains(&"wi".to_owned()) && !v.contains(&"su".to_owned()));
        assert!(v.contains(&"building_level_5".to_owned()), "the default's for the others");
        assert_eq!(v.len(), CATEGORIES.len());
        assert!(variant_of(&["nonsense".to_owned()]).is_err());
        // every default value is one of the categories'
        for d in default_variant() {
            assert!(CATEGORIES.iter().any(|c| c.has(&d)), "{d}");
        }
    }
}
