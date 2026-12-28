//! The biomes' window (docs/plans/auto_detail.md, C; `wce_tile::biomes`, `tile_document::biomes`): opened from the Tile panel. The biome
//! presets (the built-in ones and the projects' files) and the chosen one's values (its trees, undergrowth and rocks as a set or keys,
//! their densities, the edge band, its texture rules), Save, Save as, Delete; **Draw an area** of it (an exclusion polygon with
//! `wce_biome`), its points clicked or painted (the area brush, `area_brush.rs`); the selected area's biome and seed.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons};
use wce_scene::render_scene::SourceRef;
use wce_tile::biome_mask::OBJECTS_ATTR;
use wce_tile::biomes::{BIOME_ATTR, BUILTIN_FOLDER, Biome, Props, SEED_ATTR, presets_root};
use wce_tile::texture_rules::Range;
use wce_tile::vegetation_sets::{SetKind, VegetationSet};
use wce_tile_editor::tile_document::{Draft, item_of};

use crate::styled;
use crate::texture_rules_panel::{PresetAction, PresetTips, RuleView, preset_bar, preset_buttons_width};
use crate::tool::{TileTool, document, document_id, primary};

/// The window's state.
#[derive(Default)]
pub struct BiomesUi {
    pub open: bool,

    /// The biome being worked with: a copy of a preset's (or the tile's), its values as edited.
    pub draft: Option<Biome>,

    /// The draft was edited since the tile last took it (`give_tile_edited_biome`).
    edited: bool,
    save_as: Option<String>,
    delete_ask: bool,

    /// Every number (advanced) or the plain choices.
    pub advanced: bool,

    /// The texture rule of the biome shown.
    pub rule: usize,

    /// The layer of the shore biome shown (`shore_biome_ui.rs`).
    pub layer: usize,
}

impl TileTool {
    /// Shows the biomes in the Inspector (the Create panel's biome entries, a selected area's "Edit its biome").
    pub fn open_biomes(&mut self) {
        self.close_detail_panels();
        self.biomes.open = true;
    }

    /// The biome being worked with: the draft, else the first preset.
    pub(crate) fn biome_draft(&mut self, e: &mut Editor) -> Biome {
        if self.biomes.draft.is_none() {
            self.biomes.draft = self.biome_presets(e).first().cloned();
        }

        self.biomes.draft.clone().unwrap_or_default()
    }

    /// The biome in the Inspector: its preset, Draw an area and the brush, the selected area, then its settings.
    pub(crate) fn inspect_biomes(&mut self, e: &mut Editor) {
        if !self.biomes.open {
            return;
        }

        if document_id(e).is_none() {
            self.biomes.open = false;
            self.biomes.edited = false;
            return;
        }

        // An edit is given to the tile once no field is being edited (a drag: one undo entry).
        if !gui::is_any_item_active() {
            self.give_tile_edited_biome(e);
        }

        if styled::inspector_header(
            &format!("{}  Biome (experimental)", icons::SHRUB),
            "Trees, bushes, undergrowth, rocks and a texture laid in areas.",
        ) {
            self.biomes.open = false;
            return;
        }

        self.biome_preset_rows(e);
        let mut draft = self.biome_draft(e);

        // A shore biome: given to a river or a lake, not drawn.
        if draft.shore {
            self.shore_lay_rows(e, &draft);
        } else {
            self.area_lay_rows(e, &draft);
        }

        gui::separator_text("Settings");
        let row = styled::row("Show", "The plain choices, or every number");
        if let Some(i) = styled::segmented("mode", &["Simple", "Advanced"], Some(usize::from(self.biomes.advanced)), row.width) {
            self.biomes.advanced = i == 1;
        }

        let sets = self.vegetation_sets(e);
        let swatches = self.ground_swatches(e);
        let (groups, heights, no_water) = document(e)
            .map(|d| (d.texture_group_slots(), crate::texture_rules_panel::tile_heights(d), d.tile().texture_rules_found_no_water()))
            .unwrap_or((vec![], (0.0, 10.0), false));
        let variations = document(e).is_none_or(|d| !d.project().three_kingdoms_ground());
        let (advanced, unit) = (self.biomes.advanced, self.scene_unit);
        let view = RuleView { groups: &groups, swatches: &swatches, variations, heights, advanced, unit, no_water };
        let changed =
            if draft.shore { self.shore_fields(e, &mut draft, &sets, &view) } else { self.biome_fields(e, &mut draft, &sets, &view) };
        if changed {
            self.biome_draft_edited(draft);
        }
    }

