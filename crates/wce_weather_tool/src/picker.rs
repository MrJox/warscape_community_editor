//! The weather selection database (warscape_asset_variation_db): which .environment file the game picks for a set of battle conditions (the
//! Weather files panel's battle conditions, `draw_conditions`), and the Weather database window, an editor for the whole file (see
//! docs/re/variation_db.md). Loads the .bin the game uses from the packs, or any .bin / .xml file; Save
//! writes both forms as loose files in the project's loose folder (as the packs ship them, read before the packs from then on), Save As one file whose extension picks the format, and
//! Convert turns a .xml into a .bin or back without opening it.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use rpfm_lib::files::asset_variation_db::{AssetVariationDb, VariationFlags, VariationQuery};
use rpfm_lib::files::{Decodeable, Encodeable};
use wce_editor::editor::Editor;
use wce_editor::file_dialogs::{answer, ask_file};
use wce_editor::{gui, icons, styled, theme};
use wce_vfs::{Vfs, normalize};
use wce_weather::variation_rules::GameFacts;

use crate::variation_editor::{VariationEditState, blocks_saving, category_label, category_tip, draw_variation_editor, variation};

/// The window of the database's editor.
pub const WINDOW: &str = "Weather database";

const VDB_BIN: &str = "warscape_asset_variation_db/warscape_asset_variation_db.bin";
const VDB_XML: &str = "warscape_asset_variation_db/warscape_asset_variation_db.xml";

/// Why a game has no picker: it has no weather selection database, or the editor does not read it.
pub fn no_database(game: &wce_vfs::GameProfile) -> String {
    if !game.features.rendering {
        return format!("The editor does not read {}'s weather selection database (warscape_asset_variation_db) yet.", game.display_name);
    }

    format!(
        "{} has no weather selection database (warscape_asset_variation_db): its battles take the environment from the weather folders \
         (weather/<climate>/<season>/<land|sea>/<day|night>/<precipitation>/), as the Tile tool's Weather section does.",
        game.display_name
    )
}

/// Undo steps kept.
const UNDO_STEPS: usize = 100;

/// A candidate environment file: its path as stored and how many values it allows (0 for an unconstrained variation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub filename: String,
    pub flags: VariationFlags,
    pub allowed_values: u32,
}

/// The candidate list the game builds for a query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidates {
    pub candidates: Vec<Candidate>,

    /// Nothing matched the chosen map, so the game asked again with "default_map".
    pub used_default_map: bool,
}

fn candidates_of(db: &AssetVariationDb, query: &VariationQuery) -> Candidates {
    let m = db.matches("environment", query);
    Candidates {
        candidates: m
            .variations
            .iter()
            .map(|v| Candidate { filename: v.filename().clone(), flags: *v.flags(), allowed_values: v.flags().count_ones() })
            .collect(),
        used_default_map: m.used_default_map,
    }
}

fn parse_bin(bytes: &[u8]) -> Result<AssetVariationDb, String> {
    AssetVariationDb::decode(&mut Cursor::new(bytes), &None).map_err(|e| e.to_string())
}

fn parse_xml(bytes: &[u8]) -> Result<AssetVariationDb, String> {
    AssetVariationDb::from_xml(&String::from_utf8_lossy(bytes)).map_err(|e| e.to_string())
}

fn to_bin(db: &AssetVariationDb) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    db.clone().encode(&mut out, &None).map_err(|e| e.to_string())?;
    Ok(out)
}

/// True for a .xml path, false for a .bin one; other extensions are refused.
fn is_xml(path: &Path) -> Result<bool, String> {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("xml") => Ok(true),
        Some("bin") => Ok(false),
        _ => Err(format!("{}: the name must end in .xml or .bin", path.display())),
    }
}

/// Reads a database from a .bin (FASTBIN0) or .xml file.
pub fn read_db(path: &Path) -> Result<AssetVariationDb, String> {
    let xml = is_xml(path)?;
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if xml { parse_xml(&bytes) } else { parse_bin(&bytes) }
}

/// Writes a database as a .bin (FASTBIN0) or .xml file, creating its folder.
pub fn write_db(db: &AssetVariationDb, path: &Path) -> Result<(), String> {
    let bytes = if is_xml(path)? { db.to_xml().into_bytes() } else { to_bin(db)? };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }

    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// The other format's name: x.bin for x.xml and back.
