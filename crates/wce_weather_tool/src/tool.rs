//! The tool: documents, lighting the scene, the sample map, the Files / Properties / Weather scene panels and the menus.

use std::any::Any;
use std::path::PathBuf;

use wce_editor::editor::Editor;
use wce_editor::tool::Tool;
use wce_editor::{gui, icons, styled, theme};
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_editor_core::document::Document;
use wce_editor_core::selection::Selection;
use wce_formats::c_num::printf_g_prec;
use wce_formats::env_value::{ValueKind, format_value, parse_value};
use wce_formats::xml_doc::{XmlDoc, decode_entities, encode_entities};
use wce_foundation::log;
use wce_foundation::math::Float3;
use wce_render::renderer::View;
use wce_scene::environment::{EnvironmentParams, read_environment};
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_vfs::normalize;
use wce_weather::sample_map_document::SampleMapDocument;
use wce_weather::xml_file_document::{Op, Source, XmlFileDocument};

use crate::picker::WeatherPicker;

struct Category {
    label: &'static str,
    prefix: &'static str,
    ext: &'static str,
}

// VFX files are the VFX tool's (docs/plans/vfx_tool.md); weather_definitions.xml, the only one the game reads, is the Weather definitions
// panel's (docs/plans/weather_definitions_panel.md).
const CATEGORIES: [Category; 2] = [
    Category { label: "Battle environments", prefix: "", ext: ".environment" },
    Category { label: "Lighting (campaign, porthole)", prefix: "", ext: ".lighting" },
];

const VIEWS: [(View, &str); 11] = [
    (View::Final, "Final"),
    (View::HdrRaw, "HDR raw"),
    (View::Albedo, "Albedo"),
    (View::Normal, "Normal"),
    (View::Specular, "Specular"),
    (View::Depth, "Depth"),
    (View::SkyCube, "Sky cube"),
    (View::Bloom, "Bloom"),
    (View::Quarter, "Quarter"),
    (View::ToneMapped, "Tone mapped"),
    (View::Ao, "AO"),
];

/// Renderer view `n` (0 final ... 10 AO), clamped.
pub fn view_of(n: i32) -> View {
    VIEWS[n.clamp(0, 10) as usize].0
}

const MOD: [f32; 4] = [0.55, 0.85, 1.0, 1.0];

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn element_label(doc: &XmlDoc, e: usize) -> String {
    let mut label = doc.elements()[e].name.clone();
    if let Some(n) = doc.get(e, "name").or_else(|| doc.get(e, "inst_name")) {
        label += &format!("  '{n}'");
    }

    label
}

fn contains_ci(hay: &str, needle: &str) -> bool {
    needle.is_empty() || hay.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
}

/// A structural edit asked for by a context menu, applied after the tree is drawn (it changes the element indices).
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    op: Op,
    elem: usize,
    attr: usize,
    name: String,
    value: String,
}

pub struct WeatherTool {
    tile_was_open: bool,

    // Lighting the scene.
    default_env: EnvironmentParams,
    default_env_loaded: bool,
    /// The tool's document when it is an .environment / .lighting file (it lights the scene, live while it is edited).
    pub(crate) env_doc: DocumentId,

    /// The environment that lit the scene last (its path, its parameters as the packs or the project have it): it goes on lighting the scene
    /// while the tool's document is another kind of file (an .xml opened from disk).
    last_env: Option<(String, EnvironmentParams)>,

    /// The game's preferences.script.txt.
    output_gamma: f32,
    output_brightness: f32,

    /// What the viewport rendered last frame (menus read it).
    pub(crate) last_params: EnvironmentParams,

    // File browser.
    category: usize,
    pub(crate) filter: String,
    listing: Vec<String>,
    pub(crate) listing_dirty: bool,

    // Properties tree.
    attr_filter: String,
    new_name: String,
    new_value: String,
    gesture: u64,
    select_after: Option<usize>,
    pending: Option<Pending>,

    // Sample map.
    pub(crate) scene_seed: i32,
    pub(crate) scene_count: i32,

    pub(crate) picker: WeatherPicker,

    /// The sun handle, the focus pick, compare, the tone curve and histogram (visual.rs).
    pub(crate) visual: crate::visual::Visual,

    /// The Mix section: the open file cross-faded with another, saved as a new file (mix.rs).
    pub(crate) mix: crate::mix::Mix,

    /// The Weather gallery window (gallery.rs).
    pub(crate) gallery: crate::gallery::Gallery,

    /// The Inspector's sky strips (sky_strip.rs).
    pub(crate) sky: crate::sky_strip::SkyStrips,

    /// The reference screenshot and its colour comparison (reference.rs).
    pub(crate) reference: crate::reference::Reference,

    /// The Weather definitions panel: weather_definitions.xml as a table (definitions_panel.rs).
    pub(crate) definitions: crate::definitions_panel::DefinitionsPanel,

    /// A file to open once the panels are drawn (the mix just saved).
    open_after: Option<String>,
}

impl Default for WeatherTool {
    fn default() -> Self {
        Self {
            tile_was_open: false,
            default_env: EnvironmentParams::default(),
            default_env_loaded: false,
            env_doc: 0,
            last_env: None,
            output_gamma: 2.2,
            output_brightness: 1.0,
            last_params: EnvironmentParams::default(),
            category: 0,
            filter: String::new(),
            listing: vec![],
            listing_dirty: true,
            attr_filter: String::new(),
            new_name: String::new(),
            new_value: String::new(),
            gesture: 1,
            select_after: None,
            pending: None,
            scene_seed: 1,
            scene_count: 16,
            picker: WeatherPicker::default(),
            visual: crate::visual::Visual::default(),
            mix: crate::mix::Mix::default(),
            gallery: crate::gallery::Gallery::default(),
            sky: crate::sky_strip::SkyStrips::default(),
            reference: crate::reference::Reference::default(),
            definitions: crate::definitions_panel::DefinitionsPanel::default(),
            open_after: None,
        }
    }
}