    /// A setting of the biome being worked with changed (the Inspector's rows, `biomes set`): the tile takes it once no field is being
    /// edited (`give_tile_edited_biome`).
    pub(crate) fn biome_draft_edited(&mut self, draft: Biome) {
        self.biomes.draft = Some(draft);
        self.biomes.edited = true;
    }

    /// An edited draft given to the tile when the tile keeps a biome of its name (its areas, or its waters' shores, use it): one undo
    /// entry, the areas made again and the biome saved with the tile. A biome the tile does not keep stays a draft until it is drawn,
    /// given to an area or a water, or saved as a preset.
    pub(crate) fn give_tile_edited_biome(&mut self, e: &mut Editor) {
        if !std::mem::take(&mut self.biomes.edited) {
            return;
        }

        if let (Some(b), Some(d)) = (self.biomes.draft.as_ref(), document(e))
            && d.tile_biomes().iter().any(|t| t.name == b.name)
        {
            d.adopt_biome(b);
        }
    }

    /// An area biome's "Lay it": Draw an area, Paint, the brush's radius, the selected area, the areas' counts.
    fn area_lay_rows(&mut self, e: &mut Editor, draft: &Biome) {
        // Laying it first: the settings below are long.
        gui::separator_text("Lay it");
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        let painting = self.drawing && self.area_brush.paint;
        let drawing = self.drawing && !self.area_brush.paint;
        if styled::toggle_button(
            "biome_draw",
            &format!("{}  Draw an area", icons::PLUS),
            drawing,
            half,
            "Click its points on the ground, Enter or a double click to close it. An area is a vegetation exclusion polygon: the game's own trees give way to the biome's there.",
        ) {
            self.start_biome_area(e, false);
        }

        gui::same_line();
        if styled::toggle_button(
            "brush",
            &format!("{}  Paint", icons::BRUSH),
            painting,
            half,
            "Left drag in the viewport: adds to the biome area under the mouse, or makes a new one; Ctrl + drag takes away",
        ) {
            self.start_biome_area(e, true);
        }

        if painting {
            let row = styled::row("Radius", "The brush's radius (Ctrl + click to type)");
            let mut r = self.area_radius();
            gui::set_next_item_width(row.width);
            if crate::units::slider_m("##radius", &mut r, self.scene_unit, 2.0, 200.0, "%.1f m") {
                self.area_brush.radius = r;
            }

            self.biome_brush_rows(styled::row);
        }

        self.selected_area_rows(e, draft);

        if let Some(d) = document(e) {
            let (trees, rocks) = d.tile().biome_item_counts();
            let areas = d.tile().biome_areas().len();
            gui::spacing();
            gui::text_disabled(&format!("{areas} area(s): {trees} tree(s) and plant(s), {rocks} rock(s)"));
        }
    }

    /// An area of the biome being worked with drawn (`paint`: painted with the area brush, else its points clicked); again: stops.
    pub(crate) fn start_biome_area(&mut self, e: &mut Editor, paint: bool) {
        if self.drawing && self.area_brush.paint == paint {
            self.stop_making();
            return;
        }

        let biome = self.biome_draft(e);
        if biome.shore {
            self.status = format!("'{}' is a shore biome: it is given to a river or a lake, not drawn", biome.name);
            return;
        }

        if let Some(d) = document(e) {
            d.adopt_biome(&biome);
        }

        let mut d = Draft::new(wce_tile::biomes::AREA_TYPE, "");
        d.attrs.insert(BIOME_ATTR.to_owned(), biome.name.clone());
        d.attrs.insert(SEED_ATTR.to_owned(), ((self.random.unit() * 1.0e6) as u32).to_string());
        d.attrs.insert("name".to_owned(), biome.name.clone());
        self.stop_making();
        self.draft = Some(d);
        self.start_drawing();
        self.set_area_paint(paint);
    }