fn other_format(path: &Path) -> PathBuf {
    path.with_extension(if is_xml(path).unwrap_or(false) { "bin" } else { "xml" })
}

fn db_filters() -> Vec<(String, String)> {
    vec![("Weather database (FASTBIN)".to_owned(), "*.bin".to_owned()), ("Weather database (XML)".to_owned(), "*.xml".to_owned())]
}

struct Source {
    label: String,
    pack: usize,
    xml: bool,
}

/// The weather database's autosave copies: their kind, and their file in a copy.
pub const AUTOSAVE_KIND: &str = "weather_database";
const AUTOSAVE_FILE: &str = "warscape_asset_variation_db.xml";

/// The keys of the picker's file dialogs (`wce_editor::file_dialogs::ask_file`).
const DLG_OPEN: &str = "weather_picker.open";
const DLG_SAVE_AS: &str = "weather_picker.save_as";
const DLG_CONVERT_FROM: &str = "weather_picker.convert_from";
const DLG_CONVERT_TO: &str = "weather_picker.convert_to";

#[derive(Default)]
pub struct WeatherPicker {
    /// The Weather database window is shown.
    pub open: bool,
    db: Option<AssetVariationDb>,

    /// As loaded or last saved, to tell whether the working copy was edited.
    orig: AssetVariationDb,
    undo: Vec<AssetVariationDb>,
    redo: Vec<AssetVariationDb>,
    error: String,
    source: String,
    message: String,
    sources: Vec<Source>,
    source_index: usize,
    save_anyway: bool,
    edit: VariationEditState,
    script: String,

    /// Convert's source, picked: its destination's dialog is open (`DLG_CONVERT_TO`).
    convert_from: Option<PathBuf>,

    /// The database's paths in the packs that Save wrote into the project since the last `take_changed`.
    changed: Vec<String>,

    /// The working copy as autosave last copied it (`autosave_work`).
    autosaved: Option<AssetVariationDb>,

    /// What the packs say about the climates and climate change phases the game sends (read with the database).
    facts: GameFacts,

    loaded: bool,
    query: VariationQuery,

    /// Command line / command, applied when the database loads.
    overrides: VariationQuery,
}

impl WeatherPicker {
    /// A picker for another game: shown or not as this one, with the overrides of the command line; the database loads again.
    pub fn for_another_game(self) -> Self {
        Self { open: self.open, overrides: self.overrides, ..Self::default() }
    }

    /// Run once after the database loaded.
    pub fn set_script(&mut self, s: &str) {
        self.script = s.to_owned();
    }