pub(crate) fn find_xml(e: &mut Editor, id: DocumentId) -> Option<&mut XmlFileDocument> {
    if id == 0 { None } else { e.docs.find_as_mut::<XmlFileDocument>(id) }
}

/// The Weather tool's document (the file it edits), when it is open.
pub(crate) fn active_xml(e: &mut Editor) -> Option<&mut XmlFileDocument> {
    let id = e.docs.of_tool(WEATHER_TOOL_ID).unwrap_or(0);
    find_xml(e, id)
}

/// The Weather tool's id: the owner of its documents.
pub const WEATHER_TOOL_ID: &str = "weather";

fn is_environment_doc(e: &Editor, id: DocumentId) -> bool {
    e.docs.find_as::<XmlFileDocument>(id).is_some_and(|x| x.is_environment())
}

impl WeatherTool {
    /// The document that lights the scene (the tool's document when it is an .environment / .lighting file).
    pub fn environment_document<'a>(&self, e: &'a mut Editor) -> Option<&'a mut XmlFileDocument> {
        find_xml(e, self.env_doc)
    }

    pub fn picker(&mut self) -> &mut WeatherPicker {
        &mut self.picker
    }

    /// The sample map is the stand-in scene of this tool: made when nothing else brings a ground (an open tile does), hidden and shown again
    /// by the document manager.
    fn ensure_sample_map(&mut self, e: &mut Editor) {
        if e.vfs().is_none() || e.docs.shows_scene() {
            return;
        }

        if e.docs.order().iter().any(|&id| e.docs.find_as::<SampleMapDocument>(id).is_some()) {
            return;
        }

        self.reroll(e);
    }

    pub(crate) fn reroll(&mut self, e: &mut Editor) {
        let Some(files) = e.files() else { return };
        for id in e.docs.order().to_vec() {
            if e.docs.find_as::<SampleMapDocument>(id).is_some() {
                e.selection.remove_document(id);
                e.docs.close(&mut e.scene, id);
            }
        }

        let doc = SampleMapDocument::new(&*files, self.scene_seed as u32, self.scene_count as usize);
        let ext = doc.info().bounds_max - doc.info().bounds_min;
        let n = doc.info().buildings;
        if let Err(msg) = e.docs.add(&mut e.scene, Box::new(doc), WEATHER_TOOL_ID) {
            e.status(&msg, true);
            return;
        }

        // With a tile open the camera stays on the tile.
        if !e.docs.shows_scene() {
            e.viewport.controller().set_orbit(0.6, 0.35, 60.0f32.max(ext.x.max(ext.z) * 0.9), Float3::new(0.0, 5.0, 0.0));
        }

        e.status(&format!("Test map: {n} buildings."), false);
    }

    // ---- panels

    fn draw_files(&mut self, e: &mut Editor) {
        if !gui::begin("Files", None, 0) {
            gui::end();
            return;
        }

        let Some(vfs) = e.vfs().cloned() else {
            gui::text_wrapped("The game packs are not mounted. Check the status line.");
            gui::end();
            return;
        };

        gui::set_next_item_width(-1.0);
        if gui::begin_combo("##cat", CATEGORIES[self.category].label) {
            for (i, c) in CATEGORIES.iter().enumerate() {
                if gui::selectable(c.label, i == self.category, 0) {
                    self.category = i;
                    self.listing_dirty = true;
                }
            }

            gui::end_combo();
        }

        gui::set_next_item_width(-1.0);
        if gui::input_text("##filter", Some(&format!("{}  Search…", icons::SEARCH)), &mut self.filter, 256, 0) {
            self.listing_dirty = true;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Lists only the files whose path contains this.");
        }

        if self.listing_dirty {
            let c = &CATEGORIES[self.category];
            self.listing = vfs.list(c.prefix, c.ext).into_iter().filter(|p| contains_ci(p, &self.filter)).map(str::to_owned).collect();
            self.listing_dirty = false;
        }

        gui::align_text_to_frame_padding();
        gui::text_colored(theme::dim(), &format!("{} files", self.listing.len()));
        let gallery = format!("{}  Gallery", icons::LAYOUT_GRID);
        let w = gui::button_width(&gallery);
        gui::same_line();
        gui::set_cursor_pos_x(gui::cursor_pos_x() + (gui::content_region_avail().x - w).max(0.0));
        if styled::wide_button(
            &gallery,
            w,
            true,
            "Thumbnails of the listed .environment files, each drawn on this scene from the camera: click one to open it.",
        ) {
            self.gallery.open = true;
        }

        gui::begin_child("list", gui::v2(0.0, 0.0), 0, 0);
        let mut open = None;
        let listing = &self.listing;
        gui::clipped(listing.len(), |i| {
            let p = &listing[i];
            let is_mod = vfs.owner(p).is_some_and(|o| vfs.packs()[o].is_mod);
            if is_mod {
                gui::push_style_color(gui::COL_TEXT, gui::v4(MOD[0], MOD[1], MOD[2], MOD[3]));
            }

            if gui::selectable(p, false, gui::SELECTABLE_ALLOW_DOUBLE_CLICK) && gui::is_mouse_double_clicked(0) {
                open = Some(p.clone());
            }

            if is_mod {
                gui::pop_style_color(1);
            }

            if gui::is_item_hovered() {
                let tip = vfs
                    .owners(p)
                    .iter()
                    .enumerate()
                    .map(|(k, &o)| format!("{}{}", vfs.packs()[o].name, if k == 0 { "  (wins)" } else { "" }))
                    .collect::<Vec<_>>();
                gui::set_tooltip(&tip.join("\n"));
            }
        });

        gui::end_child();
        gui::end();
        if let Some(p) = open {
            match e.open_path_from(self, &p, true, true) {
                Ok(msg) => e.status(&msg, false),
                Err(msg) => e.status(&msg, true),
            }
        }
    }

    /// The Weather scene panel's Weather effects section: precipitation on or off and again, the weather definition and its effects, the
    /// wind, the battle's season and snow, the particles.
    fn draw_effects(&mut self, e: &mut Editor) {
        if !gui::collapsing_header("Weather effects", 0) {
            return;
        }

        let e_scene_season = e.scene.vegetation_season.clone();
        let Some(r) = e.renderer() else { return };
        let p = r.particles();
        let (row, _) = styled::toggle_row(
            "wfxprecip",
            "Precipitation",
            &mut p.enabled,
            "Draws the weather definition's precipitation in the viewport.",
        );
        let restart = format!("{}  Restart", icons::REFRESH_CW);
        if styled::wide_button(&restart, gui::button_width(&restart).min(row.width), true, "Starts the precipitation over.") {
            p.restart();
        }

        let fx = p.effect();
        let d = fx.definition.clone();
        let emitters = fx.emitters.iter().map(|em| format!("{} / {} / {}", em.library, em.instance, em.name)).collect::<Vec<_>>();
        let notes = fx.notes.clone();
        let (alive, capacity, errors) = (p.alive(), p.capacity(), p.errors().to_vec());
        info_row(
            "Definition",
            "The weather definition in use: its name, kind and severity.",
            &format!("{} ({}, severity {})", if d.name.is_empty() { "(none)" } else { &d.name }, d.kind, d.severity),
        );
        let mut effects = if d.vfx1.is_empty() { "(none)".to_owned() } else { format!("vfx/{}.xml", d.vfx1) };
        if !d.vfx2.is_empty() {
            effects += &format!(", vfx/{}.xml", d.vfx2);
        }

        info_row("Effect", "The weather definition's VFX files.", &effects);
        let random = self.last_params.wind_dir_random;
        info_row(
            "Wind direction",
            "Degrees. With wind_dir_random in the file, the game picks it at random for each battle.",
            &format!("{:.1}°{}", r.wind_direction_degrees(&self.last_params), if random { " (random per battle)" } else { "" }),
        );
        if random {
            gui::same_line();
            let label = format!("{}  New battle direction", icons::COMPASS);
            if styled::wide_button(&label, gui::button_width(&label), true, "Rolls another random direction, as a new battle does.") {
                r.settings.wind_dir_seed = r.settings.wind_dir_seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            }
        }

        let w = r.wind();
        info_row(
            "Wind",
            "The wind's strength now, and the weather definition's range for it.",
            &format!(
                "{:.3} (min {}, max {})",
                w.strength,
                printf_g_prec(f64::from(d.wind_size_min), 3),
                printf_g_prec(f64::from(d.wind_size_max), 3),
            ),
        );
        info_row(
            "Gusts",
            "The last gust's size and length, and when the next one is rolled.",
            &format!("last {:.3} for {:.2} s, next roll in {:.2} s", w.gust_size, w.gust_duration, w.cooldown.max(0.0)),
        );
        info_row(
            "VFX wind",
            "The wind the particles move with.",
            &format!("({:.2}, {:.2}, {:.2})", w.vfx_velocity.x, w.vfx_velocity.y, w.vfx_velocity.z),
        );
        info_row("g_wind", "The wind the shaders get (g_wind).", &format!("({:.3}, {:.3})", w.smoothed.x, w.smoothed.y));
        styled::section("Battle", &[]);
        gui::text_disabled("Not stored in the weather files.");
        // The battle's season the renderer sends (g_season_type: summer 1 and winter 3 measured, spring 0 and autumn 2 by their order;
        // no shader reads it). A tile's season (its climate and season chips) sets it while one is open.
        let from_tile = !e_scene_season.is_empty();
        let season_tip = if from_tile {
            "The battle's season (g_season_type): the open tile's season sets it (the tile's season chip)."
        } else {
            "The battle's season the game sends the shaders (g_season_type; no shader reads it: kept as the game has it)."
        };
        let row = styled::row("Season", season_tip);
        gui::begin_disabled(from_tile);
        gui::set_next_item_width(row.width);
        gui::combo("##season", &mut r.settings.season, &["spring", "summer", "autumn", "winter"]);
        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(season_tip);
        }

        let snow_tip = "Snow on the map's ground (g_snow_mask).";
        let row = styled::row("Snow", snow_tip);
        if styled::toggle_chip("wfxsnow", "On the map", r.settings.snow_cover, row.width, snow_tip) {
            r.settings.snow_cover = !r.settings.snow_cover;
        }

        styled::section("Particles", &[]);
        info_row("Alive", "The particles alive now, and the room for them.", &format!("{alive} / {capacity}"));
        for em in &emitters {
            gui::bullet_text(em);
        }

        for n in &notes {
            gui::text_colored(theme::warning(), n);
        }

        for err in &errors {
            gui::text_colored(theme::error(), err);
        }
    }

    fn draw_scene_bar(&mut self, e: &mut Editor) {
        if !gui::begin("Weather scene", None, 0) {
            gui::end();
            return;
        }

        let Some(r) = e.renderer() else {
            gui::text_disabled("Renderer unavailable (see the status line).");
            gui::end();
            return;
        };

        let mut v = VIEWS.iter().position(|(view, _)| *view == r.settings.view).unwrap_or(0) as i32;
        let row = styled::row("View", "What the viewport shows: the final image, or one of the renderer's buffers.");
        gui::set_next_item_width(row.width);
        if gui::combo("##view", &mut v, &VIEWS.map(|(_, name)| name)) {
            r.settings.view = view_of(v);
        }

        let errors = r.errors().to_vec();
        let row = styled::row("Sample map", "The stand-in scene of buildings the files light while no tile is open.");
        let reroll = format!("{}  Re-roll", icons::REFRESH_CW);
        let sp = gui::item_spacing().x;
        let labels = gui::calc_text_width("Seed") + gui::calc_text_width("Buildings");
        let field = ((row.width - labels - gui::button_width(&reroll) - sp * 4.0) * 0.5).clamp(60.0, 140.0);
        gui::text_colored(theme::dim(), "Seed");
        gui::same_line();
        gui::set_next_item_width(field);
        gui::input_int("##seed", &mut self.scene_seed);
        if gui::is_item_hovered() {
            gui::set_tooltip("The sample map's seed: another seed, another layout (Re-roll makes it).");
        }

        gui::same_line();
        gui::text_colored(theme::dim(), "Buildings");
        gui::same_line();
        gui::set_next_item_width(field);
        gui::input_int("##count", &mut self.scene_count);
        if gui::is_item_hovered() {
            gui::set_tooltip("How many buildings the sample map has (1 to 100; Re-roll makes it).");
        }

        self.scene_count = self.scene_count.clamp(1, 100);
        gui::same_line();
        if styled::wide_button(&reroll, gui::button_width(&reroll), true, "Makes the sample map again with this seed and count.") {
            self.reroll(e);
        }

        let env_title = find_xml(e, self.env_doc).map(|x| x.title());
        let lit_by = match (env_title, &self.last_env) {
            (Some(t), _) => t,
            (None, Some((path, _))) if e.docs.of_tool(WEATHER_TOOL_ID).is_some() => format!("{path} (the last one open, as saved)"),
            _ => "(none open: the default dry day)".to_owned(),
        };

        styled::row("Lit by", "The environment file that lights the viewport.");
        gui::text(&lit_by);
        let shown = self.last_params.clone();
        self.visual.draw_panel(e, self.env_doc, &shown);
        if let Some(path) = self.mix.draw(e, self.env_doc) {
            self.open_after = Some(path);
        }

        self.reference.draw_panel(e);
        self.draw_effects(e);

        if !errors.is_empty() {
            gui::text_colored(theme::error(), &format!("{}  Render errors (hover)", icons::TRIANGLE_ALERT));
            if gui::is_item_hovered() {
                gui::set_tooltip(&errors.iter().map(|e| format!("{e}\n")).collect::<String>());
            }
        }

        gui::end();
    }

    // ---- properties tree (the legacy editor's central view)

    fn draw_properties(&mut self, e: &mut Editor) {
        if !gui::begin("Properties", None, 0) {
            gui::end();
            return;
        }

        let id = e.docs.of_tool(WEATHER_TOOL_ID).unwrap_or(0);
        if find_xml(e, id).is_some() {
            self.draw_document(e, id);
        } else {
            gui::text_colored(theme::dim(), "Open a file from the Files list, or File > Open file.");
        }

        gui::end();
    }

    fn draw_document(&mut self, e: &mut Editor, id: DocumentId) {
        let (mut save, mut revert) = (false, false);
        {
            let Some(d) = e.docs.find_as_mut::<XmlFileDocument>(id) else { return };
            let src = d.source().clone();
            gui::text_colored(theme::dim(), &if src.vfs_path.is_empty() { src.disk.display().to_string() } else { src.vfs_path.clone() });
            gui::same_line();
            gui::text_colored(theme::dim(), &format!("  [{}]", src.label));
            let save_label = format!("{}  Save", icons::SAVE);
            let save_tip = format!("Saves the file to {}.", d.default_save_path().display());
            if styled::wide_button(&save_label, gui::button_width(&save_label), true, &save_tip) {
                save = true;
            }

            gui::same_line();
            let revert_label = format!("{}  Revert", icons::UNDO_2);
            if styled::wide_button(
                &revert_label,
                gui::button_width(&revert_label),
                d.modified(),
                "File > Revert > To saved: the file as it was when opened or last saved (not undoable).",
            ) {
                revert = true;
            }

            gui::same_line();
            gui::set_next_item_width(-1.0);
            gui::input_text("##af", Some(&format!("{}  Filter attributes…", icons::SEARCH)), &mut self.attr_filter, 128, 0);
            if gui::is_item_hovered() {
                gui::set_tooltip("Shows only the attributes whose names contain this.");
            }
        }

        if gui::begin_tab_bar("views") {
            if gui::begin_tab_item("Properties", 0) {
                gui::begin_child("tree", gui::v2(0.0, 0.0), 0, 0);
                if let Some(d) = e.docs.find_as_mut::<XmlFileDocument>(id) {
                    for r in d.xml().roots().to_vec() {
                        self.draw_element(&mut e.selection, d, r);
                    }
                }

                gui::end_child();
                self.apply_pending(e, id);
                gui::end_tab_item();
            }

            if gui::begin_tab_item("Changes", 0) {
                if let Some(d) = e.docs.find_as_mut::<XmlFileDocument>(id) {
                    draw_changes(d);
                }

                gui::end_tab_item();
            }

            gui::end_tab_bar();
        }

        if save {
            let _ = CommandRegistry::run(e, "save");
        }

        if revert {
            e.revert_active();
        }
    }

    fn draw_element(&mut self, sel: &mut Selection, d: &mut XmlFileDocument, e: usize) {
        let el = d.xml().elements()[e].clone();
        let doc = d.id();
        gui::push_id_int(e as i32);
        let any_mod = (0..el.attrs.len()).any(|a| d.xml().attr_modified(e, a));
        if any_mod {
            gui::push_style_color(gui::COL_TEXT, theme::v4(theme::modified()));
        }

        let mut flags = if el.parent.is_none() { gui::TREE_DEFAULT_OPEN } else { 0 };
        let me = SourceRef { doc, item: e as u64 };
        if sel.contains(me) {
            flags |= gui::TREE_SELECTED;
        }

        let open = gui::tree_node_ex_id("##el", flags, &element_label(d.xml(), e));
        if any_mod {
            gui::pop_style_color(1);
        }

        // The Inspector shows it too.
        if gui::is_item_clicked() && !gui::is_item_toggled_open() {
            sel.set(me);
        }

        if self.select_after == Some(e) {
            gui::set_scroll_here_y(0.5);
            self.select_after = None;
        }

        if gui::begin_popup_context_item("elctx") {
            let pending =
                |op, name: &str, value: &str| Some(Pending { op, elem: e, attr: 0, name: name.to_owned(), value: value.to_owned() });
            gui::text_disabled(&el.name);
            gui::separator();
            if gui::menu_item("Duplicate", None, false, true) {
                self.pending = pending(Op::Duplicate, "", "");
            }

            if gui::menu_item("Delete", None, false, true) {
                self.pending = pending(Op::Remove, "", "");
            }

            if gui::menu_item("Move up", None, false, true) {
                self.pending = pending(Op::MoveUp, "", "");
            }

            if gui::menu_item("Move down", None, false, true) {
                self.pending = pending(Op::MoveDown, "", "");
            }

            if gui::begin_menu("Add child element") {
                gui::set_next_item_width(220.0);
                let go = gui::input_text("##cn", Some("element name, Enter to add"), &mut self.new_name, 96, gui::INPUT_ENTER_RETURNS_TRUE);
                if go && !self.new_name.is_empty() {
                    self.pending = pending(Op::AddChild, &self.new_name, "");
                    self.new_name.clear();
                    gui::close_current_popup();
                }

                gui::end_menu();
            }

            if gui::begin_menu("Add attribute") {
                gui::set_next_item_width(220.0);
                gui::input_text("##an", Some("attribute name"), &mut self.new_name, 96, 0);
                gui::set_next_item_width(220.0);
                let go = gui::input_text("##av", Some("value, Enter to add"), &mut self.new_value, 256, gui::INPUT_ENTER_RETURNS_TRUE);
                if go && !self.new_name.is_empty() {
                    self.pending = pending(Op::AddAttr, &self.new_name, &self.new_value);
                    self.new_name.clear();
                    self.new_value.clear();
                    gui::close_current_popup();
                }

                gui::end_menu();
            }

            if gui::begin_menu("Rename (name attribute)") {
                if gui::is_window_appearing() {
                    self.new_value = d.xml().get(e, "name").unwrap_or_default();
                }

                gui::set_next_item_width(220.0);
                if gui::input_text("##rn", None, &mut self.new_value, 256, gui::INPUT_ENTER_RETURNS_TRUE) {
                    match d.xml().find_attr(e, "name") {
                        Some(k) => {
                            let quote = d.xml().elements()[e].attrs[k].quote;
                            d.set_attr(e, k, encode_entities(self.new_value.as_bytes(), quote), 0);
                        }

                        None => self.pending = pending(Op::AddAttr, "name", &self.new_value),
                    }

                    gui::close_current_popup();
                }

                gui::end_menu();
            }

            gui::end_popup();
        }

        if open {
            let filter = self.attr_filter.clone();
            let shown = |name: &str| name != "name" && contains_ci(name, &filter);
            let has_attrs = el.attrs.iter().any(|a| shown(&a.name));
            if has_attrs && gui::begin_table("attrs", 2, gui::TABLE_SIZING_STRETCH_PROP | gui::TABLE_ROW_BG, gui::v2(0.0, 0.0)) {
                gui::table_setup_column("name", gui::COLUMN_WIDTH_FIXED, 280.0);
                gui::table_setup_column("value", gui::COLUMN_WIDTH_STRETCH, 0.0);
                for (a, attr) in el.attrs.iter().enumerate() {
                    if shown(&attr.name) {
                        self.draw_attribute(d, e, a);
                    }
                }

                gui::end_table();
            }

            // A structural edit of a sibling may have changed the indices: draw the children the element has now.
            let children = d.xml().elements().get(e).map(|el| el.children.clone()).unwrap_or_default();
            for c in children {
                self.draw_element(sel, d, c);
            }

            gui::tree_pop();
        }

        gui::pop_id();
    }

    fn draw_attribute(&mut self, d: &mut XmlFileDocument, e: usize, a: usize) {
        let xml = d.xml();
        let at = xml.elements()[e].attrs[a].clone();
        let mut v = parse_value(&text(&decode_entities(xml.attr_raw(e, a))));
        let modified = xml.attr_modified(e, a);
        let original = xml.original_raw(e, a).to_vec();

        gui::table_next_row();
        gui::table_next_column();
        if modified {
            gui::push_style_color(gui::COL_TEXT, theme::v4(theme::modified()));
        }

        gui::align_text_to_frame_padding();
        gui::text(&at.name);
        if modified {
            gui::pop_style_color(1);
            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("original: {}", text(&original)));
            }
        }

        gui::table_next_column();
        gui::push_id_int(a as i32);
        gui::set_next_item_width(-f32::MIN_POSITIVE);
        let changed = match v.kind {
            ValueKind::Bool => gui::checkbox("##v", &mut v.b),
            ValueKind::Int => gui::drag_i64("##v", &mut v.i, 0.2),
            ValueKind::Float => {
                let speed = (v.f[0].abs() * 0.005).max(0.001);
                gui::drag_float("##v", &mut v.f[0], speed, 0.0, 0.0, "%.6g")
            }

            ValueKind::Rgb => edit_array::<3>(&mut v.f, |f| gui::color_edit3("##v", f, gui::COLOR_FLOAT | gui::COLOR_HDR)),

            // "argb(...)" lists r, g, b, a (verified against the game's fog colour).
            ValueKind::Argb => {
                edit_array::<4>(&mut v.f, |f| gui::color_edit4("##v", f, gui::COLOR_FLOAT | gui::COLOR_HDR | gui::COLOR_ALPHA_BAR))
            }
            ValueKind::Variance => edit_array::<2>(&mut v.f, |f| gui::drag_float2("##v", f, 0.01, "%.6g")),
            ValueKind::Euler => edit_array::<3>(&mut v.f, |f| gui::drag_float3("##v", f, 0.01, "%.6g")),
            ValueKind::String => {
                let mut buf = v.s.clone();
                let entered = gui::input_text("##v", None, &mut buf, 512, gui::INPUT_ENTER_RETURNS_TRUE);
                if entered {
                    v.s = buf;
                }

                entered
            }
        };

        // A drag or a typing run is one undo entry.
        if gui::is_item_activated() {
            self.gesture += 1;
        }

        if changed {
            let gesture = if v.kind == ValueKind::String { 0 } else { self.gesture };
            d.set_attr(e, a, encode_entities(format_value(&v).as_bytes(), at.quote), gesture);
        }

        if gui::is_item_deactivated() {
            d.history_mut().break_merge();
        }

        if gui::begin_popup_context_item("ctx") {
            if gui::menu_item("Revert to original", None, false, modified) {
                d.set_attr(e, a, original, 0);
            }

            if gui::menu_item("Remove attribute", None, false, true) {
                self.pending = Some(Pending { op: Op::RemoveAttr, elem: e, attr: a, name: String::new(), value: String::new() });
            }

            gui::end_popup();
        }

        gui::pop_id();
    }

    fn apply_pending(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(p) = self.pending.take() else { return };
        let Some(d) = e.docs.find_as_mut::<XmlFileDocument>(id) else { return };
        match d.structural(p.op, p.elem, p.attr, &p.name, &p.value) {
            Err(err) => e.status(&format!("Edit failed: {err}"), true),
            Ok(sel) => {
                self.select_after = sel;

                // Element indices changed.
                e.selection.remove_document(id);
                if let Some(s) = sel {
                    e.selection.set(SourceRef { doc: id, item: s as u64 });
                }
            }
        }
    }
}

