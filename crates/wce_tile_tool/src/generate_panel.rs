//! The Generate tile panel (docs/plans/tile_generator.md, Phase 6; `wce_tile::tile_gen`, `tile_document::tile_gen`): shown in the
//! Inspector from Tile > Generate tile... The profile, the seed and a new one, each stage's main settings (drawn by the seed from the
//! profile's range until set to a value) and its reroll, Remove, and Save as variation. A change generates the tile again off the editor's
//! thread once the controls have been still for a moment; the results laid one after another while nothing else is edited make one undo
//! entry.

use std::time::{Duration, Instant};

use wce_editor::editor::Editor;
use wce_editor::{gui, icons};
use wce_tile::tile_gen::record::Record;
use wce_tile::tile_gen::{KnobKind, KnobUnit, stage_named};

use crate::styled;
use crate::tool::{TileTool, document, document_id};

/// How long the controls stay still before a change is generated.
const SETTLE: Duration = Duration::from_millis(500);

/// The panel's state.
#[derive(Default)]
pub struct GenerateUi {
    pub open: bool,

    /// The record being edited (the tile's, or the one to generate it with first), and since when a change of it waits to be generated.
    draft: Option<Record>,
    pending: Option<Instant>,

    /// What the last run made, or why it failed.
    status: String,
    failed: bool,
}

impl TileTool {
    /// Shows the Generate tile panel in the Inspector (Tile > Generate tile...).
    pub fn open_generate(&mut self, e: &mut Editor) {
        self.close_detail_panels();
        self.generate.open = true;
        self.generate.draft = None;
        self.generate.pending = None;
        self.generate.status.clear();
        self.generate_draft(e);
    }

    /// The record being edited: the tile's, else a new one (a seed from the clock, the tile set's profile or the first).
    fn generate_draft(&mut self, e: &mut Editor) -> Option<Record> {
        if self.generate.draft.is_none() {
            let d = document(e)?;
            self.generate.draft = Some(match d.tile_gen_record() {
                Some(r) => r.clone(),
                None => {
                    let profiles = wce_tile::tile_gen::profile::profiles();
                    let profile = profiles.for_tile_set(&d.tile_set_name()).or(profiles.profiles.first())?;
                    Record::new(u64::from(wce_tile::new_tile::clock_seed()), &profile.name)
                }
            });
        }

        self.generate.draft.clone()
    }

    /// The panel's profile or seed changed (`generate_panel profile|seed`, as its controls do): another profile starts from its own
    /// settings.
    pub(crate) fn generate_choose(&mut self, e: &mut Editor, profile: Option<&str>, seed: Option<u64>) -> Result<(), String> {
        let mut draft = self.generate_draft(e).ok_or("no tile")?;
        if let Some(name) = profile {
            if wce_tile::tile_gen::profile::profiles().named(name).is_none() {
                return Err(format!("no profile {name}"));
            }

            if name != draft.profile {
                draft = Record::new(draft.seed, name);
            }
        }

        if let Some(seed) = seed {
            draft.seed = seed;
        }

        self.generate_changed(draft, false);
        Ok(())
    }

    /// A change of the record: generated once the controls are still (`now`: at once, a button's).
    fn generate_changed(&mut self, record: Record, now: bool) {
        self.generate.draft = Some(record);
        self.generate.pending = Some(if now { Instant::now().checked_sub(SETTLE).unwrap_or_else(Instant::now) } else { Instant::now() });
    }

