//! The editor shell: owns the packs, the renderer, the shared scene and the open documents, draws the dockspace, menus, toolbar and panels,
//! switches tools (with a layout file per tool), and runs commands and scripts. The app creates one editor, registers the tools and calls
//! `pre_frame` / `inject_input` before Dear ImGui's frame and `frame` inside it.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use wce_d3d11::{ID3D11Device, ID3D11DeviceContext};
use wce_editor_core::camera_controller::{CameraMode, CameraOptions};
use wce_editor_core::command_registry::{CommandHost, CommandRegistry, ScriptRunner};
use wce_editor_core::document::Document;
use wce_editor_core::document_manager::DocumentManager;
use wce_editor_core::selection::Selection;
use wce_formats::xml_doc::XmlDoc;
use wce_foundation::clock::Clock;
pub use wce_foundation::settings::DEFAULT_FRAME_CAP;
use wce_foundation::settings::Settings;
use wce_foundation::{log, wce_prof};
use wce_imgui::renderer::D3D11Renderer;
use wce_render::files::Files;
use wce_render::renderer::Renderer;
use wce_scene::camera::Camera;
use wce_scene::environment::{EnvironmentParams, read_environment};
use wce_scene::render_scene::{DocumentId, EnvironmentSlot, RenderScene};
use wce_vfs::files::LiveFiles;
use wce_vfs::{Config, GameProfile, ModPack, ModSource, Vfs, normalize};

use crate::panels::PanelState as PanelData;
use crate::perf::PerfStats;
use crate::steam_detect::detect_game_folder;
use crate::tool::{FileMenu, Tool};
use crate::viewport::{GizmoMode, Viewport};
use crate::{gui, icons};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PromptKind {
    #[default]
    None,
    Close,
    Quit,

    /// Opening a file in a tool whose document has unsaved changes: Save or Discard, then the open goes on.
    Replace,
}

/// An open that waits for the answer to the replace prompt (`Editor::clear_to_replace`).
type PendingOpen = Box<dyn FnOnce(&mut Editor) -> Result<String, String>>;

#[cfg(all(test, windows))]
#[path = "save_prompt_tests.rs"]
mod save_prompt_tests;

/// The scripted mouse: positions are pixels of the viewport image.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MouseState {
    pub x: f32,
    pub y: f32,
    pub down: [bool; 3],
    pub wheel: f32,
}

/// Which shared panels are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panels {
    pub viewport: bool,
    pub inspector: bool,
    pub assets: bool,
    pub log: bool,
    pub history: bool,
    pub imports: bool,
}

/// The Assets panel starts hidden (little used; View > Assets shows it), and so do the Imported assets.
impl Default for Panels {
    fn default() -> Self {
        Self { viewport: true, inspector: true, assets: false, log: true, history: true, imports: false }
    }
}

/// A weather file lighting the scene outside the weather tool ("Preview this weather on this tile").
pub(crate) struct WeatherPreview {
    /// The file's path in the packs, normalized (a document's `source_key`).
    path: String,

    /// The file as the packs have it.
    params: EnvironmentParams,
}

/// What the shell keeps of a tool while it is lent out.
struct ToolInfo {
    id: String,
    title: String,
    icon: String,
    opens: Vec<String>,

    /// `Tool::opens_under`.
    opens_under: Vec<String>,

    /// `Tool::project_folder`.
    folder: &'static str,
}

/// [`Editor::linked_entities`]'s last answer.
struct LinkedCache {
    /// The document, its history's version and the scene's structure revision.
    key: (DocumentId, u64, u64),
    items: Vec<wce_scene::render_scene::SourceRef>,
    entities: Vec<wce_scene::render_scene::EntityId>,
    colour: [f32; 4],
}

pub struct Editor {
    pub(crate) dev: ID3D11Device,
    pub(crate) ctx: ID3D11DeviceContext,
    settings: Settings,
    vfs: Option<Arc<Vfs>>,

    /// `vfs` as the renderer reads it.
    live_files: Option<Arc<LiveFiles>>,
    pub renderer: Option<Renderer>,
    pub scene: RenderScene,
    pub docs: DocumentManager,
    pub selection: Selection,

    /// The selection's outlined entities (`selection_entities`), for the selection and the scene structure they were found for.
    outline_cache: Option<(Vec<wce_scene::render_scene::SourceRef>, u64, Vec<wce_scene::render_scene::EntityId>)>,

    /// The active document's tint (`Document::tint`) as entities: its document, key and the scene's structure revision it was found for.
    tint_cache: Option<(DocumentId, u64, u64, Vec<wce_scene::render_scene::EntityId>, [f32; 4])>,

    /// `linked_entities` as of a selection, the active document with its history's version, and the scene's structure.
    linked_cache: Option<LinkedCache>,
    pub(crate) commands: CommandRegistry<Editor>,
    pub(crate) script: ScriptRunner,
    pub(crate) script_lines: Vec<String>,
    pub viewport: Viewport,

    /// A window to bring to the front on the next frame (`window_focus`, for scripts).
    pub pending_focus: Option<String>,

    /// What the Inspector showed last frame (the active tool's index and its key, see `raise_inspector`).
    inspector_shown: Option<(usize, u64)>,
    pub clock: Clock,
    tools: Vec<Option<Box<dyn Tool>>>,
    tool_info: Vec<ToolInfo>,

    /// The tools that work with a game only in part are shown too ([`Self::show_unfinished`]).
    unfinished: bool,
    active_tool: usize,

    /// The tool whose camera settings the viewport has (its id; empty before the first tool): `apply_tool_switch` keeps the camera of
    /// each tool apart.
    camera_tool: String,
    pending_tool: Option<usize>,
    layout_pending_default: bool,
    layout_loaded: bool,
    dockspace: gui::ImGuiID,
    quit: bool,
    exit_code: i32,
    frame: u64,
    status: String,
    status_error: bool,
    pub(crate) first_run: bool,
    pub(crate) weather_preview: Option<WeatherPreview>,

    /// The open files the particle system reads, as edited (particle_overlay.rs).
    pub(crate) particle_overlay: crate::particle_overlay::ParticleOverlay,

    /// Counts the renderers made (the particle overlay's reader goes on each new one).
    pub(crate) renderer_generation: u64,
    pub(crate) cam_mark: Option<Camera>,
    output_gamma: f32,
    output_brightness: f32,
    prompt: PromptKind,
    prompt_docs: Vec<DocumentId>,

    /// The quit prompt's work held by the tools that no document saves (`Tool::unsaved_work`).
    prompt_work: Vec<String>,
    prompt_close: Vec<DocumentId>,
    prompt_error: String,

    /// The game the close prompt switches to once the documents are closed.
    prompt_game: Option<&'static GameProfile>,

    /// The open the replace prompt runs after Save or Discard.
    prompt_open: Option<PendingOpen>,

    /// The file dialog open now and what waits for its answer (`file_dialogs`).
    pub(crate) file_dialog: Option<crate::file_dialogs::Pending>,

    /// A script's answer for the next replace (`open <path> save|discard`), taken by `clear_to_replace`.
    pub(crate) replace_answer: Option<Answer>,

    /// The document whose unsaved changes the user (or a script) discarded to open another file in its tool: it is closed without asking
    /// once the new one is open. Cleared every frame.
    replace_granted: Option<DocumentId>,

    /// What each document opened by `open_path` was opened from (the path, from the packs or not): File > Reload opens it again.
    opened_paths: HashMap<DocumentId, (String, bool)>,

    /// A script line is running (`ScriptRunner::step`): what would ask fails instead.
    pub(crate) in_script: bool,
    pub(crate) mouse_queue: VecDeque<MouseState>,
    pub(crate) mouse_cur: MouseState,
    mouse_active: bool,

    /// The modifiers `hold_mods` keeps down in scripted runs (Ctrl, Shift, Alt), and those last sent.
    pub(crate) held_mods: [bool; 3],
    held_mods_sent: [bool; 3],

    /// Keys the `key` command holds down for a couple of frames.
    pub(crate) test_keys: Vec<(i32, i32)>,
    first_run_game: String,
    first_run_message: String,
    mod_checks: Vec<(bool, ModPack)>,

    /// The packs' order of priority (the saved choice, or the launcher's list), the first wins; packs ticked since come after them.
    mod_order: Vec<String>,

    /// The check list's name filter, and what it says of packs it left out because they are found nowhere.
    mod_filter: String,
    mod_note: String,

    /// The game that was mounted before a switch to one that is not set up: the first-run dialog offers to go back to it.
    game_before: Option<&'static GameProfile>,
    mod_checks_for: String,
    mods_popup: bool,

    /// Revert to game's version, the old output folder's files.
    pub(crate) project_prompts: crate::project_prompts::ProjectPrompts,
    pub(crate) autosaver: crate::autosave::Autosaver,

    /// The Fixes menu.
    pub(crate) fixes: crate::fixes::Fixes,

    /// Frame times (the app loop records them).
    pub perf: PerfStats,
    pub(crate) wait_loaded_start: Option<Instant>,

    /// The app loop presents with it (command `vsync`, environment WCE_VSYNC=0).
    pub vsync: bool,

    /// Frames per second an interactive session is held to (0: no limit; settings `frame_cap`, environment WCE_FRAME_CAP). A laptop GPU
    /// rendering the scene as fast as a fast display refreshes heats up and throttles itself to a fraction of its clock.
    frame_cap: u32,
    pub panels: Panels,
    pub(crate) panel_data: PanelData,

    pub(crate) settings_window: crate::settings_window::SettingsWindow,
    pub(crate) updates: crate::updates::Updates,
    pub(crate) changelog: crate::changelog::Changelog,
    pub(crate) blender: crate::blender_addon::BlenderAddon,
    pub(crate) lods: crate::lods_window::LodsWindow,
    pub(crate) art: crate::art_repo::ArtRepo,
    pub(crate) imports: crate::imports::Imports,
    pub(crate) project_pack: crate::project_pack::ProjectPack,

    /// Files of the loose folders that changed and the tools were not told of yet ([`Editor::tell_changed_files`]).
    changed_files: Vec<String>,

    /// Counts the changes of the loose folders' files.
    pub(crate) files_version: u64,

    /// Quit was asked while something was being written (`writes_in_progress`): it goes on once that is done.
    quit_waiting: bool,

    /// An interactive session: the active tool is kept in the settings (`restore_last_tool`).
    remember_tool: bool,

    /// The display's scale the theme's sizes are multiplied by (`set_display_scale`).
    display_scale: f32,

    /// The appearance the style was built from: `pre_frame` builds it again when the settings' differs.
    applied_appearance: Option<wce_foundation::settings::Appearance>,

    /// Pictures tools draw with (see `images`).
    pub images: crate::images::ImageTextures,

    /// A tool without a 3D viewport sets this every frame so that the scripted mouse (`mouse ...`) is in window pixels from this origin.
    pub input_origin: Option<gui::Vec2>,

    /// The file the next `shot` writes, handled by the app loop.
    pub pending_shot: Option<PathBuf>,
}

impl CommandHost for Editor {
    fn commands(&self) -> &CommandRegistry<Self> {
        &self.commands
    }

    fn take_script_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.script_lines)
    }
}