    pub fn set_pick(&mut self, category: &str, value: &str) {
        self.overrides.insert(category.to_owned(), value.to_owned());
        if self.db.is_some() {
            self.query.insert(category.to_owned(), value.to_owned());
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn db(&self) -> Option<&AssetVariationDb> {
        self.db.as_ref()
    }

    /// The environment files the game would choose for the current query.
    pub fn candidates(&self) -> Candidates {
        self.db.as_ref().map(|db| candidates_of(db, &self.query)).unwrap_or_default()
    }

    /// Lists every .bin and .xml of the database in the packs and loads the one the game uses (the winning pack's .bin); reads the climates of
    /// the facts about the game files for the checks.
    fn load(&mut self, e: &Editor) {
        self.loaded = true;
        self.db = None;
        self.error.clear();
        self.message.clear();
        self.sources.clear();
        let Some(vfs) = e.vfs() else {
            self.error = "Packs are not mounted.".to_owned();
            return;
        };

        self.facts = GameFacts::read(vfs);
        let winner = vfs.owner(VDB_BIN);
        let mut use_source = None;
        for &pack in vfs.owners(VDB_BIN) {
            if winner == Some(pack) {
                use_source = Some(self.sources.len());
            }

            self.sources.push(Source { label: format!("{} : .bin", vfs.packs()[pack].name), pack, xml: false });
        }

        for &pack in vfs.owners(VDB_XML) {
            self.sources.push(Source { label: format!("{} : .xml", vfs.packs()[pack].name), pack, xml: true });
        }

        match use_source {
            Some(i) => self.load_source(vfs, i),
            None => self.error = format!("{VDB_BIN} is in no pack"),
        }
    }

    fn reset_query(&mut self) {
        self.query.clear();
        if let Some(db) = &self.db {
            for m in db.categories() {
                if let Some(first) = m.values().first() {
                    self.query.insert(m.name().clone(), first.clone());
                }
            }
        }
    }

    /// Makes `db` the working copy, as loaded from `source`.
    fn set_db(&mut self, db: AssetVariationDb, source: String) {
        self.source = source;
        self.orig = db.clone();
        self.db = Some(db);
        self.undo.clear();
        self.redo.clear();
        self.edit.reset();
        self.reset_query();
        for (k, v) in &self.overrides {
            self.query.insert(k.clone(), v.clone());
        }
    }

    fn load_source(&mut self, vfs: &Vfs, index: usize) {
        self.db = None;
        self.error.clear();
        self.message.clear();
        let Some(src) = self.sources.get(index) else { return };
        self.source_index = index;
        let (pack, xml, label) = (src.pack, src.xml, src.label.clone());
        let read = |path: &str| vfs.read_from(pack, path).map_err(|_| format!("cannot extract the file from {}", vfs.packs()[pack].name));
        let loaded = read(if xml { VDB_XML } else { VDB_BIN }).and_then(|bytes| if xml { parse_xml(&bytes) } else { parse_bin(&bytes) });
        let db = match loaded {
            Ok(db) => db,
            Err(e) => {
                self.error = e;
                return;
            }
        };

        // The other format of the same pack should hold the same data.
        if let Ok(other) = vfs.read_from(pack, if xml { VDB_BIN } else { VDB_XML }) {
            let o = if xml { parse_bin(&other) } else { parse_xml(&other) };
            match o {
                Ok(o) if o == db => {}
                Ok(_) => self.message = format!("The .bin and the .xml in {} hold different data.", vfs.packs()[pack].name),
                Err(e) => {
                    self.error = e;
                    return;
                }
            }
        }

        self.set_db(db, label);
    }

    fn load_file(&mut self, path: &Path) {
        match read_db(path) {
            Ok(db) => {
                self.error.clear();
                self.message = format!("Opened {}", path.display());
                self.set_db(db, path.display().to_string());
            }

            Err(e) => self.message = format!("Cannot open: {e}"),
        }
    }

    /// Why the working copy must not be written, unless "save anyway" is ticked.
    fn refuse_saving(&self, db: &AssetVariationDb) -> Option<String> {
        (blocks_saving(db, &self.facts) && !self.save_anyway).then(|| {
            "Not saved: the game would lose weather with this database (see the problems in the Edit tab). Tick \"Save anyway\" \
                 to write it regardless."
                .to_owned()
        })
    }

    /// Commands separated by ';' for automated tests: add-value:<category>=<value>, remove-value:<category>=<value>,
    /// rename-value:<category>=<from>><to>, clone-value:<category>=<from>><to>, add-variation:<file>, save:xml|bin|both, save-as:<file>,
    /// open:<file>, convert:<in>><out>. The result is shown in the picker window.
    fn run_script(&mut self, loose_dir: &Path) {
        let script = std::mem::take(&mut self.script);
        let mut log = String::new();
        for cmd in script.split(';').filter(|c| !c.is_empty()) {
            let (op, arg) = cmd.split_once(':').unwrap_or((cmd, ""));
            let eq = arg.find('=');
            let arrow = |from: usize| arg[from..].find('>').map(|i| from + i);
            let result = match (op, eq) {
                ("save", _) | ("save-as", _) | ("open", _) | ("convert", _) => {
                    match op {
                        "save" => self.save(loose_dir, arg == "xml" || arg == "both", arg == "bin" || arg == "both"),
                        "save-as" => self.save_as(Path::new(arg)),
                        "open" => self.load_file(Path::new(arg)),
                        _ => match arrow(0) {
                            Some(gt) => self.convert(Path::new(&arg[..gt]), Path::new(&arg[gt + 1..])),
                            None => self.message = "convert:<in>><out>".to_owned(),
                        },
                    }

                    log += &self.message;
                    log.push(' ');
                    continue;
                }

                _ if self.db.is_none() => Err("no database".to_owned()),
                ("add-value", Some(eq)) => {
                    self.db.as_mut().expect("checked").add_value(&arg[..eq], &arg[eq + 1..]).map_err(|e| e.to_string())
                }
                ("remove-value", Some(eq)) => {
                    self.db.as_mut().expect("checked").remove_value(&arg[..eq], &arg[eq + 1..]).map_err(|e| e.to_string())
                }
                ("rename-value" | "clone-value", Some(eq)) if arrow(eq).is_some() => {
                    let gt = arrow(eq).expect("checked");
                    let db = self.db.as_mut().expect("checked");
                    let (category, from, to) = (&arg[..eq], &arg[eq + 1..gt], &arg[gt + 1..]);
                    let result =
                        if op == "rename-value" { db.rename_value(category, from, to) } else { db.clone_value(category, from, to) };
                    result.map_err(|e| e.to_string())
                }

                ("add-variation", _) if !self.db.as_ref().expect("checked").entries().is_empty() => {
                    let db = self.db.as_mut().expect("checked");
                    let flags = db.flags_for(&BTreeMap::new());
                    db.entries_mut()[0].variations_mut().push(variation(arg, flags));
                    Ok(())
                }

                _ => Err("unknown command".to_owned()),
            };

            log += &match result {
                Ok(()) => format!("{op} ok "),
                Err(why) => format!("{op} FAILED ({why}) "),
            };
        }

        self.message = log;
    }

    /// Writes the working copy as loose files in the project's loose folder, at the in-pack path of the database.
    fn save(&mut self, loose_dir: &Path, xml: bool, bin: bool) {
        let Some(db) = &self.db else { return };
        if let Some(why) = self.refuse_saving(db) {
            self.message = why;
            return;
        }

        let dir = loose_dir.join("warscape_asset_variation_db");
        let written = (|| -> Result<String, String> {
            let mut done = String::new();
            if xml {
                write_db(db, &dir.join("warscape_asset_variation_db.xml"))?;
                done += "warscape_asset_variation_db.xml ";
                self.changed.push(VDB_XML.to_owned());
            }

            if bin {
                write_db(db, &dir.join("warscape_asset_variation_db.bin"))?;
                done += "warscape_asset_variation_db.bin ";
                self.changed.push(VDB_BIN.to_owned());
            }

            Ok(done)
        })();

        match written {
            Ok(done) => {
                self.message = format!("Saved {done}to {}", dir.display());
                self.orig = db.clone();
            }

            Err(e) => self.message = format!("Cannot save: {e}"),
        }
    }

    /// Autosave (docs/plans/autosave.md): the edited working copy as a copy of the project's database (where Save writes it), and
    /// whether it changed since its last copy; `None` while it is not edited.
    pub fn autosave_work(&self, loose_dir: &Path) -> Option<(wce_editor_core::autosave::AutosaveMeta, bool)> {
        let db = self.db.as_ref().filter(|db| **db != self.orig)?;
        let meta = wce_editor_core::autosave::AutosaveMeta {
            kind: AUTOSAVE_KIND.to_owned(),
            title: "Weather database".to_owned(),
            target: loose_dir.join("warscape_asset_variation_db"),
            inner: AUTOSAVE_FILE.to_owned(),
            ..Default::default()
        };
        Some((meta, self.autosaved.as_ref() != Some(db)))
    }

    /// Writes the autosave copy of the working copy into `dir`.
    ///
    /// # Errors
    ///
    /// Nothing edited, or the file can't be written.
    pub fn write_autosave(&mut self, dir: &Path) -> Result<(), String> {
        let db = self.db.as_ref().ok_or("no weather database")?;
        write_db(db, &dir.join(AUTOSAVE_FILE))?;
        self.autosaved = Some(db.clone());
        Ok(())
    }

    /// An autosave copy taken back: the database the game uses is loaded (if it was not), and the copy becomes the working copy, edited
    /// (Undo goes back to the loaded one); the picker opens on it.
    ///
    /// # Errors
    ///
    /// The copy does not read.
    pub fn restore_autosave(&mut self, e: &Editor, file: &Path) -> Result<(), String> {
        let db = read_db(file)?;
        if !self.loaded {
            self.load(e);
        }

        if let Some(current) = self.db.take() {
            self.undo.push(current);
        }

        self.redo.clear();
        self.db = Some(db);
        self.open = true;
        self.message = "restored from an autosave: Save writes it into the project".to_owned();
        Ok(())
    }

    /// The database's paths in the packs that Save wrote into the project since the last call: the editor indexes them again
    /// (`Editor::loose_changed`).
    pub fn take_changed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.changed)
    }