/// A row of the Weather effects section: a label (its tooltip) and a value shown as text.
fn info_row(label: &str, tip: &str, value: &str) {
    styled::row(label, tip);
    gui::text(value);
}

/// Edits the first N components of a value through a fixed-size widget.
fn edit_array<const N: usize>(f: &mut [f32], edit: impl FnOnce(&mut [f32; N]) -> bool) -> bool {
    let mut a = [0.0f32; N];
    for (d, s) in a.iter_mut().zip(f.iter()) {
        *d = *s;
    }

    let changed = edit(&mut a);
    for (d, s) in f.iter_mut().zip(a.iter()) {
        *d = *s;
    }

    changed
}

fn draw_changes(d: &XmlFileDocument) {
    let xml = d.xml();
    if !xml.modified() {
        gui::text_colored(theme::dim(), "No changes.");
        return;
    }

    if xml.structural_edits() > 0 {
        gui::text_colored(
            theme::modified(),
            &format!("{} structural edit(s): the changes below are since the last one.", xml.structural_edits()),
        );
        if gui::is_item_hovered() {
            gui::set_tooltip("Elements or attributes added, removed or moved.");
        }
    }

    if gui::begin_table("chg", 3, gui::TABLE_ROW_BG | gui::TABLE_RESIZABLE | gui::TABLE_SCROLL_Y, gui::v2(0.0, 0.0)) {
        gui::table_setup_column("attribute", 0, 0.0);
        gui::table_setup_column("original", 0, 0.0);
        gui::table_setup_column("new", 0, 0.0);
        gui::table_headers_row();
        for (e, el) in xml.elements().iter().enumerate() {
            for (a, attr) in el.attrs.iter().enumerate() {
                if xml.attr_modified(e, a) {
                    gui::table_next_row();
                    gui::table_next_column();
                    gui::text(&format!("{} @{}", xml.path_of(e), attr.name));
                    gui::table_next_column();
                    gui::text(&text(xml.original_raw(e, a)));
                    gui::table_next_column();
                    gui::text(&text(xml.attr_raw(e, a)));
                }
            }
        }

        gui::end_table();
    }
}