impl Editor {
    pub fn new(dev: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Self {
        Self::with_settings(dev, ctx, Settings::load_default())
    }

    fn with_settings(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, settings: Settings) -> Self {
        let mut e = Self {
            dev: dev.clone(),
            ctx: ctx.clone(),
            settings,
            vfs: None,
            live_files: None,
            renderer: None,
            scene: RenderScene::default(),
            docs: DocumentManager::default(),
            selection: Selection::default(),
            commands: CommandRegistry::default(),
            script: ScriptRunner::default(),
            script_lines: vec![],
            viewport: Viewport::default(),
            pending_focus: None,
            inspector_shown: None,
            clock: Clock::live(),
            tools: vec![],
            tool_info: vec![],
            unfinished: false,
            active_tool: 0,
            camera_tool: String::new(),
            pending_tool: None,
            layout_pending_default: false,
            layout_loaded: false,
            dockspace: 0,
            quit: false,
            exit_code: 0,
            frame: 0,
            status: String::new(),
            status_error: false,
            first_run: false,
            weather_preview: None,
            particle_overlay: Default::default(),
            renderer_generation: 0,
            cam_mark: None,
            output_gamma: 2.2,
            output_brightness: 1.0,
            prompt: PromptKind::None,
            prompt_docs: vec![],
            prompt_work: vec![],
            outline_cache: None,
            tint_cache: None,
            linked_cache: None,
            prompt_close: vec![],
            prompt_error: String::new(),
            prompt_game: None,
            prompt_open: None,
            file_dialog: None,
            replace_answer: None,
            replace_granted: None,
            opened_paths: HashMap::new(),
            in_script: false,
            mouse_queue: VecDeque::new(),
            mouse_cur: MouseState::default(),
            mouse_active: false,
            held_mods: [false; 3],
            held_mods_sent: [false; 3],
            test_keys: vec![],
            first_run_game: String::new(),
            first_run_message: String::new(),
            mod_checks: vec![],
            mod_filter: String::new(),
            mod_order: vec![],
            mod_note: String::new(),
            fixes: Default::default(),
            game_before: None,
            mod_checks_for: String::new(),
            mods_popup: false,
            project_prompts: Default::default(),
            autosaver: Default::default(),
            perf: PerfStats::default(),
            wait_loaded_start: None,
            vsync: true,
            frame_cap: DEFAULT_FRAME_CAP,
            panels: Panels::default(),
            panel_data: PanelData::default(),
            settings_window: Default::default(),
            updates: Default::default(),
            changelog: Default::default(),
            blender: Default::default(),
            lods: Default::default(),
            art: Default::default(),
            imports: Default::default(),
            project_pack: Default::default(),
            changed_files: vec![],
            files_version: 0,
            quit_waiting: false,
            remember_tool: false,
            display_scale: 1.0,
            applied_appearance: None,
            images: Default::default(),
            input_origin: None,
            pending_shot: None,
        };

        crate::shortcuts::register(crate::shortcuts::EDITOR);
        crate::shortcuts::set_overrides(&e.settings.shortcuts);
        e.frame_cap = e.settings.frame_cap();
        e.viewport.gizmo_points = e.settings.appearance.gizmo_size;
        e.apply_camera_settings();
        crate::commands::register_builtin(&mut e.commands);
        crate::imports::register(&mut e.commands);
        crate::project_pack::register(&mut e.commands);
        e
    }

    /// The display's scale (1 for a high pixel density window, whose fonts Dear ImGui already rasterizes at its density).
    pub fn set_display_scale(&mut self, dpi: f32) {
        self.display_scale = dpi;
        self.viewport.gizmo_points = self.settings.appearance.gizmo_size * dpi;
        self.applied_appearance = None;
    }

    /// The selection outline's colour (the theme's highlight) and width: 2 px at 100 % (the display's scale, and the pixel density of a high
    /// density window). Scripted runs keep 2 px, so that shots do not depend on the machine.
    /// The entities the selection is outlined and framed by: each item's, a group's being the items below it (`Document::outline_items`).
    /// Found again when the selection or the scene's structure changes.
    pub fn selection_entities(&mut self) -> Vec<wce_scene::render_scene::EntityId> {
        let items = self.selection.items().to_vec();
        let rev = self.scene.structure_revision();
        if let Some((i, r, ents)) = &self.outline_cache
            && *i == items
            && *r == rev
        {
            return ents.clone();
        }

        let mut expanded = vec![];
        for &it in &items {
            match self.docs.find(it.doc) {
                Some(d) => expanded.extend(d.outline_items(it)),
                None => expanded.push(it),
            }
        }

        let ents = match expanded.as_slice() {
            [] => vec![],
            &[r] => self.scene.entities_of(r),
            many => {
                let wanted = many.iter().copied().collect::<std::collections::HashSet<_>>();
                self.scene.entities().iter().filter(|e| wanted.contains(&e.source)).map(|e| e.id).collect()
            }
        };

        self.outline_cache = Some((items, rev, ents.clone()));
        ents
    }

    /// The entities the active document tints in the viewport and the colour (`Document::tint`), none when it tints nothing.
    pub fn tint_entities(&mut self) -> (Vec<wce_scene::render_scene::EntityId>, [f32; 4]) {
        let Some(d) = self.docs.active() else { return (vec![], [0.0; 4]) };
        let (doc, key, rev) = (d.id(), d.tint_key(), self.scene.structure_revision());
        if key == 0 {
            return (vec![], [0.0; 4]);
        }

        if let Some((cd, ck, cr, ents, colour)) = &self.tint_cache
            && (*cd, *ck, *cr) == (doc, key, rev)
        {
            return (ents.clone(), *colour);
        }

        let (items, colour) = d.tint();
        let wanted = items.into_iter().collect::<std::collections::HashSet<_>>();
        let ents = self
            .scene
            .entities()
            .iter()
            .filter(|e| e.source.doc == doc && wanted.contains(&e.source.item))
            .map(|e| e.id)
            .collect::<Vec<_>>();
        self.tint_cache = Some((doc, key, rev, ents.clone(), colour));
        (ents, colour)
    }

    /// The entities the active document has with the selection (`Document::linked_items`) and their outline's colour.
    pub fn linked_entities(&mut self) -> (Vec<wce_scene::render_scene::EntityId>, [f32; 4]) {
        let Some(d) = self.docs.active() else { return (vec![], [0.0; 4]) };
        let items = self.selection.items();
        if items.is_empty() {
            return (vec![], [0.0; 4]);
        }

        let key = (d.id(), d.history().version(), self.scene.structure_revision());
        if let Some(c) = &self.linked_cache
            && c.key == key
            && c.items == items
        {
            return (c.entities.clone(), c.colour);
        }

        let (linked, colour) = d.linked_items(items);
        let wanted = linked.into_iter().collect::<std::collections::HashSet<_>>();
        let entities = if wanted.is_empty() {
            vec![]
        } else {
            self.scene.entities().iter().filter(|e| wanted.contains(&e.source)).map(|e| e.id).collect::<Vec<_>>()
        };
        self.linked_cache = Some(LinkedCache { key, items: items.to_vec(), entities: entities.clone(), colour });
        (entities, colour)
    }

    pub fn selection_outline_style(&self) -> ([f32; 4], f32) {
        let density = if self.scripted_input() { 1.0 } else { self.display_scale * gui::io().DisplayFramebufferScale.x.max(1.0) };
        (crate::theme::palette().highlight, 2.0 * density)
    }

    pub fn frame_cap(&self) -> u32 {
        self.frame_cap
    }

    /// Sets the frame cap (0: no limit) and keeps it in the settings.
    /// The gizmo's handles' length in points (before the display's scale), kept in the settings.
    pub fn set_gizmo_size(&mut self, points: f32) {
        let points = points.clamp(20.0, 300.0);
        self.settings.appearance.gizmo_size = points;
        self.viewport.gizmo_points = points * self.display_scale;
        self.save_settings();
    }

    /// The active tool's camera in the settings (each tool keeps its own; the defaults for a tool without one).
    fn tool_camera(&self) -> wce_foundation::settings::CameraSettings {
        self.settings.cameras.get(&self.camera_tool).cloned().unwrap_or_default()
    }

    /// The active tool's camera settings: its mode and options into the viewport. The game's height limits are hidden until they are
    /// investigated: off whatever the settings say (their value is left alone), and only the `camera limits` command turns them on, for
    /// its run.
    pub fn apply_camera_settings(&mut self) {
        let c = &self.tool_camera();
        self.viewport.camera_options = CameraOptions {
            smoothing: c.smoothing.clamp(0.0, 1.0),
            game_limits: false,
            respect_ground: c.respect_ground,
            ground_clearance: c.ground_clearance.max(0.0),
            respect_collisions: c.respect_collisions,
        };

        self.viewport.edge_scroll = c.edge_scroll;
        if let Some(mode) = CameraMode::from_key(&c.mode) {
            self.viewport.set_mode(mode);
        }
    }

    /// The viewport's camera mode and options into the settings, saved.
    pub fn save_camera_settings(&mut self) {
        self.sync_camera_settings();
        self.save_settings();
    }

    /// The viewport's camera mode and options into the active tool's camera settings, not saved (scripts change them for their run
    /// only).
    pub fn sync_camera_settings(&mut self) {
        let o = self.viewport.camera_options;
        let c = self.settings.cameras.entry(self.camera_tool.clone()).or_default();
        c.mode = self.viewport.mode().key().to_owned();
        (c.smoothing, c.respect_ground, c.ground_clearance, c.respect_collisions) =
            (o.smoothing, o.respect_ground, o.ground_clearance, o.respect_collisions);
        c.edge_scroll = self.viewport.edge_scroll;
    }

    fn camera_settings_changed(&self) -> bool {
        let (o, c) = (self.viewport.camera_options, &self.tool_camera());
        (o.smoothing, o.respect_ground, o.ground_clearance, o.respect_collisions, self.viewport.edge_scroll)
            != (c.smoothing, c.respect_ground, c.ground_clearance, c.respect_collisions, c.edge_scroll)
            || self.viewport.mode().key() != c.mode
    }

    /// Switches the camera mode, kept in the settings.
    pub fn set_camera_mode(&mut self, mode: CameraMode) {
        self.viewport.set_mode(mode);
        self.save_camera_settings();
    }

    pub fn set_frame_cap(&mut self, fps: u32) {
        self.frame_cap = fps;
        self.settings.frame_cap = fps;
        self.save_settings();
    }

    /// Sets the frame cap of this session only.
    pub(crate) fn set_frame_cap_live(&mut self, fps: u32) {
        self.frame_cap = fps;
    }

    // ---- setup

    /// Shows the tools that are unfinished for a game too, and the games with only such tools (development builds).
    pub fn show_unfinished(&mut self) {
        self.unfinished = true;
    }

    pub fn add_tool(&mut self, tool: Box<dyn Tool>) {
        tool.register_commands(&mut self.commands);
        self.settings.set_game_fields(tool.id(), tool.game_settings_fields());
        crate::shortcuts::register(tool.shortcuts());
        crate::shortcuts::set_overrides(&self.settings.shortcuts);
        self.tool_info.push(ToolInfo {
            id: tool.id().to_owned(),
            title: tool.title().to_owned(),
            icon: tool.icon().to_owned(),
            opens: tool.opens(),
            opens_under: tool.opens_under(),
            folder: tool.project_folder(),
        });
        self.fixes.list.extend(tool.fixes());
        self.tools.push(Some(tool));
    }

    /// Runs `f` on tool `i`, lent out of the editor meanwhile; `None` when it is already lent (a tool calling into itself). The tool comes
    /// back when `f` panics too (the panic goes on, to the command registry's catch): else the tool would be gone for the session, its
    /// commands and panels with it, and its unsaved work no longer asked about at quit.
    pub fn with_tool_at<R>(&mut self, i: usize, f: impl FnOnce(&mut dyn Tool, &mut Editor) -> R) -> Option<R> {
        let mut tool = self.tools.get_mut(i)?.take()?;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(tool.as_mut(), &mut *self)));
        self.tools[i] = Some(tool);
        match r {
            Ok(r) => Some(r),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    /// Runs `f` on the tool of type `T` (a tool's commands reach their tool this way).
    pub fn with_tool<T: Tool, R>(&mut self, f: impl FnOnce(&mut T, &mut Editor) -> R) -> Option<R> {
        let i = self.tools.iter_mut().position(|t| t.as_mut().is_some_and(|t| t.as_any_mut().is::<T>()))?;
        self.with_tool_at(i, |t, e| f(t.as_any_mut().downcast_mut::<T>().expect("the tool of that type"), e))
    }

    pub fn set_fixed_step(&mut self, step: f64) {
        self.clock = Clock::fixed(step);
    }

    pub fn status(&mut self, text: &str, error: bool) {
        self.status = text.to_owned();
        self.status_error = error;
        if error {
            log::error(text);
        } else {
            log::info(text);
        }
    }

    /// Whether the status line's text is an error.
    pub fn status_is_error(&self) -> bool {
        self.status_error
    }

    pub fn status_text(&self) -> &str {
        &self.status
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.dev
    }

    /// The viewport's last image as RGBA8 rows (width, height, pixels; top row first), as shown. Waits for the GPU: for occasional reads (a
    /// histogram twice a second), not every frame.
    pub fn read_viewport_rgba8(&self) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.viewport.target();
        Some((t.width(), t.height(), t.read_rgba8(&self.dev, &self.ctx)?))
    }

    /// Starts copying the viewport's last image back without waiting for the GPU (`Readback::take` reads it a frame or more later).
    pub fn start_viewport_readback(&self, rb: &mut wce_render::image_io::Readback) -> bool {
        self.viewport.target().texture().is_some_and(|t| rb.start(&self.dev, &self.ctx, t))
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.ctx
    }

