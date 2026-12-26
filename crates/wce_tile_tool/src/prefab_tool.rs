//! The Prefab tool (docs/plans/prefab_tool.md): prefabs edited on a stage of their own, as the Weather tool edits weathers. It is a Tile
//! tool in its prefab profile (`Profile::Prefab`: no Tile panel, no tile browser, no minimap, no texture painting) over a flat stage tile
//! (`wce_tile::prefab_stage`) holding the prefab's group; the prefab's height layer is the stage's `Prefab ground` layer, and the Ground
//! brush paints its footprint. Saving the stage (Ctrl+S, the Prefab menu) writes the prefab into the projects' `art/prefabs` (`.wce`, with
//! its height layer), never the stage's tile.
//!
//! The stage is a document of this tool: the Tile tool's commands reach this tool's Tile tool while it is the active one (`tool::with_tile`),
//! and each tool sees its own tiles (`tool::document_id`). Activated, it shows its stage and hides the tiles (they are where the stage is); the
//! Tile tool, activated, puts them back.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wce_editor::editor::Editor;
use wce_editor::tool::{ImportedAsset, Tool, ViewportEvent};
use wce_editor::{gui, icons, theme};
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_editor_core::document::Document;
use wce_foundation::math::Float3;
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_tile::prefab_stage::{FEATHER_ATTR, NORMALIZE_ATTR, STAGE_ATTR, StageSettings};
use wce_tile::prefab_terrain::DEFAULT_FEATHER;
use wce_tile::prefabs::{self, PrefabLibrary};
use wce_tile::share::ShareKind;
use wce_tile_editor::terrain_bake::TerrainLook;
use wce_tile_editor::tile_document::{TileDocument, item_of};

use crate::create_panel::{FolderRows, PROJECT_PREFAB_ICON, PROJECT_PREFAB_TIP, folder_order, folder_tree};
use crate::settings::{SETTINGS_ID, TileSettings};
use crate::tool::{Profile, TILE_TOOL_ID, TileTool};
use crate::{styled, units};

/// The tool's id: the owner of its stages.
pub const PREFAB_TOOL_ID: &str = "prefab";

/// The prefab dialogs' name and folder fields (here and the Tile tool's Save as prefab): their width, hints and tooltips.
pub(crate) const PREFAB_FIELD_WIDTH: f32 = 260.0;
pub(crate) const PREFAB_NAME_HINT: &str = "the prefab's key (file name)";
pub(crate) const PREFAB_NAME_TIP: &str = "The prefab's name: its key and file name.";
pub(crate) const PREFAB_FOLDER_HINT: &str = "below art/prefabs, e.g. global/rocks";
pub(crate) const PREFAB_FOLDER_TIP: &str = "The prefab's folder below art/prefabs (optional).";

/// What the stage's ground's size was found for: the stage, its history's and terrain's versions, the flag and the feather's bits.
type SizeKey = (DocumentId, u64, bool, u32);

/// The prefab open on the stage.
struct Open {
    doc: DocumentId,
    key: String,

    /// Set by the stage's save: the libraries are scanned again, and the open tiles' copies follow.
    saved: Arc<AtomicBool>,

    /// Its contents as the file had them (references filled in) when opened or last saved: what the tiles' copies differ from.
    old: Vec<u8>,
}

pub struct PrefabTool {
    /// The Tile tool the stage is edited with.
    pub(crate) tile: TileTool,
    stage: StageSettings,
    open: Option<Open>,

    /// The tiles hidden while the stage shows (the Tile tool shows them again).
    pub(crate) hidden: Vec<DocumentId>,

    /// The stage's settings being edited (applied by opening the prefab again), whether its outlines show, and the stage's ground look
    /// (climate, season) kept from one prefab to the next.
    stage_draft: StageSettings,
    outline: bool,
    look: Option<TerrainLook>,

    /// A prefab's name asked for: what for, the prefab it is about, the name and the folder typed.
    asking: Option<(Ask, String, String, String)>,

    /// The dialog asking it opens on the next frame.
    ask_open: bool,

    /// The stage's ground's size, and what it was found for (the stage, its history's and terrain's versions, the flag and feather).
    ground_size: (SizeKey, Option<(f64, f64)>),

    // The Prefabs panel: its filter, and the list it shows (by folder, as the Create panel's) and what it was made for (the library, the
    // filter).
    filter: String,
    list: Option<((usize, String), Vec<prefabs::PrefabEntry>, FolderRows)>,
}

impl Default for PrefabTool {
    fn default() -> Self {
        let mut tile = TileTool::default();
        tile.profile = Profile::Prefab;
        Self {
            tile,
            stage: StageSettings::default(),
            stage_draft: StageSettings::default(),
            outline: true,
            look: None,
            asking: None,
            ask_open: false,
            open: None,
            hidden: vec![],
            ground_size: ((0, 0, false, 0), None),
            filter: String::new(),
            list: None,
        }
    }
}

/// What a name is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    New,
    SaveAs,
    Duplicate,
    Rename,
    Delete,
    PortKits,
}

/// A group with nothing in it, as a new prefab's.
fn empty_group(name: &str) -> String {
    let name = String::from_utf8_lossy(&wce_formats::xml_doc::encode_entities(name.as_bytes(), b'"')).into_owned();
    format!(
        "<UserInstanceGroup flags=\" OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE\" position=\"vector(0,0,0)\" name=\"{name}\" orientation=\"euler(0,0,0)\">\n    <children>\n    </children>\n</UserInstanceGroup>\n"
    )
}

impl PrefabTool {
    /// The projects' prefab folder, where every save goes.
    fn projects_prefabs(e: &mut Editor) -> PathBuf {
        prefabs::prefab_root(&TileTool::workspace_dir(e).join("raw_data"))
    }

    /// The stage's folder: the editor's own, in the projects.
    fn stage_root(e: &mut Editor) -> PathBuf {
        TileTool::workspace_dir(e).join(".prefab_stage")
    }

    fn library(&mut self, e: &mut Editor) -> Arc<PrefabLibrary> {
        self.tile.prefab_library(e)
    }