impl Tool for WeatherTool {
    fn id(&self) -> &str {
        WEATHER_TOOL_ID
    }

    fn project_folder(&self) -> &'static str {
        "loose/weather"
    }

    fn title(&self) -> &str {
        "Weather"
    }

    fn icon(&self) -> &str {
        wce_editor::icons::CLOUD_SUN
    }

    fn opens(&self) -> Vec<String> {
        vec![".environment".to_owned(), ".lighting".to_owned(), ".xml".to_owned()]
    }

    fn default_layout(&self, dockspace: gui::ImGuiID) {
        let (left, center) = gui::dock_builder_split(dockspace, gui::DIR_LEFT, 0.22);
        let (right, center) = gui::dock_builder_split(center, gui::DIR_RIGHT, 0.34);
        let (bottom, center) = gui::dock_builder_split(center, gui::DIR_DOWN, 0.22);
        gui::dock_builder_dock_window("Viewport", center);
        gui::dock_builder_dock_window("Files", left);
        gui::dock_builder_dock_window("Properties", right);
        gui::dock_builder_dock_window("Inspector", right);
        gui::dock_builder_dock_window("Weather scene", bottom);
        gui::dock_builder_dock_window(crate::definitions_panel::WINDOW, bottom);
        gui::dock_builder_dock_window("Assets", bottom);
        gui::dock_builder_dock_window("Log", bottom);
        gui::dock_builder_dock_window("History", bottom);
    }

    fn register_commands(&self, commands: &mut CommandRegistry<Editor>) {
        crate::commands::register(commands);
    }

    fn lights_scene(&self) -> bool {
        true
    }

    fn shortcuts(&self) -> &'static [wce_editor::shortcuts::Action] {
        crate::visual::SHORTCUTS
    }

    fn viewport_underlay(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        self.visual.draw_wipe(e, self.env_doc, origin, size);
    }

    fn viewport_overlay(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        let shown = self.last_params.clone();
        self.visual.overlay(e, self.env_doc, &shown, origin, size);
        self.reference.draw_overlay(e, origin, size);
        if self.reference.picking && gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            self.reference.picking = false;
        }
    }

    fn viewport_input(&mut self, e: &mut Editor, event: &wce_editor::tool::ViewportEvent) -> bool {
        // A reference comparison armed: the click compares the screenshot and the render there.
        if self.reference.picking && event.kind == wce_editor::tool::ViewportEventKind::Press && event.button == 0 {
            self.reference.picking = false;
            match self.reference.compare_at(e, event.x, event.y) {
                Ok(p) => e.status(&crate::reference::describe(&p), false),
                Err(m) => e.status(&m, true),
            }

            return true;
        }

        let shown = self.last_params.clone();
        self.visual.viewport_input(e, self.env_doc, &shown, event)
    }

    fn claims_left_button(&self, _: &Editor) -> bool {
        self.visual.claims_left_button() || self.reference.picking
    }

    /// An environment or lighting file is inspected by effect (sun, fog, exposure, ...) whatever element is selected; the other files by the
    /// selected element's attributes.
    fn inspect(&mut self, e: &mut Editor, ins: &mut dyn wce_editor_core::inspector::Inspector) -> bool {
        let Some(d) = active_xml(e).filter(|d| d.is_environment()) else { return false };
        gui::text_colored(theme::dim(), &d.title());
        gui::text_disabled("Hover a name for what it does; a dim one is added when edited.");
        if gui::is_item_hovered() {
            gui::set_tooltip("A dim name is not in the file yet: editing it adds it.");
        }
        let strips = crate::sky_strip::SkyStrips::images(e);
        // definition_name offers the definitions as the panel has them (its unsaved edits too).
        self.definitions.ensure_loaded(e);
        let definitions = self.definitions.names();
        let Some(d) = active_xml(e).filter(|d| d.is_environment()) else { return false };
        d.inspect_environment_with(ins, &definitions, &mut |section, ins| {
            if section == "Sky" && !strips.is_empty() {
                ins.hint(
                    "The game's sky with this file, looking up towards the sun and away from it; each strip's exposure settles on what \
                     it sees.",
                );
                ins.images("sky_strips", "the sky, looking up", &strips);
            }
        });
        true
    }

    fn inspector_subject(&mut self, e: &Editor) -> Option<u64> {
        // The environment file it shows (another one opened: the Inspector to the front).
        let id = e.docs.of_tool(WEATHER_TOOL_ID).unwrap_or(0);
        (id != 0 && e.docs.find_as::<XmlFileDocument>(id).is_some_and(|d| d.is_environment())).then_some(id as u64)
    }

    fn game_changed(&mut self, _: &mut Editor) {
        let picker = std::mem::take(&mut self.picker).for_another_game();
        *self = Self { picker, ..Self::default() };
    }

    fn settings_applied(&mut self, e: &mut Editor) {
        // The game's output gamma and brightness may be the editor's now (Settings > Game, Graphics).
        let go = e.graphics_options();
        self.output_gamma = go.gamma;
        self.output_brightness = go.brightness;
    }

    fn activated(&mut self, e: &mut Editor) {
        let Some(vfs) = e.vfs().cloned() else { return };
        let go = e.graphics_options();
        self.output_gamma = go.gamma;
        self.output_brightness = go.brightness;
        if !self.default_env_loaded {
            match vfs
                .read(e.game().default_environment)
                .map_err(|e| e.to_string())
                .and_then(|b| XmlDoc::parse(b).map_err(|e| e.to_string()))
            {
                Ok(doc) => {
                    self.default_env = read_environment(&doc);
                    self.default_env_loaded = true;
                }

                Err(err) => log::warn(format!("default environment: {err}")),
            }
        }

        // Precipitation reads the open vfx/ and weather definitions documents first, whichever tool has them (the editor's particle overlay).
        self.ensure_sample_map(e);
    }

    fn update(&mut self, e: &mut Editor) {
        // The last tile closed: the stand-in scene is back.
        if self.tile_was_open && !e.docs.shows_scene() {
            self.ensure_sample_map(e);
        }

        self.tile_was_open = e.docs.shows_scene();
        let doc = e.docs.of_tool(WEATHER_TOOL_ID).unwrap_or(0);
        self.env_doc = if is_environment_doc(e, doc) { doc } else { 0 };
        let env = find_xml(e, self.env_doc).map(|x| (x.source().vfs_path.clone(), read_environment(x.xml())));
        let lit = env.is_some();
        let params = match env {
            Some((path, params)) => {
                // Remembered as the packs (or the project) have it: unsaved edits are not what lights another file opened after it.
                if !path.is_empty() && self.last_env.as_ref().is_none_or(|(p, _)| *p != path) {
                    let saved = e.vfs().and_then(|v| v.read(&path).ok()).and_then(|b| XmlDoc::parse(b).ok()).map(|d| read_environment(&d));
                    self.last_env = saved.map(|p| (path, p));
                }

                Some(params)
            }

            // Another kind of file: the last environment goes on lighting it. No document: the default light.
            None if doc != 0 => self.last_env.as_ref().map(|(_, p)| p.clone()),
            None => {
                self.last_env = None;
                None
            }
        };

        let mut params = params.unwrap_or_else(|| self.default_env.clone());
        if let Some(saved) = self.visual.compare_params(e, self.env_doc) {
            params = saved;
        }

        // The preview switches (the viewport's light only).
        self.visual.apply_switches(&mut params);

        params.output_gamma = self.output_gamma;
        params.output_brightness = self.output_brightness;
        let slot = &mut e.scene.environment;
        slot.active = Some(params);
        slot.blend = None;
        slot.blend_t = 0.0;
        slot.owner = if lit { self.env_doc } else { 0 };

        // The Mix section open: the viewport cross-fades to the other file (not while comparing with the saved file).
        let preview = if self.visual.comparing() { None } else { self.mix.preview(e, self.env_doc) };
        self.visual.mixing = preview.is_some();
        if let Some((mut other, t)) = preview {
            self.visual.apply_switches(&mut other);
            let slot = &mut e.scene.environment;
            slot.blend = Some(other);
            slot.blend_t = t;
        }

        let slot = &mut e.scene.environment;

        self.last_params = slot.resolved();

        self.gallery.update(e);
        let shown = self.last_params.clone();
        self.sky.update(e, self.env_doc != 0, &shown);
        self.definitions.update(e);
    }

    fn draw_panels(&mut self, e: &mut Editor) {
        self.draw_files(e);
        self.draw_properties(e);
        self.draw_scene_bar(e);
        self.definitions.draw(e);
        let listing = self.listing.clone();
        if let Some(path) = self.gallery.draw(e, &listing) {
            self.open_after = Some(path);
        }

        if let Some(path) = self.open_after.take()
            && let Err(msg) = e.open_path_from(self, &path, true, true)
        {
            e.status(&msg, true);
        }
        let env = find_xml(e, self.env_doc).map(|x| x.source().vfs_path.clone()).unwrap_or_default();
        let loose = e.loose_dir();
        let picked = self.picker.draw(e, &loose, &env);
        for path in self.picker.take_changed() {
            e.loose_changed(&path);
        }

        if let Some(path) = picked
            && let Err(msg) = e.open_path_from(self, &path, true, true)
        {
            e.status(&msg, true);
        }
    }

    fn view_menu(&mut self, e: &mut Editor) {
        gui::separator();
        let game = e.game();
        if game.features.variation_db {
            gui::menu_item_toggle("Weather picker", &mut self.picker.open);
            if gui::is_item_hovered() {
                gui::set_tooltip("Which environment file the game chooses for a battle (the weather selection database), and editing it.");
            }
        } else {
            gui::menu_item("Weather picker", None, false, false);
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(&crate::picker::no_database(game));
            }
        }

        gui::menu_item_toggle("Weather gallery", &mut self.gallery.open);
        if gui::is_item_hovered() {
            gui::set_tooltip("Thumbnails of the files the Files panel lists, each drawn on this scene; click one to open it.");
        }

        gui::menu_item_toggle(crate::definitions_panel::WINDOW, &mut self.definitions.open);
        if gui::is_item_hovered() {
            gui::set_tooltip(
                "weather_definitions.xml as a table: the wind, the precipitation effects and the weather type environments name in \
                 definition_name.",
            );
        }
    }

    fn open(&mut self, e: &mut Editor, path: &str, from_packs: bool) -> Result<Box<dyn Document>, String> {
        if is_vfx_path(path) {
            return Err("VFX files open in the VFX tool".to_owned());
        }

        // The game's only definitions file is the panel's, not a document.
        if from_packs && normalize(path) == wce_weather::definitions::PATH {
            self.definitions.show();
            return Err(format!("it is edited in the {} panel (now shown)", crate::definitions_panel::WINDOW));
        }

        let (source, bytes) = if from_packs {
            // The project's loose copy (where Save writes it) wins over the packs: it is mounted before them.
            let vfs = e.vfs().ok_or("the game packs are not mounted")?;
            let p = normalize(path);
            let owner = vfs.owner(&p).ok_or("not found in the packs")?;
            let bytes = vfs.read(&p).map_err(|e| e.to_string())?;
            let pack = &vfs.packs()[owner];
            let label = if e.loose_copy(&p).is_some() { "project".to_owned() } else { pack.name.clone() };
            (Source { vfs_path: p, disk: pack.path.clone(), label }, bytes)
        } else {
            let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            (Source { vfs_path: String::new(), disk: PathBuf::from(path), label: "loose".to_owned() }, bytes)
        };

        Ok(Box::new(XmlFileDocument::new(source, bytes, e.loose_dir())?))
    }

    /// A weather file opened again and the copy's text laid over it; the weather database into the picker.
    fn restore(
        &mut self,
        e: &mut Editor,
        copy: &std::path::Path,
        meta: &wce_editor_core::autosave::AutosaveMeta,
    ) -> Result<Option<Box<dyn Document>>, String> {
        let file = copy.join(&meta.inner);
        if meta.kind == crate::picker::AUTOSAVE_KIND {
            self.picker.restore_autosave(e, &file)?;
            return Ok(None);
        }

        // The panel's copies, and those of the file when it was a document.
        if meta.kind == crate::definitions_panel::AUTOSAVE_KIND {
            self.definitions.restore(e, &file)?;
            return Ok(None);
        }

        let bytes = std::fs::read(&file).map_err(|err| format!("{}: {err}", file.display()))?;
        let mut doc = self.open(e, &meta.open, meta.from_packs)?;
        doc.as_any_mut().downcast_mut::<XmlFileDocument>().ok_or("not a weather file")?.restore_from(bytes)?;
        Ok(Some(doc))
    }

    fn autosave_work(&self, e: &Editor) -> Vec<(wce_editor_core::autosave::AutosaveMeta, bool)> {
        self.picker.autosave_work(&e.loose_dir()).into_iter().chain(self.definitions.autosave_work()).collect()
    }

    fn write_autosave_work(&mut self, kind: &str, dir: &std::path::Path) -> Result<(), String> {
        if kind == crate::definitions_panel::AUTOSAVE_KIND { self.definitions.write_autosave(dir) } else { self.picker.write_autosave(dir) }
    }

    fn unsaved_work(&self) -> Vec<String> {
        self.definitions.unsaved_work()
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A `vfx/` file (in the packs, or a loose copy under a `vfx` folder): the VFX tool's, not this one's.
fn is_vfx_path(path: &str) -> bool {
    let p = normalize(path);
    p.starts_with("vfx/") || p.contains("/vfx/")
}

/// Runs `f` on the weather tool (a command reaching its tool).
pub(crate) fn with_weather(e: &mut Editor, f: impl FnOnce(&mut WeatherTool, &mut Editor) -> CommandResult) -> CommandResult {
    e.with_tool::<WeatherTool, _>(f).unwrap_or_else(|| CommandResult::fail("the weather tool is not available"))
}
