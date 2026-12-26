//! A shore biome in the biomes window (docs/plans/shore_biomes.md, step 5): given to the selected river or lake instead of drawn as an
//! area, its layers (each one's keys; in the advanced view the list and every layer's numbers) and its texture rules along the water.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_tile::biomes::Biome;
use wce_tile::layers::{Group, Kind, Layer, Place, Shape, Span, Stand};
use wce_tile::texture_rules::Range;
use wce_tile::vegetation_sets::{SetKind, VegetationSet};
use wce_tile_editor::tile_document::shores::SHORE_BIOME_ATTR;

use crate::biomes_panel::{metres_row, same_values, size_row, slider_row};
use crate::styled;
use crate::texture_rules_panel::RuleView;
use crate::tool::{TileTool, document, primary};

/// What a layer's keys are, for the key picker.
fn picker_kind(k: Kind) -> &'static str {
    match k {
        Kind::Vegetation => "VEGETATION_INSTANCE",
        Kind::Building => "BUILDING_INSTANCE",
        Kind::Decal => "ProjectedDecalInstance",
        Kind::Vfx => "VFXInstance",
    }
}

/// A span's ends as a row: a range bar (an end dragged onto the bar's end: none, any value) and, under it, each end's number, metres
/// (the span keeps the scene's units). Whether an end excludes its value is kept.
fn span_row(id: &str, label: &str, tip: &str, s: &mut Span, u: f32, lo: f32, hi: f32) -> bool {
    let row = styled::row(label, tip);
    gui::push_id(id);
    let bar = styled::Bar { domain: (lo, hi), step: 0.05, unit: "m", open_ends: true, fade: false };
    let shown = Range { lo: s.lo.map(|v| v * u), hi: s.hi.map(|v| v * u), fade: 0.0 };
    let mut r = shown;
    let (dragged, _) = styled::range_bar("bar", &mut r, &bar, row.width, true);
    row.next_line();
    let typed = crate::texture_rules_panel::range_fields(id, &mut r, &bar, row.width);
    gui::pop_id();

    // Only an end that changed is written back: the other keeps its value exactly.
    let mut changed = false;
    if (dragged || typed) && r.lo != shown.lo {
        s.lo = r.lo.map(|v| v / u);
        changed = true;
    }

    if (dragged || typed) && r.hi != shown.hi {
        s.hi = r.hi.map(|v| v / u);
        changed = true;
    }

    changed
}

/// A grid layer's slope condition: its toggle and its bar (degrees, soft ends); off, the layer lays on any slope.
fn slope_row(slope: &mut Option<Range>) -> bool {
    let first = Range { lo: None, hi: Some(25.0), fade: 8.0 };
    let mut on = slope.is_some();
    let (row, clicked) =
        styled::toggle_row("slope", "Slope", &mut on, "The ground's slope in degrees it lays on (thinning out at the soft ends)");
    let mut changed = false;
    if clicked {
        *slope = on.then_some(first);
        changed = true;
    }

    let bar = styled::Bar { domain: (0.0, 90.0), step: 1.0, unit: "deg", open_ends: true, fade: true };
    let mut shown = slope.unwrap_or(first);
    let (dragged, ask) = styled::range_bar("slopebar", &mut shown, &bar, row.width, slope.is_some());
    if ask || (dragged && slope.is_some()) {
        *slope = Some(shown);
        changed = true;
    }

    if let Some(r) = slope.as_mut() {
        row.next_line();
        changed |= crate::texture_rules_panel::range_fields("slope", r, &bar, row.width);
    }

    changed
}

/// A layer's sizes as a row: the least and how much more at most, two fields.
fn size_fields(id: &str, base: &mut f32, spread: &mut f32) -> bool {
    let row = styled::row("Sizes", "Its size: the least and how much more at most");
    let field = (row.width - gui::item_spacing().x) * 0.5;
    gui::set_next_item_width(field);
    let mut changed = gui::drag_float(&format!("##{id}base"), base, 0.01, 0.01, 1000.0, "least %.2f");
    if gui::is_item_hovered() {
        gui::set_tooltip("The least size (times the model's)");
    }

    gui::same_line();
    gui::set_next_item_width(field);
    changed |= gui::drag_float(&format!("##{id}spread"), spread, 0.01, 0.0, 1000.0, "+ %.2f");
    if gui::is_item_hovered() {
        gui::set_tooltip("How much more it may be at most");
    }

    changed
}