    /// The presets: a combo, Save, Save as, Delete.
    fn biome_preset_rows(&mut self, e: &mut Editor) {
        let presets = self.biome_presets(e);
        let draft = self.biome_draft(e);
        let label = |b: &Biome| {
            if b.folder.is_empty() || b.folder == BUILTIN_FOLDER { b.name.clone() } else { format!("{}   {}", b.name, b.folder) }
        };
        let current = presets.iter().find(|b| b.name == draft.name).cloned();
        let shown = match &current {
            Some(b) if same_values(b, &draft) => label(b),
            Some(b) => format!("{} (changed)", label(b)),
            None => format!("{} (the tile's)", draft.name),
        };

        let mut pick = None;
        let row = styled::row("Biome", "The built-in biomes and the projects' (raw_data/art/biomes)");
        gui::set_next_item_width((row.width - preset_buttons_width()).max(100.0));
        if gui::begin_combo("##biome", &shown) {
            for b in presets.iter() {
                let mut text = if b.folder == BUILTIN_FOLDER { format!("{} (built in)", b.name) } else { label(b) };
                if b.shore {
                    text = format!("{}  {text}", icons::WAVES);
                }

                if gui::selectable(&text, b.name == draft.name, 0) {
                    pick = Some(b.clone());
                }
            }

            gui::end_combo();
        }

        let file = current.as_ref().is_some_and(|b| b.path.is_some());
        let tips = PresetTips {
            save: "Save the biome into its file (a built-in one has none: Save as)",
            save_as: "Save as a new biome",
            delete: "Delete the biome's file",
            hint: "the new biome's name",
            noun: "biome",
        };
        let ui = &mut self.biomes;
        let action = preset_bar("biomepreset", file, &draft.name, &tips, &mut ui.save_as, &mut ui.delete_ask);
        if let Some(b) = pick {
            self.biomes.draft = Some(b);
        }

        let result = match action {
            Some(PresetAction::Save) => Some(self.save_biome(e, None)),
            Some(PresetAction::SaveAs(name)) => Some(self.save_biome(e, Some(&name))),
            Some(PresetAction::Delete) => Some(self.delete_biome(e, &draft)),
            None => None,
        };

        if let Some(r) = result {
            self.status = r.unwrap_or_else(|err| err);
        }
    }

    /// The draft into a preset's file: its own (`None`) or a new one.
    fn save_biome(&mut self, e: &mut Editor, new_name: Option<&str>) -> Result<String, String> {
        let root = presets_root(&Self::workspace_dir(e).join("raw_data"));
        let mut b = self.biome_draft(e);
        if let Some(name) = new_name {
            if name.contains(['/', '\\']) || wce_tile::biomes::builtin().iter().any(|x| x.name == name) {
                return Err(format!("'{name}' can't be a biome's name"));
            }

            b.name = name.to_owned();
            b.folder.clear();
            b.path = Some(root.join(format!("{name}.wce")));
        }

        b.save()?;
        self.biome_presets = None;
        self.forget_biome_thumbnails();
        self.biomes.draft = Some(b.clone());
        Ok(format!("biome '{}' saved", b.name))
    }

