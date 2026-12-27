//! A tool is a mode of the editor (Weather, Tile, and the future Unit, VFX, Terrain and Cinematic editors). It decides which documents it opens,
//! which panels and menus it adds, what the viewport does with clicks, and the default dock layout. The shell (docking, inspector,
//! asset browser, log, history, viewport, gizmos, commands, layouts) is shared.
//!
//! The editor owns its tools; while it calls one, the tool is lent out of the editor, so the tool and the editor can both be changed.

use std::any::Any;

use wce_editor_core::command_registry::CommandRegistry;
use wce_editor_core::document::Document;
use wce_foundation::math::Float3;
use wce_foundation::settings::Settings;
use wce_scene::render_scene::{EntityId, SourceRef};

use crate::editor::Editor;
use crate::gui;

/// What the viewport tells the active tool about the mouse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewportEventKind {
    /// A press and release without moving (the default selects).
    Click,

    /// The left button, every frame it is held; a tool that returns true from Press owns the gesture (no camera rotation, no click).
    Press,
    Drag,
    Release,

    /// Every frame the cursor is over the viewport.
    #[default]
    Hover,

    /// A right click (no drag): what is under the cursor is in `hit` / `hit_source`.
    ContextMenu,
}

/// The groups of the File menu a tool adds to (`Tool::file_menu`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMenu {
    /// After Open file: what the tool makes or opens its own way (New tile..., Open tile...).
    Open,

    /// After Save as: the tool's own saves (Save tile as...).
    Save,

    /// In the Revert submenu, after To saved and To the game's version.
    Revert,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewportEvent {
    pub kind: ViewportEventKind,

    /// Pixel in the viewport image.
    pub x: i32,
    pub y: i32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,

    /// What is under the cursor (clicks only), 0 for nothing.
    pub hit: EntityId,

    /// The document element behind `hit`.
    pub hit_source: SourceRef,

    /// 0 left, 1 right, 2 middle.
    pub button: i32,
}

/// Something imported (`crate::imports`), as a tool is asked about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedAsset {
    pub name: String,

    /// A building's key: its folder in `rigidmodels/buildings/`. None: it is something else.
    pub building: Option<String>,

    /// The path in the game of a model for units: a part, a weapon, a prop.
    pub model: Option<String>,

    /// If that one moves with bones, or hangs from one whole; None: it was not looked at.
    pub skinned: Option<bool>,

    /// The path in the game of an animation.
    pub clip: Option<String>,
}

/// Where a tool is to use something imported.
#[derive(Clone, Debug, PartialEq)]
pub enum UseAt {
    /// Where a ray of the camera (origin, direction) meets the scene.
    Ray(Float3, Float3),

    /// One of [`Tool::import_places`], or a [`DropPlace`]'s, by its id.
    Place(String),

    /// Where the user clicks next.
    Click,
}

/// What a point of the view is to files dropped there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropPlace {
    /// Its id, for [`UseAt::Place`]; None: nothing there takes one.
    pub id: Option<String>,

    /// The game's folder of the models that belong there; empty when nothing tells.
    pub folder: String,

    /// The skeleton of what is there, for an animation that fits several; empty when nothing tells.
    pub skeleton: String,
}

/// The standard layout every tool starts from: inspector right, assets / log / history below, the viewport in the middle; a tool's main
/// panel, when it has one named like the tool, tabs with the inspector.
pub fn default_layout(dockspace: gui::ImGuiID, title: &str) {
    let center = dockspace;
    let (right, center) = gui::dock_builder_split(center, gui::DIR_RIGHT, 0.25);
    let (bottom, center) = gui::dock_builder_split(center, gui::DIR_DOWN, 0.25);
    gui::dock_builder_dock_window("Viewport", center);
    gui::dock_builder_dock_window("Inspector", right);
    gui::dock_builder_dock_window("Assets", bottom);
    gui::dock_builder_dock_window("Log", bottom);
    gui::dock_builder_dock_window("History", bottom);
    gui::dock_builder_dock_window(title, right);
}