    /// Writes the working copy to one file; .xml or .bin by its extension.
    fn save_as(&mut self, path: &Path) {
        let Some(db) = &self.db else { return };
        if let Some(why) = self.refuse_saving(db) {
            self.message = why;
            return;
        }

        match write_db(db, path) {
            Ok(()) => {
                self.message = format!("Saved {}", path.display());
                self.orig = db.clone();
            }

            Err(e) => self.message = format!("Cannot save: {e}"),
        }
    }

    /// Converts a database file to the other format (by the extensions), without touching the working copy.
    fn convert(&mut self, from: &Path, to: &Path) {
        let converted = read_db(from).and_then(|db| match self.refuse_saving(&db) {
            Some(_) => Err(format!("{} has problems for the game; open it to see them, or tick \"Save anyway\"", from.display())),
            None => write_db(&db, to),
        });

        self.message = match converted {
            Ok(()) => format!("Converted {} to {}", from.display(), to.display()),
            Err(e) => format!("Cannot convert: {e}"),
        };
    }

    /// Loads the database now (otherwise on first draw) and runs a pending script; true when a database is loaded.
    pub fn ensure_loaded(&mut self, e: &Editor, loose_dir: &Path) -> bool {
        if !self.loaded {
            self.load(e);
        }

        if !self.script.is_empty() {
            self.run_script(loose_dir);
        }

        self.db.is_some()
    }