/// Whether a layer's sizes are shown: a building's need the non-vanilla features (twdll's building scale; without, it is laid at the
/// model's size whatever its layer says).
fn sized(e: &mut Editor, kind: Kind) -> bool {
    kind != Kind::Building || e.settings().non_vanilla_features()
}

impl TileTool {
    /// The selected river or lake, if one is selected alone.
    fn selected_water(&self, e: &mut Editor) -> Option<usize> {
        let sel = primary(e)?;
        (e.selection.items().len() == 1).then_some(())?;
        let d = document(e)?;
        let t = d.tile();
        (t.tscene().type_of(sel) == "SplineRiverInstance" || t.is_lake(sel)).then_some(sel)
    }

    /// A shore biome's "Lay it": give it to the selected river or lake; the water's shore now.
    pub(crate) fn shore_lay_rows(&mut self, e: &mut Editor, draft: &Biome) {
        gui::separator_text("Give it");
        let water = self.selected_water(e);
        let current = water.and_then(|w| document(e).map(|d| d.tile().shore_biome_of(w)));
        let same = current.as_ref().is_some_and(|b| b.name == draft.name && same_values(b, draft));
        let width = gui::content_region_avail().x;
        let tip = if water.is_none() {
            "Select a river or a lake first"
        } else {
            "The selected river or lake takes this shore as shown here (every water of that shore in the tile follows)"
        };
        if styled::wide_button(&format!("{}  Give the selected water this shore", icons::WAVES), width, water.is_some() && !same, tip)
            && let (Some(w), Some(d)) = (water, document(e))
        {
            // A built-in shore as it is stays the built-in one (it follows the shores' table); a changed one or a preset is the tile's
            // copy.
            if !wce_tile::biomes::builtin().iter().any(|b| b.name == draft.name && same_values(b, draft)) {
                d.adopt_biome(draft);
            }

            d.set_attribute(w, SHORE_BIOME_ATTR, &draft.name);
        }

        match (water, &current) {
            (Some(_), Some(b)) => gui::text_disabled(&format!("The selected water's shore: {}", b.name)),
            _ => gui::text_disabled("A shore biome is given to a river or a lake, not drawn."),
        }

        if let Some(d) = document(e) {
            let (reeds, stones) = d.tile().shore_counts();
            gui::text_disabled(&format!("The shores: {reeds} plant(s), {stones} rock(s) and stone(s)"));
        }
    }

    /// A shore biome's fields: its layers (each one's keys; advanced: the list and every number), its texture band and rules.
    pub(crate) fn shore_fields(&mut self, e: &mut Editor, b: &mut Biome, sets: &[VegetationSet], view: &RuleView) -> bool {
        let mut changed = false;
        if view.advanced {
            changed |= self.layer_list(b);
            let at = self.biomes.layer.min(b.layers.len().saturating_sub(1));
            if let Some(l) = b.layers.get_mut(at) {
                changed |= self.layer_fields(e, l, sets, view);
            }
        } else {
            gui::separator_text("What lies along the water");
            for (i, l) in b.layers.iter_mut().enumerate() {
                gui::push_id_int(i as i32);
                let kind = if l.kind == Kind::Building { SetKind::Building } else { SetKind::Vegetation };
                changed |= self.props_row_of(e, &l.name.clone(), &mut l.keys, sets, kind, picker_kind(l.kind));
                gui::pop_id();
            }
        }

        // The water's own buildings: their sizes need the non-vanilla features (twdll's building scale), as a biome's rocks.
        if view.advanced && e.settings().non_vanilla_features() {
            gui::separator_text("River features");
            let f = &mut b.feature_sizes;
            let rows: [(&str, &str, &str, &mut (f32, f32)); 4] = [
                ("fordsize", "Ford stones", "The stones lining a ford's ends", &mut f.ford_stones),
                ("rapidsize", "Rapids rocks", "The rapids' rocks out on the water (their tops stay as high over it)", &mut f.rapids),
                (
                    "fallsize",
                    "Falls rocks",
                    "A waterfall's rocks across its lip and at its foot (their tops stay as high)",
                    &mut f.falls_rocks,
                ),
                ("endsize", "End rocks", "The rocks at a cliff bank's ends and round a waterfall, on the banks", &mut f.end_rocks),
            ];
            for (id, label, tip, v) in rows {
                let tip =
                    format!("{tip}: their sizes, smallest to largest (times the model's). The mod packs must bring twdll's building scale");
                changed |= size_row(id, label, &tip, v);
            }
        }

        gui::separator_text("Texture");
        changed |= metres_row(
            "band",
            "Texture band",
            "How far from the water its texture rules reach (they fade out over the last part)",
            &mut b.edge,
            view.unit,
            0.0,
            60.0,
            "%.1f m",
        );
        let mut selected = self.biomes.rule;
        changed |=
            crate::texture_rules_panel::rule_list("shorerules", "Rules", &mut b.rules, &mut selected, view.groups, view.swatches, "Shore");
        self.biomes.rule = selected;
        if let Some(r) = b.rules.get_mut(selected) {
            changed |= crate::texture_rules_panel::rule_fields(&format!("shorerule{selected}"), r, view);
        }

        changed
    }