    fn delete_biome(&mut self, e: &mut Editor, b: &Biome) -> Result<String, String> {
        let path = b.path.clone().ok_or("a built-in biome can't be deleted")?;
        std::fs::remove_file(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        self.biome_presets = None;
        self.biomes.draft = self.biome_presets(e).first().cloned();
        Ok(format!("biome '{}' deleted", b.name))
    }

    /// The biome area selected alone, if one is.
    pub(crate) fn selected_biome_area(&self, e: &mut Editor) -> Option<wce_tile_editor::tile_document::biomes::BiomeArea> {
        let sel = primary(e)?;
        (e.selection.items().len() == 1).then_some(())?;
        document(e)?.tile().biome_areas().into_iter().find(|a| a.elem == sel)
    }

    /// Below a biome area's properties in the Inspector (the biome not shown): its biome and seed, Edit its biome, Reroll.
    pub(crate) fn inspect_biome_area(&mut self, e: &mut Editor) {
        if self.biomes.open {
            return;
        }

        let Some(area) = self.selected_biome_area(e) else { return };
        gui::separator_text(&format!("{}  Biome", icons::SHRUB));
        styled::inspector_row("Biome", "The area's biome and the seed it is laid with");
        gui::text(&format!("{}, seed {}", area.biome, area.seed));
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        if styled::wide_button(
            &format!("{}  Edit its biome", icons::PENCIL),
            half,
            true,
            "Shows the area's biome in the Inspector: its settings, Draw an area and the brush",
        ) {
            let biome = document(e).and_then(|d| d.tile().biome_named(&area.biome));
            self.open_biomes();
            if let Some(b) = biome {
                self.biomes.draft = Some(b);
            }
        }

        gui::same_line();
        if styled::wide_button(&format!("{}  Reroll", icons::REFRESH_CW), half, true, "Another layout of the same biome") {
            let seed = ((self.random.unit() * 1.0e6) as u32).to_string();
            if let Some(d) = document(e) {
                d.set_attribute(area.elem, SEED_ATTR, &seed);
            }
        }

        self.area_change_buttons(e, &area);
    }

    /// What a biome area can be made: soft at its edge (one drawn as a polygon), and objects (or generated again).
    fn area_change_buttons(&mut self, e: &mut Editor, area: &wce_tile_editor::tile_document::biomes::BiomeArea) {
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        if styled::wide_button(
            &format!("{}  Soften its edge", icons::BRUSH),
            half,
            area.strength.is_none(),
            "The biome thins out past the drawn outline and its textures break up there, as a painted one's; its middle stays as it is",
        ) {
            self.status = self.soften_biome_area(e, area.elem).unwrap_or_else(|err| err);
        }

        gui::same_line();
        if area.objects {
            if styled::wide_button(
                &format!("{}  Generate again", icons::REFRESH_CW),
                half,
                true,
                "The biome grows in the area again. The objects it was made into stay in their layer: delete that first",
            ) && let Some(d) = document(e)
            {
                d.set_attribute(area.elem, OBJECTS_ATTR, "0");
            }
        } else if styled::wide_button(
            &format!("{}  Make objects", icons::TREES),
            half,
            true,
            "Its trees, plants and rocks become ordinary objects in a new layer, to be moved and deleted one by one. The area stays for its \
             textures, and no longer follows its biome's trees",
        ) {
            self.status = self.biome_area_to_objects(e, area.elem).unwrap_or_else(|err| err);
        }
    }

    pub(crate) fn soften_biome_area(&mut self, e: &mut Editor, elem: usize) -> Result<String, String> {
        let id = document_id(e).ok_or("no tile is open")?;
        let now = document(e).ok_or("no tile is open")?.soften_biome_edge(elem)?;
        e.selection.clear();
        e.selection.set(SourceRef { doc: id, item: item_of(now) });
        Ok("the biome's edge is soft".to_owned())
    }

    pub(crate) fn biome_area_to_objects(&mut self, e: &mut Editor, elem: usize) -> Result<String, String> {
        let id = document_id(e).ok_or("no tile is open")?;
        let (layer, n) = document(e).ok_or("no tile is open")?.biome_to_objects(elem)?;
        e.selection.clear();
        e.selection.set(SourceRef { doc: id, item: item_of(layer) });
        Ok(format!("{n} trees, plants and rocks are objects now, in a layer of their own"))
    }

    /// The selected area's biome (the draft given to it, or the tile's copy updated from the draft) and seed.
    fn selected_area_rows(&mut self, e: &mut Editor, draft: &Biome) {
        let Some(sel) = primary(e) else { return };
        let Some(d) = document(e) else { return };
        let Some(area) = d.tile().biome_areas().into_iter().find(|a| a.elem == sel) else { return };
        gui::separator_text("The selected area");
        styled::row("Biome", "The area's biome and the seed it is laid with");
        gui::text(&format!("{}, seed {}", area.biome, area.seed));
        let differs = d.tile().biome_named(&area.biome).is_none_or(|b| !same_values(&b, draft) || b.name != draft.name);
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        if styled::wide_button(
            &format!("{}  Give it {}", icons::CHECK, draft.name),
            half,
            differs,
            "The area takes the biome as shown here (every area of that biome in the tile follows)",
        ) {
            d.adopt_biome(draft);
            d.set_attribute(sel, BIOME_ATTR, &draft.name);
        }

        gui::same_line();
        if styled::wide_button(&format!("{}  Reroll", icons::REFRESH_CW), half, true, "Another layout of the same biome") {
            let seed = ((self.random.unit() * 1.0e6) as u32).to_string();
            if let Some(d) = document(e) {
                d.set_attribute(sel, SEED_ATTR, &seed);
            }
        }

        self.area_change_buttons(e, &area);
    }
}

/// Whether two biomes have the same values (their files aside).
pub(crate) fn same_values(a: &Biome, b: &Biome) -> bool {
    Biome { folder: String::new(), path: None, ..a.clone() } == Biome { folder: String::new(), path: None, ..b.clone() }
}

/// A biome's number by its file attribute's name (`biomes set`).
pub(crate) fn number_field<'a>(b: &'a mut Biome, name: &str) -> Option<&'a mut f32> {
    Some(match name {
        "tree_density" => &mut b.tree_density,
        "bush_density" => &mut b.bush_density,
        "undergrowth_density" => &mut b.undergrowth_density,
        "rock_density" => &mut b.rock_density,
        "tree_spacing" => &mut b.tree_spacing,
        "bush_spacing" => &mut b.bush_spacing,
        "edge" => &mut b.edge,
        "edge_tree_scale" => &mut b.edge_tree_scale,
        "edge_tree_density" => &mut b.edge_tree_density,
        "edge_bushes" => &mut b.edge_bushes,
        "edge_undergrowth" => &mut b.edge_undergrowth,
        "rock_plants" => &mut b.rock_plants,
        _ => return None,
    })
}