    /// Source, Open, Save, Save As, Convert, Undo / Redo / Revert; true when the window must stop drawing this frame (a new database was loaded).
    /// The file bar's dialogs answer in a later frame (`wce_editor::file_dialogs`): what they asked for runs then. Convert asks for its
    /// destination once its source is picked.
    fn take_dialog_answers(&mut self) {
        if let Some(path) = answer(DLG_OPEN) {
            self.load_file(&path);
        }

        if let Some(path) = answer(DLG_SAVE_AS) {
            self.save_as(&path);
        }

        if let Some(from) = answer(DLG_CONVERT_FROM) {
            let filters = if is_xml(&from).unwrap_or(false) { db_filters() } else { db_filters().into_iter().rev().collect() };
            ask_file(DLG_CONVERT_TO, true, &other_format(&from), &filters);
            self.convert_from = Some(from);
        }

        if let Some(to) = answer(DLG_CONVERT_TO)
            && let Some(from) = self.convert_from.take()
        {
            self.convert(&from, &to);
        }
    }

    fn draw_file_bar(&mut self, e: &mut Editor, loose_dir: &Path) -> bool {
        let source_tip = "The database in each pack; the game uses the .bin of the pack that wins";
        let reload = format!("{}  Reload", icons::REFRESH_CW);
        let open = format!("{}  Open...", icons::FOLDER_OPEN);
        let r = styled::row("Database", source_tip);
        let buttons = gui::button_width(&reload) + gui::button_width(&open) + 2.0 * gui::item_spacing().x;
        gui::set_next_item_width((r.width - buttons).max(120.0));
        if gui::begin_combo("##source", &self.source) {
            let mut chosen = None;
            for (i, s) in self.sources.iter().enumerate() {
                if gui::selectable(&s.label, i == self.source_index, 0) {
                    chosen = Some(i);
                }
            }

            gui::end_combo();
            if let Some(i) = chosen {
                if let Some(vfs) = e.vfs().cloned() {
                    self.load_source(&vfs, i);
                }

                return true;
            }
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(source_tip);
        }

        gui::same_line();
        if gui::button(&reload) {
            self.loaded = false;
            return true;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Reads the database from the packs again (the edits are dropped)");
        }

        gui::same_line();
        if gui::button(&open) {
            ask_file(DLG_OPEN, false, &loose_dir.join(VDB_BIN), &[("Weather database".to_owned(), "*.bin *.xml".to_owned())]);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Opens a .bin or .xml database file");
        }

        let dirty = self.db.as_ref() != Some(&self.orig);
        if gui::button(&format!("{}  Save", icons::SAVE)) {
            self.save(loose_dir, true, true);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(&format!(
                "Writes warscape_asset_variation_db.xml and .bin (the game reads the .bin) into the project, read before the packs \
                 from then on:\n{}",
                loose_dir.join("warscape_asset_variation_db").display()
            ));
        }

        gui::same_line();
        if gui::button(&format!("{}  Save As...", icons::FILE)) {
            ask_file(DLG_SAVE_AS, true, &loose_dir.join(VDB_BIN), &db_filters());
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("One file: a name ending in .bin writes FASTBIN (what the game reads), .xml the XML form");
        }

        gui::same_line();
        if gui::button(&format!("{}  Convert...", icons::CHEVRONS_RIGHT_LEFT)) {
            ask_file(DLG_CONVERT_FROM, false, &loose_dir.join(VDB_XML), &[("Weather database".to_owned(), "*.bin *.xml".to_owned())]);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Turns a .xml into a .bin or a .bin into a .xml, without opening it");
        }

        gui::same_line();
        gui::begin_disabled(self.undo.is_empty());
        if gui::button(&format!("{}##vdb_undo", icons::UNDO_2))
            && let Some(prev) = self.undo.pop()
        {
            self.redo.extend(self.db.replace(prev));
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Undo");
        }

        gui::same_line();
        gui::begin_disabled(self.redo.is_empty());
        if gui::button(&format!("{}##vdb_redo", icons::REDO_2))
            && let Some(next) = self.redo.pop()
        {
            self.undo.extend(self.db.replace(next));
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Redo");
        }

        if dirty {
            gui::same_line();
            if gui::button(&format!("{}  Revert", icons::HISTORY)) {
                self.undo.extend(self.db.replace(self.orig.clone()));
                self.edit.reset();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Back to the database as loaded or last saved (Undo brings the edits back)");
            }
        }

        gui::same_line();
        let anyway = "Save anyway";
        if styled::toggle_chip(
            "vdb_save_anyway",
            anyway,
            self.save_anyway,
            gui::frame_height() + 10.0 + gui::calc_text_width(anyway),
            "Writes the database even when the game would lose weather with it",
        ) {
            self.save_anyway = !self.save_anyway;
        }

        gui::same_line();
        gui::align_text_to_frame_padding();
        if dirty {
            gui::text_colored(theme::modified(), &format!("{}  Edited, not saved", icons::PENCIL));
        } else {
            gui::text_disabled(&format!("{}  No changes", icons::CHECK));
        }

        if !self.message.is_empty() {
            gui::push_text_wrap_pos(0.0);
            gui::text_colored(theme::warning(), &self.message.clone());
            gui::pop_text_wrap_pos();
        }

        false
    }