    /// The layers as a list: add (a copy of the selected), remove, earlier, later; select one.
    fn layer_list(&mut self, b: &mut Biome) -> bool {
        let n = b.layers.len();
        let at = self.biomes.layer.min(n.saturating_sub(1));
        let mut changed = false;
        let clicked = styled::section(
            "Layers",
            &[
                (icons::COPY, "dup", "Add a copy of the selected layer", n > 0),
                (icons::TRASH_2, "remove", "Remove the selected layer", n > 0),
                (icons::ARROW_BIG_UP, "up", "Earlier: it takes a place before the layers after it", at > 0),
                (icons::ARROW_BIG_DOWN, "down", "Later: it takes a place after the layers before it", at + 1 < n),
            ],
        );
        match clicked {
            Some(0) if n > 0 => {
                let mut l = b.layers[at].clone();
                l.name = format!("{} (copy)", l.name);
                b.layers.insert(at + 1, l);
                self.biomes.layer = at + 1;
                changed = true;
            }
            Some(1) if n > 0 => {
                b.layers.remove(at);
                self.biomes.layer = at.saturating_sub(1);
                changed = true;
            }
            Some(2) if at > 0 => {
                b.layers.swap(at, at - 1);
                self.biomes.layer = at - 1;
                changed = true;
            }
            Some(3) if at + 1 < n => {
                b.layers.swap(at, at + 1);
                self.biomes.layer = at + 1;
                changed = true;
            }
            _ => {}
        }

        if b.layers.is_empty() {
            gui::text_disabled("No layers.");
            return changed;
        }

        let line = gui::frame_height();
        let list_h = (line + gui::item_spacing().y) * (b.layers.len().clamp(2, 8) as f32) + 8.0;
        gui::begin_child("##layers", gui::v2(0.0, list_h), gui::CHILD_BORDERS, 0);
        for (i, l) in b.layers.iter().enumerate() {
            gui::push_id_int(i as i32);
            gui::align_text_to_frame_padding();
            if gui::selectable(&l.name, self.biomes.layer == i, 0) {
                self.biomes.layer = i;
            }

            // How it lays, at the row's right.
            let (lo, hi) = gui::item_rect();
            let what = format!("{} {}", l.kind.text(), if matches!(l.place, Place::Grid(_)) { "on the grid" } else { "along the edge" });
            let w = gui::calc_text_width(&what);
            let y = lo.y + (hi.y - lo.y - gui::text_line_height()) * 0.5;
            gui::window_draw_list().text(gui::v2(hi.x - w - 6.0, y), theme::u32(theme::dim()), &what);
            gui::pop_id();
        }

        gui::end_child();
        changed
    }