    /// The game being edited.
    pub fn game(&self) -> &'static GameProfile {
        self.settings.game_profile()
    }

    /// The games to choose from: those with a tool to show in this build ([`GameProfile::offered`]).
    pub fn games(&self) -> Vec<&'static GameProfile> {
        GameProfile::offered(self.tool_info.iter().map(|t| t.id.as_str()), self.unfinished)
    }

    /// Whether this build shows a tool for a game (one that is built in; the current game's: [`Self::tool_supported`]).
    pub fn shows_tool(&self, game: &GameProfile, id: &str) -> bool {
        self.tool_info.iter().any(|t| t.id == id) && game.shows_tool(id, self.unfinished)
    }

    /// Leaves a game of the settings this build doesn't offer (chosen in a build that did) for the first one it does; the game's own
    /// settings stay. Once, after the tools are added and before [`Self::start`].
    pub fn leave_hidden_game(&mut self) {
        let (games, current) = (self.games(), self.game());
        if let Some(first) = games.first()
            && !games.iter().any(|g| g.key == current.key)
        {
            log::warn(format!("this version has no finished editor for {}: {} opened instead", current.display_name, first.display_name));
            first.key.clone_into(&mut self.settings.game);
        }
    }

    /// Switches to another game: closes every document (the unsaved-changes prompt asks first if one has changes), then mounts the
    /// game's packs and creates the renderer again. A game that is not set up yet opens the first-run dialog.
    ///
    /// # Errors
    ///
    /// The editor doesn't offer the game ([`Self::games`]).
    pub fn switch_game(&mut self, key: &str) -> Result<(), String> {
        let game = self.games().into_iter().find(|g| g.key == key).ok_or_else(|| format!("the editor doesn't support the game '{key}'"))?;
        if game.key == self.game().key && self.is_mounted() {
            return Ok(());
        }

        let all = self.docs.order().to_vec();
        self.prompt_docs = self.docs.unsaved();
        if self.prompt_docs.is_empty() {
            for id in all {
                self.close_document(id);
            }

            self.enter_game(game);
            return Ok(());
        }

        self.prompt = PromptKind::Close;
        self.prompt_error.clear();
        self.prompt_close = all;
        self.prompt_game = Some(game);
        Ok(())
    }

    /// Makes `game` the current one (its documents closed already): the tools drop what was the old game's, then the game's files are
    /// mounted and the tools activated.
    fn enter_game(&mut self, game: &'static GameProfile) {
        // Kept until a game mounts: a switch to a game that is not set up can go back.
        if self.is_mounted() && game.key != self.game().key {
            self.game_before = Some(self.game());
        }

        self.settings.game = game.key.to_owned();
        self.save_settings();
        self.mod_checks_reset();
        self.images.clear();
        for i in 0..self.tools.len() {
            self.with_tool_at(i, |t, e| t.game_changed(e));
        }

        self.first_run_game.clear();
        self.first_run_message.clear();
        if self.start() {
            self.game_before = None;
            self.activate_all_tools();
            self.status(&format!("{}: {}", game.display_name, self.status_text().to_owned()), false);
        }
    }

    pub fn vfs(&self) -> Option<&Arc<Vfs>> {
        self.vfs.as_ref()
    }

    /// The game's files, for the renderer and the tools.
    pub fn files(&self) -> Option<Arc<dyn Files>> {
        self.vfs.clone().map(|v| v as Arc<dyn Files>)
    }

    /// The game's files as they are at each read, with what a save or an import changes from then on: for what outlives the moment
    /// ([`Self::files`] stays as it was).
    pub fn live_files(&self) -> Option<Arc<dyn Files>> {
        self.live_files.clone().map(|f| f as Arc<dyn Files>)
    }

    pub fn renderer(&mut self) -> Option<&mut Renderer> {
        self.renderer.as_mut()
    }

    pub fn has_renderer(&self) -> bool {
        self.renderer.is_some()
    }

    /// The current game's graphics options as the settings choose them (the game's preferences file, or the editor's own values).
    pub fn graphics_options(&self) -> wce_scene::environment::GraphicsOptions {
        let graphics = self.settings.games.get(&self.settings.game).map(|g| g.graphics.clone()).unwrap_or_default();
        wce_scene::environment::graphics_options(self.game(), &graphics)
    }

    /// Puts the current game's graphics settings in the renderer (its options, the render scale) and the output gamma and brightness.
    pub fn apply_graphics_settings(&mut self) {
        let go = self.graphics_options();
        let graphics = self.settings.games.get(&self.settings.game).map(|g| g.graphics.clone()).unwrap_or_default();
        self.output_gamma = go.gamma;
        self.output_brightness = go.brightness;
        if let Some(r) = self.renderer.as_mut() {
            r.settings.apply_graphics_options(&go);
            r.settings.render_scale = graphics.render_scale();
            r.settings.sharpness = graphics.sharpness.clamp(0.0, 1.0);
        }

        if let Some(env) = self.scene.environment.active.as_mut() {
            env.output_gamma = go.gamma;
            env.output_brightness = go.brightness;
        }
    }

    /// The settings, to change them; `save_settings` writes them.
    pub fn settings(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// The Log's lines have the keyboard (one was clicked): Ctrl+C there copies them, so a tool's own Ctrl+C waits.
    pub fn log_has_keys(&self) -> bool {
        self.panel_data.log_focused
    }

    pub fn settings_ref(&self) -> &Settings {
        &self.settings
    }

    /// The folders File > Open folder lists, by group: the game's (its folder, the Assembly Kits, the projects), then the editor's own.
    /// The game's that are not there are listed as None (shown disabled); the editor's own are made when opened.
    fn open_folder_entries(&self) -> Vec<(String, Option<PathBuf>)> {
        let s = &self.settings;
        let there = |p: PathBuf| p.is_dir().then_some(p);
        let mut out = vec![("Game folder".to_owned(), s.game_dir().and_then(there))];
        let kits = s.assembly_kit_dirs();
        if kits.is_empty() {
            out.push(("Assembly Kit".to_owned(), None));
        }

        for (i, kit) in kits.iter().enumerate() {
            let name = if kits.len() == 1 { "Assembly Kit".to_owned() } else { format!("Assembly Kit {}", i + 1) };
            out.push((name, there(kit.clone())));
        }

        out.push(("Projects".to_owned(), Some(s.projects_dir())));
        let paths = s.paths();
        out.push((String::new(), None));
        out.push(("Settings".to_owned(), Some(paths.config_dir().to_path_buf())));
        out.push(("Your files".to_owned(), Some(paths.data_dir().to_path_buf())));
        out.push(("Caches".to_owned(), Some(paths.cache_dir().to_path_buf())));
        out.push(("Log files".to_owned(), Some(paths.log_dir().to_path_buf())));
        out
    }

    /// File > Open folder: shows one of the folders the editor reads or keeps its files in, in the system's file manager.
    fn open_folder_menu(&mut self) {
        if !gui::begin_menu(&format!("{}  Open folder", icons::FOLDER_OPEN)) {
            return;
        }

        for (name, path) in self.open_folder_entries() {
            if name.is_empty() {
                gui::separator();
                continue;
            }

            if gui::menu_item(&name, None, false, path.is_some())
                && let Some(p) = &path
            {
                crate::settings_window::open_folder(p);
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(&path.map_or_else(|| "Not set, or not there: Settings > Game".to_owned(), |p| p.display().to_string()));
            }
        }

        gui::end_menu();
    }

    /// Writes the settings file; a failure is logged.
    pub fn save_settings(&mut self) {
        if let Err(err) = self.settings.save() {
            log::error(format!("Cannot write {}: {err}", self.settings.file().display()));
        }
    }

    /// A tool's settings (its `[tools.<id>]` table), defaults where unset.
    pub fn tool_settings<T: serde::de::DeserializeOwned + Default>(&self, id: &str) -> T {
        self.settings.tool(id)
    }

    /// Changes a tool's settings and writes the file.
    pub fn update_tool_settings<T: serde::de::DeserializeOwned + serde::Serialize + Default>(&mut self, id: &str, f: impl FnOnce(&mut T)) {
        let mut value: T = self.settings.tool(id);
        f(&mut value);
        self.settings.set_tool(id, &value);
        self.save_settings();
    }

    pub fn commands(&self) -> &CommandRegistry<Editor> {
        &self.commands
    }

    pub fn script(&mut self) -> &mut ScriptRunner {
        &mut self.script
    }

    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    pub fn frame_number(&self) -> u64 {
        self.frame
    }

    pub fn request_quit(&mut self, exit_code: i32) {
        self.quit = true;
        self.exit_code = exit_code;
    }

    /// Tool `i`, unless it is lent out (`with_tool_at`).
    pub(crate) fn tool_ref(&self, i: usize) -> Option<&dyn Tool> {
        self.tools.get(i)?.as_deref()
    }

    pub fn tool_count(&self) -> usize {
        self.tools.len()
    }

    /// Tool `i` works with the current game (`GameProfile::tools`): a tool built in but not shown for the game is hidden.
    pub fn tool_supported(&self, i: usize) -> bool {
        self.tool_info.get(i).is_some_and(|t| self.game().shows_tool(&t.id, self.unfinished))
    }

    /// The tools shown for the current game, in the switcher's order (Ctrl+1 is the first).
    pub fn shown_tools(&self) -> Vec<usize> {
        (0..self.tool_info.len()).filter(|&i| self.tool_supported(i)).collect()
    }

    pub fn tool_ids(&self) -> Vec<String> {
        self.tool_info.iter().map(|t| t.id.clone()).collect()
    }

    pub fn tool_title(&self, id: &str) -> Option<&str> {
        self.tool_info.iter().find(|t| t.id == id).map(|t| t.title.as_str())
    }

    /// Runs `f` on the active tool.
    pub fn with_active_tool<R>(&mut self, f: impl FnOnce(&mut dyn Tool, &mut Editor) -> R) -> Option<R> {
        self.with_tool_at(self.active_tool, f)
    }

    /// The edit under way that undo and redo wait for: a drag of the gizmo, or the active tool's gesture ([`Tool::open_gesture`]).
    pub fn open_gesture(&self) -> Option<&'static str> {
        if self.viewport.gizmo_was_using {
            return Some("the gizmo drag");
        }

        self.tools.get(self.active_tool)?.as_ref()?.open_gesture()
    }

    pub fn active_tool_id(&self) -> &str {
        self.tool_info.get(self.active_tool).map_or("", |t| t.id.as_str())
    }

    pub fn active_tool_opens(&self) -> &[String] {
        self.tool_info.get(self.active_tool).map_or(&[], |t| t.opens.as_slice())
    }

    /// The projects' loose files (`<projects>/loose`): the UI tool's skins, saved layouts and pictures live there, read before every pack.
    pub fn loose_dir(&self) -> PathBuf {
        self.settings.loose_dir()
    }

    /// What to mount: the game's release packs, the mod packs the user chose, and the loose folders above them. The launcher's list of
    /// enabled mods is not used.
    fn vfs_config(&self, game_dir: PathBuf) -> Config {
        let mut cfg = Config::new(game_dir, self.game().clone());
        cfg.use_mods = false;
        cfg.mod_packs = Some(self.selected_mod_packs());
        cfg.overlay_folders = self.overlay_folders();
        cfg
    }

    /// The mod packs the user chose (the current game's `mod_packs` in the settings: file names, the first wins).
    pub fn selected_mod_packs(&self) -> Vec<String> {
        self.settings.mod_packs()
    }

    /// Chooses the mod packs and mounts the files again.
    ///
    /// # Errors
    ///
    /// The files cannot be mounted.
    pub fn set_mod_packs(&mut self, names: &[String]) -> Result<(), String> {
        self.settings.game_mut().mod_packs = names.to_vec();
        self.save_settings();
        self.remount_vfs()
    }

    /// The chosen mod packs that are on disk, in their order: what a launch gives the game.
    pub fn found_mod_packs(&self) -> Vec<ModPack> {
        let Some(dir) = self.settings.game_dir() else { return vec![] };
        self.game().find_mods(&dir, &self.selected_mod_packs()).0
    }

    /// The check list of mod packs (first run and the toolbar's game list > Mod packs...).
    fn mod_pack_checks(&mut self, game: &str) {
        let (profile, chosen) = (self.game(), self.selected_mod_packs());
        self.mod_pack_checks_at(game, profile, &chosen, gui::cursor_pos_x(), 560.0);
    }

    /// Builds the check list again from the settings the next time it is drawn.
    pub(crate) fn mod_checks_reset(&mut self) {
        self.mod_checks_for.clear();
    }

    /// The ticked mod packs, if the check list is the one of `profile` in the folder `game`.
    pub(crate) fn mod_checks_for_game(&self, profile: &GameProfile, game: &Option<PathBuf>) -> Option<Vec<String>> {
        let game = game.as_ref().map(|g| g.display().to_string()).unwrap_or_default();
        (self.mod_checks_for == format!("{}|{game}", profile.key)).then(|| self.checked_mod_packs())
    }

    /// The check list at a cursor x, `width` wide: the mod packs of `profile` for the game folder `game`, `chosen` ticked (the Settings
    /// window passes the game it shows, which needn't be the current one).
    pub(crate) fn mod_pack_checks_at(&mut self, game: &str, profile: &GameProfile, chosen: &[String], x: f32, width: f32) {
        // The list is that game's: another game's choice is not carried over (it would be saved as this one's).
        let key = format!("{}|{game}", profile.key);
        let dir = Path::new(game);
        if self.mod_checks_for != key {
            self.mod_checks_for = key;
            self.mod_filter.clear();
            self.mod_checks = profile.available_mod_packs(dir).into_iter().map(|p| (false, p)).collect();

            // A chosen pack that is no longer on disk leaves the list (and the settings, when they are saved); with no data folder there (a
            // wrong game folder) the choice is kept as it is.
            let data = dir.join(profile.data_dir);
            let mut missing = self.tick_mods(profile, dir, chosen);
            if !data.is_dir() {
                for name in std::mem::take(&mut missing) {
                    self.mod_checks.push((true, ModPack::new(&name, ModSource::Data(data.clone()))));
                }
            }

            self.mod_note = if missing.is_empty() { String::new() } else { format!("No longer found, removed: {}", missing.join(", ")) };
        }

        gui::set_cursor_pos_x(x);
        if !self.mod_note.is_empty() {
            gui::push_text_wrap_pos(x + width);
            gui::text_disabled(&self.mod_note);
            gui::pop_text_wrap_pos();
            gui::set_cursor_pos_x(x);
        }

        if self.mod_checks.is_empty() {
            gui::text_disabled("No mod packs found in the game's data folder or the Steam Workshop's.");
            return;
        }

        let launchers = format!("{}  Use the launcher's list", icons::PACKAGE_CHECK);
        gui::set_next_item_width(width - gui::button_width(&launchers) - gui::item_spacing().x);
        gui::input_text("##modfilter", Some("Search packs"), &mut self.mod_filter, 256, 0);
        gui::same_line();
        if gui::button(&launchers) {
            let listed = profile.launcher_mods(dir);
            self.mod_note = if listed.is_empty() {
                format!("The launcher's list names no mod ({}).", dir.join(profile.used_mods_file).display())
            } else {
                let missing = self.tick_mods(profile, dir, &listed);
                if missing.is_empty() { String::new() } else { format!("On the launcher's list, but not found: {}", missing.join(", ")) }
            };
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Ticks the mods enabled in the game's launcher, in its order, and no others.");
        }

        let filter = self.mod_filter.to_lowercase();
        let ticked = self.mod_checks.iter().filter(|(on, _)| *on).count();
        gui::set_cursor_pos_x(x);
        if gui::begin_child("##modlist", gui::v2(width, 180.0), 1, 0) {
            for (on, pack) in self.mod_checks.iter_mut().filter(|(_, p)| filter.is_empty() || p.name.to_lowercase().contains(&filter)) {
                gui::checkbox(&pack.name, on);
                let source = match &pack.source {
                    ModSource::Data(_) if pack.always_loaded => "the game loads it, ticked or not".to_owned(),
                    ModSource::Data(_) => continue,
                    ModSource::Workshop(item, _) => format!("Workshop {item}"),
                    ModSource::Folder(dir) => dir.display().to_string(),
                };
                gui::same_line();
                gui::text_disabled(&source);
            }
        }

        gui::end_child();
        gui::set_cursor_pos_x(x);
        let workshop = self.mod_checks.iter().filter(|(_, p)| matches!(p.source, ModSource::Workshop(..))).count();
        let found = self.mod_checks.len();
        let from = if workshop > 0 { format!("; {workshop} of the {found} are from the Workshop") } else { String::new() };
        gui::text_disabled(&format!("{ticked} of {found} ticked{from}"));
    }

    /// Ticks the packs `names` in the check list and no others, puts them first in their order (the first wins) and returns those found
    /// nowhere.
    fn tick_mods(&mut self, profile: &GameProfile, game: &Path, names: &[String]) -> Vec<String> {
        // Looked up again: one may be a pack the list leaves out (another language's).
        let (found, missing) = profile.find_mods(game, names);
        self.mod_order = names.to_vec();
        let mut rest = std::mem::take(&mut self.mod_checks).into_iter().map(|(_, p)| p).collect::<Vec<_>>();
        rest.retain(|p| !found.iter().any(|f| f.name.eq_ignore_ascii_case(&p.name)));
        rest.sort_by_key(|p| p.name.to_ascii_lowercase());
        self.mod_checks = found.into_iter().map(|p| (true, p)).chain(rest.into_iter().map(|p| (false, p))).collect();
        missing
    }

    fn checked_mod_packs(&self) -> Vec<String> {
        let ticked = self.mod_checks.iter().filter(|(on, _)| *on).map(|(_, p)| p.name.clone()).collect();
        in_mod_order(&self.mod_order, ticked)
    }

    fn draw_mods_popup(&mut self) {
        if self.mods_popup {
            self.mods_popup = false;
            self.mod_checks_for.clear();
            gui::open_popup("Mod packs");
        }

        if gui::begin_popup_modal("Mod packs", None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            gui::text_wrapped(
                "The editor reads the game's own (release) packs and, on top of them, only the mod packs ticked here, from the game's data folder and the Steam Workshop. Your own loose skin folder is always read before all of them.",
            );
            let game = self.settings.game_dir().map(|d| d.display().to_string()).unwrap_or_default();
            self.mod_pack_checks(&game);
            if gui::button("Apply") {
                let names = self.checked_mod_packs();
                match self.set_mod_packs(&names) {
                    Ok(()) => {
                        self.activate_all_tools();
                        self.status(&format!("{} mod pack(s) selected", names.len()), false);
                    }
                    Err(m) => self.status(&m, true),
                }

                gui::close_current_popup();
            }

            gui::same_line();
            if gui::button("Cancel") {
                gui::close_current_popup();
            }

            gui::end_popup();
        }
    }

    /// Loose folders read before every pack, highest priority first: the projects' loose files, then the current game's `overlay_folders`.
    fn overlay_folders(&self) -> Vec<PathBuf> {
        let mut v = vec![self.loose_dir()];
        v.extend(self.settings.overlay_folders());
        v
    }

    /// Mounts the files again (the project folder changed), and makes the renderer again on them.
    ///
    /// # Errors
    ///
    /// The game folder is not set or cannot be read.
    pub fn remount_vfs(&mut self) -> Result<(), String> {
        let dir = self.settings.game_dir().ok_or("the game folder is not set")?;
        self.make_project_folders();
        let vfs = Arc::new(Vfs::mount(&self.vfs_config(dir)).map_err(|e| e.to_string())?);
        self.vfs = Some(vfs.clone());
        self.images.clear();

        // The renderer reads models, textures, shaders and effects from the files it was made with: it is made again on these (with its
        // settings), else what a mod added or the projects folder changed would show only from the next start, and what they took away
        // would still be drawn.
        if let Some(old) = self.renderer.take() {
            let live = Arc::new(LiveFiles::new(vfs));
            match Renderer::new(&self.dev, &self.ctx, live.clone()) {
                Ok(mut r) => {
                    self.live_files = Some(live);
                    r.settings = old.settings.clone();
                    self.renderer = Some(r);
                    self.renderer_generation += 1;
                }

                Err(e) => {
                    log::error(format!("the renderer could not be made again on the new files (it reads the old ones): {}", e.0));
                    self.renderer = Some(old);
                }
            }

            self.apply_graphics_settings();
        }

        Ok(())
    }

    /// Mounts the packs and creates the renderer (for a game it draws: `GameFeatures::rendering`). False (with a message in the log) when the
    /// game is not configured: the first-run dialog opens.
    pub fn start(&mut self) -> bool {
        let game_dir = self.settings.game_dir();
        log::info(format!("Data paths: game={}", game_dir.as_ref().map_or_else(|| "(unset)".to_owned(), |d| d.display().to_string())));
        // Another game's folder would mount (the data folders look alike) and show that game as this one.
        let game = self.game();
        if game_dir.is_some() {
            self.make_project_folders();
        }

        let mounted = game_dir.ok_or_else(|| "the game folder is not set".to_owned()).and_then(|dir| match game.folder_problem(&dir) {
            Some(problem) => Err(problem),
            None => Vfs::mount(&self.vfs_config(dir)).map_err(|e| e.to_string()),
        });

        match mounted.and_then(|vfs| {
            let vfs = Arc::new(vfs);
            let live = Arc::new(LiveFiles::new(vfs.clone()));
            let renderer =
                if game.features.rendering { Some(Renderer::new(&self.dev, &self.ctx, live.clone()).map_err(|e| e.0)?) } else { None };
            Ok((vfs, live, renderer))
        }) {
            Ok((vfs, live, renderer)) => {
                self.live_files = Some(live);
                self.first_run = false;
                let mut msg = format!("Mounted {} packs, {} files.", vfs.packs().len(), vfs.files().len());
                for m in vfs.missing_mods() {
                    msg += &format!(" Missing mod: {m}.");
                }

                self.vfs = Some(vfs);
                self.renderer = renderer;
                self.renderer_generation += 1;
                self.apply_graphics_settings();
                self.status(&msg, false);
                true
            }

            Err(e) => {
                self.vfs = None;
                self.renderer = None;
                self.first_run = true;
                log::error(format!("Start failed: {e}"));
                self.first_run_message = e;
                if self.first_run_game.is_empty() {
                    self.first_run_game = self.first_run_folder(self.game());
                }

                false
            }
        }
    }

    // ---- layouts

    pub fn layout_file(&self, tool_id: &str) -> PathBuf {
        self.settings.paths().layouts_dir().join(format!("{tool_id}.ini"))
    }

    /// Where Save writes a file opened from the game's packs: `<projects>/loose/<its path in the packs>`. The loose folder is mounted
    /// before every pack, so the copy is what every loader reads from then on.
    pub fn loose_path(&self, path: &str) -> PathBuf {
        normalize(path).split('/').filter(|p| !p.is_empty()).fold(self.loose_dir(), |d, p| d.join(p))
    }

    /// The loose copy of a game file in the project (Save writes files there, under their path in the packs), if there is one. A path on
    /// disk (a tile's `source_key` is its folder) is no game file: none.
    pub fn loose_copy(&self, path: &str) -> Option<PathBuf> {
        let p = self.loose_path(self.game_path(path)?);
        p.is_file().then_some(p)
    }

    /// `path` when it is a path in the game's files (relative: what a document of a file of the packs gives as its `source_key`), not a
    /// path on disk (a tile's folder) or nothing.
    fn game_path<'a>(&self, path: &'a str) -> Option<&'a str> {
        let disk = Path::new(path).is_absolute() || path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
        (!path.is_empty() && !disk).then_some(path)
    }

    /// The project's throw-away build files (`<projects>/build`): launch staging, dry runs. Nothing reads them back between runs.
    pub fn build_dir(&self) -> PathBuf {
        self.settings.projects_dir().join("build")
    }

    /// The projects folder of the game (`Settings::projects_dir`).
    pub fn projects_dir(&self) -> PathBuf {
        self.settings.projects_dir()
    }

    /// A tool's folder in the projects folder (`Tool::project_folder`; the projects folder itself for a tool without one, or no such tool):
    /// where its file dialogs start.
    pub fn tool_folder(&self, tool_id: &str) -> PathBuf {
        let folder = self.tool_info.iter().find(|t| t.id == tool_id).map_or("", |t| t.folder);
        folder.split('/').filter(|p| !p.is_empty()).fold(self.projects_dir(), |d, p| d.join(p))
    }

    /// Makes the projects folder's layout: `loose/` and every tool's folder, so that the dialogs can start in them.
    fn make_project_folders(&self) {
        let ids: Vec<String> = self.tool_info.iter().map(|t| t.id.clone()).collect();
        for dir in std::iter::once(self.loose_dir()).chain(ids.iter().map(|id| self.tool_folder(id))) {
            if let Err(err) = std::fs::create_dir_all(&dir) {
                log::warn(format!("cannot make the project folder {}: {err}", dir.display()));
            }
        }
    }

    /// Where File > Save as starts for a document: its file on disk; a file of the packs at its place in the project's loose folder; else
    /// its tool's folder, with its title as the name.
    pub fn save_as_start(&self, id: DocumentId) -> PathBuf {
        let Some(d) = self.docs.find(id) else { return self.projects_dir() };
        if let Some(dir) = d.save_destination() {
            return dir;
        }
        // A file of the game's files (packs or loose), at its place in the project's loose folder; not a tile's or a map's folder.
        let key = d.source_key();
        if let Some(key) = self.game_path(&key).filter(|k| self.vfs.as_ref().is_some_and(|v| v.owner(k).is_some())) {
            return self.loose_path(key);
        }

        d.file_path().unwrap_or_else(|| self.tool_folder(&self.docs.tool_of(id)).join(d.title()))
    }

    /// Where the File > Export entry `key` writes when nothing else is asked: its last destination, else the projects folder.
    pub fn export_dir(&self, key: &str) -> PathBuf {
        self.settings.game_settings().export_dirs.get(key).cloned().unwrap_or_else(|| self.projects_dir())
    }

    /// Remembers the destination of the File > Export entry `key` (per game; kept in the settings file in interactive sessions).
    pub fn set_export_dir(&mut self, key: &str, dir: &Path) {
        if self.settings.game_settings().export_dirs.get(key).is_some_and(|d| d == dir) {
            return;
        }

        self.settings.game_mut().export_dirs.insert(key.to_owned(), dir.to_path_buf());
        if self.interactive() {
            self.save_settings();
        }
    }

    /// Asks for the folder of the File > Export entry `key`, starting at its last one, and remembers the answer; `done` runs with it in a
    /// later frame (`file_dialogs`).
    pub fn pick_export_folder(&mut self, key: &str, title: &str, done: impl FnOnce(&mut Editor, PathBuf) + 'static) {
        let start = self.export_dir(key);
        let key = key.to_owned();
        self.pick_folder(title, &start, move |e, dir| {
            e.set_export_dir(&key, &dir);
            done(e, dir);
        });
    }

    /// Asks for the file of the File > Export entry `key` (a pack, an XML), starting in its last folder, and remembers its folder; `done`
    /// runs with it in a later frame (`file_dialogs`).
    pub fn pick_export_file(
        &mut self,
        key: &str,
        name: &str,
        filters: &[(String, String)],
        done: impl FnOnce(&mut Editor, PathBuf) + 'static,
    ) {
        let start = self.export_dir(key).join(name);
        let key = key.to_owned();
        self.file_dialog(true, &start, filters, move |e, path| {
            if let Some(dir) = path.parent() {
                e.set_export_dir(&key, dir);
            }

            done(e, path);
        });
    }

    /// A file of the loose folders was written or deleted (a save, a revert): the mounted files index it again, and the weather preview
    /// reads it again when it is that file.
    pub fn loose_changed(&mut self, path: &str) {
        self.loose_changed_all(&[path.to_owned()]);
    }

    /// `loose_changed` for many files at once (a rename that rewrote every file naming a weather definition): the mounted files are copied
    /// once for all of them, not once each.
    pub fn loose_changed_all(&mut self, paths: &[String]) {
        let paths = paths.iter().map(|p| normalize(p)).filter(|p| !p.is_empty()).collect::<Vec<_>>();
        if paths.is_empty() {
            return;
        }

        if let Some(vfs) = self.vfs.as_mut() {
            let vfs = Arc::make_mut(vfs);
            for path in &paths {
                vfs.refresh_loose(path);
            }
        }

        self.import_files_changed(&paths);
        if let (Some(live), Some(vfs)) = (&self.live_files, &self.vfs) {
            live.set(vfs.clone());
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.models().files_changed(&paths);
            }
        }

        if let Some(path) = self.weather_preview.as_ref().map(|w| w.path.clone()).filter(|p| paths.contains(p)) {
            self.weather_preview = None;
            if let Err(err) = self.set_weather_preview(Some(&path)) {
                log::warn(format!("weather preview: {err}"));
            }
        }

        self.changed_files.extend(paths);
        self.files_version += 1;
    }

    /// Tells every tool of the loose files that changed since the last call ([`Tool::game_files_changed`]). Per frame, with no tool lent out.
    pub(crate) fn tell_changed_files(&mut self) {
        if self.changed_files.is_empty() {
            return;
        }

        let paths = std::mem::take(&mut self.changed_files);
        for i in 0..self.tools.len() {
            self.with_tool_at(i, |t, e| t.game_files_changed(e, &paths));
        }
    }

    /// The documents saved since the last call whose file is a loose copy of a game file: [`Editor::loose_changed`] for each.
    pub fn follow_saves(&mut self) {
        for key in self.docs.take_saved() {
            if !key.is_empty() && self.loose_copy(&key).is_some() {
                self.loose_changed(&key);
            }
        }
    }

    /// Deletes the project's loose copy of the document's game file and opens the packs' file in its place (the document closes,
    /// unsaved changes and all: ask first).
    ///
    /// # Errors
    ///
    /// No such document, it is not a loose copy of a game file, or the copy can't be deleted.
    pub fn revert_to_game(&mut self, id: DocumentId) -> Result<String, String> {
        let d = self.docs.find(id).ok_or("no such document")?;
        let key = d.source_key();
        let copy = (!key.is_empty())
            .then(|| self.loose_copy(&key))
            .flatten()
            .ok_or_else(|| format!("{} is not a project's copy of a game file", d.title()))?;
        let tool = self.docs.tool_of(id);
        std::fs::remove_file(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;

        // The folders the copy leaves empty go too, up to the loose folder.
        let loose = self.loose_dir();
        let mut dir = copy.parent().map(Path::to_path_buf);
        while let Some(d) = dir.filter(|d| d.starts_with(&loose) && *d != loose) {
            if std::fs::remove_dir(&d).is_err() {
                break;
            }

            dir = d.parent().map(Path::to_path_buf);
        }
        self.docs.close(&mut self.scene, id);
        self.selection.clear();
        self.loose_changed(&key);
        let switch = self.active_tool_id() == tool;
        self.open_path(&key, true, switch).map(|_| format!("{key}: the game's file again (the project's copy deleted)"))
    }

    /// If the document is a game file the project has a loose copy of (Revert to game's version applies): the copy is what it was
    /// opened from, or what its first save wrote.
    pub fn is_loose_copy(&self, id: DocumentId) -> bool {
        self.docs.find(id).is_some_and(|d| {
            let key = d.source_key();
            !key.is_empty() && self.loose_copy(&key).is_some()
        })
    }

    pub fn save_layout(&self) {
        let Some(t) = self.tool_info.get(self.active_tool) else { return };
        let p = self.layout_file(&t.id);
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }

        gui::save_ini(&p);
    }

    pub fn reset_layout(&mut self) {
        let Some(t) = self.tool_info.get(self.active_tool) else { return };
        let _ = std::fs::remove_file(self.layout_file(&t.id));
        self.layout_pending_default = true;
    }

    /// Takes effect in the next `pre_frame`. False for a tool not in this build or not supported by the current game.
    pub fn set_tool(&mut self, id: &str) -> bool {
        match self.tool_info.iter().position(|t| t.id == id) {
            Some(i) if self.tool_supported(i) => {
                // The active document is the tool's from now on (the layout switches on the next frame).
                self.pending_tool = Some(i);
                self.docs.set_active_tool(id);
                true
            }

            _ => false,
        }
    }

    /// Starts in the tool the last interactive session was in, and keeps the active tool in the settings from now on (interactive runs; a
    /// tool asked for on the command line or a scripted run starts as it says).
    pub fn restore_last_tool(&mut self) {
        self.remember_tool = true;
        let last = self.settings.last_tool.clone();
        if !last.is_empty() && !self.set_tool(&last) {
            log::warn(format!("the last tool used, '{last}', is not in this build or not for {}", self.game().display_name));
        }
    }

    fn apply_tool_switch(&mut self) {
        // The active tool hidden for this game (after a game switch): the first one shown instead.
        if self.pending_tool.is_none() && !self.tool_supported(self.active_tool) {
            self.pending_tool = self.shown_tools().first().copied();
        }

        match self.pending_tool.take() {
            Some(i) if i != self.active_tool && i < self.tools.len() && self.tool_supported(i) => {
                // A layout not loaded yet (the first frame) is not the tool's: the file keeps the saved one.
                if self.layout_loaded {
                    self.save_layout();
                }

                let was = self.active_tool;
                if self.tool_supported(was) {
                    self.with_tool_at(was, |t, e| t.deactivated(e));
                }

                // The coordinates' frames were that tool's.
                (self.viewport.map_frame, self.viewport.battle_frame) = (None, None);
                self.active_tool = i;
                self.layout_loaded = false;
                if self.remember_tool && self.settings.last_tool != self.tool_info[i].id {
                    self.settings.last_tool.clone_from(&self.tool_info[i].id);
                    self.save_settings();
                }
            }

            _ => {}
        }

        if let Some(t) = self.tool_info.get(self.active_tool) {
            self.docs.set_active_tool(&t.id);
        }

        // Each tool its own camera: the one the viewport had kept for the tool it was, the new tool's applied.
        let id = self.tool_info.get(self.active_tool).map_or("", |t| t.id.as_str());
        if id != self.camera_tool {
            let id = id.to_owned();
            if !self.camera_tool.is_empty() && self.camera_settings_changed() {
                self.save_camera_settings();
            }

            self.camera_tool = id;
            self.apply_camera_settings();
        }
    }

    fn release_test_keys(&mut self) {
        for k in &mut self.test_keys {
            k.1 -= 1;
            if k.1 == 0 {
                crate::shortcuts::send(k.0, false);
            }
        }

        self.test_keys.retain(|k| k.1 > 0);
    }

    pub fn queue_mouse(&mut self, s: MouseState) {
        self.mouse_queue.push_back(s);
        self.mouse_active = true;
    }

    pub fn park_mouse(&mut self) {
        self.mouse_queue.clear();
        self.mouse_active = false;
        self.mouse_cur = MouseState::default();
    }

    /// A plain interactive session (no script, command, capture or `--tool`): what only the user should be asked happens in it.
    pub fn interactive(&self) -> bool {
        self.remember_tool
    }

    /// A script has lines left to run.
    pub(crate) fn running_script(&self) -> bool {
        !self.script.done() && !self.script.failed()
    }

    /// A script's line is running (a question to the user would wait for nobody).
    pub fn in_script(&self) -> bool {
        self.in_script
    }

    fn step_script(&mut self, script: &mut ScriptRunner) -> bool {
        self.in_script = true;
        let prompts = self.docs.set_save_prompts(false);
        let ok = script.step(self);
        self.docs.set_save_prompts(prompts);
        self.in_script = false;
        ok
    }

    /// Scripted (fixed-step) runs ignore the real mouse; the `mouse` commands drive the same Dear ImGui events.
    pub fn scripted_input(&self) -> bool {
        self.clock.fixed_step()
    }

    /// The pointer is the script's: in fixed-step runs, and in a `--live` one from its first `mouse` command to `mouse off` (a drag measured
    /// at the speed of a session).
    pub fn scripted_mouse(&self) -> bool {
        self.clock.fixed_step() || self.mouse_active
    }

    /// Between the platform's frame setup and Dear ImGui's frame: replays the scripted mouse (or parks the cursor) in such runs.
    pub fn inject_input(&mut self) {
        if !self.scripted_mouse() {
            return;
        }

        // The modifiers a script holds (`hold_mods`): down every frame while held, let go once.
        for (i, m) in [gui::MOD_CTRL, gui::MOD_SHIFT, gui::MOD_ALT].into_iter().enumerate() {
            if self.held_mods[i] || self.held_mods_sent[i] {
                gui::add_key_event(m, self.held_mods[i]);
            }
        }

        self.held_mods_sent = self.held_mods;
        if !self.mouse_active {
            // The real cursor is ignored.
            gui::add_mouse_pos_event(-f32::MAX, -f32::MAX);
            for b in 0..3 {
                gui::add_mouse_button_event(b, false);
            }

            return;
        }

        if let Some(m) = self.mouse_queue.pop_front() {
            self.mouse_cur = m;
        }

        // The scripted positions are pixels of the viewport image, which has the window's pixel density.
        let o = self.input_origin.unwrap_or_else(|| self.viewport.image_origin());
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        gui::add_mouse_pos_event(o.x + self.mouse_cur.x / density, o.y + self.mouse_cur.y / density);
        for b in 0..3 {
            gui::add_mouse_button_event(b, self.mouse_cur.down[b as usize]);
        }

        if self.mouse_cur.wheel != 0.0 {
            gui::add_mouse_wheel_event(0.0, self.mouse_cur.wheel);
            self.mouse_cur.wheel = 0.0;
        }
    }

    /// Before Dear ImGui's frame: releases the keys of the `key` command and applies a pending tool switch (its layout file).
    pub fn pre_frame(&mut self) {
        self.release_test_keys();
        if self.applied_appearance.as_ref() != Some(self.shown_appearance()) {
            let appearance = self.shown_appearance().clone();
            // SAFETY: the shell calls pre_frame outside a frame, on the current context.
            unsafe { crate::theme::apply(&appearance, self.display_scale) };
            self.applied_appearance = Some(appearance);
        }

        if self.tools.is_empty() {
            return;
        }

        self.apply_tool_switch();
        if !self.layout_loaded {
            let p = self.layout_file(&self.tool_info[self.active_tool].id);
            if p.exists() {
                gui::load_ini(&p);
                self.layout_pending_default = false;
                self.imports.no_place = crate::imports::has_no_place(&std::fs::read_to_string(&p).unwrap_or_default());
            } else {
                gui::load_ini_empty();
                self.layout_pending_default = true;
            }

            self.layout_loaded = true;
            if self.vfs.is_some() && self.tool_supported(self.active_tool) {
                self.with_tool_at(self.active_tool, |t, e| t.activated(e));
            }
        }
    }

    // ---- documents

    /// Routed to the tool that claims the extension; that tool becomes the active one unless `switch_tool` is false (opening a weather file to
    /// preview it on the tile being edited).
    ///
    /// # Errors
    ///
    /// No tool opens the file, or the tool can't.
    /// True when a tool opens files like `path` (by its extension).
    pub fn can_open(&self, path: &str) -> bool {
        let ext = self.extension_of(path);
        self.shown_tools().into_iter().any(|i| self.tool_info[i].opens.contains(&ext))
    }

    /// [`extension_among`] what the tools shown for the game open.
    fn extension_of(&self, path: &str) -> String {
        extension_among(path, self.shown_tools().into_iter().flat_map(|i| self.tool_info[i].opens.iter()))
    }

    pub fn open_path(&mut self, path: &str, from_packs: bool, switch_tool: bool) -> Result<String, String> {
        self.open_path_with(None, path, from_packs, switch_tool)
    }

    /// `open_path` for a tool that opens a file while the editor calls it (a double-click in its own panel): the tool is lent out then, so
    /// it passes itself, and opens the file when it is the tool that claims it.
    ///
    /// # Errors
    ///
    /// No tool opens the file, or the tool can't.
    pub fn open_path_from(&mut self, me: &mut dyn Tool, path: &str, from_packs: bool, switch_tool: bool) -> Result<String, String> {
        self.open_path_with(Some(me), path, from_packs, switch_tool)
    }

    fn open_path_with(&mut self, me: Option<&mut dyn Tool>, path: &str, from_packs: bool, switch_tool: bool) -> Result<String, String> {
        let ext = self.extension_of(path);
        let claims = |i: usize| self.tool_supported(i) && self.tool_info[i].opens.contains(&ext);

        // A tool that takes the file's folder first (the VFX tool's vfx/), then the active tool, then the first that opens the extension.
        let key = normalize(path);
        let under = |i: usize| {
            claims(i) && self.tool_info[i].opens_under.iter().any(|f| key.starts_with(f.as_str()) || key.contains(&format!("/{f}")))
        };
        let tool = (0..self.tool_info.len()).find(|&i| under(i));
        let tool =
            tool.or_else(|| if claims(self.active_tool) { Some(self.active_tool) } else { (0..self.tool_info.len()).find(|&i| claims(i)) });
        let Some(tool) = tool else { return Err(format!("no tool opens '{ext}' files")) };

        // Already open: just show it (in its tool).
        let open = self.docs.order().iter().copied().find(|&id| {
            self.docs.find(id).is_some_and(|d| !d.stand_in() && if from_packs { d.source_key() == key } else { d.opened_from(path) })
        });

        let title = self.tool_info[tool].title.clone();
        let tid = self.tool_info[tool].id.clone();
        if let Some(id) = open {
            let owner = self.docs.tool_of(id);
            if switch_tool && owner != self.active_tool_id() {
                self.set_tool(&owner);
            }

            return Ok(format!("already open: {path}"));
        }

        // The tool's document gives way to the new one (asked about first when it has unsaved changes).
        let old = self.docs.of_tool(&tid);
        if old.is_some() {
            let again = path.to_owned();
            if !self.clear_to_replace(&tid, Box::new(move |e| e.open_path_with(None, &again, from_packs, switch_tool)))? {
                return Ok(format!("{title}: asking about the unsaved changes before opening {path}"));
            }
        }

        let opened = match me {
            Some(me) if self.tools[tool].is_none() && me.id() == tid => Some(me.open(self, path, from_packs)),
            _ => self.with_tool_at(tool, |t, e| t.open(e, path, from_packs)),
        };

        let doc = opened.unwrap_or_else(|| Err(format!("{title} is busy"))).map_err(|e| format!("cannot open {path}: {e}"))?;
        let id = self.replace_document(&tid, doc)?;
        self.opened_paths.insert(id, (path.to_owned(), from_packs));
        if switch_tool && tool != self.active_tool {
            self.set_tool(&tid);
        }

        Ok(format!("opened {path}"))
    }

    /// Adds `doc` as the tool's document, closing the one it had (the caller cleared that with `clear_to_replace`).
    ///
    /// # Errors
    ///
    /// The document manager refused it (it should not: the old one is closed first).
    pub fn replace_document(&mut self, tool: &str, doc: Box<dyn Document>) -> Result<DocumentId, String> {
        let old = (!doc.stand_in()).then(|| self.docs.of_tool(tool)).flatten();
        if let Some(path) = doc.save_destination()
            && let Some(owner) = self.docs.destination_owner(&path, old)?
        {
            return Err(format!("Save destination is already owned by open document {owner}"));
        }
        if !doc.stand_in()
            && let Some(old) = self.docs.of_tool(tool)
        {
            self.close_document(old);
        }

        self.replace_granted = None;
        self.docs.add(&mut self.scene, doc, tool)
    }

    /// Before a tool's document gives way to another file: true when the open can go on now (no document, nothing unsaved, or the answer is
    /// known: a script's `save` / `discard`, the prompt's). With unsaved changes and no answer the replace prompt opens and false comes back:
    /// `retry` runs after its Save or Discard. A script without an answer fails instead.
    ///
    /// # Errors
    ///
    /// The save failed, a script gave no answer, or another prompt is open.
    pub fn clear_to_replace(&mut self, tool: &str, retry: PendingOpen) -> Result<bool, String> {
        let Some(old) = self.docs.of_tool(tool) else { return Ok(true) };
        let Some(d) = self.docs.find(old) else { return Ok(true) };
        if !d.modified() || self.replace_granted == Some(old) {
            return Ok(true);
        }

        let title = d.title();
        match self.replace_answer.take() {
            Some(Answer::Save) => {
                let msg = self.docs.save_one(old)?;
                self.status(&msg, false);
                Ok(true)
            }

            Some(Answer::Discard) => {
                self.replace_granted = Some(old);
                Ok(true)
            }

            Some(Answer::Cancel) => Err("cancelled".to_owned()),
            None if self.in_script => {
                Err(format!("{title} has unsaved changes: open <path> save|discard, or close it first (close <document> save|discard)"))
            }
            None if self.prompt != PromptKind::None => Err("another unsaved-changes prompt is open".to_owned()),
            None => {
                self.prompt = PromptKind::Replace;
                self.prompt_error.clear();
                self.prompt_close.clear();
                self.prompt_docs = vec![old];
                self.prompt_open = Some(retry);
                Ok(false)
            }
        }
    }

    // ---- cross-tool composition

    /// The scene is lit by the document the weather tool edits while the weather tool is active. In every other tool, `path` (an .environment
    /// file of the packs, `None` for the default light) lights it: "Preview this weather on this tile". The file is read from the packs; while a
    /// document of the same file is open (the weather tool's), the preview is that document, live while it is edited.
    ///
    /// # Errors
    ///
    /// The packs are not mounted, or the file is not in them or is not an environment.
    pub fn set_weather_preview(&mut self, path: Option<&str>) -> Result<String, String> {
        let Some(path) = path.map(normalize).filter(|p| !p.is_empty()) else {
            self.weather_preview = None;
            return Ok("weather preview off".to_owned());
        };

        if self.weather_preview.as_ref().is_some_and(|w| w.path == path) {
            return Ok(format!("previewing {path}"));
        }

        if !path.ends_with(".environment") && !path.ends_with(".lighting") {
            return Err(format!("{path} is not an .environment or .lighting file"));
        }

        // The project's loose copy (a saved edit) wins over the packs: it is mounted before them.
        let bytes = self.vfs.as_ref().ok_or("the game packs are not mounted")?.read(&path).map_err(|e| format!("{path}: {e}"))?;

        let doc = XmlDoc::parse(bytes).map_err(|e| format!("{path}: {e}"))?;

        self.weather_preview = Some(WeatherPreview { params: read_environment(&doc), path: path.clone() });
        Ok(format!("previewing {path}"))
    }

    /// Lights the scene with an environment made by a tool (a campaign map's lighting spheres blended at the camera), named `key` (not
    /// a file: no document follows it).
    pub fn set_weather_params(&mut self, key: &str, params: EnvironmentParams) {
        self.weather_preview = Some(WeatherPreview { params, path: key.to_owned() });
    }

    /// The previewed weather file (normalized), if any.
    pub fn weather_preview(&self) -> Option<&str> {
        self.weather_preview.as_ref().map(|w| w.path.as_str())
    }

    /// The open document of the previewed weather file, if there is one: the preview follows its edits.
    pub fn weather_preview_document(&self) -> Option<DocumentId> {
        let path = self.weather_preview()?;
        self.docs
            .order()
            .iter()
            .copied()
            .find(|&id| self.docs.find(id).is_some_and(|d| d.environment().is_some() && d.source_key() == path))
    }

    /// The scene's lighting outside the weather tool: the previewed weather (its open document if there is one), else the default environment.
    fn update_lighting(&mut self) {
        if self.with_tool_at(self.active_tool, |t, _| t.lights_scene()).unwrap_or(true) {
            return;
        }

        let live = self.weather_preview_document().and_then(|id| self.docs.find(id)).and_then(|d| d.environment().map(|p| (d.id(), p)));
        match live.or_else(|| self.weather_preview.as_ref().map(|w| (0, w.params.clone()))) {
            Some((owner, mut p)) => {
                p.output_gamma = self.output_gamma;
                p.output_brightness = self.output_brightness;
                let slot = &mut self.scene.environment;
                slot.active = Some(p);
                slot.blend = None;
                slot.blend_t = 0.0;
                slot.owner = owner;
            }

            None => self.scene.environment = EnvironmentSlot::default(),
        }
    }

    // ---- closing and quitting

    /// Closes a document without asking (the selection drops its items too).
    pub fn close_document(&mut self, id: DocumentId) {
        self.selection.remove_document(id);
        self.opened_paths.remove(&id);

        self.docs.close(&mut self.scene, id);
    }

    /// Closes at once when nothing is unsaved; otherwise the prompt opens.
    pub fn ask_close(&mut self, id: DocumentId) {
        let Some(d) = self.docs.find(id) else { return };
        if !d.modified() {
            self.close_document(id);
            return;
        }

        self.prompt = PromptKind::Close;
        self.prompt_error.clear();
        self.prompt_close = vec![id];
        self.prompt_docs = vec![id];
    }

    pub fn ask_close_all(&mut self) {
        let all = self.docs.order().to_vec();
        self.prompt_docs = self.docs.unsaved();
        if self.prompt_docs.is_empty() {
            for id in all {
                self.close_document(id);
            }

            return;
        }

        self.prompt = PromptKind::Close;
        self.prompt_error.clear();
        self.prompt_close = all;
    }

    /// The tools' work that no document saves (`Tool::unsaved_work`).
    fn tools_unsaved_work(&self) -> Vec<String> {
        self.tools.iter().flatten().flat_map(|t| t.unsaved_work()).collect()
    }

    /// What has unsaved changes, one line each: the documents (by title) and the tools' work. For a question asked outside the UI (the graphics
    /// device lost: no frame to draw a prompt in).
    pub fn unsaved_summary(&self) -> Vec<String> {
        let docs = self.docs.unsaved().into_iter().filter_map(|id| self.docs.find(id).map(|d| d.title()));
        docs.chain(self.tools_unsaved_work()).collect()
    }

    /// Emergency Save with no frame: attempts every document without opening a prompt.
    /// Conflicted/failed documents stay dirty and get recovery copies instead of overwriting
    /// unreviewed outside changes. True when every ordinary Save succeeded.
    pub fn save_all_documents(&mut self) -> (bool, Vec<String>) {
        let mut messages = vec![];
        let all = self.docs.save_all_without_prompt(&mut messages);
        if !all {
            match self.autosave_run() {
                Ok(n) => messages.push(format!("Recovery copies preserved: {n} in {}", self.autosave_root().display())),
                Err(e) => messages.push(format!("Recovery copy failed: {e}")),
            }
        }
        self.follow_saves();
        (all, messages)
    }

    /// What is being written on another thread (an update installing, a fix writing packs, a tool's export): quitting waits for it, as the
    /// process ending would cut the files short (an update half installed does not start again).
    pub fn writes_in_progress(&self) -> Vec<String> {
        let mut w = vec![];
        w.extend(self.updates.writing().map(str::to_owned));
        w.extend(self.art.writing().map(str::to_owned));
        w.extend(self.imports.writing().map(str::to_owned));
        w.extend(self.project_pack.writing().map(str::to_owned));
        w.extend(self.blender.writing().map(str::to_owned));
        w.extend(self.fix_writing());
        w.extend(self.tools.iter().flatten().filter_map(|t| t.writing()));
        w
    }

    /// The `quit` command leaves at once, as scripts expect; this one asks about unsaved changes (and the tools' unsaved work).
    pub fn ask_quit(&mut self) {
        let writing = self.writes_in_progress();
        if !writing.is_empty() {
            self.quit_waiting = true;
            let verb = if writing.len() == 1 { "is" } else { "are" };
            self.status(
                &format!("Quitting once {} {verb} done (quitting now would leave the files half written)", writing.join(", ")),
                false,
            );
            return;
        }

        self.quit_waiting = false;
        self.prompt_docs = self.docs.unsaved();
        self.prompt_work = self.tools_unsaved_work();
        if self.prompt_docs.is_empty() && self.prompt_work.is_empty() {
            self.request_quit(0);
            return;
        }

        self.prompt = PromptKind::Quit;
        self.prompt_error.clear();
        self.prompt_close.clear();
    }

    /// The window's close button: true when the prompt took over (there are unsaved changes), false to let the window close.
    pub fn window_close_requested(&mut self) -> bool {
        if !self.writes_in_progress().is_empty() {
            self.ask_quit();
            return true;
        }

        if self.docs.unsaved().is_empty() && self.tools_unsaved_work().is_empty() {
            return false;
        }

        self.ask_quit();
        true
    }

    pub fn prompt_kind(&self) -> PromptKind {
        self.prompt
    }

    pub fn prompt_documents(&self) -> &[DocumentId] {
        &self.prompt_docs
    }

    /// Applies the answer to the open prompt (Save: save the documents it lists, then close / quit; if one cannot be saved nothing closes).
    ///
    /// # Errors
    ///
    /// No prompt is open, or a document could not be saved.
    pub fn answer_prompt(&mut self, a: Answer) -> Result<String, String> {
        if self.prompt == PromptKind::None {
            return Err("no prompt is open".to_owned());
        }

        let kind = self.prompt;
        self.prompt_error.clear();
        if matches!(a, Answer::Cancel | Answer::Discard) && self.docs.pending_changed_save().is_some() {
            let _ = self.docs.answer_changed_save(false);
        }
        let message = match a {
            Answer::Cancel => {
                self.cancel_restart();
                self.prompt = PromptKind::None;
                self.prompt_game = None;
                self.prompt_open = None;
                return Ok("cancelled".to_owned());
            }

            Answer::Save => {
                let mut saved = vec![];
                for id in self.prompt_docs.clone() {
                    if self.docs.find(id).is_none_or(|d| !d.modified()) {
                        continue;
                    }
                    match self.docs.save_one(id) {
                        Ok(m) => saved.push(m),
                        Err(m) => {
                            // Nothing closes; the prompt stays so that the user can discard or cancel.
                            let title = self.docs.find(id).map_or_else(|| "a document".to_owned(), |d| d.title());
                            self.prompt_error = format!("cannot save {title}: {m}");
                            log::error(self.prompt_error.clone());
                            return Err(self.prompt_error.clone());
                        }
                    }
                }

                saved.join(", ")
            }

            Answer::Discard => format!("discarded {} unsaved document(s)", self.prompt_docs.len()),
        };

        self.prompt = PromptKind::None;
        if kind == PromptKind::Replace {
            // Saved, or discarded: the old document closes once the new one is open (it stays when the open fails).
            if a == Answer::Discard {
                self.replace_granted = self.prompt_docs.first().copied();
            }

            self.prompt_docs.clear();
            let opened = self.prompt_open.take().map_or_else(|| Ok(message.clone()), |open| open(self));
            self.replace_granted = None;
            return match opened {
                Ok(m) => {
                    self.status(&m, false);
                    Ok(if message.is_empty() { m } else { format!("{message}; {m}") })
                }

                Err(m) => {
                    self.status(&format!("open failed: {m}"), true);
                    Err(m)
                }
            };
        }

        if kind == PromptKind::Close {
            for id in std::mem::take(&mut self.prompt_close) {
                self.close_document(id);
            }

            if let Some(game) = self.prompt_game.take() {
                self.enter_game(game);
            }
        } else {
            self.request_quit(0);
        }

        self.prompt_docs.clear();
        self.prompt_work.clear();
        self.prompt_close.clear();
        Ok(message)
    }

    fn draw_changed_save_prompt(&mut self) {
        if self.prompt != PromptKind::None {
            return;
        }
        let Some(pending) = self.docs.pending_changed_save().cloned() else { return };
        gui::open_popup("Files changed on disk");
        let mut open = true;
        if !gui::begin_popup_modal("Files changed on disk", Some(&mut open), gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            if !open {
                let _ = self.answer_changed_save(false);
            }
            return;
        }
        self.draw_changed_save_contents(&pending.reason, open);
        if self.docs.pending_changed_save().is_none() {
            gui::close_current_popup();
        }
        gui::end_popup();
    }

    /// Complete the interrupted Save before resuming its close/open/quit action.
    fn answer_changed_save(&mut self, overwrite: bool) -> Result<String, String> {
        let result = self.docs.answer_changed_save(overwrite);
        let result = match result {
            Ok(_) if self.prompt != PromptKind::None => self.answer_prompt(if overwrite { Answer::Save } else { Answer::Cancel }),
            other => other,
        };
        if let Err(error) = &result {
            self.prompt_error.clone_from(error);
        }
        match &result {
            Ok(message) => self.status(message, false),
            Err(error) => self.status(error, true),
        }
        self.follow_saves();
        result
    }

    fn draw_changed_save_contents(&mut self, reason: &str, open: bool) {
        gui::text(reason);
        let answer = if gui::button("Overwrite") { Some(true) } else { None };
        gui::same_line();
        let answer = if gui::button("Cancel") || !open || gui::is_key_pressed(gui::KEY_ESCAPE, false) { Some(false) } else { answer };
        if let Some(overwrite) = answer {
            let _ = self.answer_changed_save(overwrite);
        }
    }

    fn draw_prompt(&mut self) {
        if self.prompt == PromptKind::None {
            return;
        }

        let quit = self.prompt == PromptKind::Quit;
        let replace = self.prompt == PromptKind::Replace;
        gui::open_popup("Unsaved changes");
        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5), gui::COND_ALWAYS, gui::v2(0.5, 0.5));
        let mut open = true;
        if !gui::begin_popup_modal("Unsaved changes", Some(&mut open), gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            if !open {
                let _ = self.answer_prompt(Answer::Cancel);
            }
            return;
        }

        if let Some(pending) = self.docs.pending_changed_save().cloned() {
            self.draw_changed_save_contents(&pending.reason, open);
            if self.prompt == PromptKind::None {
                gui::close_current_popup();
            }
            gui::end_popup();
            return;
        }

        let docs = !self.prompt_docs.is_empty();
        if docs {
            gui::text(if quit {
                "These documents have unsaved changes:"
            } else if replace {
                "Opening another file closes this document, which has unsaved changes:"
            } else {
                "This document has unsaved changes:"
            });
        }

        for &id in &self.prompt_docs {
            if let Some(d) = self.docs.find(id) {
                gui::bullet_text(&format!("{}  ({})", d.title(), d.kind()));
            }
        }

        // The tools' work: saving the documents does not keep it.
        if quit && !self.prompt_work.is_empty() {
            gui::text("Not saved anywhere yet (lost on quitting):");
            for w in &self.prompt_work {
                gui::bullet_text(w);
            }
        }

        if !self.prompt_error.is_empty() {
            gui::text_colored(crate::theme::error(), &self.prompt_error.clone());
        }

        gui::spacing();
        if docs {
            if gui::button(if quit {
                "Save all and quit"
            } else if replace {
                "Save and open"
            } else {
                "Save and close"
            }) {
                let _ = self.answer_prompt(Answer::Save);
            }

            gui::same_line();
        }

        if gui::button(if !docs {
            "Quit anyway"
        } else if quit {
            "Quit without saving"
        } else if replace {
            "Discard changes and open"
        } else {
            "Discard changes"
        }) {
            let _ = self.answer_prompt(Answer::Discard);
        }

        gui::same_line();
        if gui::button("Cancel") || !open || gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            gui::close_current_popup();
            let _ = self.answer_prompt(Answer::Cancel);
        }

        if self.prompt == PromptKind::None {
            gui::close_current_popup();
        }

        gui::end_popup();
    }

    // ---- frame

    /// Between Dear ImGui's NewFrame and Render: the script, the documents, the tool, the dockspace, menus, toolbar and panels. `textures`
    /// shows the viewport's image.
    pub fn frame(&mut self, textures: &mut D3D11Renderer) {
        wce_prof!("editor.frame");
        // A discard answer is for the open it was given to: it never carries over to a later one.
        self.replace_granted = None;
        self.replace_answer = None;
        self.frame += 1;
        self.images.flush(&self.dev, &self.ctx, textures);
        self.input_origin = None;

        // Lines of a `script` command run outside a script (the command line, the console).
        if !self.script_lines.is_empty() {
            let lines = std::mem::take(&mut self.script_lines);
            self.script.include_lines(lines);
        }

        if !self.script.done() && !self.script.failed() {
            let mut script = std::mem::take(&mut self.script);
            let ok = self.step_script(&mut script);
            self.script = script;
            if !ok {
                self.request_quit(1);
            }
        } else if self.script.failed() {
            self.request_quit(1);
        }

        // A file dialog's answer runs what waited for it; while one is open, the card over the window (drawn over everything else).
        self.poll_file_dialog();
        self.draw_file_dialog_overlay();
        self.poll_import();
        self.poll_project_pack();

        self.follow_saves();
        if !self.first_run {
            self.check_autosaves();
        }

        {
            wce_prof!("editor.docs_update");
            self.docs.update(&mut self.scene);
        }

        if !self.first_run {
            wce_prof!("editor.autosave");
            self.autosave_tick();
        }

        if self.tools.is_empty() {
            return;
        }

        if self.vfs.is_some() {
            wce_prof!("editor.tool_update");
            self.with_tool_at(self.active_tool, |t, e| t.update(e));
            self.update_particle_overlay();
            self.update_lighting();
        }

        // The status bar first: it takes its row off the work area the host window fills.
        self.draw_status_bar();
        let vp = gui::main_viewport();
        gui::set_next_window_pos(vp.WorkPos, 0, gui::v2(0.0, 0.0));
        gui::set_next_window_size(vp.WorkSize, 0);
        gui::push_style_var_f(gui::VAR_WINDOW_ROUNDING, 0.0);
        gui::push_style_var_f(gui::VAR_WINDOW_BORDER_SIZE, 0.0);
        gui::push_style_var_v(gui::VAR_WINDOW_PADDING, gui::v2(0.0, 0.0));
        gui::begin(
            "##host",
            None,
            gui::WINDOW_MENU_BAR
                | gui::WINDOW_NO_TITLE_BAR
                | gui::WINDOW_NO_COLLAPSE
                | gui::WINDOW_NO_RESIZE
                | gui::WINDOW_NO_MOVE
                | gui::WINDOW_NO_BRING_TO_FRONT
                | gui::WINDOW_NO_NAV_FOCUS
                | gui::WINDOW_NO_DOCKING
                | gui::WINDOW_NO_SAVED_SETTINGS,
        );
        gui::pop_style_var(3);
        self.draw_menu_bar();
        self.draw_toolbar();
        self.dockspace = gui::get_id("wce_dockspace");
        let avail = gui::content_region_avail();
        gui::dock_space(self.dockspace, avail);
        if self.layout_pending_default {
            gui::dock_builder_reset(self.dockspace, avail);
            let dockspace = self.dockspace;
            self.with_tool_at(self.active_tool, |t, _| t.default_layout(dockspace));
            gui::dock_builder_finish(self.dockspace);
            self.layout_pending_default = false;
            self.imports.no_place = true;
        }

        gui::end();
        self.draw_mods_popup();
        self.draw_project_prompts();
        self.draw_recovery();
        self.draw_fix_window();
        self.draw_lods_window();
        self.draw_settings_window();
        self.draw_updates();
        // Opened from the Update Manager, the changelog is drawn inside its window (a modal over a modal).
        if !self.updates.is_open() {
            self.draw_changelog();
        }

        self.draw_blender_addon();

        self.draw_art_publish();
        if self.quit_waiting && self.writes_in_progress().is_empty() {
            self.ask_quit();
        }

        if self.first_run {
            self.draw_first_run();
            return;
        }

        // Save works from anywhere, a text field too; the other shortcuts not while typing into a field (`shortcuts`: Settings > Shortcuts).
        use crate::shortcuts::pressed;
        if pressed("save", false) {
            let _ = CommandRegistry::run(self, "save");
        }

        if pressed("save_all", false) {
            let _ = CommandRegistry::run(self, "save_all");
        }

        let io = gui::io();
        if !io.WantTextInput {
            for (k, i) in self.shown_tools().into_iter().take(9).enumerate() {
                if pressed(&format!("tool_{}", k + 1), false) {
                    let id = self.tool_info[i].id.clone();
                    self.set_tool(&id);
                }
            }

            for what in ["undo", "redo"] {
                if !pressed(what, true) {
                    continue;
                }

                match self.open_gesture() {
                    Some(gesture) => self.status(&format!("No {what} during {gesture}: finish or cancel it first"), true),
                    None => {
                        let _ = CommandRegistry::run(self, what);
                    }
                }
            }

            // Not while the tool has the left button (placing, drawing, a brush): its keys are its own then.
            let claimed = self.with_tool_at(self.active_tool, |t, e| t.claims_left_button(e)).unwrap_or(false);
            if self.viewport.hovered && !claimed {
                // The gizmo, in the toolbar's order (none, move, rotate, scale).
                for (i, id) in ["gizmo_none", "gizmo_move", "gizmo_rotate", "gizmo_scale"].into_iter().enumerate() {
                    if pressed(id, false) {
                        self.viewport.gizmo = GizmoMode::from_index(i);
                    }
                }

                if pressed("focus", false) {
                    self.focus_selection();
                }

                if pressed("local_coordinates", false) {
                    self.viewport.local_coordinates = !self.viewport.local_coordinates;
                }
            }
        }

        {
            wce_prof!("editor.draw_panels");
            self.draw_panels(textures);
        }

        self.draw_prompt();
        self.draw_changed_save_prompt();
        self.draw_imports();
        self.draw_project_pack();
    }

    /// When what the Inspector shows changes (the selection, the active tool's part of it: a mode, what it places, a brush's settings) to
    /// something, its tab is selected in its dock, so that the change is seen; the keyboard stays where it was. Only on a change: a tab the
    /// user picked over it stays picked while they work in it, and so does the panel the change was made in when it is a tab of the same
    /// dock (the Unit tool's Structure beside the Inspector). A tool's switch only takes the new tool's as the start.
    fn raise_inspector(&mut self) {
        use std::hash::{Hash, Hasher};
        let tool = self.with_active_tool(|t, e| t.inspector_subject(e)).flatten();
        let mut h = std::hash::DefaultHasher::new();
        self.selection.items().hash(&mut h);
        tool.hash(&mut h);
        let now = (self.active_tool, h.finish());
        let before = self.inspector_shown.replace(now);
        let shows = !self.selection.is_empty() || tool.is_some();
        let changed = before.is_some_and(|(t, k)| t == now.0 && k != now.1);
        if self.panels.inspector && shows && changed && !gui::shares_dock_with_focus("Inspector") {
            gui::select_dock_tab("Inspector");
        }
    }

    /// The camera on what is selected: the active tool's own selection, else the editor's.
    pub fn focus_selection(&mut self) {
        if self.tool_can_focus() {
            self.with_active_tool(|t, e| t.focus(e));
        } else {
            crate::viewport::focus_selection(self);
        }
    }

    fn tool_can_focus(&mut self) -> bool {
        self.with_active_tool(|t, _| t.can_focus()).unwrap_or(false)
    }

    fn draw_panels(&mut self, textures: &mut D3D11Renderer) {
        if let Some(name) = self.pending_focus.take() {
            gui::set_window_focus_named(&name);
        }

        self.raise_inspector();

        let shows_viewport = self.with_tool_at(self.active_tool, |t, _| t.shows_viewport()).unwrap_or(true);
        if self.panels.viewport && shows_viewport {
            wce_prof!("panel.viewport");
            crate::viewport::draw(self, textures);
        }

        if self.panels.inspector {
            wce_prof!("panel.inspector");
            crate::panels::inspector(self);
        }

        if self.panels.assets {
            wce_prof!("panel.assets");
            crate::panels::assets(self);
        }

        if self.panels.log {
            wce_prof!("panel.log");
            crate::panels::log(self);
        }

        if self.panels.history {
            wce_prof!("panel.history");
            crate::panels::history(self);
        }

        if self.panels.imports {
            wce_prof!("panel.imports");
            crate::imports::draw_panel(self);
        }

        wce_prof!("panel.tool");
        self.with_tool_at(self.active_tool, |t, e| t.draw_panels(e));
    }

    /// The toolbar: the tools' tabs, then the game list (the game, its mod packs, remount, fixes) at the right. What the left mouse does in the
    /// viewport is the viewport's mode strip (`chips::draw_mode_strip`); messages are the status bar's (`draw_status_bar`).
    fn draw_toolbar(&mut self) {
        gui::set_cursor_pos_x(gui::cursor_pos_x() + 6.0);
        gui::align_text_to_frame_padding();
        for (k, i) in self.shown_tools().into_iter().enumerate() {
            let active = i == self.active_tool;
            if active {
                gui::push_style_color(gui::COL_BUTTON, gui::style_color(gui::COL_BUTTON_ACTIVE));
            }

            let info = &self.tool_info[i];
            let label = if info.icon.is_empty() { info.title.clone() } else { format!("{}  {}", info.icon, info.title) };
            if gui::button(&format!("{label}##tool{i}")) {
                let id = self.tool_info[i].id.clone();
                self.set_tool(&id);
            }

            if k < 9 && gui::is_item_hovered() {
                gui::set_tooltip(&format!("{}  (Ctrl+{})", self.tool_info[i].title, k + 1));
            }

            if active {
                gui::pop_style_color(1);
            }

            gui::same_line();
        }

        // The game, switched from here (the documents close, asking about unsaved ones).
        let current = self.game();
        let width = gui::calc_text_size(current.display_name).x + 60.0;
        gui::same_line_at(gui::window_width() - width - 8.0);
        gui::set_next_item_width(width);
        if gui::begin_combo("##game", &format!("{}  {}", icons::SWORDS, current.display_name)) {
            for game in self.games() {
                if gui::selectable(game.display_name, game.key == current.key, 0)
                    && game.key != current.key
                    && let Err(m) = self.switch_game(game.key)
                {
                    self.status(&m, true);
                }
            }

            gui::separator();
            if gui::selectable(&format!("{}  Mod packs...", icons::LAYERS), false, 0) {
                self.mods_popup = true;
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The mod packs read on top of the game's own packs (also in Settings > Game data).");
            }

            if gui::selectable(&format!("{}  Remount packs", icons::REFRESH_CW), false, 0) {
                let _ = CommandRegistry::run(self, "remount");
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Reads the game's and the mod packs again (after one changed outside the editor) and rebuilds the renderer.",
                );
            }

            self.draw_fixes_items();
            gui::end_combo();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("The game the editor works on (switching closes the open documents), its mod packs and fixes");
        }

        gui::separator();
    }

    /// The status bar at the window's bottom: the last message (red for an error; a click opens the Log), the active document (amber while
    /// it has unsaved changes) and the frame rate at the right.
    fn draw_status_bar(&mut self) {
        gui::push_style_var_v(gui::VAR_WINDOW_PADDING, gui::v2(0.0, 2.0));
        let open = gui::begin_bottom_bar("##statusbar", gui::frame_height() + 4.0);
        gui::pop_style_var(1);
        if !open {
            gui::end();
            return;
        }

        // The frame rate (not in scripted runs: their shots must not depend on the machine's speed); the active document left of it.
        let fps = if self.perf.count() > 10 && !self.clock.fixed_step() {
            let ms = self.perf.mean_frame_ms(60);
            format!("{:.0} fps  {ms:.1} ms", if ms > 0.0 { 1000.0 / ms } else { 0.0 })
        } else {
            String::new()
        };

        let fps_w = if fps.is_empty() { 0.0 } else { gui::calc_text_width(&fps) + 24.0 };
        let label = self.document_label();
        let label_w = if label.is_empty() { 0.0 } else { gui::calc_text_width(&label) + 16.0 };

        // The art resources' badge (local changes, the team's new commits), left of the document.
        let badge = self.art_badge().unwrap_or_default();
        let badge_w = if badge.is_empty() { 0.0 } else { gui::calc_text_width(&badge) + 24.0 };

        // The message in what the two leave of the bar, its first line, cut short with "..." (the whole of it in the tooltip and the Log): a
        // long one was drawn under them.
        const GAP: f32 = 24.0;
        let left = 8.0;
        gui::set_cursor_pos_x(gui::cursor_pos_x() + left);
        gui::align_text_to_frame_padding();
        let colour = if self.status_error { crate::theme::v4(crate::theme::error()) } else { gui::style_color(gui::COL_TEXT_DISABLED) };
        gui::push_style_color(gui::COL_TEXT, colour);
        let status = if self.status.is_empty() { " ".to_owned() } else { self.status.clone() };
        let room = gui::window_width() - left - label_w - fps_w - badge_w - GAP;
        gui::text(&fit_text(status.lines().next().unwrap_or(" "), room));
        gui::pop_style_color(1);
        if gui::is_item_hovered() {
            gui::set_tooltip(&format!("{status}\nClick: the Log, with every message"));
        }

        if gui::is_item_clicked() {
            self.panels.log = true;
            self.pending_focus = Some("Log".to_owned());
        }

        if !badge.is_empty() {
            gui::same_line();
            gui::set_cursor_pos_x(gui::window_width() - fps_w - label_w - badge_w + 8.0);
            gui::text_colored(crate::theme::warning(), &badge);
            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "The art resources (Settings > Game): click to publish your changes, or to bring the team's in (Help > Update Manager)",
                );
            }

            if gui::is_item_clicked() {
                self.art_badge_clicked();
            }
        }

        if !label.is_empty() {
            gui::same_line();
            gui::set_cursor_pos_x(gui::window_width() - fps_w - gui::calc_text_width(&label) - 16.0);

            if self.docs.active().is_some_and(|d| d.modified()) {
                gui::text_colored(crate::theme::modified(), &label);
            } else {
                gui::text(&label);
            }
        }

        if !fps.is_empty() {
            gui::same_line();
            gui::set_cursor_pos_x(gui::window_width() - gui::calc_text_width(&fps) - 16.0);
            gui::text_disabled(&fps);
        }

        gui::end();
    }

    /// File > Revert > To saved: the active tool's own revert, else its document's (`Document::revert`); the outcome in the status line.
    pub fn revert_active(&mut self) {
        let id = self.docs.active_id();
        let by_tool = self.with_tool_at(self.active_tool, |t, e| t.revert(e)).flatten();
        let result = match by_tool {
            Some(r) => r,
            None => self.docs.find_mut(id).map_or_else(|| Err("no document".to_owned()), |d| d.revert()),
        };

        match result {
            Ok(m) => self.status(&m, false),
            Err(m) => self.status(&m, true),
        }
    }

    /// What File > Reload would open the document from again, when the editor reopens it (`Tool::reload` does not): the path `open_path`
    /// opened it from, else its file on disk, else its file in the packs.
    fn reopen_path(&self, id: DocumentId) -> Option<(String, bool)> {
        if let Some(p) = self.opened_paths.get(&id) {
            return Some(p.clone());
        }

        let d = self.docs.find(id)?;
        if let Some(path) = d.file_path() {
            return Some((path.display().to_string(), false));
        }

        let key = d.source_key();
        (!key.is_empty() && self.can_open(&key)).then_some((key, true))
    }

    /// The index of a tool by its id.
    fn tool_index(&self, id: &str) -> Option<usize> {
        self.tool_info.iter().position(|t| t.id == id)
    }

    /// Whether File > Reload can reload the active document.
    fn can_reload_active(&mut self) -> bool {
        let id = self.docs.active_id();
        if self.docs.find(id).is_none_or(|d| d.stand_in()) {
            return false;
        }

        let tool = self.docs.tool_of(id);
        let by_tool = self.tool_index(&tool).and_then(|i| self.with_tool_at(i, |t, e| t.reloads(e))).unwrap_or(false);
        by_tool || self.reopen_path(id).is_some()
    }

    /// File > Reload: the active document closed and opened again from where it was opened (by its tool, `Tool::reload`, or by its path);
    /// asked about first when it has unsaved changes (Save, Discard or Cancel, as an open over it). The outcome in the status line.
    pub fn reload_active(&mut self) {
        match self.reload_document(self.docs.active_id()) {
            Ok(m) => self.status(&m, false),
            Err(m) => self.status(&format!("reload failed: {m}"), true),
        }
    }

    /// Closes a document and opens it again (`reload_active`).
    ///
    /// # Errors
    ///
    /// No such document, nothing to open it from again, a script gave no answer about its unsaved changes, or the open failed (the document
    /// is closed then).
    pub fn reload_document(&mut self, id: DocumentId) -> Result<String, String> {
        let d = self.docs.find(id).ok_or("no document")?;
        if d.stand_in() {
            return Err(format!("{} is not opened from a file", d.title()));
        }

        let title = d.title();
        let tool = self.docs.tool_of(id);
        let index = self.tool_index(&tool).ok_or_else(|| format!("{title} belongs to no tool"))?;
        let by_tool = self.with_tool_at(index, |t, e| t.reloads(e)).unwrap_or(false);
        let path = self.reopen_path(id);
        if !by_tool && path.is_none() {
            return Err(format!("{title} is not opened from a file: there is nothing to read again"));
        }

        // Unsaved changes: Save, Discard or Cancel first (the reload goes on after the prompt's Save or Discard).
        if self.docs.of_tool(&tool) == Some(id) {
            let retry = Box::new(move |e: &mut Editor| e.reload_document(id));
            if !self.clear_to_replace(&tool, retry)? {
                return Ok(format!("asking about {title}'s unsaved changes before reloading it"));
            }
        } else if self.docs.find(id).is_some_and(|d| d.modified()) {
            return Err(format!("{title} has unsaved changes: save or revert it first"));
        }

        if by_tool {
            let r = self.with_tool_at(index, |t, e| t.reload(e)).flatten();
            self.replace_granted = None;
            return r.unwrap_or_else(|| Err(format!("{title}: its tool is busy")));
        }

        let (path, from_packs) = path.ok_or("nothing to open again")?;
        self.close_document(id);
        self.replace_granted = None;
        self.open_path(&path, from_packs, false).map(|_| format!("reloaded {path}")).map_err(|e| format!("{e} ({title} was closed)"))
    }

    /// "Files this editor opens" and "All files" for the file dialogs.
    fn open_filters(&self) -> Vec<(String, String)> {
        let mut exts: Vec<String> = vec![];
        for e in self.tool_info.iter().flat_map(|t| t.opens.iter()) {
            let p = format!("*{e}");
            if !exts.contains(&p) {
                exts.push(p);
            }
        }

        let mine = if exts.is_empty() { "*.*".to_owned() } else { exts.join(" ") };
        vec![("Files this editor opens".to_owned(), mine), ("All files".to_owned(), "*.*".to_owned())]
    }

    fn draw_menu_bar(&mut self) {
        if !gui::begin_menu_bar() {
            return;
        }

        let active = self.docs.active_id();
        let (can_save, modified, has_doc) =
            self.docs.active().map_or((false, false, false), |d| (d.can_save(), d.modified() || d.save_wanted(), true));
        if gui::begin_menu("File") {
            if gui::menu_item(&format!("{}  Open file...", icons::FOLDER_OPEN), None, false, true) {
                let (start, filters) = (self.tool_folder(self.active_tool_id()), self.open_filters());
                self.file_dialog(false, &start, &filters, |e, p| match e.open_path(&p.display().to_string(), false, true) {
                    Ok(msg) => e.status(&msg, false),
                    Err(msg) => e.status(&format!("open failed: {msg}"), false),
                });
            }

            self.with_tool_at(self.active_tool, |t, e| t.file_menu(e, FileMenu::Open));
            let blocked = self.import_blocked();
            if gui::menu_item(&format!("{}  Import...", icons::DOWNLOAD), None, false, blocked.is_none()) {
                self.ask_import();
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(blocked.as_deref().unwrap_or(
                    "Makes the game's files of models (CS2) and textures (TGA), into the project. Dropping them on the window does too.",
                ));
            }

            gui::separator();
            if gui::menu_item(&format!("{}  Save", icons::SAVE), crate::shortcuts::label("save").as_deref(), false, can_save && modified) {
                let _ = CommandRegistry::run(self, "save");
            }

            // The document marks itself saved when the file picked is its own; a copy elsewhere leaves it unsaved.
            let blocked = self.docs.active().and_then(|d| d.save_as_blocked());
            if gui::menu_item(&format!("{}  Save as...", icons::FILE), None, false, can_save && blocked.is_none()) {
                let start = self.save_as_start(active);
                // The document the dialog was asked for, even if another is active when it answers.
                let save = move |e: &mut Editor, p: PathBuf| {
                    let result = e.docs.save_to(active, &wce_editor_core::document::SaveTarget { path: p });
                    let msg = result.unwrap_or_else(|e| e);
                    e.status(&msg, false);
                };
                if self.docs.find(active).is_some_and(|d| d.save_destination().is_some()) {
                    self.pick_folder("Save map copy", &start, save);
                } else {
                    self.file_dialog(true, &start, &[("All files".to_owned(), "*.*".to_owned())], save);
                }
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(blocked.as_deref().unwrap_or(
                    "Writes the document to a file you pick. A file on disk goes on as the new file; a game file's copy elsewhere is only a copy (Save still writes the project's).",
                ));
            }

            self.with_tool_at(self.active_tool, |t, e| t.file_menu(e, FileMenu::Save));
            let unsaved = self.docs.unsaved().len();
            let label =
                if unsaved != 0 { format!("{}  Save all ({unsaved})", icons::SAVE_ALL) } else { format!("{}  Save all", icons::SAVE_ALL) };
            if gui::menu_item(&label, crate::shortcuts::label("save_all").as_deref(), false, unsaved > 0) {
                let _ = CommandRegistry::run(self, "save_all");
            }

            if gui::begin_menu_enabled(&format!("{}  Revert", icons::UNDO_2), has_doc) {
                if gui::menu_item("To saved", None, false, modified) {
                    self.revert_active();
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(
                        "The document as its file has it: the edits since the last save go (the status line says whether Undo or Redo brings them back).",
                    );
                }

                let loose = self.is_loose_copy(active);
                if gui::menu_item("To the game's version...", None, false, loose) {
                    self.ask_revert(active);
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(
                        "Deletes the project's copy of this game file (what Save wrote into the project's loose folder): the packs' file is read again, by every tool.",
                    );
                }

                self.with_tool_at(self.active_tool, |t, e| t.file_menu(e, FileMenu::Revert));
                gui::end_menu();
            }

            let can_reload = has_doc && self.can_reload_active();
            if gui::menu_item(&format!("{}  Reload", icons::REFRESH_CW), None, false, can_reload) {
                self.reload_active();
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(if can_reload || !has_doc {
                    "Closes the document and opens it again from where it was opened, reading its files anew (what changed on disk since shows). With unsaved changes it asks first: save them, discard them, or cancel."
                } else {
                    "This document is not opened from a file: there is nothing to read again."
                });
            }

            if gui::menu_item("Recover autosaves...", None, false, true) {
                self.open_recovery(true);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "The autosaved copies a session that did not close cleanly left in the projects' autosave folder: restore one (it opens with the copy's changes, unsaved) or discard them. Settings > General sets how often copies are made.",
                );
            }

            gui::separator();

            if gui::begin_menu(&format!("{}  Export", icons::PACKAGE)) {
                if self.with_tool_at(self.active_tool, |t, e| t.export_menu(e)).unwrap_or(false) {
                    gui::separator();
                }

                let blocked = self.import_blocked();
                if gui::menu_item(&format!("{}  Project to mod pack...", icons::PACKAGE), None, false, blocked.is_none()) {
                    self.open_project_pack();
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(blocked.as_deref().unwrap_or(
                        "All that the project has for the game in one mod pack to give to players: what you imported and changed, the tiles you tick, and what they use.",
                    ));
                }

                gui::end_menu();
            }

            let _ = self.with_tool_at(self.active_tool, |t, e| t.share_menu(e));
            if gui::menu_item(&format!("{}  Publish art resources...", icons::ARROW_UP), None, false, self.art_publishable()) {
                self.open_art_publish();
            }

            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(if self.art_set_up() {
                    "Shares your changes in the art folder (prefabs, models, CS2 files) with the team: committed and pushed to the art resources' repository."
                } else {
                    "Settings > Game > Art resources: a git repository a team shares its models, CS2 files and prefabs in."
                });
            }

            gui::separator();
            if gui::menu_item(&format!("{}  Close document", icons::X), None, false, has_doc) {
                self.ask_close(active);
            }

            if gui::menu_item("Close all documents", None, false, !self.docs.order().is_empty()) {
                self.ask_close_all();
            }

            gui::separator();
            self.open_folder_menu();
            if gui::menu_item(&format!("{}  Settings...", icons::SETTINGS), None, false, true) {
                self.show_settings_window(true);
            }

            gui::separator();
            if gui::menu_item(&format!("{}  Quit", icons::LOG_OUT), None, false, true) {
                self.ask_quit();
            }

            gui::end_menu();
        }

        if gui::begin_menu("Edit") {
            let h = self
                .docs
                .active()
                .map(|d| (d.history().can_undo(), d.history().can_redo(), d.history().position()))
                .filter(|_| self.open_gesture().is_none());
            let name = |i: usize| self.docs.active().map(|d| d.history().name(i)).unwrap_or_default();
            let undo = match h {
                Some((true, _, p)) => format!("{}  Undo {}", icons::UNDO_2, name(p - 1)),
                _ => format!("{}  Undo", icons::UNDO_2),
            };

            let redo = match h {
                Some((_, true, p)) => format!("{}  Redo {}", icons::REDO_2, name(p)),
                _ => format!("{}  Redo", icons::REDO_2),
            };

            if gui::menu_item(&undo, crate::shortcuts::label("undo").as_deref(), false, h.is_some_and(|h| h.0)) {
                let _ = CommandRegistry::run(self, "undo");
            }

            if gui::menu_item(&redo, crate::shortcuts::label("redo").as_deref(), false, h.is_some_and(|h| h.1)) {
                let _ = CommandRegistry::run(self, "redo");
            }

            gui::separator();
            if gui::menu_item("Select none", None, false, !self.selection.is_empty()) {
                self.selection.clear();
            }

            self.with_tool_at(self.active_tool, |t, e| t.edit_menu(e));

            gui::end_menu();
        }

        // The camera's options (the viewport's camera chip) are saved once a slider is let go.
        if !gui::is_mouse_down(0) && self.camera_settings_changed() {
            self.save_camera_settings();
        }

        if gui::begin_menu("View") {
            gui::menu_item_toggle("Viewport", &mut self.panels.viewport);
            gui::menu_item_toggle("Inspector", &mut self.panels.inspector);
            gui::menu_item_toggle("Assets", &mut self.panels.assets);
            gui::menu_item_toggle("Log", &mut self.panels.log);
            gui::menu_item_toggle("History", &mut self.panels.history);
            gui::menu_item_toggle("Imported assets", &mut self.panels.imports);
            gui::separator();
            let any = !self.selection.is_empty() || self.tool_can_focus();
            if gui::menu_item(&format!("{}  Focus selection", icons::FOCUS), crate::shortcuts::label("focus").as_deref(), false, any) {
                self.focus_selection();
            }

            gui::menu_item_toggle("Grid", &mut self.viewport.show_grid);
            gui::menu_item_toggle("Compass", &mut self.viewport.show_compass);
            gui::menu_item_toggle("Coordinates", &mut self.viewport.show_coords);
            if let Some(r) = self.renderer.as_mut() {
                gui::menu_item_toggle("Fog", &mut r.settings.fog);
            }

            if gui::begin_menu("Gizmo size") {
                for (size, label) in
                    [(45.0, "Small"), (wce_foundation::settings::DEFAULT_GIZMO_SIZE, "Medium"), (90.0, "Large"), (120.0, "Extra large")]
                {
                    if gui::menu_item(label, None, self.settings.appearance.gizmo_size == size, true) {
                        self.set_gizmo_size(size);
                    }
                }

                gui::end_menu();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "How long the move / rotate / scale gizmo's handles are on screen: always the same, however far the camera is or however big the object.",
                );
            }

            self.with_tool_at(self.active_tool, |t, e| t.view_menu(e));
            gui::separator();
            if gui::menu_item(&format!("{}  Save layout", icons::LAYOUT_GRID), None, false, true) {
                self.save_layout();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Keeps where the panels are, for the next start.");
            }

            if gui::menu_item("Reset layout", None, false, true) {
                self.reset_layout();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The panels back where they start out.");
            }

            gui::end_menu();
        }

        self.with_tool_at(self.active_tool, |t, e| t.draw_menus(e));
        if gui::begin_menu("Help") {
            gui::menu_item(&format!("Warscape Community Editor {}", env!("CARGO_PKG_VERSION")), None, false, false);
            gui::separator();
            if gui::menu_item(&self.updates_menu_label(), None, false, true) {
                self.updates_menu_clicked();
            }

            if gui::menu_item(&format!("{}  Changelog...", icons::SCROLL_TEXT), None, false, true) {
                self.show_changelog(false);
            }

            gui::end_menu();
        }

        gui::end_menu_bar();
    }

    /// Stores the game folder in the settings and mounts: what the first-run dialog's button does, also the `setup` command.
    ///
    /// # Errors
    ///
    /// The packs can't be mounted.
    pub fn setup(&mut self, game_dir: &str) -> Result<String, String> {
        self.settings.game_mut().dir = Some(PathBuf::from(game_dir));
        match self.settings.save() {
            Ok(()) => log::info(format!("Saved {}", self.settings.file().display())),
            Err(err) => log::error(format!("Cannot write {}: {err}", self.settings.file().display())),
        }

        // The environment may still override game_dir.
        if !self.start() {
            return Err(self.first_run_message.clone());
        }

        self.with_tool_at(self.active_tool, |t, e| t.activated(e));
        Ok(format!("mounted {} packs", self.vfs.as_ref().map_or(0, |v| v.packs().len())))
    }

    /// The folder the first-run dialog offers for `game`: the settings' if it is that game's, else the one in the Steam libraries.
    fn first_run_folder(&self, game: &GameProfile) -> String {
        let set = self.settings.game_dir().filter(|d| game.folder_problem(d).is_none());
        set.or_else(|| detect_game_folder(game)).map(|p| p.display().to_string()).unwrap_or_default()
    }

    /// The first-run dialog's choice of game: choosing one shows its folder (the settings', else the one found in the Steam libraries).
    fn game_combo(&mut self) {
        let current = self.game();
        gui::set_next_item_width(470.0);
        if gui::begin_combo("Game", current.display_name) {
            for game in self.games() {
                if gui::selectable(game.display_name, game.key == current.key, 0) && game.key != current.key {
                    self.settings.game = game.key.to_owned();
                    self.first_run_message.clear();
                    self.mod_checks_reset();
                    self.first_run_game = self.first_run_folder(game);
                }
            }

            gui::end_combo();
        }
    }

    fn draw_first_run(&mut self) {
        gui::open_popup("First run");
        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5), gui::COND_ALWAYS, gui::v2(0.5, 0.5));
        gui::set_next_window_size(gui::v2(640.0, 0.0), 0);
        if !gui::begin_popup_modal("First run", None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let game = self.game();
        gui::text_wrapped(&format!(
            "Warscape Community Editor needs {}. Nothing from the game is copied: files are read from your installation.",
            game.display_name
        ));
        self.game_combo();
        gui::spacing();
        gui::set_next_item_width(470.0);
        gui::input_text("Game folder", None, &mut self.first_run_game, 1024, 0);
        gui::same_line();
        if gui::button("Browse##Game folder") {
            let start = PathBuf::from(&self.first_run_game);
            self.pick_folder(&format!("{} folder", game.display_name), &start, |e, p| e.first_run_game = p.display().to_string());
        }

        if gui::button("Detect")
            && let Some(g) = detect_game_folder(self.game())
        {
            self.first_run_game = g.display().to_string();
        }

        gui::same_line();
        let problem = if self.first_run_game.is_empty() {
            Some("no game folder".to_owned())
        } else {
            self.game().folder_problem(Path::new(&self.first_run_game))
        };
        let game_ok = problem.is_none();
        if let Some(problem) = problem {
            gui::text_colored(crate::theme::error(), &problem);
        }

        if !self.first_run_message.is_empty() {
            gui::push_text_wrap_pos(600.0);
            gui::text_disabled(&self.first_run_message.clone());
            gui::pop_text_wrap_pos();
        }

        if game_ok {
            gui::spacing();
            gui::text_wrapped(
                "Mod packs to read besides the game's own (optional; you can change this later in the game list at the toolbar's left, Mod packs...):",
            );
            let game = self.first_run_game.clone();
            self.mod_pack_checks(&game);
        }

        gui::spacing();
        gui::begin_disabled(!game_ok);
        if gui::button("Save and continue") {
            gui::close_current_popup();
            self.settings.game_mut().mod_packs = self.checked_mod_packs();
            let game = self.first_run_game.clone();
            if let Err(msg) = self.setup(&game) {
                self.first_run_message = msg;
            }
        }

        gui::end_disabled();

        // Backing out: the game that was open before the switch, or leaving the editor.
        if let Some(before) = self.game_before.filter(|b| b.key != self.game().key) {
            gui::same_line();
            if gui::button(&format!("Back to {}", before.display_name)) {
                gui::close_current_popup();
                self.mod_checks_reset();
                self.enter_game(before);
            }
        }

        gui::same_line();
        if gui::button("Quit") {
            gui::close_current_popup();
            self.request_quit(0);
        }

        gui::end_popup();
    }

    pub fn dockspace_id(&self) -> gui::ImGuiID {
        self.dockspace
    }

    pub fn is_mounted(&self) -> bool {
        self.vfs.is_some()
    }

    pub fn active_document(&mut self) -> Option<&mut dyn Document> {
        self.docs.active_mut()
    }

    /// Re-activates every tool of the current game (after the packs were mounted again).
    pub fn activate_all_tools(&mut self) {
        for i in self.shown_tools() {
            self.with_tool_at(i, |t, e| t.activated(e));
        }
    }

    /// The active tool's document as the menu bar and the window title name it: `[Tool] title *` (`*`: unsaved changes); empty without one.
    pub fn document_label(&self) -> String {
        let Some(d) = self.docs.active() else { return String::new() };
        let tool = self.tool_info.get(self.active_tool).map_or("", |t| t.title.as_str());
        format!("[{tool}] {}{}", d.title(), if d.modified() { " *" } else { "" })
    }

    /// The OS window's title: the editor's name, then the active tool's document.
    pub fn window_title(&self) -> String {
        let label = self.document_label();
        if label.is_empty() { "Warscape Community Editor".to_owned() } else { format!("{label} - Warscape Community Editor") }
    }

    pub(crate) fn viewport_and_tool_claims(&mut self) -> bool {
        self.with_tool_at(self.active_tool, |t, e| t.claims_left_button(e)).unwrap_or(false)
    }

    pub(crate) fn tool_viewport_input(&mut self, ev: &crate::tool::ViewportEvent) -> bool {
        self.with_tool_at(self.active_tool, |t, e| t.viewport_input(e, ev)).unwrap_or(false)
    }

    pub fn has_active_tool(&self) -> bool {
        !self.tools.is_empty()
    }
}

