//! The Weather definitions panel: `weather/weather_definitions.xml`, the game's only one (docs/re/particles.md, "Weather definition type
//! and ranges"), as a table with a row per definition, edited in place. The panel holds the file itself, so the tool's document stays the
//! environment being edited: it has its own Save, Undo and Redo; its unsaved edits play live in the precipitation (a particle override),
//! are listed by the quit prompt and are autosaved. Rename rewrites every environment and lighting file that names the definition, after a
//! dialog listing them; Delete warns with the files that use it; `none` keeps its name and stays.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled, theme};
use wce_editor_core::autosave::AutosaveMeta;
use wce_editor_core::document::{Document, SaveTarget};
use wce_formats::env_value::parse_value;
use wce_formats::xml_doc::{XmlDoc, encode_entities};
use wce_vfs::{Vfs, normalize};
use wce_weather::definitions::{self as defs, COLUMNS, Column, ColumnKind, TYPES};
use wce_weather::xml_file_document::{Op, Source, XmlFileDocument};

/// The panel's window title.
pub const WINDOW: &str = "Weather definitions";

/// The autosave copies of the file (the same kind a document of it had, so older copies come back here too).
pub const AUTOSAVE_KIND: &str = "weather_definitions";
const AUTOSAVE_FILE: &str = "weather_definitions.xml";

/// The files a dialog lists before "and N more".
const LISTED: usize = 12;

const RENAME_TITLE: &str = "Rename weather definition";
const DELETE_TITLE: &str = "Delete weather definition";

/// The files of the game (in-pack paths) that name a definition, and those that could not be read.
#[derive(Clone, Debug, Default)]
pub struct Users {
    pub files: Vec<String>,
    pub unreadable: Vec<String>,
}

/// The environment and lighting files that name `name` (`WEATHER@definition_name`, `WEATHER_DEFINITION_REF@definition_name`), as the
/// mounted files have them (the project's copies first).
pub fn files_naming(vfs: &Vfs, name: &str) -> Users {
    let needles = [name.as_bytes().to_vec(), encode_entities(name.as_bytes(), b'\''), encode_entities(name.as_bytes(), b'"')];
    let has = |bytes: &[u8]| needles.iter().any(|n| !n.is_empty() && bytes.windows(n.len()).any(|w| w == n.as_slice()));
    let mut out = Users::default();
    // `.environment_group`: Warhammer III's, several environments in one file.
    for ext in [".environment", ".environment_group", ".lighting"] {
        for path in vfs.list("", ext) {
            let bytes = match vfs.read(path) {
                Ok(b) => b,
                Err(_) => {
                    out.unreadable.push(path.to_owned());
                    continue;
                }
            };

            if !has(&bytes) {
                continue;
            }

            match XmlDoc::parse(bytes) {
                Ok(x) if !defs::references(&x, name).is_empty() => out.files.push(path.to_owned()),
                Ok(_) => {}
                Err(_) => out.unreadable.push(path.to_owned()),
            }
        }
    }

    out.files.sort();
    out
}

/// An open dialog.
#[derive(Clone, Debug)]
enum Dialog {
    Rename { elem: usize, old: String, new: String },
    Delete { elem: usize, name: String },
}

/// The search for the files that name a definition, on a thread.
struct Scan {
    name: String,
    rx: Option<Receiver<Users>>,

    /// Once found: the files as the packs have them, then corrected by the open documents (their unsaved edits).
    users: Option<Users>,

    /// The files among them open in a document (edited there by a rename, not written).
    open: Vec<String>,
}

#[derive(Default)]
pub struct DefinitionsPanel {
    pub open: bool,
    doc: Option<XmlFileDocument>,
    loaded: bool,
    error: String,

    /// The selected definition (its element).
    selected: Option<usize>,
    filter: String,

    /// The names of the `vfx/*.xml` effects (listed once).
    vfx: Option<Vec<String>>,
    vfx_search: String,

    gesture: u64,
    dialog: Option<Dialog>,
    open_dialog: bool,
    scan: Option<Scan>,
    message: String,

    /// The history version laid over the particle system's reads (None: nothing laid).
    overridden: Option<u64>,

    /// The history version of the last autosave copy.
    autosaved: Option<u64>,

    /// Bring the window to the front at its next draw.
    focus: bool,

    /// A structural edit asked for while the table was drawn.
    pending: Option<(Op, usize)>,
}

impl DefinitionsPanel {
    /// Opens the panel, in front.
    pub fn show(&mut self) {
        self.open = true;
        self.focus = true;
    }