    /// Starts the waiting change when the controls have been still long enough, and lays what was generated (every frame, the panel
    /// shown or not).
    pub(crate) fn update_generate(&mut self, e: &mut Editor) {
        if let Some(at) = self.generate.pending
            && at.elapsed() >= SETTLE
            && !gui::is_any_item_active()
            && let Some(record) = self.generate.draft.clone()
        {
            self.generate.pending = None;
            if let Some(d) = document(e)
                && let Err(why) = d.start_tile_gen(record)
            {
                self.generate.status = why;
                self.generate.failed = true;
            }
        }

        let Some(d) = document(e) else { return };
        if let Some(result) = d.poll_tile_gen(false) {
            (self.generate.status, self.generate.failed) = match result {
                Ok(made) => (made, false),
                Err(why) => (why, true),
            };

            // Laid during the tool's update, after the editor published its documents this frame: published now, as the editor does
            // after any edit, before the tile's view runs over its elements (their indices moved).
            e.docs.update(&mut e.scene);
        }

        let Some(d) = document(e) else { return };

        // Nothing waiting or running: the panel shows the tile's record (an undo, a command changed it).
        if self.generate.pending.is_none()
            && !d.tile_gen_running()
            && let Some(r) = d.tile_gen_record()
            && self.generate.draft.as_ref() != Some(r)
        {
            self.generate.draft = Some(r.clone());
        }
    }

    /// The panel in the Inspector.
    pub(crate) fn inspect_generate(&mut self, e: &mut Editor) {
        if !self.generate.open {
            return;
        }

        if document_id(e).is_none() {
            self.generate.open = false;
            return;
        }

        if styled::inspector_header(
            &format!("{}  Generate tile (experimental)", icons::SPARKLES),
            "A new look for the tile by a seed: its ground, cliffs, woods and textures, from a profile. A change generates it again.",
        ) {
            self.generate.open = false;
            return;
        }

        let Some(mut draft) = self.generate_draft(e) else { return };
        let (generated, running, unit_scale) =
            document(e).map(|d| (d.tile_gen_record().is_some(), d.tile_gen_running(), d.project().unit_scale)).unwrap_or_default();
        let unit_scale = if unit_scale > 0.0 { unit_scale } else { 2.0 };
        let profiles = wce_tile::tile_gen::profile::profiles();
        let mut changed = false;

        // The profile and the seed.
        let row = styled::row("Profile", "How the tile is generated (tile_gen.toml): its relief, stages and their settings");
        gui::set_next_item_width(row.width);
        if gui::begin_combo("##gen_profile", &draft.profile) {
            for p in &profiles.profiles {
                let text = if p.description.is_empty() { p.name.clone() } else { format!("{}   {}", p.name, p.description) };
                if gui::selectable(&text, p.name == draft.profile, 0) && p.name != draft.profile {
                    // Another profile: its own settings (what was set over the last one goes).
                    draft = Record::new(draft.seed, &p.name);
                    changed = true;
                }
            }

            gui::end_combo();
        }

        let row = styled::row("Seed", "The number the tile is drawn from: the same seed and settings make the same tile");
        let button = gui::frame_height();
        gui::set_next_item_width((row.width - button - gui::item_spacing().x).max(60.0));
        let mut seed = i32::try_from(draft.seed % (i32::MAX as u64)).unwrap_or(0);
        if gui::input_int("##gen_seed", &mut seed) {
            draft.seed = u64::try_from(seed.max(0)).unwrap_or(0);
            changed = true;
        }

        gui::same_line();
        if styled::icon_button(icons::REFRESH_CW, "gen_new_seed", "A new seed (the settings set are kept)") {
            draft.seed = (draft.seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407) >> 33) % 1_000_000;
            self.generate_changed(draft.clone(), true);
        }

        let Some(profile) = profiles.named(&draft.profile).cloned() else {
            gui::text_disabled(&format!("No profile {}", draft.profile));
            return;
        };

        // The relief.
        gui::separator_text("Relief");
        let relief = (profile.relief.0 / unit_scale, profile.relief.1 / unit_scale);
        changed |= knob_row(
            "gen_relief",
            "Height",
            "How far the tile's heights span, from its lowest to its highest place",
            draft.relief.map(|v| v / unit_scale),
            relief,
            (relief.0 * 0.25, relief.1 * 2.0),
            false,
            "m",
            |v| draft.relief = v.map(|v| v * unit_scale),
        );