/// Something of the project a tool compiles into a mod pack ([`Tool::pack_items`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackItem {
    /// It in the settings and for the tool: a path in the projects folder, the same on every machine.
    pub id: String,
    pub name: String,

    /// Its tooltip.
    pub about: String,
}

/// Puts an item into the pack given (made if missing; what other items put there stays), telling what it is doing.
/// The work of [`Tool::project_uses`].
pub type ProjectUses = Box<dyn FnOnce() -> Vec<(String, String)> + Send>;

pub type PackItemJob = Box<dyn FnOnce(&std::path::Path, &dyn Fn(String)) -> Result<PackedItem, String> + Send>;

/// What an item was packed with.
pub struct PackedItem {
    /// The game files it places, by their paths: they are followed as those are that its files name.
    pub uses: Vec<String>,

    /// For [`Tool::pack_item_done`].
    pub kept: Box<dyn std::any::Any + Send>,
}

pub trait Tool: Any {
    /// "weather", "tile", ...
    fn id(&self) -> &str;
    fn title(&self) -> &str;

    /// The tool's icon in the switcher (one of `icons`); none by default.
    fn icon(&self) -> &str {
        ""
    }

    /// File extensions (with the dot, lower case) this tool opens from the packs or from disk; the asset browser filters by them.
    fn opens(&self) -> Vec<String> {
        vec![]
    }

    /// In-pack folders (normalized, with the trailing `/`) whose files of an extension in [`Self::opens`] this tool takes before any other
    /// tool that opens that extension: the VFX tool's `vfx/` among the `.xml` files. A file on disk matches when its path has the folder
    /// as a component.
    fn opens_under(&self) -> Vec<String> {
        vec![]
    }