/// The ticked mod packs (by name) in their order of priority: those of `order` in that order, then the others; all by name when `order`
/// itself is by name, as a choice made in the list alone is (mods are named, `!...`, for that order).
fn in_mod_order(order: &[String], mut ticked: Vec<String>) -> Vec<String> {
    let place = |name: &String| order.iter().position(|o| o.eq_ignore_ascii_case(name)).unwrap_or(order.len());
    ticked.sort_by_key(|name| name.to_ascii_lowercase());
    let kept = ticked.iter().map(place).filter(|p| *p < order.len()).collect::<Vec<_>>();
    if !kept.is_sorted() {
        ticked.sort_by_key(place);
    }

    ticked
}

/// `text` as it fits in `width` pixels of the current font: whole, else its longest start that fits with "..." after it (nothing when not
/// even that does).
fn fit_text(text: &str, width: f32) -> String {
    if gui::calc_text_width(text) <= width {
        return text.to_owned();
    }

    let ends = text.char_indices().map(|(i, _)| i).skip(1).collect::<Vec<_>>();
    let fits = |n: usize| gui::calc_text_width(&format!("{}...", &text[..ends[n]])) <= width;
    // The number of characters kept: the most that fit (`fits` is monotonic in it).
    let (mut lo, mut hi) = (0usize, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if mid > 0 && fits(mid - 1) { lo = mid } else { hi = mid - 1 }
    }

    if lo == 0 { String::new() } else { format!("{}...", &text[..ends[lo - 1]]) }
}