/// A biome's size range (smallest, largest) by its file attribute's name (`biomes set`).
pub(crate) fn range_field<'a>(b: &'a mut Biome, name: &str) -> Option<&'a mut (f32, f32)> {
    Some(match name {
        "tree_scale" => &mut b.tree_scale,
        "bush_scale" => &mut b.bush_scale,
        "undergrowth_scale" => &mut b.undergrowth_scale,
        "rock_scale" => &mut b.rock_scale,
        "rock_sink" => &mut b.rock_sink,
        "ford_stone_scale" => &mut b.feature_sizes.ford_stones,
        "rapids_scale" => &mut b.feature_sizes.rapids,
        "falls_rock_scale" => &mut b.feature_sizes.falls_rocks,
        "end_rock_scale" => &mut b.feature_sizes.end_rocks,
        _ => return None,
    })
}

/// A biome's switch by its file attribute's name (`biomes set`: 0 or 1).
pub(crate) fn switch_field<'a>(b: &'a mut Biome, name: &str) -> Option<&'a mut bool> {
    Some(match name {
        "exclude_water" => &mut b.exclude_water,
        "exclude_buildings" => &mut b.exclude_buildings,
        "exclude_zones" => &mut b.exclude_zones,
        _ => return None,
    })
}

/// What a biome grows of one sort by its file attribute's name (`biomes set`).
pub(crate) fn props_field<'a>(b: &'a mut Biome, name: &str) -> Option<&'a mut Props> {
    Some(match name {
        "trees" => &mut b.trees,
        "bushes" => &mut b.bushes,
        "undergrowth" => &mut b.undergrowth,
        "rocks" => &mut b.rocks,
        _ => return None,
    })
}