    /// The tool's folder in the game's projects folder (relative to it, `/` separated; empty: the projects folder itself). The editor
    /// makes it when it mounts the game's files, and the tool's Save as and Open file dialogs start in it.
    fn project_folder(&self) -> &'static str {
        ""
    }

    /// False for a tool that has its own canvas and no use for the 3D viewport.
    fn shows_viewport(&self) -> bool {
        true
    }

    /// Builds the first-run layout in the dockspace. The default is the standard layout.
    fn default_layout(&self, dockspace: gui::ImGuiID) {
        default_layout(dockspace, self.title());
    }

    /// Extra panels of the tool, every frame while it is active.
    fn draw_panels(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Extra menus of the tool (inside the menu bar), every frame while it is active.
    fn draw_menus(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// What the tool offers in the Fixes menu.
    fn fixes(&self) -> Vec<std::sync::Arc<dyn crate::fixes::Fix>> {
        vec![]
    }

    /// The tool's modes in the viewport's mode strip (`chips::draw_mode_strip`), under the editor's Select / Move / Rotate / Scale and
    /// Global / Local: chips of what the left mouse does in the tool (the Tile tool's sculpt and paint brushes). True while one of them is
    /// on (the gizmo's buttons then show unlit).
    fn viewport_modes(&mut self, editor: &mut Editor) -> bool {
        let _ = editor;
        false
    }

    /// Whether the tool has anything the gizmo moves: without, the viewport has no Select / Move / Rotate / Scale strip and no snapping.
    fn uses_gizmo(&self) -> bool {
        true
    }

    /// Whether the tool frames what it has selected itself (`focus`): its selection is not the editor's.
    fn can_focus(&self) -> bool {
        false
    }

    /// The camera on what the tool has selected ("Focus selection").
    fn focus(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Whether the Inspector has something to show; where it doesn't, a panel docked by it gets its place.
    fn needs_inspector(&self, editor: &mut Editor) -> bool {
        let _ = editor;
        true
    }

    /// Whether the move gizmo's centre is a handle of the tool's: a drag there moves the selection over the surface under the cursor
    /// (`begin_centre_drag`). The viewport draws the handle only then.
    fn can_centre_drag(&self, editor: &Editor) -> bool {
        let _ = editor;
        false
    }

    /// A press on the move gizmo's centre: the tool starts moving the selection with the mouse (the Tile tool's grab); the Drag and
    /// Release events that follow are the tool's. False when it did not start.
    fn begin_centre_drag(&mut self, editor: &mut Editor) -> bool {
        let _ = editor;
        false
    }

    /// One of the mode strip's Select / Move / Rotate / Scale was clicked: the tool leaves its own mode (a brush).
    fn leave_mode(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Another tool was switched to: what this one changed in the shared scene for itself (other tools' documents hidden) is put back,
    /// and what it shows only while active goes (the VFX tool's preview effect).
    fn deactivated(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Items of the tool in a group of the File menu (`FileMenu`): what the tool opens or makes, saves its own way, or reverts to.
    fn file_menu(&mut self, editor: &mut Editor, part: FileMenu) {
        let _ = (editor, part);
    }

    /// Items of the tool at the end of the View menu (its windows, what its viewport shows).
    fn view_menu(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// File > Revert > To saved for a tool that reverts its document its own way (the Prefab tool reads its prefab again); `None`: the
    /// document's own `Document::revert`.
    fn revert(&mut self, editor: &mut Editor) -> Option<Result<String, String>> {
        let _ = editor;
        None
    }

    /// File > Reload for a tool that opens its document its own way (a tile by its entry, a prefab by its key, a map by its name): it
    /// closes the document and opens what it was opened from again. The editor asked about unsaved changes first. `None`: the editor
    /// reopens it by the path it was opened from (`Editor::open_path`).
    fn reload(&mut self, editor: &mut Editor) -> Option<Result<String, String>> {
        let _ = editor;
        None
    }

    /// Whether `reload` reloads the tool's open document (File > Reload is enabled for it).
    fn reloads(&self, editor: &Editor) -> bool {
        let _ = editor;
        false
    }

    /// Items of the tool at the end of the Edit menu.
    fn edit_menu(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Items of the File menu after Export: sharing the tool's projects with other users (a zip to give, one to import). True when the
    /// tool drew any.
    fn share_menu(&mut self, editor: &mut Editor) -> bool {
        let _ = editor;
        false
    }

    /// What the tool has in the projects folder that goes into a mod pack only once it is compiled (File > Export > Project to mod pack);
    /// the files of the project's loose folder are taken as they are, by the editor.
    fn pack_items(&mut self, editor: &mut Editor) -> Vec<PackItem> {
        let _ = editor;
        vec![]
    }

    /// Work for a thread that finds the game files that the tool's things in the projects folder use: each path with the thing's name.
    fn project_uses(&mut self, editor: &mut Editor) -> Option<ProjectUses> {
        let _ = editor;
        None
    }

    /// Widgets for what the tool has to be told to pack an item, on what is left of its line. Returns why it can't be packed yet.
    fn draw_pack_item(&mut self, editor: &mut Editor, id: &str) -> Option<String> {
        let _ = (editor, id);
        None
    }

    /// Tells the tool what it would ask for an item (a script's answer to [`Tool::draw_pack_item`]).
    ///
    /// # Errors
    ///
    /// The tool asks nothing, or takes no such answer.
    fn answer_pack_item(&mut self, editor: &mut Editor, id: &str, answer: &str) -> Result<(), String> {
        let _ = (editor, id);
        Err(format!("nothing takes '{answer}'"))
    }

    /// The work that puts an item into a pack, made here and run on a thread.
    ///
    /// # Errors
    ///
    /// The item can't be packed.
    fn pack_item_job(&mut self, editor: &mut Editor, id: &str) -> Result<PackItemJob, String> {
        let _ = editor;
        Err(format!("{id} can't be packed"))
    }

    /// Takes back what a job of [`Tool::pack_item_job`] read and the next one needs too.
    fn pack_item_done(&mut self, editor: &mut Editor, kept: Box<dyn std::any::Any + Send>) {
        let _ = (editor, kept);
    }

    /// Items of File > Export: what the tool writes for the game or for TEd (a kit, a mod pack, an exported tile...), each asking for its
    /// destination. Saves go into the project; exports go where they are asked to. True when the tool drew any.
    fn export_menu(&mut self, editor: &mut Editor) -> bool {
        let _ = editor;
        false
    }

    /// Drawn on the viewport's image right after it, under the editor's own overlays (the compass, the coordinates) and the tool's
    /// `viewport_overlay`: a picture that stands in for part of the image (the Weather tool's split compare).
    fn viewport_underlay(&mut self, editor: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        let _ = (editor, origin, size);
    }

    /// Widgets over the viewport image (inside the viewport window, after the image): `origin` and `size` are the image's, in screen
    /// pixels. A child window there takes the mouse before the viewport.
    fn viewport_overlay(&mut self, editor: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        let _ = (editor, origin, size);
    }

    /// The tool's part of the viewport's camera chip's popup (crate::chips), after the editor's camera options.
    fn camera_chip(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// The tool's part of the viewport's snap chip's popup (crate::chips), after the gizmo's steps.
    fn snap_chip(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// What of the tool's snapping is on, for the snap chip's tooltip (it is lit then); None when nothing is.
    fn snapping(&mut self, editor: &mut Editor) -> Option<String> {
        let _ = editor;
        None
    }

    /// The Inspector's contents instead of the selection's (what the tool is about to make, say): true when it filled it.
    fn inspect(&mut self, editor: &mut Editor, inspector: &mut dyn wce_editor_core::inspector::Inspector) -> bool {
        let _ = (editor, inspector);
        false
    }

    /// What the tool's part of the Inspector shows, as a key (its mode, what it places, its brush's settings): when it changes, the Inspector
    /// is brought to the front of its dock. None when the tool shows nothing there of its own.
    fn inspector_subject(&mut self, editor: &Editor) -> Option<u64> {
        let _ = editor;
        None
    }

    /// Rows of the tool's below what the document shows of the selection, in the Inspector.
    fn inspect_below(&mut self, _editor: &mut Editor) {}

    /// What the tool holds that no document saves (a new vegetation set not saved yet, say), one line each: quitting asks first and lists it
    /// as lost.
    fn unsaved_work(&self) -> Vec<String> {
        vec![]
    }

    /// True when the event was handled (the default click-to-select is then skipped).
    fn viewport_input(&mut self, editor: &mut Editor, event: &ViewportEvent) -> bool {
        let _ = (editor, event);
        false
    }

    /// A write the tool has under way on another thread (an export into a pack), named for the status line: quitting waits for it, as the
    /// process ending would cut the file short. `None` without one.
    fn writing(&self) -> Option<String> {
        None
    }

    /// The edit the tool has under way (a grab, a drag of a handle, a brush stroke), as the status line names it; `None` without one. Undo
    /// and redo are refused meanwhile: the gesture's entries merge and it keeps where it began in the history and which items it moves, which
    /// an undo under it would take apart.
    fn open_gesture(&self) -> Option<&'static str> {
        None
    }

    /// True while the left mouse button belongs to the tool (a brush is active, a polygon is being drawn): Press always goes to the tool, the
    /// left button does not rotate the camera and a click does not select.
    fn claims_left_button(&self, editor: &Editor) -> bool {
        let _ = editor;
        false
    }

    /// A gizmo of the tool's own instead of the selection's (its frame, unit axes), even while the tool has the left button: it moves
    /// along x and z and turns about y, always in its own axes, and tells `tool_gizmo_moved`. `dragging`: it is being dragged, its height
    /// has to stay.
    fn tool_gizmo(&self, editor: &Editor, dragging: bool) -> Option<wce_foundation::math::Float4x4> {
        let _ = (editor, dragging);
        None
    }

    /// Copies of `items` for a Shift + drag of the gizmo, made the tool's way (the Tile tool's go into its working layer), selected by the
    /// caller; `None`: the document's own (`Document::duplicate_items`).
    fn duplicate_items(&mut self, editor: &mut Editor, items: &[SourceRef]) -> Option<Vec<SourceRef>> {
        let _ = (editor, items);
        None
    }

    /// The tool's gizmo was dragged to `frame`.
    fn tool_gizmo_moved(&mut self, editor: &mut Editor, frame: &wce_foundation::math::Float4x4) {
        let _ = (editor, frame);
    }

    /// Whether a left drag that starts off the gizmo (and off what the tool takes the press for) draws a selection box instead of turning
    /// the camera (`box_drag`); a click without a drag still selects. The camera keeps the right and middle buttons.
    fn left_drag_selects(&self, editor: &Editor) -> bool {
        let _ = editor;
        false
    }

    /// The selection box of a left drag (`left_drag_selects`): from the press to the mouse, image pixels; `done` on the release, which
    /// selects what is inside (Shift adds, Ctrl takes away).
    fn box_drag(&mut self, editor: &mut Editor, from: (i32, i32), to: (i32, i32), done: bool) {
        let _ = (editor, from, to, done);
    }

    /// Where the translate gizmo puts `item` (world metres) when its drag asks for `to` (it was at `from`): the tool's snapping. An axis
    /// that did not move (`to` equals `from` there) is the tool's to leave alone. The default does not snap.
    fn snap_gizmo_move(&self, editor: &Editor, item: SourceRef, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        let _ = (editor, item, from);
        to
    }

    /// Where the rotate gizmo leaves `item` (its world matrix `moved`, from `frame` at the drag's start): the tool's snapping. The default
    /// leaves it.
    fn snap_gizmo_rotate(
        &self,
        editor: &Editor,
        item: SourceRef,
        frame: &wce_foundation::math::Float4x4,
        moved: wce_foundation::math::Float4x4,
    ) -> wce_foundation::math::Float4x4 {
        let _ = (editor, item, frame);
        moved
    }

    /// The tool's commands; they reach the tool through `Editor::with_tool`.
    fn register_commands(&self, commands: &mut CommandRegistry<Editor>) {
        let _ = commands;
    }

    /// True when `update` puts the lighting into the scene's environment slot itself (the weather tool). For every other tool the editor
    /// lights the scene: with the previewed weather document if there is one, the default environment otherwise.
    fn lights_scene(&self) -> bool {
        false
    }

    /// Once per frame while the tool is active, after the documents were re-published and before the viewport renders.
    fn update(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// The editor switched to another game: drop what belongs to the old one. Its documents are closed already; once the new game's
    /// files are mounted every tool is activated again.
    fn game_changed(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Files of the loose folders were written or deleted (normalized game paths: an import, a save): drop what was read of them. Told to
    /// every tool, the active one or not.
    fn game_files_changed(&mut self, editor: &mut Editor, paths: &[String]) {
        let _ = (editor, paths);
    }

    /// What the tool does with something imported, as a button says it ("Place"); None when it has no use for it now.
    fn import_use(&self, editor: &Editor, asset: &ImportedAsset) -> Option<&'static str> {
        let _ = (editor, asset);
        None
    }

    /// The places the user has to choose from first, when there are several (a unit's slots): each one's id and name, the likeliest first.
    fn import_places(&mut self, editor: &mut Editor, asset: &ImportedAsset) -> Vec<(String, String)> {
        let _ = (editor, asset);
        vec![]
    }

    /// Uses it, and says what was done.
    ///
    /// # Errors
    ///
    /// Why it can't.
    fn use_import(&mut self, editor: &mut Editor, asset: &ImportedAsset, at: &UseAt) -> Result<String, String> {
        let _ = (editor, asset, at);
        Err(format!("{} has no use for it", self.title()))
    }

    /// What the tool does with a file dropped on it, said while files hover over its view; None: it is only imported.
    fn drop_hint(&self, editor: &Editor) -> Option<&'static str> {
        let _ = editor;
        None
    }

    /// What is under a ray of the camera for files about to be imported from there, when the tool can tell before it knows what they are.
    fn drop_place(&mut self, editor: &mut Editor, ray: (Float3, Float3)) -> Option<DropPlace> {
        let _ = (editor, ray);
        None
    }

    /// Takes a dropped file that no import knows (a sound). None: it is not the tool's.
    fn take_dropped(&mut self, editor: &mut Editor, path: &std::path::Path) -> Option<Result<String, String>> {
        let _ = (editor, path);
        None
    }

    /// The tool became the active one (open a default document, set the camera, ...).
    fn activated(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// Opens a file of the packs or a disk file this tool claims.
    ///
    /// # Errors
    ///
    /// Why it can't be opened.
    fn open(&mut self, editor: &mut Editor, path: &str, from_packs: bool) -> Result<Box<dyn Document>, String> {
        let _ = (editor, from_packs);
        Err(format!("{} does not open {path}", self.title()))
    }

    /// Autosave recovery (docs/plans/autosave.md): a document of this tool made from its copy in `copy` (`meta`: what it was a copy of,
    /// `meta.inner` its file or folder in `copy`, which stays until the session ends). It opens modified, and its Save writes where the
    /// document's did. `Ok(None)`: the tool takes the copy back on its own (a map read on a worker, the weather database).
    ///
    /// # Errors
    ///
    /// Why the copy can't be taken back (its file is gone, the copy does not read).
    fn restore(
        &mut self,
        editor: &mut Editor,
        copy: &std::path::Path,
        meta: &wce_editor_core::autosave::AutosaveMeta,
    ) -> Result<Option<Box<dyn Document>>, String> {
        let _ = (editor, copy, meta);
        Err(format!("{} does not take autosave copies back", self.title()))
    }

    /// Unsaved work the tool holds outside its documents that autosave copies too (the weather database, the weather definitions): what
    /// each piece is and whether it changed since its last copy, one entry per piece (`AutosaveMeta::kind` tells them apart); empty while
    /// nothing is unsaved.
    fn autosave_work(&self, editor: &Editor) -> Vec<(wce_editor_core::autosave::AutosaveMeta, bool)> {
        let _ = editor;
        vec![]
    }

    /// Writes the copy of the `autosave_work` piece of `kind` into `dir` (an empty folder), and takes it as copied.
    ///
    /// # Errors
    ///
    /// Why it could not be written.
    fn write_autosave_work(&mut self, kind: &str, dir: &std::path::Path) -> Result<(), String> {
        let _ = (kind, dir);
        Err(format!("{} has nothing to autosave", self.title()))
    }

    /// True when the tool has a page in the Settings window (`draw_settings`).
    fn has_settings(&self) -> bool {
        false
    }

    /// The fields of the tool's settings table that are about the current game's files (recent files, per-file choices): each game keeps
    /// its own (`Settings::set_game_fields`). The others are the editor's, the same in every game.
    fn game_settings_fields(&self) -> &'static [&'static str] {
        &[]
    }

    /// The actions its keys do (`shortcuts`: rebindable in Settings > Shortcuts; read with `shortcuts::pressed`).
    fn shortcuts(&self) -> &'static [crate::shortcuts::Action] {
        &[]
    }

    /// The tool's page in the Settings window. It edits `draft`, the window's copy of the settings (the tool's table: `Settings::tool` and
    /// `Settings::set_tool`); OK or Apply put it in place and call `settings_applied`.
    fn draw_settings(&mut self, draft: &mut Settings) {
        let _ = draft;
    }

    /// The other programs the tool works with (ffmpeg), each a section of the Settings window's Integrations page. What is picked there is
    /// kept at once, not with the window's OK.
    fn draw_integrations(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// The settings window applied new settings: take up what changed.
    fn settings_applied(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    /// The art resources brought new files into the projects' `raw_data/art` (an update, a setup): read what is kept from there again.
    fn art_updated(&mut self, editor: &mut Editor) {
        let _ = editor;
    }

    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// A registered tool with no features yet: a panel that says what is planned. Keeps the switcher, layout files and document routing
/// exercised from the first day.
pub struct PlaceholderTool {
    id: String,
    title: String,
    icon: &'static str,
    plan: String,
}

impl PlaceholderTool {
    pub fn new(id: &str, title: &str, icon: &'static str, plan: &str) -> Self {
        Self { id: id.to_owned(), title: title.to_owned(), icon, plan: plan.to_owned() }
    }
}

impl Tool for PlaceholderTool {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn icon(&self) -> &str {
        self.icon
    }

    fn draw_panels(&mut self, _: &mut Editor) {
        gui::set_next_window_size(gui::v2(420.0, 160.0), gui::COND_FIRST_USE_EVER);
        if gui::begin(&self.title, None, 0) {
            gui::text_wrapped(&self.plan);
            gui::separator();
            gui::text_disabled(
                "Registered so that the tool switcher, the layout files and document routing are exercised. No features yet.",
            );
        }

        gui::end();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
