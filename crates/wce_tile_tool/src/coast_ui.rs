//! The Tile panel's Sea coast (docs/plans/shore_biomes.md, step 7): on a tile of the sea's sets, a shore biome laid along its coastline
//! (`wce_tile_editor::tile_document::coast`): on or off, its biome, how much of each of its groups and its seed.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons};
use wce_scene::render_scene::DocumentId;
use wce_tile::biomes::Coast;
use wce_tile::shores::AMOUNTS;
use wce_tile_editor::tile_document::TileDocument;

use crate::styled;
use crate::tool::TileTool;

impl TileTool {
    /// The Sea coast section (a sea tile only).
    pub(crate) fn draw_coast_section(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        if !d.tile().is_sea_tile() || !d.tile().lays_pieces() {
            return;
        }

        gui::separator();
        let open = gui::collapsing_header("Sea coast", 0);
        if gui::is_item_hovered() {
            gui::set_tooltip("A shore biome laid along this sea tile's coastline");
        }

        if !open {
            return;
        }

        let coast = d.tile().coast().cloned();
        let mut on = coast.is_some();
        let (_, clicked) = styled::toggle_row(
            "coast_on",
            "Coast shore",
            &mut on,
            "Lays a shore biome along the coastline (where the ground meets the sea, 0 m): beach decals, rocks, stones, its sand",
        );
        if clicked {
            let biome = d.tile().default_coast_biome();
            d.set_coast(on.then(|| Coast::new(biome)));
            return;
        }

        let Some(coast) = coast else {
            gui::text_disabled("Off");
            return;
        };

        match d.tile().coastline_length() {
            Some(m) => gui::text_disabled(&format!("{m:.0} m of coastline, {} thing(s)", d.tile().coast_item_count())),
            None => gui::text_disabled("No coastline: no ground at the sea's level"),
        }

        // Its biome: the coast presets first, then any other shore biome.
        let row = styled::row("Biome", "The shore biome laid along the coast (the Inspector's Biome part shows and edits it)");
        let mut names = wce_tile::shores::COAST_PRESETS.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
        for n in d.tile().shore_biome_names() {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        gui::set_next_item_width(row.width);
        let mut picked = None;
        if gui::begin_combo("##coast_biome", &coast.biome) {
            for n in &names {
                if gui::selectable(n, *n == coast.biome, 0) {
                    picked = Some(n.clone());
                }
            }

            gui::end_combo();
        }

        if let Some(biome) = picked {
            d.set_coast(Some(Coast { biome, ..coast.clone() }));
            return;
        }

        let amounts = AMOUNTS.iter().map(|(n, _)| *n).collect::<Vec<_>>();
        for (label, tip, field) in [
            ("Rocks", "Its rocks and stones", 0),
            ("Decals", "Its beach and rock decals", 1),
            ("Dirt", "Its dirt and mud decals", 2),
            ("Plants", "Its plants: a marsh coast's reeds", 3),
        ] {
            let current = match field {
                0 => &coast.stones,
                1 => &coast.decals,
                2 => &coast.bed_decals,
                _ => &coast.reeds,
            };
            let row = styled::row(label, tip);
            let at = amounts.iter().position(|a| a == current);
            if let Some(i) = styled::segmented(&format!("coast_amount_{field}"), &amounts, at, row.width) {
                let mut c = coast.clone();
                let v = amounts[i].to_owned();
                match field {
                    0 => c.stones = v,
                    1 => c.decals = v,
                    2 => c.bed_decals = v,
                    _ => c.reeds = v,
                }

                d.set_coast(Some(c));
                return;
            }
        }

        styled::row("Seed", "The coast's random seed");
        gui::text(&coast.seed.to_string());
        gui::same_line();
        if styled::icon_button(icons::REFRESH_CW, "coast_seed", "Another seed: the same coast laid differently") {
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.as_nanos() as u64 % 1_000_000);
            d.set_coast(Some(Coast { seed, ..coast }));
        }
    }
}