    /// The Weather database window: the database's file bar and its editor. The battle conditions and the files the game picks for them
    /// are the Weather files panel's (`draw_conditions`, `draw_picked_when`).
    pub fn draw(&mut self, e: &mut Editor, loose_dir: &Path) {
        if !self.open {
            return;
        }

        gui::set_next_window_size(gui::v2(820.0, 860.0), gui::COND_FIRST_USE_EVER);
        gui::set_next_window_bg_alpha(1.0);
        if !gui::begin(WINDOW, Some(&mut self.open), 0) {
            gui::end();
            return;
        }

        // A game without the database (Rome 2) picks its weather by the folders: nothing to edit here.
        let game = e.game();
        if !game.features.variation_db {
            gui::text_wrapped(&no_database(game));
            gui::end();
            return;
        }

        if !self.loaded {
            self.load(e);
        }

        self.take_dialog_answers();
        if self.db.is_none() {
            gui::text_colored(theme::error(), &format!("Cannot read the variation database: {}", self.error));
            if gui::button(&format!("{}  Retry", icons::REFRESH_CW)) {
                self.loaded = false;
            }

            gui::same_line();
            if gui::button(&format!("{}  Open...", icons::FOLDER_OPEN)) {
                ask_file(DLG_OPEN, false, &loose_dir.join(VDB_BIN), &[("Weather database".to_owned(), "*.bin *.xml".to_owned())]);
            }

            gui::end();
            return;
        }

        if !self.script.is_empty() {
            self.run_script(loose_dir);
        }

        if self.draw_file_bar(e, loose_dir) {
            gui::end();
            return;
        }

        let vfs = e.vfs().cloned();
        if let Some(db) = self.db.as_mut() {
            let before = db.clone();
            if draw_variation_editor(db, &mut self.edit, vfs.as_deref(), &self.facts) {
                self.undo.push(before);
                if self.undo.len() > UNDO_STEPS {
                    self.undo.remove(0);
                }

                self.redo.clear();
            }
        }

        gui::end();
    }