    /// The stage document, when one is open.
    fn stage<'a>(&self, e: &'a mut Editor) -> Option<&'a mut TileDocument> {
        let id = self.open.as_ref()?.doc;
        e.docs.find_as_mut::<TileDocument>(id)
    }

    /// The key of the prefab open on the stage.
    #[must_use]
    pub fn open_key(&self) -> Option<&str> {
        self.open.as_ref().map(|o| o.key.as_str())
    }

    /// Opens a prefab on the stage in place of the one there (asked about first when it has unsaved changes: the open goes on after the
    /// prompt's Save or Discard).
    ///
    /// # Errors
    ///
    /// The one there has unsaved changes (a script gave no answer), no such prefab, or the stage can't be made.
    pub fn open_prefab(&mut self, e: &mut Editor, key: &str) -> Result<String, String> {
        let again = key.to_owned();
        let retry = Box::new(move |e: &mut Editor| {
            e.with_tool::<Self, _>(|p, e| p.open_prefab(e, &again)).unwrap_or_else(|| Err("the Prefab tool is busy".to_owned()))
        });
        if !e.clear_to_replace(PREFAB_TOOL_ID, retry)? {
            return Ok(format!("asking about the stage's unsaved changes before opening {key}"));
        }

        let lib = self.library(e);
        let entry = lib.get(key).ok_or_else(|| format!("no prefab '{key}'"))?.clone();
        let prefab = lib.load(&entry.key)?;
        let terrain = lib.terrain(&entry.key)?;
        if let Some(d) = self.stage(e) {
            self.look = Some(d.tile().terrain_look().clone());
        }

        // The stage is made again in its folder: the old one goes first (cleared above).
        self.close_stage(e, true)?;

        let mut project = wce_tile::prefab_stage::make(&Self::stage_root(e), &self.stage, &prefab.group_text)?;
        let group = project
            .scene
            .find_all("UserInstanceGroup")
            .into_iter()
            .find(|&g| project.scene.get(g, STAGE_ATTR).is_some())
            .ok_or("the stage lost its group")?;
        let (normalize, feather) = terrain.as_ref().map_or((false, DEFAULT_FEATHER), |t| (t.normalize, t.feather));
        project.scene.set_attr(group, NORMALIZE_ATTR, if normalize { "true" } else { "false" });
        project.scene.set_attr(group, FEATHER_ATTR, &wce_tile::ted_scene::format_number(feather));

        // The group is the prefab's origin, shown as a cross: not moved with the mouse (the stage saves only what is in it).
        project.scene.set_flag(group, "OIF_DRAGGABLE", false);

        let mut doc = self.tile.make_document(e, project)?;
        doc.begin_stage(terrain.as_ref())?;

        // No grass on a stage: it hides the prefab's foot and its ground (the Tile panel's grass switch is not here; `grass on`).
        doc.tile_mut().display_mut().show_grass = false;
        let saved = Arc::new(AtomicBool::new(false));
        let projects = Self::projects_prefabs(e);
        let (save_key, flag) = (entry.key.clone(), saved.clone());
        doc.set_stage(
            &format!("Prefab {}", entry.key),
            Box::new(move |d: &mut TileDocument| {
                let group = d.stage_group().ok_or("the stage has no prefab group")?;
                let doc = d.tile().tscene().doc();
                let normalize = doc.get(group, NORMALIZE_ATTR).is_some_and(|v| v == "true");
                let feather = doc.get(group, FEATHER_ATTR).and_then(|v| v.parse::<f64>().ok()).unwrap_or(DEFAULT_FEATHER).max(0.0);
                let terrain = d.stage_terrain(normalize, feather);
                let path = lib.save_with_terrain(&save_key, &projects, &d.stage_children_text(group), terrain.as_ref())?;
                flag.store(true, Ordering::Relaxed);
                Ok(format!("prefab saved to {}{}", path.display(), if terrain.is_some() { " with its ground" } else { "" }))
            }),
        );

        let id = e.replace_document(PREFAB_TOOL_ID, Box::new(doc))?;

        // The climate and season of the last stage; the prefab selected (its origin, its gizmo).
        if let Some(d) = e.docs.find_as_mut::<TileDocument>(id) {
            if let Some(look) = self.look.clone() {
                d.tile_mut().set_terrain_look(&mut e.scene, look);
            }

            if let Some(g) = d.stage_group() {
                e.selection.set(SourceRef { doc: id, item: item_of(g) });
            }
        }

        self.open = Some(Open { doc: id, key: entry.key.clone(), saved, old: prefab.children_text });
        self.show_stage(e);
        e.pending_focus = Some("Scene".to_owned());
        Ok(format!(
            "{} on the stage{}",
            entry.key,
            if entry.wce { "" } else { " (from the Assembly Kit: a save makes the projects' copy)" }
        ))
    }

    /// The stage's prefab saved as a new prefab of the projects (`folder` below `art/prefabs`) with what the stage holds now, and opened
    /// in its place; the prefab it was is left as its file has it.
    ///
    /// # Errors
    ///
    /// None open, a bad or taken name, or it can't be written.
    pub fn save_as(&mut self, e: &mut Editor, name: &str, folder: &str) -> Result<String, String> {
        let key = self.open_key().ok_or("no prefab on the stage")?.to_owned();
        let projects = Self::projects_prefabs(e);
        let lib = self.library(e);
        let new = lib.copy_to(&key, &projects, name, folder)?;
        self.rescan(e);
        let lib = self.library(e);
        let new_key = prefabs::check_key(name)?;
        let d = self.stage(e).ok_or("no prefab on the stage")?;
        d.refresh_terrain();
        let group = d.stage_group().ok_or("the stage has no prefab group")?;
        let doc = d.tile().tscene().doc();
        let normalize = doc.get(group, NORMALIZE_ATTR).is_some_and(|v| v == "true");
        let feather = doc.get(group, FEATHER_ATTR).and_then(|v| v.parse::<f64>().ok()).unwrap_or(DEFAULT_FEATHER).max(0.0);
        lib.save_with_terrain(&new_key, &projects, &d.stage_children_text(group), d.stage_terrain(normalize, feather).as_ref())?;
        self.close_stage(e, true)?;
        self.rescan(e);
        self.open_prefab(e, &new_key)?;
        Ok(format!("{key} saved as {new_key}: {}", new.display()))
    }

    /// A copy of a prefab as a new one of the projects.
    ///
    /// # Errors
    ///
    /// No such prefab, a bad or taken name, or it can't be written.
    pub fn duplicate(&mut self, e: &mut Editor, key: &str, name: &str, folder: &str) -> Result<String, String> {
        let projects = Self::projects_prefabs(e);
        let path = self.library(e).copy_to(key, &projects, name, folder)?;
        self.rescan(e);
        Ok(format!("{key} duplicated as {}", path.display()))
    }

    /// The Assembly Kits' prefabs ported to the projects' art/prefabs (the art resources' working tree): each kit prefab without a `.wce`
    /// there gets one, the copies of prefabs in it made references (`PrefabLibrary::port_kits`); each one checked to read back as the kit's.
    /// `dry_run`: only counted. Returns what was done.
    ///
    /// # Errors
    ///
    /// None: the prefabs that fail are listed in the message (and logged).
    pub fn port_kits(&mut self, e: &mut Editor, dry_run: bool) -> Result<String, String> {
        let projects = Self::projects_prefabs(e);
        let done = self.library(e).port_kits(&projects, dry_run);
        for f in &done.failed {
            wce_foundation::log::warn(format!("prefab port: {f}"));
        }

        if !dry_run && !done.ported.is_empty() {
            self.rescan(e);
        }

        let verb = if dry_run { "would be ported" } else { "ported" };
        let mut m = format!(
            "{} Assembly Kit prefab(s) {verb} to {} ({} the projects had already)",
            done.ported.len(),
            projects.display(),
            done.already
        );
        if !done.failed.is_empty() {
            m.push_str(&format!("; {} failed (see the log): {}", done.failed.len(), done.failed.join("; ")));
        }

        Ok(m)
    }

    /// Renames a prefab of the projects (open on the stage, it is opened again under its new name). Tiles' references to the old name are
    /// not changed.
    ///
    /// # Errors
    ///
    /// The stage has unsaved changes to it, not one of the projects' prefabs, or a bad or taken name.
    pub fn rename(&mut self, e: &mut Editor, key: &str, name: &str) -> Result<String, String> {
        let open = self.open_key().is_some_and(|k| k.eq_ignore_ascii_case(key));
        if open {
            self.close_stage(e, false)?;
        }

        let projects = Self::projects_prefabs(e);
        let path = self.library(e).rename(key, &projects, name)?;
        self.rescan(e);
        let new_key = prefabs::check_key(name)?;
        if open {
            self.open_prefab(e, &new_key)?;
        }

        Ok(format!("{key} renamed {new_key} ({}); references to {key} in tiles keep that name", path.display()))
    }

    /// Deletes a prefab of the projects (closing the stage if it is there, unsaved changes lost).
    ///
    /// # Errors
    ///
    /// Not one of the projects' prefabs, or the file can't be removed.
    pub fn delete(&mut self, e: &mut Editor, key: &str) -> Result<String, String> {
        let projects = Self::projects_prefabs(e);
        let path = self.library(e).delete(key, &projects)?;
        if self.open_key().is_some_and(|k| k.eq_ignore_ascii_case(key)) {
            self.close_stage(e, true)?;
        }

        self.rescan(e);
        let back = if self.library(e).get(key).is_some() { " (the Assembly Kit's of that name is the one found now)" } else { "" };
        Ok(format!("{} deleted{back}", path.display()))
    }

    /// The stage's settings: the prefab on it is opened again on the new stage.
    ///
    /// # Errors
    ///
    /// Out of limits, or the stage has unsaved changes.
    pub fn set_stage(&mut self, e: &mut Editor, settings: StageSettings) -> Result<String, String> {
        if !(1..=8).contains(&settings.cells) || !wce_tile::new_tile::DENSITIES.contains(&settings.density) || !settings.height.is_finite()
        {
            return Err("a stage of 1 to 8 cells, density 32, 64 or 128".to_owned());
        }

        let key = self.open_key().map(str::to_owned);
        if key.is_some() {
            self.close_stage(e, false)?;
        }

        self.stage = settings.clone();
        self.stage_draft = settings;
        match key {
            Some(k) => self.open_prefab(e, &k).map(|_| format!("{k} on a new stage")),
            None => Ok("the next stage has the new settings".to_owned()),
        }
    }

    /// Writes a new empty prefab into the projects (`folder` below `art/prefabs`) and opens it.
    ///
    /// # Errors
    ///
    /// No name, a prefab of that key exists, or it can't be written or opened.
    pub fn new_prefab(&mut self, e: &mut Editor, name: &str, folder: &str) -> Result<String, String> {
        let name = &prefabs::check_key(name)?;

        if self.library(e).get(name).is_some() {
            return Err(format!("a prefab '{name}' exists"));
        }

        let root = Self::projects_prefabs(e);
        let folder = folder.trim().trim_matches(['/', '\\']);
        let path = if folder.is_empty() { root.join(format!("{name}.wce")) } else { root.join(folder).join(format!("{name}.wce")) };
        prefabs::write(&path, empty_group(name).as_bytes(), None)?;
        self.rescan(e);
        self.open_prefab(e, name).map(|m| format!("new prefab {name}: {m}"))
    }

    /// Closes the stage. Refused with unsaved changes unless `discard`.
    ///
    /// # Errors
    ///
    /// It has unsaved changes.
    pub fn close_stage(&mut self, e: &mut Editor, discard: bool) -> Result<(), String> {
        let Some(open) = &self.open else { return Ok(()) };
        if let Some(d) = e.docs.find(open.doc) {
            if d.modified() && !discard {
                return Err(format!("{} has unsaved changes: save it (Ctrl+S) or revert it first", open.key));
            }

            // As the editor closes a document: the selection in it goes too (it named items of a document that is gone).
            e.close_document(open.doc);
        }

        self.open = None;
        Ok(())
    }

    /// The prefab as its file has it again.
    ///
    /// # Errors
    ///
    /// None open, or it can't be read.
    pub fn revert(&mut self, e: &mut Editor) -> Result<String, String> {
        let key = self.open_key().ok_or("no prefab on the stage")?.to_owned();
        self.close_stage(e, true)?;
        self.open_prefab(e, &key).map(|_| format!("{key} reverted"))
    }

    /// Saves the stage's prefab.
    ///
    /// # Errors
    ///
    /// None open, or the save failed.
    pub fn save(&mut self, e: &mut Editor) -> Result<String, String> {
        let id = self.open.as_ref().ok_or("no prefab on the stage")?.doc;
        let r = e.docs.save_one(id);
        self.after_save(e);
        r
    }

    /// Saves the stage's prefab for the Assembly Kit (as TEd reads it: no ground).
    ///
    /// # Errors
    ///
    /// None open, unsaved changes, or the save failed.
    pub fn save_for_kit(&mut self, e: &mut Editor) -> Result<String, String> {
        let key = self.open_key().ok_or("no prefab on the stage")?.to_owned();
        if self.stage(e).is_some_and(|d| d.modified()) {
            return Err(format!("save {key} first"));
        }

        self.tile.save_prefab_for_kit(e, &key, None)
    }

    /// Writes the stage's prefab into a zip to share (`share::collect_prefab`): `out`, or one the user picks. It has to be saved: its file
    /// is what is shared.
    ///
    /// # Errors
    ///
    /// None open, unsaved changes, an Assembly Kit's prefab, or the zip can't be written.
    pub fn share(&mut self, e: &mut Editor, out: Option<&Path>) -> Result<String, String> {
        let key = self.open_key().ok_or("no prefab on the stage")?.to_owned();
        if self.stage(e).is_some_and(|d| d.modified()) {
            return Err(format!("save the prefab first: {key}'s file is what is shared"));
        }

        self.tile.share_prefab(e, &key, out)
    }

    /// Asks for a shared prefab and imports it when the dialog answers (the status bar, or the import's error dialog, says how it went).
    fn import_shared(e: &mut Editor) {
        TileTool::pick_shared(e, ShareKind::Prefab, |e, zip| {
            e.with_tool::<PrefabTool, _>(|p, e| match p.import_shared_from(e, &zip, false) {
                Ok(msg) => e.status(&msg, false),
                Err(why) => p.tile.share_failed(e, "Import shared prefab", &why),
            });
        });
    }

    /// Imports a shared prefab into the projects' prefabs and opens it on the stage (after the prompt, when it replaces files or uses what
    /// is not here); `overwrite`: without asking (the console's).
    ///
    /// # Errors
    ///
    /// Not a shared prefab, another game's, it replaces the stage's prefab while that has unsaved changes, or a file can't be written.
    pub fn import_shared_from(&mut self, e: &mut Editor, zip: &Path, overwrite: bool) -> Result<String, String> {
        let plan = self.tile.plan_shared(e, zip, ShareKind::Prefab)?;

        // The stage's prefab is not replaced under its unsaved changes (the stage opens the imported prefab after).
        if let Some(key) = self.open_key().map(str::to_owned)
            && self.stage(e).is_some_and(|d| d.modified())
        {
            let raw = crate::share_prompt::projects_raw(e);
            let file =
                self.library(e).get(&key).and_then(|p| p.path.strip_prefix(&raw).ok().map(|r| r.to_string_lossy().replace('\\', "/")));
            if file.is_some_and(|f| plan.differs.contains(&f)) {
                return Err(format!("the shared prefab replaces {key}, on the stage with unsaved changes"));
            }
        }

        let msg = self.tile.import_or_ask(e, zip, plan, overwrite)?;
        Ok(match self.open_imported(e) {
            Some(Err(why)) => format!("{msg} It did not open: {why}"),
            _ => msg,
        })
    }

    /// A prefab the Tile tool imported (`TileTool::imported_prefab`): the libraries read again, and it opens on the stage.
    fn open_imported(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        let key = self.tile.imported_prefab.take()?;
        self.rescan(e);
        Some(self.open_prefab(e, &key))
    }

    /// File > Share prefab and File > Import shared prefab.
    fn share_menu_items(&mut self, e: &mut Editor) {
        if gui::menu_item("Share prefab...", None, false, self.open.is_some()) {
            match self.share(e, None) {
                Ok(msg) => e.status(&msg, false),
                Err(why) => self.tile.share_failed(e, "Share prefab", &why),
            }
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(crate::share_prompt::SHARE_PREFAB_TIP);
        }

        if gui::menu_item("Import shared prefab...", None, false, true) {
            Self::import_shared(e);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(crate::share_prompt::IMPORT_PREFAB_TIP);
        }
    }

    /// The libraries (this tool's and the Tile tool's) read again, so that the tiles' references follow a save.
    fn rescan(&mut self, e: &mut Editor) {
        self.tile.rescan_prefabs(e);
        e.with_tool::<TileTool, _>(|t, e| {
            t.rescan_prefabs(e);
        });
    }

    fn after_save(&mut self, e: &mut Editor) {
        let Some(open) = self.open.as_ref().filter(|o| o.saved.swap(false, Ordering::Relaxed)) else { return };
        let (key, old) = (open.key.clone(), open.old.clone());
        self.rescan(e);
        let n = e.with_tool::<TileTool, _>(|t, e| t.refresh_copies(e, &key, &old)).unwrap_or(0);
        if n != 0 {
            e.status(&format!("{key} saved: {n} cop{} in the open tiles updated", if n == 1 { "y" } else { "ies" }), false);
        }

        let new = self.library(e).contents(&key).unwrap_or_default();
        if let Some(open) = &mut self.open {
            open.old = new;
        }
    }

    /// The stage shows, the tiles don't (they would be where it is).
    fn show_stage(&mut self, e: &mut Editor) {
        for id in e.docs.order().to_vec() {
            let tool = e.docs.tool_of(id);
            if tool == TILE_TOOL_ID && e.docs.visible(&e.scene, id) {
                e.docs.set_visible(&mut e.scene, id, false);
                self.hidden.push(id);
            } else if tool == PREFAB_TOOL_ID {
                e.docs.set_visible(&mut e.scene, id, true);
            }
        }
    }

    /// The stage's outlines of its prefab's ground, found again after an edit.
    fn update_outline(&mut self, e: &mut Editor) {
        let show = self.outline;
        let Some(id) = self.open.as_ref().map(|o| o.doc) else { return };
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let Some(group) = d.stage_group() else { return };
        let doc = d.tile().tscene().doc();
        let normalize = doc.get(group, NORMALIZE_ATTR).is_some_and(|v| v == "true");
        let feather = doc.get(group, FEATHER_ATTR).and_then(|v| v.parse::<f64>().ok()).unwrap_or(DEFAULT_FEATHER).max(0.0);
        let version = d.project().height.as_ref().map_or(0, |f| f.version().1);
        let key = show
            .then(|| d.history().version().rotate_left(17) ^ version ^ u64::from(normalize) << 63 ^ feather.to_bits().rotate_left(29) | 1);
        d.show_stage_outline(&mut e.scene, normalize, feather, key);
        d.show_stage_cross(&mut e.scene, f64::from(self.stage.cells) * 64.0);
    }

    // ---- panels

    fn draw_prefabs_panel(&mut self, e: &mut Editor) {
        if !gui::begin("Prefabs", None, 0) {
            gui::end();
            return;
        }

        let lib = self.library(e);
        let projects = Self::projects_prefabs(e);
        let mut ask_now = None;

        // One row: New and Port (asked in the dialog), the view, the search. The stage's prefab is saved, reverted and exported from the
        // File menu (Ctrl+S, Revert, Save prefab as..., Export > For Assembly Kit); the status bar has what happened.
        for (icon, id, what, tip) in [
            (icons::PACKAGE_PLUS, "newprefab", Ask::New, "New prefab: an empty prefab in the projects' art/prefabs, opened on the stage."),
            (
                icons::FOLDER_PLUS,
                "portkits",
                Ask::PortKits,
                "Port Assembly Kit prefabs: a projects' copy in art/prefabs of each kit prefab without one. The kit's files are not touched.",
            ),
        ] {
            // Frame-high chips, as the view switch beside them.
            if styled::toggle_button(id, icon, false, gui::frame_height(), tip) {
                ask_now = Some((what, String::new()));
            }

            gui::same_line_spacing(3.0);
        }

        gui::same_line_spacing(gui::item_spacing().x * 2.0);

        // The view: a list, or a grid of pictures (the Create panel's thumbnails), kept in the settings.
        let grid = e.tool_settings::<TileSettings>(SETTINGS_ID).prefab_grid;
        if let Some(i) = styled::segmented_tips(
            "prefabview",
            &[icons::LIST_TREE, icons::LAYOUT_GRID],
            &[
                "List: the prefabs by folder.",
                "Pictures: each prefab with its thumbnail. New thumbnails are made while a prefab is on the stage.",
            ],
            Some(usize::from(grid)),
            2.0 * gui::frame_height() + 3.0,
        ) && (i == 1) != grid
        {
            e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.prefab_grid = i == 1);
        }

        gui::same_line();
        gui::set_next_item_width(-1.0);
        gui::input_text("##prefab_filter", Some(&format!("{}  Search…", icons::SEARCH)), &mut self.filter, 256, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip("Finds prefabs by folder and name: every word typed must match.");
        }

        // By folder, folders first, as the Create panel lists them; made again for another library or filter.
        let stamp = (Arc::as_ptr(&lib) as usize, self.filter.clone());
        if self.list.as_ref().is_none_or(|(s, _, _)| *s != stamp) {
            let words = self.filter.to_lowercase().split_whitespace().map(str::to_owned).collect::<Vec<_>>();
            let mut list = lib
                .entries()
                .filter(|p| {
                    let path = format!("{}/{}", p.folder, p.key).to_lowercase();
                    words.iter().all(|w| path.contains(w))
                })
                .cloned()
                .collect::<Vec<_>>();
            list.sort_by_cached_key(|p| (folder_order(&p.folder), p.key.to_lowercase()));
            let folders = FolderRows::of(list.iter().enumerate().map(|(i, p)| (i, p.folder.as_str())));
            self.list = Some((stamp, list, folders));
        }

        let (_, list, folders) = self.list.as_ref().expect("made above");
        let filtering = !self.filter.trim().is_empty();
        let on = self.open_key().map(str::to_owned);
        let tile = &mut self.tile;
        let mut open = None;
        if gui::begin_child("prefab_list", gui::v2(0.0, 0.0), 0, 0) {
            if list.is_empty() {
                if filtering {
                    gui::text_disabled("No prefab found.");
                } else {
                    gui::text_disabled(&format!("No prefabs: make one with {} (above).", icons::PACKAGE_PLUS));
                }
            }

            folder_tree("prefab_lib", folders, filtering, |rows| {
                if grid {
                    let spacing = gui::item_spacing().x;
                    let across = (((gui::content_region_avail().x + spacing) / (GRID_SIDE + spacing)) as usize).max(1);
                    let lines = rows.len().div_ceil(across);
                    gui::clipped(lines, |l| {
                        for (k, &i) in rows[l * across..((l + 1) * across).min(rows.len())].iter().enumerate() {
                            if k > 0 {
                                gui::same_line();
                            }

                            let p = &list[i];
                            let ours = p.wce && p.path.starts_with(&projects);
                            let img = tile.prefab_thumbnail(e, &p.key);
                            if prefab_cell(p, ours, on.as_deref() == Some(p.key.as_str()), img) {
                                open = Some(p.key.clone());
                            }

                            prefab_menu(p, ours, &mut open, &mut ask_now);
                        }
                    });

                    return;
                }

                gui::clipped(rows.len(), |r| {
                    let p = &list[rows[r]];
                    let ours = p.wce && p.path.starts_with(&projects);
                    if ours {
                        gui::push_style_color(gui::COL_TEXT, theme::v4(theme::palette().success));
                    }

                    let label = format!("{}  {}##{}/{}", if ours { PROJECT_PREFAB_ICON } else { icons::COMPONENT }, p.key, p.folder, p.key);
                    if gui::selectable(&label, on.as_deref() == Some(p.key.as_str()), gui::SELECTABLE_ALLOW_DOUBLE_CLICK)
                        && gui::is_mouse_double_clicked(0)
                    {
                        open = Some(p.key.clone());
                    }

                    if ours {
                        gui::pop_style_color(1);
                    }

                    if gui::is_item_hovered() {
                        let from =
                            if ours { PROJECT_PREFAB_TIP } else { "A prefab of an Assembly Kit (TEd's): a save makes the projects' copy." };
                        let here = if on.as_deref() == Some(p.key.as_str()) { ON_STAGE_TIP } else { "" };
                        gui::set_tooltip(&format!(
                            "{}\n{from}\nDouble-click: open it on the stage; right click: more{here}",
                            p.path.display()
                        ));
                    }

                    prefab_menu(p, ours, &mut open, &mut ask_now);
                });
            });
        }

        gui::end_child();

        gui::end();
        if let Some((what, key)) = ask_now {
            self.ask(e, what, key);
        }

        if let Some(key) = open {
            let r = self.open_prefab(e, &key);
            self.report(e, r);
        }
    }

    /// Opens the dialog asking for a name (New, Save as, Duplicate, Rename) or a confirmation (Delete, Port) about the prefab `key`.
    fn ask(&mut self, e: &mut Editor, what: Ask, key: String) {
        let folder = self.library(e).get(&key).map(|p| p.folder.clone()).unwrap_or_default();
        let name = match what {
            Ask::Rename | Ask::Delete | Ask::PortKits => key.clone(),
            Ask::SaveAs | Ask::Duplicate => format!("{key}_copy"),
            Ask::New => String::new(),
        };

        self.asking = Some((what, key, name, folder));
        self.ask_open = true;
    }

    /// The dialog of [`Self::ask`]: modal, in the middle of the window as the editor's other questions, outside any panel (the File menu
    /// opens it too).
    fn draw_ask(&mut self, e: &mut Editor) {
        const ID: &str = "###prefab_ask";
        if std::mem::take(&mut self.ask_open) {
            gui::open_popup(ID);
        }

        let title = match self.asking.as_ref().map(|a| a.0) {
            Some(Ask::New) => "New prefab",
            Some(Ask::SaveAs) => "Save prefab as",
            Some(Ask::Duplicate) => "Duplicate prefab",
            Some(Ask::Rename) => "Rename prefab",
            Some(Ask::Delete) => "Delete prefab",
            Some(Ask::PortKits) => "Port Assembly Kit prefabs",
            None => "Prefab",
        };

        if !gui::begin_popup_modal(&format!("{title}{ID}"), None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some((what, key, name, folder)) = &mut self.asking else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        let (what, key) = (*what, key.clone());
        let mut go = false;
        match what {
            Ask::Delete => {
                gui::text(&format!("Delete the projects' prefab {key}?"));
                gui::push_text_wrap_pos(gui::cursor_pos_x() + 420.0);
                gui::text_disabled("Its file goes; tiles' references to it find the Assembly Kit's prefab of that name, if there is one.");
                gui::pop_text_wrap_pos();
            }
            Ask::PortKits => {
                let lib = self.library(e);
                let kit = lib.entries().filter(|p| !p.wce).count();
                gui::text(&format!("Port {kit} Assembly Kit prefab(s) to the projects' art/prefabs?"));
                gui::push_text_wrap_pos(gui::cursor_pos_x() + 420.0);
                gui::text_disabled(
                    "Each gets a .wce there, which the editor uses instead of the kit's. The kit's files are not touched; prefabs the \
                     projects have already stay as they are.",
                );
                gui::pop_text_wrap_pos();
            }
            _ => {
                gui::text_disabled(match what {
                    Ask::New => "An empty prefab of the projects, opened on the stage.",
                    Ask::SaveAs => "The stage saved as a new prefab of the projects.",
                    Ask::Duplicate => "A copy of it as a new prefab of the projects.",
                    _ => "Tiles' references to the old name are not changed.",
                });

                gui::row_tip("Name", PREFAB_NAME_TIP);
                gui::set_next_item_width(PREFAB_FIELD_WIDTH);
                if gui::is_window_appearing() {
                    gui::set_keyboard_focus_here(0);
                }

                go |= gui::input_text("##ask_name", Some(PREFAB_NAME_HINT), name, 128, gui::INPUT_ENTER_RETURNS_TRUE);
                if what != Ask::Rename {
                    gui::row_tip("Folder", PREFAB_FOLDER_TIP);
                    gui::set_next_item_width(PREFAB_FIELD_WIDTH);
                    gui::input_text("##ask_folder", Some(PREFAB_FOLDER_HINT), folder, 256, 0);
                }
            }
        }

        gui::separator();
        go |= gui::button(&match what {
            Ask::New => format!("{}  Create", icons::PACKAGE_PLUS),
            Ask::SaveAs => format!("{}  Save", icons::SAVE),
            Ask::Duplicate => format!("{}  Duplicate", icons::COPY),
            Ask::Rename => format!("{}  Rename", icons::PENCIL),
            Ask::Delete => format!("{}  Delete", icons::TRASH_2),
            Ask::PortKits => format!("{}  Port", icons::FOLDER_PLUS),
        });
        gui::same_line();
        let cancel = gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false);
        if go || cancel {
            gui::close_current_popup();
        }

        gui::end_popup();
        if !go {
            if cancel {
                self.asking = None;
            }

            return;
        }

        let Some((_, _, name, folder)) = self.asking.take() else { return };
        let r = match what {
            Ask::New => self.new_prefab(e, &name, &folder),
            Ask::SaveAs => self.save_as(e, &name, &folder),
            Ask::Duplicate => self.duplicate(e, &key, &name, &folder),
            Ask::Rename => self.rename(e, &key, &name),
            Ask::Delete => self.delete(e, &key),
            Ask::PortKits => self.port_kits(e, false),
        };

        self.report(e, r);
    }

    /// The stage's size and ground, applied by opening the prefab again on a new stage; whether the outlines show. In the Inspector, under the
    /// stage's root.
    fn draw_stage_settings(&mut self, e: &mut Editor) {
        if !gui::collapsing_header("Stage", gui::TREE_DEFAULT_OPEN) {
            return;
        }

        // The stage is a battle tile: its values are kept in scene units and shown in the game's metres.
        let u = self.stage(e).map_or(2.0, |d| d.tile().unit() as f32);
        let mut cells = self.stage_draft.cells as i32;
        let r = styled::inspector_row("Cells a side", "The stage's size, in cells of 256 m a side. Takes effect on Apply.");
        gui::set_next_item_width(r.width);
        if gui::slider_int("##stage_cells", &mut cells, 1, 8) {
            self.stage_draft.cells = cells.clamp(1, 8) as u32;
        }

        let mut height = self.stage_draft.height as f32;
        let r = styled::inspector_row("Ground height", "The height of the stage's flat ground. Takes effect on Apply.");
        gui::set_next_item_width(r.width);
        if units::drag_m("##stage_height", &mut height, u, 0.5, -1000.0, 4000.0, "%.1f m") {
            self.stage_draft.height = f64::from(height);
        }

        let densities = wce_tile::new_tile::DENSITIES;
        let di = densities.iter().position(|&d| d == self.stage_draft.density).unwrap_or(densities.len() - 1);
        let r = styled::inspector_row(
            "Density",
            "Height map pixels a cell: the prefab's ground is saved at the stage's spacing (128: a pixel every 2 m). Takes effect on Apply.",
        );
        if let Some(k) = styled::segmented("stage_density", &["32", "64", "128"], Some(di), r.width) {
            self.stage_draft.density = densities[k.min(densities.len() - 1)];
        }

        if styled::wide_button(
            "Apply",
            gui::content_region_avail().x,
            self.stage_draft != self.stage,
            "A new stage with these settings, the prefab opened on it again (save it first).",
        ) {
            let r = self.set_stage(e, self.stage_draft.clone());
            self.report(e, r);
        }

        // Alone on its line: a toggle over the width (a row's label column would cut its label).
        if styled::toggle_chip(
            "stage_outline",
            "Ground outlines",
            self.outline,
            gui::content_region_avail().x,
            "Orange: where the prefab's ground covers (sculpted, or painted with the Ground brush). Yellow: how far the feather blends it \
             into a tile when it normalizes the ground.",
        ) {
            self.outline = !self.outline;
        }
    }

    /// The prefab's own settings, saved in it (with its ground): its height layer's. In the Inspector, under the prefab's group.
    fn draw_properties(&mut self, e: &mut Editor) {
        if !gui::collapsing_header("Prefab ground", gui::TREE_DEFAULT_OPEN) {
            return;
        }

        let Some(d) = self.stage(e) else { return };
        let Some(group) = d.stage_group() else { return };
        let doc = d.tile().tscene().doc();
        let mut normalize = doc.get(group, NORMALIZE_ATTR).is_some_and(|v| v == "true");
        let mut feather = doc.get(group, FEATHER_ATTR).and_then(|v| v.parse::<f32>().ok()).unwrap_or(DEFAULT_FEATHER as f32);
        // Alone on its line: a toggle over the width (a row's label column would cut its label).
        if styled::toggle_chip(
            "prefab_normalize",
            "Normalize the ground",
            normalize,
            gui::content_region_avail().x,
            "On: placed in a tile, the ground under the prefab's footprint is first levelled to the height under its origin, so it looks \
             as it does here. Off: its ground adds to the tile's.",
        ) {
            normalize = !normalize;
            d.set_attribute(group, NORMALIZE_ATTR, if normalize { "true" } else { "false" });
        }

        if normalize {
            let r = styled::inspector_row("Feather", "How far past the footprint the levelled ground blends into the tile's.");
            gui::set_next_item_width(r.width);
            // The prefab's ground is kept in the tile file's units (the game's metres: `prefab_terrain::Grid`).
            if gui::drag_float("##prefab_feather", &mut feather, 0.1, 0.0, 100.0, "%.1f m") {
                d.set_attribute(group, FEATHER_ATTR, &wce_tile::ted_scene::format_number(f64::from(feather.max(0.0))));
            }
        }

        // Found again after an edit only.
        let key = (d.id(), d.history().version() ^ d.tile().terrain_version().rotate_left(32), normalize, feather.to_bits());
        if self.ground_size.0 != key {
            let size =
                d.stage_terrain(normalize, f64::from(feather)).map(|t| (f64::from(t.width) * t.spacing, f64::from(t.height) * t.spacing));
            self.ground_size = (key, size);
        }

        let tip = "The size of the prefab's ground. To give it one, sculpt it, or paint its footprint with the Ground brush.";
        styled::inspector_row("Ground", tip);
        match self.ground_size.1 {
            Some((w, h)) => gui::text(&format!("{w:.0} x {h:.0} m")),
            None => gui::text_disabled("None"),
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }
    }

    fn report(&mut self, e: &mut Editor, r: Result<String, String>) {
        match r {
            Ok(m) => e.status(&m, false),
            Err(m) => e.status(&m, true),
        }
    }
}