/// A density's plain choices, per 100 square metres.
type Choices = [(&'static str, f32); 4];
const TREES: Choices = [("Scattered", 0.5), ("Open", 2.0), ("Wood", 3.5), ("Dense", 5.0)];
const BUSHES: Choices = [("Little", 1.0), ("Some", 2.5), ("Lots", 4.0), ("Thick", 8.0)];
const UNDERGROWTH: Choices = [("Little", 1.0), ("Some", 3.0), ("Lots", 6.0), ("Thick", 15.0)];
const ROCKS: Choices = [("None", 0.0), ("Few", 0.1), ("Some", 0.4), ("Many", 1.0)];

/// The edge band's plain choices, metres.
const EDGES: Choices = [("Hard", 0.0), ("Narrow", 6.0), ("Medium", 12.0), ("Wide", 24.0)];

/// A density row: plain choices, or (advanced) a slider; per square metre, shown per 100.
fn density_row(id: &str, label: &str, tip: &str, v: &mut f32, choices: &Choices, advanced: bool) -> bool {
    let row = styled::row(label, tip);
    let mut per100 = *v * 100.0;
    if advanced {
        gui::set_next_item_width(row.width);
        if gui::slider_float(&format!("##{id}"), &mut per100, 0.0, 20.0, "%.2f / 100 m2") {
            *v = per100 / 100.0;
            return true;
        }

        return false;
    }

    let names = choices.map(|c| c.0);
    let current = choices.iter().position(|c| (c.1 - per100).abs() < 1e-4);
    if let Some(i) = styled::segmented(id, &names, current, row.width) {
        *v = choices[i].1 / 100.0;
        return true;
    }

    false
}

/// A slider row of the advanced view.
pub(crate) fn slider_row(id: &str, label: &str, tip: &str, v: &mut f32, lo: f32, hi: f32, format: &str) -> bool {
    let row = styled::row(label, tip);
    gui::set_next_item_width(row.width);
    gui::slider_float(&format!("##{id}"), v, lo, hi, format)
}

/// [`slider_row`] of a length kept in the scene's units, shown in the game's metres (`lo`, `hi` in metres; `units.rs`).
#[allow(clippy::too_many_arguments, reason = "slider_row's, and the unit")]
pub(crate) fn metres_row(id: &str, label: &str, tip: &str, v: &mut f32, u: f32, lo: f32, hi: f32, format: &str) -> bool {
    let row = styled::row(label, tip);
    gui::set_next_item_width(row.width);
    crate::units::slider_m(&format!("##{id}"), v, u, lo, hi, format)
}

/// A size range (smallest to largest) as a bar with two ends.
pub(crate) fn size_row(id: &str, label: &str, tip: &str, v: &mut (f32, f32)) -> bool {
    let row = styled::row(label, tip);
    range_in(id, v, &SIZE_BAR, row.width)
}

/// A range of the shares of its height a rock is sunk by, as a bar with two ends.
pub(crate) fn depth_row(id: &str, label: &str, tip: &str, v: &mut (f32, f32)) -> bool {
    let row = styled::row(label, tip);
    range_in(id, v, &DEPTH_BAR, row.width)
}

/// The bar of a depth range.
const DEPTH_BAR: styled::Bar =
    styled::Bar { domain: (0.0, wce_tile::rock_plants::SINK_MOST), step: 0.05, unit: "", open_ends: false, fade: false };

/// The bar of a size range.
const SIZE_BAR: styled::Bar = styled::Bar { domain: (0.3, 2.0), step: 0.05, unit: "x", open_ends: false, fade: false };

/// What a biome's rocks get when their random sizes and depths are turned on.
const ROCK_SIZES: (f32, f32) = (0.6, 1.4);
const ROCK_DEPTHS: (f32, f32) = (0.0, 0.6);

/// A range picked from at random, its label the toggle: off, it is `off`; turned on, `on`.
fn random_row(id: &str, label: &str, tip: &str, v: &mut (f32, f32), (off, on): ((f32, f32), (f32, f32)), bar: &styled::Bar) -> bool {
    let mut random = *v != off;
    let (row, clicked) = styled::toggle_row(id, label, &mut random, tip);
    if clicked {
        *v = if random { on } else { off };
    }

    if random {
        return range_in(&format!("{id}bar"), v, bar, row.width) || clicked;
    }

    gui::align_text_to_frame_padding();
    gui::text_disabled("not varied");
    clicked
}

/// A range (smallest to largest) as a bar with two ends, in a row.
fn range_in(id: &str, v: &mut (f32, f32), bar: &styled::Bar, width: f32) -> bool {
    let mut r = Range { lo: Some(v.0), hi: Some(v.1), fade: 0.0 };
    let (changed, _) = styled::range_bar(id, &mut r, bar, width, true);
    if changed {
        *v = (r.lo.unwrap_or(v.0), r.hi.unwrap_or(v.1));
    }

    changed
}

impl TileTool {
    /// A biome's fields in rows; whether any changed.
    fn biome_fields(&mut self, e: &mut Editor, b: &mut Biome, sets: &[VegetationSet], view: &RuleView) -> bool {
        let mut changed = false;
        let advanced = view.advanced;
        gui::separator_text("What grows");
        changed |= self.props_row(e, "Trees", &mut b.trees, sets, SetKind::Vegetation);
        changed |= self.props_row(e, "Bushes", &mut b.bushes, sets, SetKind::Vegetation);
        changed |= self.props_row(e, "Undergrowth", &mut b.undergrowth, sets, SetKind::Vegetation);
        changed |= self.props_row(e, "Rocks", &mut b.rocks, sets, SetKind::Building);

        gui::separator_text("How much");
        changed |=
            density_row("treesd", "Trees", "Trees per 100 square metres, inside past the edge band", &mut b.tree_density, &TREES, advanced);
        changed |= density_row("bushesd", "Bushes", "Bushes per 100 square metres, inside", &mut b.bush_density, &BUSHES, advanced);
        changed |= density_row(
            "undergrowthd",
            "Undergrowth",
            "Plants of the undergrowth per 100 square metres, inside",
            &mut b.undergrowth_density,
            &UNDERGROWTH,
            advanced,
        );
        changed |= density_row("rocksd", "Rocks", "Rocks per 100 square metres", &mut b.rock_density, &ROCKS, advanced);
        if b.rock_density > 0.0 {
            changed |= slider_row(
                "rockplants",
                "Plants around rocks",
                "How many of the undergrowth's plants near a rock stand at its base. Above 0, no tree or plant stands inside a rock",
                &mut b.rock_plants,
                0.0,
                1.0,
                "%.2f",
            );
        }

        if b.rock_density > 0.0 {
            // Rocks are buildings: their sizes need the non-vanilla features (twdll's building scale).
            if e.settings().non_vanilla_features() {
                changed |= random_row(
                    "rocksize",
                    "Rock sizes",
                    "Each rock gets a size at random between two (times the model's). The mod packs must bring twdll's building scale",
                    &mut b.rock_scale,
                    ((1.0, 1.0), ROCK_SIZES),
                    &SIZE_BAR,
                );
            }

            changed |= random_row(
                "rocksink",
                "Rock depths",
                "Each rock is sunk into the ground at random between two shares of its height: 0 as placed, 0.5 half buried",
                &mut b.rock_sink,
                ((0.0, 0.0), ROCK_DEPTHS),
                &DEPTH_BAR,
            );
        }

        changed |= size_row("treesize", "Tree sizes", "The trees' sizes, smallest to largest (times the model's)", &mut b.tree_scale);
        if advanced {
            changed |= size_row("bushsize", "Bush sizes", "The bushes' sizes, smallest to largest", &mut b.bush_scale);
            changed |= size_row("undersize", "Plant sizes", "The undergrowth's sizes, smallest to largest", &mut b.undergrowth_scale);
            changed |= metres_row(
                "spacing",
                "Tree spacing",
                "How far apart the trees stand at least",
                &mut b.tree_spacing,
                view.unit,
                0.0,
                60.0,
                "%.1f m",
            );
            changed |= metres_row(
                "bushspacing",
                "Bush spacing",
                "How far apart the bushes stand at least. They stand under the trees too, off their trunks",
                &mut b.bush_spacing,
                view.unit,
                0.0,
                20.0,
                "%.1f m",
            );
        }

        gui::separator_text("Keep out of");
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        let tip = "Nothing of the biome stands in the tile's water: its rivers, its lakes and the sea. The banks stay green";
        if styled::toggle_chip("offwater", "Water", b.exclude_water, half, tip) {
            b.exclude_water = !b.exclude_water;
            changed = true;
        }

        gui::same_line();
        let tip = "Nothing of the biome stands in a building or right by its walls (houses, walls, towers, gates and bridges)";
        if styled::toggle_chip("offbuildings", "Buildings", b.exclude_buildings, half, tip) {
            b.exclude_buildings = !b.exclude_buildings;
            changed = true;
        }

        let tip = "Nothing of the biome stands inside the tile's own vegetation exclusion areas. Many of the game's farms and towns lie \
                   whole inside one: turn this off to paint there";
        if styled::toggle_chip("offzones", "Exclusion areas", b.exclude_zones, half, tip) {
            b.exclude_zones = !b.exclude_zones;
            changed = true;
        }

        gui::separator_text("Edge");
        let tip = "How far in from the area's boundary the edge reaches: smaller, fewer trees, more bushes and undergrowth there; the texture fades \
               over it too";
        if advanced {
            changed |= metres_row("edge", "Edge band", tip, &mut b.edge, view.unit, 0.0, 200.0, "%.1f m");
            changed |= slider_row(
                "edgesize",
                "Trees' size there",
                "At the boundary the trees are this much of their size",
                &mut b.edge_tree_scale,
                0.05,
                2.0,
                "x %.2f",
            );
            changed |= slider_row(
                "edgetrees",
                "Trees there",
                "At the boundary there are this many times as many trees",
                &mut b.edge_tree_density,
                0.0,
                1.0,
                "x %.2f",
            );
            changed |= slider_row(
                "edgebushes",
                "Bushes there",
                "At the boundary the bushes are this many times as dense",
                &mut b.edge_bushes,
                0.0,
                10.0,
                "x %.2f",
            );
            changed |= slider_row(
                "edgeunder",
                "Undergrowth there",
                "At the boundary the undergrowth is this many times as dense",
                &mut b.edge_undergrowth,
                0.0,
                10.0,
                "x %.2f",
            );
        } else {
            let row = styled::row("Edge band", tip);
            let names = EDGES.map(|c| c.0);
            let current = EDGES.iter().position(|c| (c.1 - b.edge).abs() < 1e-4);
            if let Some(i) = styled::segmented("edge", &names, current, row.width) {
                b.edge = EDGES[i].1;
                changed = true;
            }
        }

        let mut selected = self.biomes.rule;
        changed |= crate::texture_rules_panel::rule_list(
            "biomerules",
            "Texture",
            &mut b.rules,
            &mut selected,
            view.groups,
            view.swatches,
            "Ground",
        );
        self.biomes.rule = selected;
        if let Some(r) = b.rules.get_mut(selected) {
            changed |= crate::texture_rules_panel::rule_fields(&format!("rule{selected}"), r, view);
        }

        changed
    }

    /// What grows of one sort: a set (of its kind) or keys (picked from the game's, on lines of their own).
    fn props_row(&mut self, e: &mut Editor, label: &str, p: &mut Props, sets: &[VegetationSet], kind: SetKind) -> bool {
        let what = if kind == SetKind::Building { "BUILDING_INSTANCE" } else { "VEGETATION_INSTANCE" };
        self.props_row_of(e, label, p, sets, kind, what)
    }

    /// [`Self::props_row`] with the keys picked among an element type's (`what`: a decal's, an effect's too).
    pub(crate) fn props_row_of(
        &mut self,
        e: &mut Editor,
        label: &str,
        p: &mut Props,
        sets: &[VegetationSet],
        kind: SetKind,
        what: &str,
    ) -> bool {
        let mut changed = false;
        gui::push_id(label);
        let row = styled::row(label, "A set from the projects, or keys of its own picked below");
        let preview = if p.set.is_empty() { format!("keys ({})", p.keys.len()) } else { p.set.clone() };
        gui::set_next_item_width(row.width);
        if gui::begin_combo("##set", &preview) {
            if gui::selectable("keys", p.set.is_empty(), 0) {
                p.set.clear();
                changed = true;
            }

            for s in sets.iter().filter(|s| s.kind == kind) {
                if gui::selectable(&s.name, p.set == s.name, 0) {
                    p.set.clone_from(&s.name);
                    changed = true;
                }
            }

            gui::end_combo();
        }

        if p.set.is_empty() {
            row.next_line();
            changed |= self.key_list(e, label, what, &mut p.keys, row.width, "");
        }

        gui::pop_id();
        changed
    }
}

/// The sets for the document (each frame: the areas' named props are looked for in them).
pub(crate) fn feed_sets(tool: &mut TileTool, e: &mut Editor) {
    let sets: Arc<Vec<VegetationSet>> = tool.vegetation_sets(e);
    if let Some(d) = document(e) {
        d.set_biome_sets(sets);
    }
}