/// The extension the tools are asked about, of those they open: a compound one (`.twui.xml`) the path ends with, else the part from the
/// last dot (none: "").
fn extension_among<'a>(path: &str, opens: impl Iterator<Item = &'a String>) -> String {
    let lower = path.to_lowercase();
    let compound = opens.filter(|x| x.matches('.').count() > 1 && lower.ends_with(x.as_str())).max_by_key(|x| x.len());
    compound.cloned().unwrap_or_else(|| lower.rfind('.').map(|d| lower[d..].to_owned()).unwrap_or_default())
}

#[cfg(test)]
mod mod_order_tests {
    use super::in_mod_order;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_choice_by_name_stays_by_name() {
        assert_eq!(in_mod_order(&[], names(&["b.pack", "!a.pack"])), names(&["!a.pack", "b.pack"]));
        assert_eq!(
            in_mod_order(&names(&["a.pack", "C.pack"]), names(&["C.pack", "a.pack", "b.pack"])),
            names(&["a.pack", "b.pack", "C.pack"])
        );
    }

    #[test]
    fn the_launchers_order_is_kept_and_new_packs_come_after() {
        let order = names(&["z.pack", "m.pack", "c.pack"]);
        assert_eq!(
            in_mod_order(&order, names(&["a.pack", "c.pack", "m.pack", "z.pack"])),
            names(&["z.pack", "m.pack", "c.pack", "a.pack"])
        );
        assert_eq!(in_mod_order(&order, names(&["c.pack", "z.pack"])), names(&["z.pack", "c.pack"]));
    }
}

#[cfg(test)]
mod tests {
    use super::extension_among;

    #[test]
    fn a_tool_claims_a_compound_extension() {
        let opens = ["", ".cml", ".twui.xml", ".xml", ".environment"].map(String::from);
        let ext = |path: &str| extension_among(path, opens.iter());
        assert_eq!(ext("ui/campaign ui/court_screen.TWUI.xml"), ".twui.xml");
        assert_eq!(ext("weather/x.day.xml"), ".xml", "no tool claims .day.xml");
        assert_eq!(ext("ui/fonts.cml"), ".cml");
        assert_eq!(ext("ui/frontend ui/custom_battle"), "");

        // Without a tool that claims it, it is an .xml.
        assert_eq!(extension_among("ui/a.twui.xml", [".xml".to_owned()].iter()), ".xml");
    }
}