    /// Reads the file the game uses (the project's copy before the packs).
    fn load(&mut self, e: &Editor) {
        self.loaded = true;
        self.doc = None;
        self.selected = None;
        self.vfx = None;
        let loaded = (|| -> Result<XmlFileDocument, String> {
            let vfs = e.vfs().ok_or("the game packs are not mounted")?;
            let owner = vfs.owner(defs::PATH).ok_or_else(|| format!("{} is in no pack", defs::PATH))?;
            let bytes = vfs.read(defs::PATH).map_err(|err| err.to_string())?;
            let pack = &vfs.packs()[owner];
            let label = if e.loose_copy(defs::PATH).is_some() { "project".to_owned() } else { pack.name.clone() };
            let source = Source { vfs_path: defs::PATH.to_owned(), disk: pack.path.clone(), label };
            XmlFileDocument::new(source, bytes, e.loose_dir())
        })();
        match loaded {
            Ok(doc) => {
                self.doc = Some(doc);
                self.error.clear();
            }

            Err(err) => self.error = err,
        }
    }

    /// Reads the file if it was not read yet; true when it is loaded.
    pub fn ensure_loaded(&mut self, e: &Editor) -> bool {
        if !self.loaded && e.vfs().is_some() {
            self.load(e);
        }

        self.doc.is_some()
    }

    /// The names defined, unsaved edits included (empty before the file is read).
    pub fn names(&self) -> Vec<String> {
        self.doc.as_ref().map(|d| defs::names(d.xml())).unwrap_or_default()
    }

    pub fn modified(&self) -> bool {
        self.doc.as_ref().is_some_and(Document::modified)
    }