        // Each stage: its reroll and its knobs.
        for sc in &profile.stages {
            let Some(stage) = stage_named(&sc.kind) else { continue };
            let title = format!("{}{}", sc.id()[..1].to_uppercase(), &sc.id()[1..]);
            let reroll =
                styled::section(&title, &[(icons::REFRESH_CW, "gen_reroll", "Reroll: a new seed for this stage alone", generated)]);
            if reroll.is_some() {
                draft.reroll(sc.id());
                self.generate_changed(draft.clone(), true);
            }

            let params = wce_tile::tile_gen::profile::Params(&sc.params);
            for k in stage.knobs() {
                let id = format!("gen_{}_{}", sc.id(), k.key);
                let set = draft.set_value(sc.id(), k.key).cloned();
                match k.kind {
                    KnobKind::Number { min, max, whole, unit } => {
                        let to_shown = |v: f64| match unit {
                            KnobUnit::Units => v / unit_scale,
                            KnobUnit::Share => v * 100.0,
                            _ => v,
                        };
                        let from_shown = |v: f64| match unit {
                            KnobUnit::Units => v * unit_scale,
                            KnobUnit::Share => v / 100.0,
                            _ => v,
                        };
                        let suffix = match unit {
                            KnobUnit::Plain => "",
                            KnobUnit::Metres | KnobUnit::Units => "m",
                            KnobUnit::Degrees => "deg",
                            KnobUnit::Share => "%",
                        };
                        let range = params.range(k.key, (min, max));
                        let value = set.as_ref().and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64))).map(to_shown);
                        let stage_id = sc.id().to_owned();
                        let key = k.key;
                        changed |= knob_row(
                            &id,
                            k.label,
                            k.help,
                            value,
                            (to_shown(range.0), to_shown(range.1)),
                            (to_shown(min), to_shown(max)),
                            whole,
                            suffix,
                            |v| {
                                let v = v.map(|v| {
                                    let v = from_shown(v);
                                    if whole { toml::Value::Integer(v.round() as i64) } else { toml::Value::Float(v) }
                                });
                                draft.set(&stage_id, key, v);
                            },
                        );
                    }
                    KnobKind::Biome => {
                        let biomes = params.weights(k.key, &[]);
                        let chosen = set.as_ref().and_then(|v| v.as_str().map(str::to_owned));
                        let row = styled::row(k.label, k.help);
                        gui::set_next_item_width(row.width);
                        let shown = chosen.clone().unwrap_or_else(|| {
                            format!("From seed ({})", biomes.iter().map(|(b, _)| b.as_str()).collect::<Vec<_>>().join(", "))
                        });
                        if gui::begin_combo(&format!("##{id}"), &shown) {
                            if gui::selectable("From seed", chosen.is_none(), 0) && chosen.is_some() {
                                draft.set(sc.id(), k.key, None);
                                changed = true;
                            }

                            for (b, _) in &biomes {
                                if gui::selectable(b, chosen.as_deref() == Some(b.as_str()), 0) {
                                    draft.set(sc.id(), k.key, Some(toml::Value::String(b.clone())));
                                    changed = true;
                                }
                            }

                            gui::end_combo();
                        }
                    }
                }
            }
        }

        if changed {
            self.generate_changed(draft, false);
        } else if self.generate.draft.as_ref() != Some(&draft) {
            self.generate.draft = Some(draft);
        }

        // What it made, the buttons.
        gui::separator();
        let width = gui::content_region_avail().x;
        let busy = running || self.generate.pending.is_some();
        if !generated && !busy {
            if styled::primary_button(&format!("{}  Generate", icons::SPARKLES), width, true, "Generate the tile with these settings")
                && let Some(record) = self.generate.draft.clone()
            {
                self.generate_changed(record, true);
            }
        } else {
            let half = (width - gui::item_spacing().x) * 0.5;
            if styled::primary_button(
                &format!("{}  Save as variation", icons::SAVE),
                half,
                generated && !busy,
                "Save the tile as a new variation of its tile (the next free name: aa, ab, ...); the editor goes on with the new one",
            ) && let Some(id) = document_id(e)
            {
                match self.save_as_variation(e, id) {
                    Ok(msg) => (self.generate.status, self.generate.failed) = (msg, false),
                    Err(why) => (self.generate.status, self.generate.failed) = (why, true),
                }
            }

            gui::same_line();
            if styled::wide_button(
                &format!("{}  Remove", icons::TRASH_2),
                half,
                generated && !busy,
                "Take what the generator made off the tile (your own edits are kept)",
            ) && let Some(d) = document(e)
            {
                d.remove_tile_gen();
                self.generate.status.clear();
            }
        }

        gui::spacing();
        gui::push_text_wrap_pos(0.0);
        if busy {
            gui::text_disabled("Generating...");
        } else if self.generate.failed {
            gui::text_colored(wce_editor::theme::error(), &self.generate.status);
        } else if !self.generate.status.is_empty() {
            gui::text_disabled(&self.generate.status.replace("; ", "\n"));
        }

        gui::pop_text_wrap_pos();
    }
}