/// Runs `f` on the Prefab tool.
fn with_prefab(e: &mut Editor, f: impl FnOnce(&mut PrefabTool, &mut Editor) -> Result<String, String>) -> CommandResult {
    match e.with_tool::<PrefabTool, _>(f) {
        Some(Ok(m)) => CommandResult::success(m),
        Some(Err(m)) => CommandResult::fail(m),
        None => CommandResult::fail("the prefab tool is not available"),
    }
}

fn register(c: &mut CommandRegistry<Editor>) {
    c.add("prefab_tool_grid", "prefab_tool_grid on|off", "the Prefabs panel as a grid of pictures (on) or a list (off)", |e, a| {
        let on = match a.first().map(String::as_str) {
            Some("on") => true,
            Some("off") => false,
            _ => return CommandResult::fail("usage: prefab_tool_grid on|off"),
        };
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.prefab_grid = on);
        CommandResult::success("")
    });

    c.add("prefab_tool_open", "prefab_tool_open <key>", "open a prefab on the Prefab tool's stage", |e, a| {
        let Some(key) = a.first().cloned() else { return CommandResult::fail("usage: prefab_tool_open <key>") };
        with_prefab(e, |p, e| p.open_prefab(e, &key))
    });

    c.add(
        "prefab_port_kits",
        "prefab_port_kits [--dry-run]",
        "port the Assembly Kits' prefabs to the projects' art/prefabs (a .wce for each one the projects lack; the kit's files untouched)",
        |e, a| {
            let dry = a.iter().any(|w| w == "--dry-run");
            with_prefab(e, |p, e| p.port_kits(e, dry))
        },
    );

    c.add("prefab_tool_new", "prefab_tool_new <name> [folder]", "a new empty prefab in the projects, opened on the stage", |e, a| {
        let Some(name) = a.first().cloned() else { return CommandResult::fail("usage: prefab_tool_new <name> [folder]") };
        let folder = a.get(1).cloned().unwrap_or_default();
        with_prefab(e, |p, e| p.new_prefab(e, &name, &folder))
    });

    c.add("prefab_tool_save", "prefab_tool_save", "save the stage's prefab (its contents and its ground) into the projects", |e, _| {
        with_prefab(e, PrefabTool::save)
    });
    c.add("prefab_tool_revert", "prefab_tool_revert", "open the stage's prefab again as its file has it", |e, _| {
        with_prefab(e, PrefabTool::revert)
    });
    c.add(
        "prefab_tool_save_kit",
        "prefab_tool_save_kit",
        "save the stage's prefab for the Assembly Kit (TEd's prefabs have no ground)",
        |e, _| with_prefab(e, PrefabTool::save_for_kit),
    );
    c.add(
        "prefab_tool_save_as",
        "prefab_tool_save_as <name> [folder]",
        "save the stage as a new prefab of the projects and open it",
        |e, a| {
            let Some(name) = a.first().cloned() else { return CommandResult::fail("usage: prefab_tool_save_as <name> [folder]") };
            let folder = a.get(1).cloned().unwrap_or_default();
            with_prefab(e, |p, e| p.save_as(e, &name, &folder))
        },
    );

    c.add(
        "prefab_tool_duplicate",
        "prefab_tool_duplicate <key> <name> [folder]",
        "a copy of a prefab as a new one of the projects",
        |e, a| {
            let (Some(key), Some(name)) = (a.first().cloned(), a.get(1).cloned()) else {
                return CommandResult::fail("usage: prefab_tool_duplicate <key> <name> [folder]");
            };
            let folder = a.get(2).cloned().unwrap_or_default();
            with_prefab(e, |p, e| p.duplicate(e, &key, &name, &folder))
        },
    );

    c.add(
        "prefab_tool_rename",
        "prefab_tool_rename <key> <name>",
        "rename a prefab of the projects (tiles' references keep the old name)",
        |e, a| {
            let (Some(key), Some(name)) = (a.first().cloned(), a.get(1).cloned()) else {
                return CommandResult::fail("usage: prefab_tool_rename <key> <name>");
            };
            with_prefab(e, |p, e| p.rename(e, &key, &name))
        },
    );

    c.add("prefab_tool_delete", "prefab_tool_delete <key>", "delete a prefab of the projects", |e, a| {
        let Some(key) = a.first().cloned() else { return CommandResult::fail("usage: prefab_tool_delete <key>") };
        with_prefab(e, |p, e| p.delete(e, &key))
    });

    c.add(
        "prefab_tool_stage",
        "prefab_tool_stage <cells> <ground height> <density 32|64|128>",
        "the stage's settings (the prefab opened again on a new stage)",
        |e, a| {
            let parsed = (|| {
                Some(StageSettings { cells: a.first()?.parse().ok()?, height: a.get(1)?.parse().ok()?, density: a.get(2)?.parse().ok()? })
            })();
            let Some(settings) = parsed else {
                return CommandResult::fail("usage: prefab_tool_stage <cells> <ground height> <density 32|64|128>");
            };
            with_prefab(e, |p, e| p.set_stage(e, settings))
        },
    );

    c.add("prefab_tool_outline", "prefab_tool_outline on|off", "the stage's outlines of the prefab's ground", |e, a| {
        let on = a.first().is_none_or(|v| v != "off");
        with_prefab(e, |p, _| {
            p.outline = on;
            Ok(format!("outlines {}", if on { "on" } else { "off" }))
        })
    });

    c.add(
        "prefab_tool_normalize",
        "prefab_tool_normalize on|off [feather]",
        "the stage's prefab normalizes the ground it stands on, with this feather",
        |e, a| {
            let on = a.first().is_none_or(|v| v != "off");
            let feather = a.get(1).and_then(|f| f.parse::<f64>().ok());
            with_prefab(e, |p, e| {
                let d = p.stage(e).ok_or("no prefab on the stage")?;
                let g = d.stage_group().ok_or("the stage has no prefab group")?;
                d.set_attribute(g, NORMALIZE_ATTR, if on { "true" } else { "false" });
                if let Some(f) = feather {
                    d.set_attribute(g, FEATHER_ATTR, &wce_tile::ted_scene::format_number(f.max(0.0)));
                }

                Ok(format!("normalize {}", if on { "on" } else { "off" }))
            })
        },
    );

    c.add(
        "prefab_tool_share",
        "prefab_tool_share <zip>",
        "write the stage's prefab (and the projects' prefabs it uses) into a zip to share",
        |e, a| {
            let Some(out) = a.first().map(PathBuf::from) else { return CommandResult::fail("usage: prefab_tool_share <zip>") };
            with_prefab(e, |p, e| p.share(e, Some(&out)))
        },
    );

    c.add(
        "prefab_tool_import_shared",
        "prefab_tool_import_shared <zip> [overwrite]",
        "import a shared prefab into the projects and open it on the stage; without overwrite, one that replaces files asks first",
        |e, a| {
            let Some(zip) = a.first().map(PathBuf::from) else {
                return CommandResult::fail("usage: prefab_tool_import_shared <zip> [overwrite]");
            };
            let overwrite = a.get(1).is_some_and(|w| w == "overwrite");
            with_prefab(e, |p, e| p.import_shared_from(e, &zip, overwrite))
        },
    );

    c.add("prefab_tool_close", "prefab_tool_close [discard]", "close the stage", |e, a| {
        let discard = a.first().is_some_and(|v| v == "discard");
        with_prefab(e, |p, e| p.close_stage(e, discard).map(|()| "stage closed".to_owned()))
    });
}