    /// The battle conditions as combo boxes, a row per category of the database, and what the game does with them: the files it picks
    /// for them (`None` while the database is not loaded, with why). Loads the database on first use.
    pub fn draw_conditions(&mut self, e: &Editor, loose_dir: &Path) -> Option<Candidates> {
        if !self.ensure_loaded(e, loose_dir) {
            gui::text_colored(theme::error(), &format!("Cannot read the weather database: {}", self.error));
            if gui::is_item_hovered() {
                gui::set_tooltip("View > Weather database has Retry and Open.");
            }

            return None;
        }

        let db = self.db.as_ref()?;
        for m in db.categories() {
            let cur = self.query.entry(m.name().clone()).or_default();
            let r = styled::row(&category_label(m.name()), &category_tip(m.name()));
            gui::set_next_item_width(r.width);
            if gui::begin_combo(&format!("##{}", m.name()), cur) {
                for v in m.values() {
                    if gui::selectable(v, v == cur, 0) {
                        *cur = v.clone();
                    }
                }

                gui::end_combo();
            }
        }

        if db.query_mask(&self.query).is_none() {
            gui::text_colored(theme::warning(), "A value of these conditions is in no list: the game's first query matches nothing.");
        }

        let r = candidates_of(db, &self.query);
        if r.used_default_map {
            gui::push_text_wrap_pos(0.0);
            gui::text_colored(
                theme::warning(),
                &format!(
                    "Nothing matched map '{}', so the game asks again with map 'default_map'.",
                    self.query.get("map").map_or("", String::as_str)
                ),
            );
            gui::pop_text_wrap_pos();
        }

        Some(r)
    }

    /// When the game picks `environment` (a path in the packs): the conditions of each variation that names it.
    pub fn draw_picked_when(&self, environment: &str) {
        let Some(db) = self.db.as_ref() else {
            gui::text_disabled("The weather database is not loaded.");
            return;
        };

        if environment.is_empty() {
            gui::text_disabled("Open an .environment file to see when the game picks it.");
            return;
        }

        let mut found = 0;
        if let Some(env) = db.entry("environment") {
            for v in env.variations() {
                if normalize(v.filename()) != environment {
                    continue;
                }

                found += 1;
                gui::text_disabled(&format!("Picked when (variation {found}):"));
                for (cat, allowed) in db.allowed_values(*v.flags()) {
                    let s = if allowed.is_empty() {
                        "(nothing - never matches)".to_owned()
                    } else if db.category(cat).is_some_and(|m| allowed.len() == m.values().len()) {
                        "any".to_owned()
                    } else {
                        allowed.join(", ")
                    };

                    styled::row(&category_label(cat), &category_tip(cat));
                    gui::text_wrapped(&s);
                }
            }
        }

        if found == 0 {
            gui::text_disabled("No variation refers to this file: weather selection never picks it.");
        }
    }

    /// How many of the database's values a candidate's variation allows, as the files panel says it.
    pub fn allowed_text(&self, c: &Candidate) -> String {
        match &self.db {
            _ if c.flags == 0 => "any conditions".to_owned(),
            Some(db) => format!("{} of {} values", c.allowed_values, db.value_count()),
            None => String::new(),
        }
    }
}