    /// A layer's fields (advanced): its name, keys and amount, then how it lays.
    fn layer_fields(&mut self, e: &mut Editor, l: &mut Layer, sets: &[VegetationSet], view: &RuleView) -> bool {
        let mut changed = false;
        let u = view.unit;
        gui::separator_text(&format!("{}  {}", icons::LAYERS, l.name));
        gui::push_id("layer");
        let row = styled::row("Name", "The layer's name");
        gui::set_next_item_width(row.width);
        changed |= gui::input_text("##name", None, &mut l.name, 128, 0);

        let kind = if l.kind == Kind::Building { SetKind::Building } else { SetKind::Vegetation };
        changed |= self.props_row_of(e, "Keys", &mut l.keys, sets, kind, picker_kind(l.kind));

        let row = styled::row("Amount", "Which of the water's amounts (the Inspector's rows) scales it; none: always as here");
        let mut g = l.group as usize;
        if let Some(i) = styled::segmented("group", &Group::NAMES, Some(g), row.width) {
            g = i;
            l.group = Group::parse(Group::NAMES[g]).unwrap_or_default();
            changed = true;
        }

        match &mut l.place {
            Place::Grid(gr) => {
                changed |= slider_row(
                    "density",
                    "Density",
                    "How many a square metre where everything holds (times the amount, if it scales it)",
                    &mut gr.density,
                    0.0,
                    5.0,
                    "%.3f / m2",
                );
                changed |= span_row(
                    "edge",
                    "From the edge",
                    "How far from the water's drawn edge (negative: on the water)",
                    &mut gr.edge,
                    u,
                    -20.0,
                    20.0,
                );
                changed |= span_row(
                    "depth",
                    "Water depth",
                    "How deep the water over the ground is (negative: dry ground)",
                    &mut gr.depth,
                    u,
                    -5.0,
                    5.0,
                );
                changed |= span_row("over", "Over the water", "How high the ground is over the water", &mut gr.over, u, -5.0, 10.0);
                if sized(e, l.kind) {
                    changed |= size_fields("size", &mut gr.size.base, &mut gr.size.spread);
                }

                let row = styled::row("Stands", "On the ground (sunk by some metres), or floating on the water");
                let water = matches!(gr.stand, Stand::Water);
                if let Some(i) = styled::segmented("stand", &["On the ground", "On the water"], Some(usize::from(water)), row.width) {
                    gr.stand = if i == 1 { Stand::Water } else { Stand::Ground(0.0) };
                    changed = true;
                }

                if let Stand::Ground(sink) = &mut gr.stand {
                    changed |= metres_row("sink", "Sunk by", "How deep it is sunk into the ground", sink, u, -1.0, 3.0, "%.2f m");
                }

                if let Some(c) = &mut gr.clump {
                    changed |= metres_row("clump", "Clump size", "How big its clumps are across", &mut c.size, u, 1.0, 60.0, "%.1f m");
                    changed |= slider_row(
                        "clumpshare",
                        "Clumps take",
                        "How much more of the shore its clumps take as the amount grows",
                        &mut c.factor,
                        0.0,
                        1.0,
                        "%.2f",
                    );
                }

                changed |=
                    metres_row("spacing", "Spacing", "How far apart its things stand at least", &mut gr.spacing, u, 0.0, 30.0, "%.1f m");
                changed |= slope_row(&mut gr.slope);
            }

            Place::Edge(ed) => {
                changed |= slider_row(
                    "chance",
                    "Chance",
                    "How likely a place along the bank (every 4 m, either side) takes one, times the amount",
                    &mut ed.chance.factor,
                    0.0,
                    2.0,
                    "%.3f",
                );
                changed |= metres_row(
                    "offset",
                    "Out from",
                    "How far out it lies from the waterline (or the water's drawn edge)",
                    &mut ed.offset.base,
                    u,
                    -10.0,
                    10.0,
                    "%.1f m",
                );
                match &mut ed.shape {
                    Shape::Single { size, sink, .. } => {
                        if sized(e, l.kind) {
                            changed |= size_fields("esize", &mut size.base, &mut size.spread);
                        }

                        changed |= metres_row("esink", "Sunk by", "How deep it is sunk into the ground", sink, u, -1.0, 3.0, "%.2f m");
                    }

                    Shape::Clump { radius } => {
                        changed |= metres_row(
                            "radius",
                            "Clump radius",
                            "How far from its middle a clump's decals lie",
                            radius,
                            u,
                            0.5,
                            10.0,
                            "%.1f m",
                        );
                    }
                }
            }
        }

        gui::pop_id();
        changed
    }
}