impl Tool for PrefabTool {
    fn id(&self) -> &str {
        PREFAB_TOOL_ID
    }

    fn project_folder(&self) -> &'static str {
        "assembly_kit/raw_data/art/prefabs"
    }

    fn title(&self) -> &str {
        "Prefab"
    }

    fn icon(&self) -> &str {
        icons::BOX
    }

    fn default_layout(&self, dockspace: gui::ImGuiID) {
        let (left, center) = gui::dock_builder_split(dockspace, gui::DIR_LEFT, 0.22);
        let (right, center) = gui::dock_builder_split(center, gui::DIR_RIGHT, 0.30);
        let (bottom, center) = gui::dock_builder_split(center, gui::DIR_DOWN, 0.18);
        gui::dock_builder_dock_window("Viewport", center);
        gui::dock_builder_dock_window("Prefabs", left);
        gui::dock_builder_dock_window("Create", left);
        gui::dock_builder_dock_window("Scene", left);
        gui::dock_builder_dock_window("Inspector", right);
        gui::dock_builder_dock_window("Assets", bottom);
        gui::dock_builder_dock_window("Log", bottom);
        gui::dock_builder_dock_window("History", bottom);
    }

    fn draw_panels(&mut self, e: &mut Editor) {
        self.draw_prefabs_panel(e);
        self.tile.draw_panels(e);
        self.draw_ask(e);
    }

    /// File > New prefab..., and Save prefab as... (the Prefabs panel's New, and what its Save as button was).
    fn file_menu(&mut self, e: &mut Editor, part: wce_editor::tool::FileMenu) {
        use wce_editor::tool::FileMenu;
        match part {
            FileMenu::Open => {
                if gui::menu_item("New prefab...", None, false, true) {
                    self.ask(e, Ask::New, String::new());
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("An empty prefab in the projects' art/prefabs, opened on the stage.");
                }
            }

            FileMenu::Save => {
                let key = self.open_key().map(str::to_owned);
                if gui::menu_item("Save prefab as...", None, false, key.is_some())
                    && let Some(key) = key
                {
                    self.ask(e, Ask::SaveAs, key);
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip("Saves the stage as a new prefab of the projects and opens it; the old one stays as its file has it.");
                }
            }

            _ => {}
        }
    }

    /// File > Revert > To saved: the prefab as its file has it, read again (File > Save saves the stage, File > Close document closes it).
    fn revert(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        self.open.is_some().then(|| self.revert(e))
    }

    fn reloads(&self, _: &Editor) -> bool {
        self.open.is_some()
    }

    /// File > Reload: the stage made again with the prefab read from its file (the editor asked about unsaved changes first).
    fn reload(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        let key = self.open_key()?.to_owned();
        self.rescan(e);
        Some(self.revert(e).map(|_| format!("{key} reloaded")))
    }

    fn viewport_modes(&mut self, e: &mut Editor) -> bool {
        self.tile.viewport_modes(e)
    }

    fn leave_mode(&mut self, e: &mut Editor) {
        self.tile.leave_mode(e);
    }

    fn can_centre_drag(&self, e: &Editor) -> bool {
        self.tile.can_centre_drag(e)
    }

    fn begin_centre_drag(&mut self, e: &mut Editor) -> bool {
        self.tile.begin_centre_drag(e)
    }

    fn duplicate_items(&mut self, e: &mut Editor, items: &[SourceRef]) -> Option<Vec<SourceRef>> {
        self.tile.duplicate_items(e, items)
    }

    fn edit_menu(&mut self, e: &mut Editor) {
        self.tile.edit_menu(e);
    }

    fn share_menu(&mut self, e: &mut Editor) -> bool {
        self.share_menu_items(e);
        true
    }

    fn export_menu(&mut self, e: &mut Editor) -> bool {
        if gui::menu_item("For Assembly Kit", None, false, self.open.is_some()) {
            let r = self.save_for_kit(e);
            self.report(e, r);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Writes the stage's prefab as TEd reads it (its .xml: references baked, props as models, no ground) into an Assembly Kit.",
            );
        }

        true
    }

    fn viewport_overlay(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        // Nothing on the stage (none opened yet, or the one there deleted): the tiles are hidden here, so the viewport would be only black.
        if self.open.is_none() {
            let dl = gui::window_draw_list();
            let lines = [
                (format!("{}  No prefab on the stage", icons::BOX), theme::text()),
                ("Double-click one in the Prefabs panel, or make one (File > New prefab...)".to_owned(), theme::dim()),
            ];
            let line = gui::text_line_height_with_spacing();
            let mut y = origin.y + (size.y - line * lines.len() as f32) * 0.5;
            for (text, colour) in lines {
                let w = gui::calc_text_size(&text).x;
                dl.text(gui::v2(origin.x + (size.x - w) * 0.5, y), theme::u32(colour), &text);
                y += line;
            }
        }

        self.tile.viewport_overlay(e, origin, size);
    }

    fn camera_chip(&mut self, e: &mut Editor) {
        self.tile.camera_chip(e);
    }

    fn snap_chip(&mut self, e: &mut Editor) {
        self.tile.snap_chip(e);
    }

    fn snapping(&mut self, e: &mut Editor) -> Option<String> {
        self.tile.snapping(e)
    }

    fn inspect(&mut self, e: &mut Editor, ins: &mut dyn wce_editor_core::inspector::Inspector) -> bool {
        self.tile.inspect(e, ins)
    }

    /// The prefab's settings under its group, the stage's under the root.
    fn inspect_below(&mut self, e: &mut Editor) {
        let Some(id) = self.open.as_ref().map(|o| o.doc) else { return self.tile.inspect_below(e) };
        let sel = e.selection.items();
        let one = (sel.len() == 1 && sel[0].doc == id).then(|| wce_tile_editor::tile_document::elem_of(sel[0].item)).flatten();
        let what = one.and_then(|el| {
            let d = e.docs.find_as::<TileDocument>(id)?;
            if Some(el) == d.stage_group() { Some(true) } else { (d.tile().tscene().type_of(el) == "SCENE_GRAPH").then_some(false) }
        });

        match what {
            Some(true) => {
                gui::separator();
                self.draw_properties(e);
            }

            Some(false) => {
                gui::separator();
                self.draw_stage_settings(e);
            }

            None => {}
        }

        self.tile.inspect_below(e);
    }

    fn unsaved_work(&self) -> Vec<String> {
        self.tile.unsaved_work()
    }

    fn viewport_input(&mut self, e: &mut Editor, event: &ViewportEvent) -> bool {
        self.tile.viewport_input(e, event)
    }

    fn claims_left_button(&self, e: &Editor) -> bool {
        self.tile.claims_left_button(e)
    }

    fn open_gesture(&self) -> Option<&'static str> {
        self.tile.open_gesture()
    }

    fn tool_gizmo(&self, e: &Editor, dragging: bool) -> Option<wce_foundation::math::Float4x4> {
        self.tile.tool_gizmo(e, dragging)
    }

    fn tool_gizmo_moved(&mut self, e: &mut Editor, frame: &wce_foundation::math::Float4x4) {
        self.tile.tool_gizmo_moved(e, frame);
    }

    fn left_drag_selects(&self, e: &Editor) -> bool {
        self.tile.left_drag_selects(e)
    }

    fn box_drag(&mut self, e: &mut Editor, from: (i32, i32), to: (i32, i32), done: bool) {
        self.tile.box_drag(e, from, to, done);
    }

    fn snap_gizmo_move(&self, e: &Editor, item: SourceRef, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        self.tile.snap_gizmo_move(e, item, from, to)
    }

    fn snap_gizmo_rotate(
        &self,
        e: &Editor,
        item: SourceRef,
        frame: &wce_foundation::math::Float4x4,
        moved: wce_foundation::math::Float4x4,
    ) -> wce_foundation::math::Float4x4 {
        self.tile.snap_gizmo_rotate(e, item, frame, moved)
    }

    fn register_commands(&self, commands: &mut CommandRegistry<Editor>) {
        register(commands);
    }

    fn lights_scene(&self) -> bool {
        self.tile.lights_scene()
    }

    fn update(&mut self, e: &mut Editor) {
        // A stage closed elsewhere (the Documents panel) is gone.
        if let Some(open) = &self.open
            && e.docs.find(open.doc).is_none()
        {
            self.open = None;
        }

        self.after_save(e);

        // A shared prefab imported after the prompt's answer opens on the stage.
        match self.open_imported(e) {
            Some(Ok(msg)) => e.status(&msg, false),
            Some(Err(why)) => e.status(&format!("the imported prefab did not open: {why}"), true),
            None => {}
        }

        self.tile.update(e);
        self.update_outline(e);
    }

    fn game_files_changed(&mut self, e: &mut Editor, paths: &[String]) {
        self.tile.game_files_changed(e, paths);
    }

    fn import_use(&self, e: &Editor, asset: &ImportedAsset) -> Option<&'static str> {
        self.tile.import_use(e, asset)
    }

    fn use_import(&mut self, e: &mut Editor, asset: &ImportedAsset, ray: Option<(Float3, Float3)>) -> Result<String, String> {
        self.tile.use_import(e, asset, ray)
    }

    fn drop_hint(&self, e: &Editor) -> Option<&'static str> {
        self.tile.drop_hint(e)
    }

    fn game_changed(&mut self, e: &mut Editor) {
        let _ = self.close_stage(e, true);
        self.tile.game_changed(e);
    }

    fn activated(&mut self, e: &mut Editor) {
        self.show_stage(e);
        self.tile.activated(e);
    }

    fn settings_applied(&mut self, e: &mut Editor) {
        self.tile.settings_applied(e);
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl TileTool {
    /// The Tile tool activated: the tiles the Prefab tool hid show again, its stage does not.
    pub(crate) fn show_tiles(e: &mut Editor) {
        let hidden = e.with_tool::<PrefabTool, _>(|p, _| std::mem::take(&mut p.hidden)).unwrap_or_default();
        for id in e.docs.order().to_vec() {
            if e.docs.tool_of(id) == PREFAB_TOOL_ID {
                e.docs.set_visible(&mut e.scene, id, false);
            } else if hidden.contains(&id) {
                e.docs.set_visible(&mut e.scene, id, true);
            }
        }
    }
}

/// A prefab's right-click menu (the list's rows and the grid's cells): Open, Duplicate..., and for the projects' prefabs Rename... and
/// Delete...; what was picked goes into `open` / `ask_now`.
fn prefab_menu(p: &prefabs::PrefabEntry, ours: bool, open: &mut Option<String>, ask_now: &mut Option<(Ask, String)>) {
    if gui::begin_popup_context_item(&format!("##ctx{}/{}", p.folder, p.key)) {
        if gui::menu_item("Open", None, false, true) {
            *open = Some(p.key.clone());
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Opens the prefab on the stage.");
        }

        if gui::menu_item("Duplicate...", None, false, true) {
            *ask_now = Some((Ask::Duplicate, p.key.clone()));
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Copies the prefab as a new one of the projects, under a name you give.");
        }

        if gui::menu_item("Rename...", None, false, ours) {
            *ask_now = Some((Ask::Rename, p.key.clone()));
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Renames the projects' prefab; tiles' references to the old name are not changed. Only the projects' prefabs.",
            );
        }

        if gui::menu_item("Delete...", None, false, ours) {
            *ask_now = Some((Ask::Delete, p.key.clone()));
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Deletes the projects' prefab file, after asking. Only the projects' prefabs.");
        }

        gui::end_popup();
    }
}