    /// The file as the panel has it now (unsaved edits included).
    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.doc.as_ref().map(|d| d.xml().save())
    }

    /// What the quit prompt lists as lost.
    pub fn unsaved_work(&self) -> Vec<String> {
        if self.modified() { vec![format!("Weather definitions ({}), not saved", defs::PATH)] } else { vec![] }
    }

    /// Autosave: the edited file as a copy of the project's (where Save writes it), and whether it changed since its last copy.
    pub fn autosave_work(&self) -> Option<(AutosaveMeta, bool)> {
        let d = self.doc.as_ref().filter(|d| d.modified())?;
        let meta = AutosaveMeta {
            kind: AUTOSAVE_KIND.to_owned(),
            title: "Weather definitions".to_owned(),
            target: d.default_save_path(),
            open: defs::PATH.to_owned(),
            from_packs: true,
            inner: AUTOSAVE_FILE.to_owned(),
            ..Default::default()
        };
        Some((meta, self.autosaved != Some(d.history().version())))
    }

    /// Writes the autosave copy into `dir`.
    ///
    /// # Errors
    ///
    /// The file is not loaded, or the copy can't be written.
    pub fn write_autosave(&mut self, dir: &Path) -> Result<(), String> {
        let d = self.doc.as_ref().ok_or("the weather definitions are not loaded")?;
        let to = dir.join(AUTOSAVE_FILE);
        std::fs::write(&to, d.xml().save()).map_err(|err| format!("cannot write {}: {err}", to.display()))?;
        self.autosaved = Some(d.history().version());
        Ok(())
    }

    /// An autosave copy taken back: its text over the file as read, one undoable edit, unsaved; the panel opens on it.
    ///
    /// # Errors
    ///
    /// The file can't be read, or the copy is not XML.
    pub fn restore(&mut self, e: &Editor, file: &Path) -> Result<(), String> {
        let bytes = std::fs::read(file).map_err(|err| format!("{}: {err}", file.display()))?;
        if !self.ensure_loaded(e) {
            return Err(format!("cannot read {}: {}", defs::PATH, self.error));
        }

        self.doc.as_mut().expect("loaded").restore_from(bytes)?;
        self.show();
        Ok(())
    }

    /// Saves the file into the project.
    ///
    /// # Errors
    ///
    /// Not loaded, or the write failed.
    pub fn save(&mut self, e: &mut Editor) -> Result<String, String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        d.save(&SaveTarget::default())?;
        let to = d.default_save_path();
        e.loose_changed(defs::PATH);
        Ok(format!("Saved {}", to.display()))
    }

    /// Once a frame: unsaved edits laid over what the particle system reads (the precipitation plays them), the file search taken in.
    pub fn update(&mut self, e: &mut Editor) {
        let want = self.doc.as_ref().filter(|d| d.modified()).map(|d| d.history().version());
        if want != self.overridden {
            let bytes = want.and_then(|v| self.bytes().map(|b| (v, b)));
            e.set_particle_override(defs::PATH, bytes);
            self.overridden = want;
        }

        self.take_scan(e);
    }

    // ---- the search for the files naming a definition

    /// Starts looking for the files that name `name` (on a thread: the game has about a thousand).
    fn start_scan(&mut self, e: &Editor, name: &str) {
        let Some(vfs) = e.vfs().cloned() else {
            self.scan = Some(Scan { name: name.to_owned(), rx: None, users: Some(Users::default()), open: vec![] });
            return;
        };

        let (tx, rx) = channel();
        let wanted = name.to_owned();
        std::thread::spawn(move || {
            // The mounted files are let go before the answer: a rename refreshes them right after.
            let users = {
                let vfs: Arc<Vfs> = vfs;
                files_naming(&vfs, &wanted)
            };
            let _ = tx.send(users);
        });
        self.scan = Some(Scan { name: name.to_owned(), rx: Some(rx), users: None, open: vec![] });
    }

    /// The search's answer, once it is in.
    fn take_scan(&mut self, e: &Editor) {
        let Some(scan) = self.scan.as_mut() else { return };
        let Some(users) = scan.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        scan.rx = None;
        let (users, open) = with_open_documents(e, &scan.name, users);
        scan.users = Some(users);
        scan.open = open;
    }

    /// The files found for `name`, once the search is done.
    fn users_of(&self, name: &str) -> Option<(&Users, &[String])> {
        let scan = self.scan.as_ref().filter(|s| s.name == name)?;
        Some((scan.users.as_ref()?, &scan.open))
    }

    // ---- edits

    /// Renames the definition `elem` from `old` to `new`. With files naming it, the definitions file is saved and every one of them gets
    /// the new name at once: written into the project, or edited in its document when it is open. Not undoable then.
    ///
    /// # Errors
    ///
    /// The name can't be taken, or the definitions file could not be saved (nothing else is written then).
    pub fn rename(&mut self, e: &mut Editor, elem: usize, old: &str, new: &str, users: &Users) -> Result<String, String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        if d.xml().get(elem, "name").as_deref() != Some(old) {
            return Err(format!("'{old}' is not that definition any more"));
        }

        if let Some(problem) = defs::name_problem(d.xml(), elem, new) {
            return Err(problem);
        }

        if old == new {
            return Ok("The name is unchanged.".to_owned());
        }

        let a = d.xml().find_attr(elem, "name").ok_or("the definition has no name attribute")?;
        let quote = d.xml().elements()[elem].attrs[a].quote;
        d.set_attr(elem, a, encode_entities(new.as_bytes(), quote), 0);
        if users.files.is_empty() {
            return Ok(format!("Renamed '{old}' to '{new}' (no file names it; Save writes it)."));
        }

        if let Err(err) = self.save(e) {
            // Nothing written: the rename stays an unsaved, undoable edit.
            return Err(format!("{err}; no file was changed"));
        }

        let vfs = e.vfs().cloned().ok_or("the game packs are not mounted")?;
        let (mut written, mut edited, mut failed) = (vec![], 0usize, vec![]);
        for file in &users.files {
            let key = normalize(file);
            let open = e.docs.order().iter().copied().find(|&id| {
                e.docs.find_as::<XmlFileDocument>(id).is_some_and(|d| d.is_environment() && normalize(&d.source().vfs_path) == key)
            });

            if let Some(id) = open {
                let d = e.docs.find_as_mut::<XmlFileDocument>(id).expect("found above");
                let places = defs::references(d.xml(), old);
                for &(el, at) in &places {
                    let quote = d.xml().elements()[el].attrs[at].quote;
                    d.set_attr(el, at, encode_entities(new.as_bytes(), quote), 0);
                }

                if places.len() > 1 {
                    d.join_last(places.len(), &format!("Rename definition '{old}' to '{new}'"));
                }

                edited += 1;
                continue;
            }

            let result = vfs.read(&key).map_err(|err| err.to_string()).and_then(|b| XmlDoc::parse(b).map_err(|err| err.to_string()));
            let mut x = match result {
                Ok(x) => x,
                Err(err) => {
                    failed.push(format!("{file}: {err}"));
                    continue;
                }
            };

            if defs::rename_references(&mut x, old, new) == 0 {
                continue;
            }

            let to = e.loose_path(&key);
            if let Some(parent) = to.parent() {
                let _ = std::fs::create_dir_all(parent);
            }

            match wce_foundation::files::write_replacing(&to, x.save()) {
                Ok(()) => written.push(key),
                Err(err) => failed.push(format!("{}: {err}", to.display())),
            }
        }

        drop(vfs);
        e.loose_changed_all(&written);
        let mut msg =
            format!("Renamed '{old}' to '{new}': weather_definitions.xml saved, {} file(s) written into the project", written.len());
        if edited > 0 {
            msg += &format!(", {edited} open document(s) edited (not saved yet)");
        }

        if !failed.is_empty() {
            msg += &format!("; {} failed: {}", failed.len(), failed.join("; "));
        }

        Ok(msg)
    }

    /// Deletes the definition `elem` (undoable until saved).
    ///
    /// # Errors
    ///
    /// `none`, or the edit failed.
    pub fn delete(&mut self, elem: usize) -> Result<String, String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        let name = d.xml().get(elem, "name").unwrap_or_default();
        if name == defs::NONE {
            return Err(format!("'{}' is the definition the game takes when an environment names none: it stays.", defs::NONE));
        }

        d.structural(Op::Remove, elem, 0, "", "")?;
        self.selected = None;
        Ok(format!("Deleted '{name}' (Undo brings it back until the file is saved)."))
    }

    /// Adds a definition after the others, every attribute at `none`'s values; returns its element.
    ///
    /// # Errors
    ///
    /// The file has no group to add to.
    pub fn add(&mut self) -> Result<usize, String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        let group = defs::group(d.xml()).ok_or("the file has no WEATHER_DEFINITION_GROUP")?;
        let name = defs::free_name(d.xml(), "new definition");
        let elem = d.add_child_text(group, defs::new_definition_text(&name).as_bytes(), &format!("Add definition '{name}'"))?;
        self.selected = Some(elem);
        Ok(elem)
    }

    /// A copy of the definition `elem` after it, named `<name> copy`; returns the copy's element.
    ///
    /// # Errors
    ///
    /// The edit failed.
    pub fn duplicate(&mut self, elem: usize) -> Result<usize, String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        let name = d.xml().get(elem, "name").unwrap_or_default();
        let copy = d.structural(Op::Duplicate, elem, 0, "", "")?.ok_or("nothing duplicated")?;
        let new = defs::free_name(d.xml(), &format!("{name} copy"));
        if let Some(a) = d.xml().find_attr(copy, "name") {
            let quote = d.xml().elements()[copy].attrs[a].quote;
            d.set_attr(copy, a, encode_entities(new.as_bytes(), quote), 0);
            d.join_last(2, &format!("Duplicate definition '{name}'"));
        }

        self.selected = Some(copy);
        Ok(copy)
    }

    /// Sets an attribute of the definition `elem` as typed, in the number style of the value it replaces; a missing one is added.
    ///
    /// # Errors
    ///
    /// The attribute could not be added.
    pub fn set(&mut self, elem: usize, attr: &str, value: &str, gesture: u64) -> Result<(), String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        d.set_named(elem, attr, value, gesture)
    }

    /// Takes an attribute away (an effect set to none).
    ///
    /// # Errors
    ///
    /// The edit failed.
    pub fn remove_attr(&mut self, elem: usize, attr: &str) -> Result<(), String> {
        let d = self.doc.as_mut().ok_or("the weather definitions are not loaded")?;
        match d.xml().find_attr(elem, attr) {
            Some(a) => d.structural(Op::RemoveAttr, elem, a, "", "").map(|_| ()),
            None => Ok(()),
        }
    }

    /// The definition of a name.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.doc.as_ref().and_then(|d| defs::find(d.xml(), name))
    }

    /// Reads the file again from the project or the packs (unsaved edits are dropped).
    pub fn reload(&mut self, e: &Editor) {
        self.loaded = false;
        self.ensure_loaded(e);
    }

    pub fn undo(&mut self) -> bool {
        self.doc.as_mut().is_some_and(|d| d.history_mut().undo())
    }

    pub fn redo(&mut self) -> bool {
        self.doc.as_mut().is_some_and(|d| d.history_mut().redo())
    }

    // ---- drawing

    pub fn draw(&mut self, e: &mut Editor) {
        if !self.open {
            return;
        }

        if std::mem::take(&mut self.focus) {
            gui::set_next_window_focus();
        }

        gui::set_next_window_size(gui::v2(1100.0, 420.0), gui::COND_FIRST_USE_EVER);
        if !gui::begin(WINDOW, Some(&mut self.open), 0) {
            gui::end();
            return;
        }

        if !self.ensure_loaded(e) {
            let why = if e.vfs().is_none() { "The game packs are not mounted. Check the status line." } else { self.error.as_str() };
            gui::text_colored(theme::error(), &format!("Cannot read {}: {why}", defs::PATH));
            let retry = format!("{}  Retry", icons::REFRESH_CW);
            if styled::wide_button(&retry, gui::button_width(&retry), true, "Reads the file again.") {
                self.loaded = false;
            }

            gui::end();
            return;
        }

        self.draw_bar(e);
        self.draw_table(e);
        self.apply_pending();
        self.draw_dialogs(e);
        gui::end();
    }

    fn draw_bar(&mut self, e: &mut Editor) {
        let Some(d) = self.doc.as_ref() else { return };
        let (label, modified, can_undo, can_redo) =
            (d.source().label.clone(), d.modified(), d.history().can_undo(), d.history().can_redo());
        let save_to = d.default_save_path();
        gui::align_text_to_frame_padding();
        gui::text_colored(theme::dim(), &format!("{}  [{label}]", defs::PATH));
        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The game's only weather definitions file (the engine loads this path, a mod's copy replaces the game's). The panel \
                 edits the project's copy when there is one, else the packs'.",
            );
        }

        gui::same_line();
        let save = format!("{}  Save", icons::SAVE);
        if styled::wide_button(
            &save,
            gui::button_width(&save),
            modified,
            &format!("Writes the file into the project:\n{}", save_to.display()),
        ) {
            self.message = self.save(e).unwrap_or_else(|err| err);
        }

        gui::same_line();
        if styled::icon_button_enabled(icons::UNDO_2, "wd_undo", can_undo, "Undo (this panel's edits)") {
            self.undo();
        }

        gui::same_line();
        if styled::icon_button_enabled(icons::REDO_2, "wd_redo", can_redo, "Redo (this panel's edits)") {
            self.redo();
        }

        gui::same_line();
        let reload = format!("{}  Reload", icons::REFRESH_CW);
        let reload_tip = if modified {
            "Reads the file again from the project or the packs: the unsaved edits are dropped."
        } else {
            "Reads the file again from the project or the packs."
        };
        if styled::wide_button(&reload, gui::button_width(&reload), true, reload_tip) {
            self.reload(e);
            self.message = "Read again.".to_owned();
            return;
        }

        gui::same_line();
        let add = format!("{}  Add", icons::PLUS);
        if styled::wide_button(&add, gui::button_width(&add), true, "Adds a definition after the others: no wind, no effect, type WT_NONE.")
        {
            match self.add() {
                Ok(_) => self.message = "Added a definition: rename it (double-click its name).".to_owned(),
                Err(err) => self.message = err,
            }
        }

        gui::same_line();
        gui::set_next_item_width(220.0);
        gui::input_text("##wd_filter", Some(&format!("{}  Filter names…", icons::SEARCH)), &mut self.filter, 128, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip("Shows only the definitions whose names contain this.");
        }

        gui::same_line();
        gui::align_text_to_frame_padding();
        if modified {
            gui::text_colored(theme::modified(), &format!("{}  Edited, not saved", icons::PENCIL));
        } else {
            gui::text_disabled(&format!("{}  No changes", icons::CHECK));
        }

        // Its engine is another: the effects, ranges and defaults were read in Attila's.
        if !e.game().features.rendering {
            gui::text_disabled(&format!("The tooltips and ranges are Attila's: not checked in {}.", e.game().display_name));
        }

        if !self.message.is_empty() {
            gui::push_text_wrap_pos(0.0);
            gui::text_colored(theme::dim(), &self.message);
            gui::pop_text_wrap_pos();
        }
    }

    /// The effect names, listed once from the mounted `vfx/` folder.
    fn effects(&mut self, e: &Editor) -> Vec<String> {
        if self.vfx.is_none() {
            let list = e.vfs().map(|vfs| {
                vfs.list("vfx/", ".xml")
                    .into_iter()
                    .filter_map(|p| p.strip_prefix("vfx/").and_then(|p| p.strip_suffix(".xml")).map(str::to_owned))
                    .collect::<Vec<_>>()
            });
            self.vfx = Some(list.unwrap_or_default());
        }

        self.vfx.clone().unwrap_or_default()
    }

    fn draw_table(&mut self, e: &mut Editor) {
        let effects = self.effects(e);
        let Some(mut doc) = self.doc.take() else { return };
        let flags = gui::TABLE_ROW_BG | gui::TABLE_BORDERS | gui::TABLE_SCROLL_Y | gui::TABLE_SCROLL_X | gui::TABLE_RESIZABLE;
        if gui::begin_table("wd_table", COLUMNS.len() as i32, flags | gui::TABLE_SIZING_FIXED_FIT, gui::v2(0.0, 0.0)) {
            gui::table_setup_scroll_freeze(1, 1);
            for c in &COLUMNS {
                let width = match c.kind {
                    ColumnKind::Name => 170.0,
                    ColumnKind::Type => 100.0,
                    ColumnKind::Vfx => 210.0,
                    ColumnKind::Int { .. } => 70.0,
                    ColumnKind::Float { .. } => 95.0,
                };
                gui::table_setup_column(c.label, gui::COLUMN_WIDTH_FIXED, width);
            }

            let headers = COLUMNS.iter().map(|c| (c.label, header_tip(c))).collect::<Vec<_>>();
            let headers = headers.iter().map(|(l, t)| (*l, t.as_str())).collect::<Vec<_>>();
            gui::table_headers_row_tips(&headers);
            for elem in defs::definitions(doc.xml()) {
                let name = doc.xml().get(elem, "name").unwrap_or_default();
                if !self.filter.is_empty() && !name.to_lowercase().contains(&self.filter.to_lowercase()) {
                    continue;
                }

                gui::push_id_int(elem as i32);
                gui::table_next_row();
                for (k, c) in COLUMNS.iter().enumerate() {
                    gui::table_set_column_index(k as i32);
                    gui::push_id(c.attr);
                    self.draw_cell(&mut doc, elem, &name, c, &effects);
                    gui::pop_id();
                }

                gui::pop_id();
            }

            gui::end_table();
        }

        self.doc = Some(doc);
    }

    fn draw_cell(&mut self, doc: &mut XmlFileDocument, elem: usize, name: &str, c: &Column, effects: &[String]) {
        let raw = doc.xml().get(elem, c.attr);
        let present = raw.is_some();
        match c.kind {
            ColumnKind::Name => self.draw_name(elem, name),
            ColumnKind::Type => {
                let current = raw.unwrap_or_else(|| TYPES[0].0.to_owned());
                let known = TYPES.iter().any(|(t, _)| *t == current);
                gui::set_next_item_width(-f32::MIN_POSITIVE);
                if !known {
                    gui::push_style_color(gui::COL_FRAME_BG, theme::v4(theme::palette().error_bg));
                }

                let open = gui::begin_combo("##type", &current);
                if !known {
                    gui::pop_style_color(1);
                    if gui::is_item_hovered() {
                        gui::set_tooltip(&format!("'{current}' is no value the engine takes (WT_NONE, WT_RAIN, WT_SNOW, WT_DUST)."));
                    }
                }

                if open {
                    for (t, tip) in TYPES {
                        if gui::selectable(t, t == current, 0)
                            && let Err(err) = doc.set_named(elem, c.attr, t, 0)
                        {
                            self.message = err;
                        }

                        if gui::is_item_hovered() {
                            gui::set_tooltip(tip);
                        }
                    }

                    gui::end_combo();
                }
            }

            ColumnKind::Int { lo, hi } => {
                let mut v = raw.as_deref().map(parse_value).map_or(c.default as i64, |v| v.f.first().map_or(v.i, |f| *f as i64));
                let before = v;
                dim_if(!present, || {
                    gui::set_next_item_width(-f32::MIN_POSITIVE);
                    gui::drag_i64("##v", &mut v, 0.05);
                });
                self.track_gesture(doc);
                v = v.clamp(lo, hi);
                if v != before {
                    let g = self.gesture;
                    if let Err(err) = doc.set_named(elem, c.attr, &v.to_string(), g) {
                        self.message = err;
                    }
                }
            }

            ColumnKind::Float { lo, hi } => {
                let mut v = raw.as_deref().map(parse_value).and_then(|v| v.f.first().copied()).unwrap_or(c.default);
                let before = v;
                let speed = (v.abs() * 0.005).max(0.001);
                dim_if(!present, || {
                    gui::set_next_item_width(-f32::MIN_POSITIVE);
                    gui::drag_float("##v", &mut v, speed, lo, hi.unwrap_or(f32::MAX), "%.6g");
                });
                self.track_gesture(doc);
                v = v.max(lo).min(hi.unwrap_or(f32::MAX));
                if v != before {
                    let g = self.gesture;
                    if let Err(err) = doc.set_named(elem, c.attr, &format!("{v}"), g) {
                        self.message = err;
                    }
                }
            }

            ColumnKind::Vfx => {
                let current = raw.unwrap_or_default();
                if let Some(picked) = self.vfx_combo(&current, effects) {
                    let result = if picked.is_empty() {
                        match doc.xml().find_attr(elem, c.attr) {
                            Some(a) => doc.structural(Op::RemoveAttr, elem, a, "", "").map(|_| ()),
                            None => Ok(()),
                        }
                    } else {
                        doc.set_named(elem, c.attr, &picked, 0)
                    };

                    if let Err(err) = result {
                        self.message = err;
                    }
                }
            }
        }

        if !present && !matches!(c.kind, ColumnKind::Name | ColumnKind::Vfx) && gui::is_item_hovered() {
            gui::set_tooltip(&format!("Not in the file: the engine takes {} (editing it adds @{}).", default_text(c), c.attr));
        }
    }

    /// A drag or a typing run is one undo entry.
    fn track_gesture(&mut self, doc: &mut XmlFileDocument) {
        if gui::is_item_activated() {
            self.gesture += 1;
        }

        if gui::is_item_deactivated() {
            doc.history_mut().break_merge();
        }
    }

    fn draw_name(&mut self, elem: usize, name: &str) {
        let is_none = name == defs::NONE;
        let selected = self.selected == Some(elem);
        // Level with the combo boxes and fields of the row.
        gui::align_text_to_frame_padding();
        if gui::selectable(name, selected, gui::SELECTABLE_ALLOW_DOUBLE_CLICK) {
            self.selected = Some(elem);
            if gui::is_mouse_double_clicked(0) && !is_none {
                self.ask_rename(elem, name);
            }
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(if is_none {
                "'none': the definition the game takes when an environment names none. It keeps its name and can't be deleted."
            } else {
                "Double-click to rename it (in every file that names it); right-click for more."
            });
        }

        if gui::begin_popup_context_item("wd_row") {
            gui::text_disabled(name);
            gui::separator();
            if gui::menu_item(&format!("{}  Rename…", icons::SQUARE_PEN), None, false, !is_none) {
                self.ask_rename(elem, name);
            }

            if gui::menu_item(&format!("{}  Duplicate", icons::COPY), None, false, true) {
                self.pending = Some((Op::Duplicate, elem));
            }

            if gui::menu_item("Move up", None, false, true) {
                self.pending = Some((Op::MoveUp, elem));
            }

            if gui::menu_item("Move down", None, false, true) {
                self.pending = Some((Op::MoveDown, elem));
            }

            gui::separator();
            if gui::menu_item(&format!("{}  Delete…", icons::TRASH_2), None, false, !is_none) {
                self.dialog = Some(Dialog::Delete { elem, name: name.to_owned() });
                self.open_dialog = true;
            }

            if is_none && gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip("'none' stays: the game takes it when an environment names no definition.");
            }

            gui::end_popup();
        }
    }

    fn ask_rename(&mut self, elem: usize, name: &str) {
        self.dialog = Some(Dialog::Rename { elem, old: name.to_owned(), new: name.to_owned() });
        self.open_dialog = true;
    }

    /// A searchable combo box of the effects; `Some` with the pick ("" for none).
    fn vfx_combo(&mut self, current: &str, effects: &[String]) -> Option<String> {
        let missing = !current.is_empty() && !effects.iter().any(|v| v == current);
        let preview = if current.is_empty() { "(none)" } else { current };
        gui::set_next_item_width(-f32::MIN_POSITIVE);
        if missing {
            gui::push_style_color(gui::COL_FRAME_BG, theme::v4(theme::palette().error_bg));
        }

        let open = gui::begin_combo("##vfx", preview);
        if missing {
            gui::pop_style_color(1);
            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("vfx/{current}.xml is in no pack: the game plays nothing."));
            }
        } else if !current.is_empty() && gui::is_item_hovered() {
            gui::set_tooltip(&format!("vfx/{current}.xml"));
        }

        if !open {
            return None;
        }

        if gui::is_window_appearing() {
            self.vfx_search.clear();
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(-f32::MIN_POSITIVE);
        gui::input_text("##vfx_search", Some(&format!("{}  Search effects…", icons::SEARCH)), &mut self.vfx_search, 128, 0);
        let mut picked = None;
        if gui::selectable("(none)", current.is_empty(), 0) {
            picked = Some(String::new());
        }

        let search = self.vfx_search.to_lowercase();
        let shown = effects.iter().filter(|v| search.is_empty() || v.to_lowercase().contains(&search)).collect::<Vec<_>>();
        let rows = shown.len().min(14) as f32;
        gui::begin_child("vfx_list", gui::v2(380.0, rows * gui::frame_height()), 0, 0);
        gui::clipped(shown.len(), |i| {
            if gui::selectable(shown[i], shown[i] == current, 0) {
                picked = Some(shown[i].clone());
            }
        });
        gui::end_child();
        if picked.is_some() {
            gui::close_current_popup();
        }

        gui::end_combo();
        picked
    }

    fn apply_pending(&mut self) {
        let Some((op, elem)) = self.pending.take() else { return };
        let result = match op {
            Op::Duplicate => self.duplicate(elem).map(|_| ()),
            _ => self.doc.as_mut().map_or(Ok(()), |d| d.structural(op, elem, 0, "", "").map(|_| ())),
        };

        if let Err(err) = result {
            self.message = err;
        } else if matches!(op, Op::MoveUp | Op::MoveDown) {
            self.selected = None;
        }
    }

    // ---- dialogs

    fn draw_dialogs(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.open_dialog) {
            let (title, name) = match &self.dialog {
                Some(Dialog::Rename { old, .. }) => (RENAME_TITLE, old.clone()),
                Some(Dialog::Delete { name, .. }) => (DELETE_TITLE, name.clone()),
                None => return,
            };

            self.start_scan(e, &name);
            gui::open_popup(title);
        }

        match self.dialog.clone() {
            Some(Dialog::Rename { elem, old, new }) => self.draw_rename(e, elem, &old, new),
            Some(Dialog::Delete { elem, name }) => self.draw_delete(elem, &name),
            None => {}
        }
    }

    /// The files found for the dialog's definition, listed (or the search going on).
    fn draw_users(&self, name: &str) -> Option<Users> {
        let Some((users, open)) = self.users_of(name) else {
            gui::text_disabled(&format!("{}  Looking for the files that name '{name}'…", icons::SEARCH));
            return None;
        };

        for f in users.files.iter().take(LISTED) {
            let note = if open.contains(&normalize(f)) { "  (open: edited there, not saved)" } else { "" };
            gui::bullet_text(&format!("{f}{note}"));
        }

        if users.files.len() > LISTED {
            gui::text_disabled(&format!("and {} more", users.files.len() - LISTED));
        }

        if !users.unreadable.is_empty() {
            gui::text_colored(theme::warning(), &format!("{} file(s) could not be read and were not looked at.", users.unreadable.len()));
            if gui::is_item_hovered() {
                gui::set_tooltip(&users.unreadable.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
            }
        }

        Some(users.clone())
    }

    fn draw_rename(&mut self, e: &mut Editor, elem: usize, old: &str, mut new: String) {
        if !gui::begin_popup_modal(RENAME_TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            self.dialog = None;
            return;
        }

        gui::text(&format!("Rename '{old}' to:"));
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(360.0);
        let entered = gui::input_text("##new", None, &mut new, 256, gui::INPUT_ENTER_RETURNS_TRUE | gui::INPUT_AUTO_SELECT_ALL);
        let problem = self.doc.as_ref().and_then(|d| defs::name_problem(d.xml(), elem, &new));
        if let Some(p) = &problem {
            gui::text_colored(theme::error(), p);
        }

        gui::spacing();
        gui::push_text_wrap_pos(560.0);
        match self.users_of(old).map(|(u, _)| u.files.len()) {
            Some(0) => gui::text_wrapped(&format!(
                "No environment or lighting file names '{old}': the name changes in the table, undoable, and Save writes it."
            )),
            Some(n) => gui::text_colored(
                theme::warning(),
                &format!(
                    "{}  {n} file(s) name '{old}'. Rename saves weather_definitions.xml (with its other unsaved edits) and writes these \
                     files into the project with the new name, all at once. It can't be undone: renaming back reverses it.",
                    icons::TRIANGLE_ALERT
                ),
            ),
            None => {}
        }

        let users = self.draw_users(old);
        gui::pop_text_wrap_pos();
        gui::spacing();
        let ready = users.is_some() && problem.is_none() && new != old;
        let mut close = false;
        if styled::primary_button("Rename", gui::button_width("Rename"), ready, "Renames it, as said above.") || (entered && ready) {
            let users = users.unwrap_or_default();
            self.message = self.rename(e, elem, old, &new, &users).unwrap_or_else(|err| err);
            close = true;
        }

        gui::same_line();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            close = true;
        }

        if close {
            self.dialog = None;
            self.scan = None;
            gui::close_current_popup();
        } else if let Some(Dialog::Rename { new: n, .. }) = self.dialog.as_mut() {
            *n = new;
        }

        gui::end_popup();
    }

    fn draw_delete(&mut self, elem: usize, name: &str) {
        if !gui::begin_popup_modal(DELETE_TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            self.dialog = None;
            return;
        }

        gui::text(&format!("Delete '{name}'?"));
        gui::spacing();
        gui::push_text_wrap_pos(560.0);
        let users = self.users_of(name).map(|(u, _)| u.files.len());
        match users {
            Some(0) => gui::text_wrapped("No environment or lighting file names it."),
            Some(n) => gui::text_colored(
                theme::warning(),
                &format!(
                    "{}  {n} file(s) name it. They would name a definition that no longer exists (what the game does then is not \
                     known):",
                    icons::TRIANGLE_ALERT
                ),
            ),
            None => {}
        }

        self.draw_users(name);
        gui::text_disabled("Undo brings it back until the file is saved.");
        gui::pop_text_wrap_pos();
        gui::spacing();
        let mut close = false;
        if styled::primary_button(
            "Delete",
            gui::button_width("Delete"),
            users.is_some(),
            "Deletes the definition from the table (not saved yet).",
        ) {
            self.message = self.delete(elem).unwrap_or_else(|err| err);
            close = true;
        }

        gui::same_line();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            close = true;
        }

        if close {
            self.dialog = None;
            self.scan = None;
            gui::close_current_popup();
        }

        gui::end_popup();
    }
}