/// A knob's row: a slider showing the value set, or the profile's range while the seed draws it ("from seed"); a reset button once set.
/// `set` is called with the new value (None: from the seed again) when it changes; true then.
#[allow(clippy::too_many_arguments, reason = "a row's label, tip, value, ranges, kind and setter")]
fn knob_row(
    id: &str,
    label: &str,
    tip: &str,
    value: Option<f64>,
    seed_range: (f64, f64),
    limits: (f64, f64),
    whole: bool,
    suffix: &str,
    mut set: impl FnMut(Option<f64>),
) -> bool {
    let row = styled::row(label, tip);
    let button = gui::frame_height();
    gui::set_next_item_width((row.width - button - gui::item_spacing().x).max(60.0));
    let precision = if whole {
        "%.0f"
    } else if limits.1 - limits.0 <= 5.0 {
        "%.2f"
    } else {
        "%.0f"
    };
    let shown = |v: f64| {
        if whole {
            format!("{v:.0}")
        } else if limits.1 - limits.0 <= 5.0 {
            format!("{v:.2}")
        } else {
            format!("{v:.0}")
        }
    };
    // ImGui's format: the value's, or a text alone while the seed draws it (a percent sign doubled).
    let suffix = suffix.replace('%', "%%");
    let format = match value {
        Some(_) => format!("{precision} {suffix}"),
        None if (seed_range.1 - seed_range.0).abs() < 1e-9 => format!("From seed: {} {suffix}", shown(seed_range.0)),
        None => format!("From seed: {} to {} {suffix}", shown(seed_range.0), shown(seed_range.1)),
    };
    let mut v = value.unwrap_or((seed_range.0 + seed_range.1) * 0.5) as f32;
    let mut changed = false;
    // While the seed draws it: no grab (the value it would show is not the tile's) and the text dimmed.
    if value.is_none() {
        gui::push_style_color(gui::COL_SLIDER_GRAB, gui::style_color(gui::COL_FRAME_BG));
        gui::push_style_color(gui::COL_TEXT, gui::style_color(gui::COL_TEXT_DISABLED));
    }

    let moved = gui::slider_float(&format!("##{id}"), &mut v, limits.0 as f32, limits.1 as f32, &format);
    if value.is_none() {
        gui::pop_style_color(2);
    }

    if moved {
        let v = if whole { f64::from(v).round() } else { f64::from(v) };
        set(Some(v));
        changed = true;
    }

    gui::same_line();
    if styled::icon_button_enabled(icons::UNDO_2, &format!("{id}_reset"), value.is_some(), "From the seed again (the profile's range)") {
        set(None);
        changed = true;
    }

    changed
}