/// The side of a picture in the Prefabs panel's grid (points), as the Create panel's.
const GRID_SIDE: f32 = 96.0;

/// The tooltip's last line for the prefab on the stage: where its settings are.
const ON_STAGE_TIP: &str = "\nOn the stage: its settings are in the Inspector (select its group for its ground, the root for the stage's)";

/// A prefab's cell in the grid: its thumbnail (its icon until there is one) over its name (green for the projects'), lit while it is on
/// the stage. True on a double click (open it).
fn prefab_cell(p: &prefabs::PrefabEntry, ours: bool, on: bool, img: Option<wce_editor::images::ImageRef>) -> bool {
    let line = gui::text_line_height_with_spacing();
    let at = gui::cursor_screen_pos();
    let id = format!("##cell{}/{}", p.folder, p.key);
    let picked = gui::selectable_sized(&id, on, gui::SELECTABLE_ALLOW_DOUBLE_CLICK, gui::v2(GRID_SIDE, GRID_SIDE + line))
        && gui::is_mouse_double_clicked(0);
    let hovered = gui::is_item_hovered();
    let dl = gui::window_draw_list();
    let (lo, hi) = (gui::v2(at.x + 2.0, at.y + 2.0), gui::v2(at.x + GRID_SIDE - 2.0, at.y + GRID_SIDE - 2.0));
    match img {
        Some(img) => dl.image(img.id, lo, hi, gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), 0xFFFF_FFFF),
        None => {
            dl.rect_filled(lo, hi, crate::create_panel::style_u32(gui::COL_FRAME_BG), 4.0);
            let icon = if ours { PROJECT_PREFAB_ICON } else { icons::COMPONENT };
            let size = gui::calc_text_size(icon);
            dl.text(
                gui::v2(at.x + (GRID_SIDE - size.x) * 0.5, at.y + (GRID_SIDE - size.y) * 0.5),
                crate::create_panel::style_u32(gui::COL_TEXT_DISABLED),
                icon,
            );
        }
    }

    // The name, cut to the cell.
    let mut name = p.key.clone();
    while name.chars().count() > 3 && gui::calc_text_size(&name).x > GRID_SIDE - 4.0 {
        name.pop();
        name.pop();
        name.push('\u{2026}');
    }

    let colour = if ours { theme::palette().success } else { theme::text() };
    dl.text(gui::v2(at.x + 2.0, at.y + GRID_SIDE), theme::u32(colour), &name);
    if hovered {
        let from = if ours { PROJECT_PREFAB_TIP } else { "A prefab of an Assembly Kit (TEd's): a save makes the projects' copy." };
        let here = if on { ON_STAGE_TIP } else { "" };
        gui::set_tooltip(&format!("{}\n{}\n{from}\nDouble-click: open it on the stage; right click: more{here}", p.key, p.path.display()));
    }

    picked
}