/// The files naming `name` now, on this thread (scripts), corrected by the open documents as the dialogs' search is.
pub fn users_now(e: &Editor, name: &str) -> Users {
    let users = e.vfs().map(|vfs| files_naming(vfs, name)).unwrap_or_default();
    with_open_documents(e, name, users).0
}

/// `users` corrected by the open environment documents (a file open in one is judged by its unsaved text), and those of them that name
/// `name`.
fn with_open_documents(e: &Editor, name: &str, mut users: Users) -> (Users, Vec<String>) {
    let mut open = vec![];
    for &id in e.docs.order() {
        let Some(d) = e.docs.find_as::<XmlFileDocument>(id).filter(|d| d.is_environment()) else { continue };
        let path = normalize(&d.source().vfs_path);
        if path.is_empty() {
            continue;
        }

        users.files.retain(|f| normalize(f) != path);
        if !defs::references(d.xml(), name).is_empty() {
            users.files.push(path.clone());
            open.push(path);
        }
    }

    users.files.sort();
    (users, open)
}

/// The header tooltip: the column's, its range and what a missing attribute means.
fn header_tip(c: &Column) -> String {
    let range = match c.kind {
        ColumnKind::Int { lo, hi } => format!("\n\nRange {lo} to {hi}."),
        ColumnKind::Float { lo, hi: Some(hi) } => format!("\n\nRange {lo} to {hi}."),
        _ => String::new(),
    };
    let default = match c.kind {
        ColumnKind::Int { .. } | ColumnKind::Float { .. } => {
            format!(" A dim value is not in the file: the engine takes {}.", default_text(c))
        }
        _ => String::new(),
    };
    format!("{}{range}{default}\n\n@{}", c.tip, c.attr)
}

fn default_text(c: &Column) -> String {
    match c.kind {
        ColumnKind::Type => "WT_NONE".to_owned(),
        _ => format!("{}", c.default),
    }
}

/// Draws `f` with dim text when `dim` (a value the file lacks).
fn dim_if(dim: bool, f: impl FnOnce()) {
    if dim {
        gui::push_style_color(gui::COL_TEXT, theme::v4(theme::dim()));
    }

    f();
    if dim {
        gui::pop_style_color(1);
    }
}
