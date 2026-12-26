//! File > Export > Project to mod pack: all that the project has for the game in one mod pack, over `wce_import::pack`, and the command
//! `project_pack`.
//!
//! The window lists what there is, ticked (the tiles are not, at first), says what goes along because it is used, what players need besides
//! and what is wrong, and writes the pack. The tiles are the tools' ([`crate::tool::Tool::pack_items`]): each is prepared here in a frame of
//! its own and compiled on a thread into a pack in the temporary folder. The pack asked for is written last, whole: until then nothing of
//! it has changed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_foundation::log;
use wce_import::pack::{Check, Group, Item, Made, check, items, write};
use wce_import::{Level, Project};

use crate::editor::Editor;
use crate::imports::{Action, Notice, marked_text, plural};
use crate::tool::{PackItem, PackedItem};
use crate::{gui, icons, styled};

const TITLE: &str = "Project to mod pack";
const SETTINGS: &str = "project_pack";
const FILTER: (&str, &str) = ("Mod pack", "*.pack");

/// The names a line lists before "and more".
const NAMED: usize = 3;

/// What is remembered, by the game's key.
type Kept = BTreeMap<String, Choices>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Choices {
    pack: String,

    /// What the user took out ([`Item::id`]): new things of the project are in.
    left_out: BTreeSet<String>,

    /// The tiles the user ticked ([`PackItem::id`]).
    tiles: BTreeSet<String>,

    /// The packs written from here, which are written again without a question.
    written: BTreeSet<String>,
}

#[derive(Default)]
pub(crate) struct ProjectPack {
    window: Option<Window>,
    job: Option<Job>,
}

struct Window {
    items: Arc<Vec<Item>>,

    /// Each with the tool it is of, by its index.
    tiles: Vec<(usize, PackItem)>,
    choices: Choices,
    check: Option<Check>,
    checking: Option<JoinHandle<(Vec<Item>, Check)>>,

    /// The imports as they were at the last check: it is made again when they change.
    seen: usize,

    /// The choice changed since the check began.
    again: bool,

    /// Write over a pack that isn't from here.
    replace: bool,

    /// Why the last try failed.
    failed: String,
}

enum Work {
    /// The next tile's turn.
    Next,
    Tile(usize, String, JoinHandle<Result<PackedItem, String>>),
    Write(JoinHandle<Result<Written, String>>),
}

struct Written {
    files: usize,
    check: Check,
}

struct Job {
    work: Work,
    tiles: Vec<(usize, PackItem)>,
    done: usize,
    all: usize,

    /// What the tiles place, and what they are compiled into.
    uses: Vec<(String, String)>,
    scratch: PathBuf,
    items: Arc<Vec<Item>>,
    ticked: BTreeSet<String>,
    pack: PathBuf,
    step: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,

    /// The script line that waits for it.
    waits: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        // The folder was made for this job, by its name.
        if let Some(dir) = self.scratch.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl ProjectPack {
    /// Quitting waits for it.
    pub(crate) fn writing(&self) -> Option<&'static str> {
        self.job.as_ref().map(|_| "the mod pack's export")
    }
}

impl Window {
    fn ticked(&self) -> BTreeSet<String> {
        self.items.iter().map(|i| i.id.clone()).filter(|id| !self.choices.left_out.contains(id)).collect()
    }

    fn ticked_tiles(&self) -> Vec<(usize, PackItem)> {
        self.tiles.iter().filter(|(_, t)| self.choices.tiles.contains(&t.id)).cloned().collect()
    }

    fn tick(&mut self, id: &str, on: bool) {
        if on {
            self.choices.left_out.remove(id)
        } else {
            self.choices.left_out.insert(id.to_owned())
        };
        self.again = true;
    }

    fn tick_tile(&mut self, id: &str, on: bool) {
        if on {
            self.choices.tiles.insert(id.to_owned())
        } else {
            self.choices.tiles.remove(id)
        };
    }
}

/// The first few names, and how many more.
fn some<'a>(names: impl ExactSizeIterator<Item = &'a String>) -> String {
    let more = names.len().saturating_sub(NAMED);
    let first: Vec<&str> = names.take(NAMED).map(|n| n.rsplit('/').next().unwrap_or(n)).collect();
    if more == 0 { first.join(", ") } else { format!("{} and {more} more", first.join(", ")) }
}

/// Each path with what names it, for a tooltip.
fn listed(paths: &BTreeMap<String, String>) -> String {
    let mut lines: Vec<String> = paths.iter().take(20).map(|(p, by)| format!("{p}\n    used by {by}")).collect();
    lines.extend((paths.len() > 20).then(|| format!("and {} more", paths.len() - 20)));
    lines.join("\n")
}

/// What there is to say about a pack: how bad, in short, and the whole of it.
fn report(check: &Check) -> Vec<(Level, String, String)> {
    let mut out = vec![];
    for (name, _, state) in &check.stale {
        out.push((Level::Warning, format!("{name} is not up to date in the game's files"), state.to_string()));
    }

    for (pack, files) in &check.mods {
        out.push((Level::Warning, format!("Players also need {pack}: {} of it", plural(files.len(), "file")), listed(files)));
    }

    if !check.missing.is_empty() {
        let text = format!("{} that nothing has: {}", plural(check.missing.len(), "used file"), some(check.missing.keys()));
        out.push((Level::Warning, text, listed(&check.missing)));
    }

    if !check.not_read.is_empty() {
        let text = format!("The game doesn't read effects and shaders from a mod pack: {}", some(check.not_read.iter()));
        out.push((Level::Warning, text, "It takes them from packs of the movie type only. They are in the pack all the same.".to_owned()));
    }

    if !check.empty.is_empty() {
        let text = format!("Left out, as there is nothing in them: {}", some(check.empty.iter()));
        out.push((Level::Warning, text, check.empty.join("\n")));
    }

    if !check.taken.is_empty() {
        out.push((Level::Note, format!("Taken along, as they are used: {}", some(check.taken.keys())), listed(&check.taken)));
    }

    if !check.replaces.is_empty() {
        let text = format!("In place of the game's own: {}", plural(check.replaces.len(), "file"));
        out.push((Level::Note, text, check.replaces.iter().take(20).cloned().collect::<Vec<_>>().join("\n")));
    }

    out
}

/// What a tool's own To mod pack takes along of the project ([`Editor::pack_along`]), on whatever thread it writes the pack.
pub struct PackAlong {
    project: Project,
    vfs: Arc<wce_vfs::Vfs>,
    game: wce_vfs::GameProfile,
}

impl PackAlong {
    /// Adds to a pack, just written with `files`, the project's files that they and `uses` (path, what uses it) name, and what those use.
    /// What there is to say of it, a line each; the log has all of it.
    ///
    /// # Errors
    ///
    /// As `wce_import::pack::add_used`.
    pub fn add(&self, pack: &Path, files: Vec<(String, Vec<u8>)>, uses: Vec<(String, String)>) -> Result<Vec<String>, String> {
        let check = wce_import::pack::add_used(&self.game, pack, &self.project, &self.vfs, &Made { files, uses })?;
        let said = report(&check);
        for (_, short, all) in &said {
            log::info(format!("{}: {short}\n{all}", pack.display()));
        }

        Ok(said.into_iter().map(|(_, short, _)| short).collect())
    }
}

fn size(bytes: u64) -> String {
    match bytes as f64 / (1024.0 * 1024.0) {
        mb if mb < 0.1 => format!("{} KB", bytes.div_ceil(1024)),
        mb => format!("{mb:.1} MB"),
    }
}

/// The game files an import makes, by the text of its settings file.
pub fn files_of_import(settings: &str) -> Vec<String> {
    let file = wce_import::ImportFile::parse(settings);
    file.map_or(vec![], |f| f.outputs.iter().map(|o| wce_vfs::normalize(&o.file)).collect())
}

impl Editor {
    /// The sources and settings files of the project's imports among what `uses` (path, what uses it) names, and of what those use.
    pub fn import_sources(&self, uses: Vec<(String, String)>) -> Vec<PathBuf> {
        self.vfs().map_or(vec![], |vfs| wce_import::pack::sources_used(&self.import_project(), vfs, uses))
    }

    /// For a tool's own To mod pack: what takes the project's files along that the tool's use.
    pub fn pack_along(&self) -> Option<PackAlong> {
        Some(PackAlong { project: self.import_project(), vfs: self.vfs()?.clone(), game: self.game().clone() })
    }

    fn pack_choices(&self) -> Choices {
        let mut kept = self.tool_settings::<Kept>(SETTINGS).remove(self.game().key).unwrap_or_default();
        if kept.pack.is_empty() {
            let data = self.settings_ref().game_dir().unwrap_or_default().join(self.game().data_dir);
            kept.pack = data.join("wce_project.pack").display().to_string();
        }

        kept
    }

    fn keep_pack_choices(&mut self, choices: &Choices) {
        if *choices != self.pack_choices() {
            let key = self.game().key.to_owned();
            self.update_tool_settings(SETTINGS, |k: &mut Kept| {
                k.insert(key, choices.clone());
            });
        }
    }

    /// What there is to put in a pack now, with the choices kept.
    fn pack_window(&mut self) -> Window {
        let mut tiles = vec![];
        for tool in 0..self.tool_count() {
            if self.tool_supported(tool) {
                let found = self.with_tool_at(tool, |t, e| t.pack_items(e)).unwrap_or_default();
                tiles.extend(found.into_iter().map(|i| (tool, i)));
            }
        }

        let items = Arc::new(items(&self.import_project()));
        let choices = self.pack_choices();
        Window {
            items,
            tiles,
            choices,
            check: None,
            checking: None,
            seen: self.imports_count(),
            again: true,
            replace: false,
            failed: String::new(),
        }
    }

    /// Opens the window.
    pub(crate) fn open_project_pack(&mut self) {
        if self.project_pack.job.is_none() {
            self.project_pack.window = Some(self.pack_window());
        }
    }

    /// The pack a path would replace, if it is mounted: what is only in it is not there once it is written anew.
    fn mounted_name(&self, pack: &Path) -> Option<String> {
        let vfs = self.vfs()?;
        vfs.packs().iter().find(|p| !p.loose && wce_editor_core::document::same_path(&p.path, pack)).map(|p| p.name.clone())
    }

    /// Why a pack can't be written at a path; and if it can once the user says that what is there may go.
    fn pack_problem(&self, choices: &Choices) -> Option<(String, bool)> {
        let pack = Path::new(choices.pack.trim());
        let no = |why: &str| Some((why.to_owned(), false));
        if !pack.extension().is_some_and(|x| x.eq_ignore_ascii_case("pack")) {
            return no("Its name has to end in .pack");
        }

        if !pack.parent().is_some_and(Path::is_dir) {
            return no("There is no such folder");
        }

        let games_own = |p: &&wce_vfs::Pack| !p.loose && !p.is_mod && wce_editor_core::document::same_path(&p.path, pack);
        if self.vfs().is_some_and(|v| v.packs().iter().any(|p| games_own(&p))) {
            return no("This is a pack of the game: choose another name");
        }

        if pack.exists() && !choices.written.contains(&pack.display().to_string()) {
            return Some(("There is a pack of this name, which was not written from here".to_owned(), true));
        }

        None
    }

    /// Starts writing a pack with what is ticked.
    fn start_project_pack(&mut self, w: &Window, waits: bool) -> Result<(), String> {
        if self.project_pack.job.is_some() {
            return Err("a pack is being written already".to_owned());
        }

        if let Some((why, may)) = self.pack_problem(&w.choices)
            && !(may && w.replace)
        {
            return Err(why);
        }

        let mut said = vec![];
        if !self.docs.save_all_without_prompt(&mut said) {
            return Err(said.pop().unwrap_or_else(|| "an open document can't be saved".to_owned()));
        }

        self.follow_saves();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let scratch = std::env::temp_dir().join(format!("wce_project_pack_{}_{stamp}", std::process::id()));
        std::fs::create_dir(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
        let mut tiles = w.ticked_tiles();
        tiles.reverse();
        self.keep_pack_choices(&w.choices);
        self.project_pack.job = Some(Job {
            work: Work::Next,
            done: 0,
            all: tiles.len() + 1,
            tiles,
            uses: vec![],
            scratch: scratch.join("tiles.pack"),
            // Those saved just now too.
            items: Arc::new(items(&self.import_project())),
            ticked: BTreeSet::new(),
            pack: PathBuf::from(w.choices.pack.trim()),
            step: Arc::default(),
            stop: Arc::default(),
            waits,
        });
        if let Some(job) = &mut self.project_pack.job {
            job.ticked = job.items.iter().map(|i| i.id.clone()).filter(|id| !w.choices.left_out.contains(id)).collect();
        }

        Ok(())
    }

    /// Goes on with the job: the next tile, or the pack itself. Its end, once it is there.
    fn step_project_pack(&mut self) -> Option<Result<Written, String>> {
        let job = self.project_pack.job.as_mut()?;
        match std::mem::replace(&mut job.work, Work::Next) {
            Work::Tile(tool, name, worker) if worker.is_finished() => match worker.join() {
                Ok(Ok(packed)) => {
                    job.done += 1;
                    job.uses.extend(packed.uses.into_iter().map(|p| (p, name.clone())));
                    self.with_tool_at(tool, |t, e| t.pack_item_done(e, packed.kept));
                }

                Ok(Err(why)) => return Some(Err(format!("{name}: {why}"))),
                Err(_) => return Some(Err(format!("{name}: its compile stopped, please report this"))),
            },

            Work::Write(worker) if worker.is_finished() => {
                return Some(worker.join().unwrap_or_else(|_| Err("the export stopped: please report this".to_owned())));
            }

            Work::Next => {
                if job.stop.load(Ordering::Relaxed) {
                    return Some(Err("stopped: no pack was written".to_owned()));
                }

                let step = job.step.clone();
                let say = move |what: String| *step.lock().unwrap_or_else(PoisonError::into_inner) = what;
                if let Some((tool, tile)) = job.tiles.pop() {
                    say(tile.name.clone());
                    let scratch = job.scratch.clone();
                    let made = self.with_tool_at(tool, |t, e| t.pack_item_job(e, &tile.id));
                    let run = match made.unwrap_or_else(|| Err("its tool is busy".to_owned())) {
                        Ok(run) => run,
                        Err(why) => return Some(Err(format!("{}: {why}", tile.name))),
                    };
                    let name = tile.name.clone();
                    let worker = std::thread::spawn(move || run(&scratch, &|what| say(format!("{name}: {what}"))));
                    self.project_pack.job.as_mut()?.work = Work::Tile(tool, tile.name, worker);
                } else {
                    say("Writing the pack".to_owned());
                    let (items, ticked, pack) = (job.items.clone(), job.ticked.clone(), job.pack.clone());
                    let (uses, scratch) = (std::mem::take(&mut job.uses), job.scratch.clone());
                    let (project, game) = (self.import_project(), self.game().clone());
                    let Some(vfs) = self.vfs().cloned() else { return Some(Err("the game's packs are not mounted".to_owned())) };
                    let without = self.mounted_name(&pack);
                    let worker = std::thread::spawn(move || {
                        // Without the notes and settings rpfm keeps in every pack.
                        let files = wce_vfs::mod_pack::read_files(&game, &scratch, &|p| !p.ends_with(".rpfm_reserved"))?;
                        let made = Made { files, uses };
                        let check = check(&project, &vfs, &items, &ticked, &made, without.as_deref());
                        let files = write(&game, &pack, &project, &check, &made)?;
                        Ok(Written { files, check })
                    });
                    self.project_pack.job.as_mut()?.work = Work::Write(worker);
                }
            }

            running => job.work = running,
        }

        None
    }

    /// Takes the job's end: the settings, the editor's own files, the log. What there is to say.
    fn end_project_pack(&mut self, result: Result<Written, String>) -> Result<(String, Vec<(Level, String)>, PathBuf), String> {
        let job = self.project_pack.job.take().ok_or("no export")?;
        let written = result?;
        let mut choices = self.pack_choices();
        choices.written.insert(job.pack.display().to_string());
        self.keep_pack_choices(&choices);

        // The editor reads it too: where its files are in it changed.
        if self.mounted_name(&job.pack).is_some()
            && let Err(e) = self.remount_vfs()
        {
            log::error(format!("the game's packs could not be read again: {e}"));
        }

        let bytes = std::fs::metadata(&job.pack).map_or(0, |m| m.len());
        let name = job.pack.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let said = report(&written.check);
        for (_, short, all) in &said {
            log::info(format!("{name}: {short}\n{all}"));
        }

        let said = said.into_iter().map(|(level, short, _)| (level, short)).collect();
        Ok((format!("Wrote {name}: {}, {}", plural(written.files, "file"), size(bytes)), said, job.pack.clone()))
    }

    /// Per frame: the job, when no script waits for it, and the check of what is ticked.
    pub(crate) fn poll_project_pack(&mut self) {
        if self.project_pack.job.as_ref().is_some_and(|j| !(j.waits && self.running_script()))
            && let Some(result) = self.step_project_pack()
        {
            match self.end_project_pack(result) {
                Ok((text, said, pack)) => {
                    self.project_pack.window = None;
                    self.notify(Notice::new(text, said, vec![Action::Folder(pack)]).lasting(30.0));
                }

                Err(why) => match &mut self.project_pack.window {
                    Some(w) => w.failed = why,
                    None => self.notify(Notice::error(&format!("The mod pack was not written: {why}"))),
                },
            }
        }

        let Some(mut w) = self.project_pack.window.take() else { return };
        if w.checking.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some((items, check)) = w.checking.take().and_then(|c| c.join().ok())
        {
            w.items = Arc::new(items);
            w.check = Some(check);
        }

        // Something was imported, made again or deleted meanwhile.
        let seen = self.imports_count();
        w.again |= std::mem::replace(&mut w.seen, seen) != seen;

        if w.again
            && w.checking.is_none()
            && self.project_pack.job.is_none()
            && let Some(vfs) = self.vfs().cloned()
        {
            w.again = false;
            let (project, out) = (self.import_project(), w.choices.left_out.clone());
            let without = self.mounted_name(Path::new(w.choices.pack.trim()));
            w.checking = Some(std::thread::spawn(move || {
                let items = items(&project);
                let ticked = items.iter().map(|i| i.id.clone()).filter(|id| !out.contains(id)).collect();
                let check = check(&project, &vfs, &items, &ticked, &Made::default(), without.as_deref());
                (items, check)
            }));
        }

        self.project_pack.window = Some(w);
    }

    /// The list of what there is.
    fn draw_pack_items(&mut self, w: &mut Window) -> Vec<String> {
        let mut waiting = vec![];
        let tiles = w.tiles.clone();
        if !tiles.is_empty() {
            let on = tiles.iter().filter(|(_, t)| w.choices.tiles.contains(&t.id)).count();
            if let Some(all) = group_head("Tiles", on, tiles.len()) {
                tiles.iter().for_each(|(_, t)| w.tick_tile(&t.id, all));
            }

            if group_open("Tiles", on, tiles.len()) {
                for (tool, t) in &tiles {
                    let mut on = w.choices.tiles.contains(&t.id);
                    if gui::checkbox(&format!("{}##{}", t.name, t.id), &mut on) {
                        w.tick_tile(&t.id, on);
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(&t.about);
                    }

                    if on {
                        gui::indent(gui::frame_height());
                        if let Some(Some(why)) = self.with_tool_at(*tool, |tool, e| tool.draw_pack_item(e, &t.id)) {
                            waiting.push(format!("{}: {why}", t.name));
                        }

                        gui::unindent(gui::frame_height());
                    }
                }

                gui::tree_pop();
            }
        }

        let items = w.items.clone();
        for group in Group::ALL {
            let these: Vec<&Item> = items.iter().filter(|i| i.group == group).collect();
            if these.is_empty() {
                continue;
            }

            let on = these.iter().filter(|i| !w.choices.left_out.contains(&i.id)).count();
            if let Some(all) = group_head(group.label(), on, these.len()) {
                these.iter().for_each(|i| w.tick(&i.id, all));
            }

            if group_open(group.label(), on, these.len()) {
                for i in &these {
                    let mut on = !w.choices.left_out.contains(&i.id);
                    if gui::checkbox(&format!("{}##{}", i.name, i.id), &mut on) {
                        w.tick(&i.id, on);
                    }

                    if gui::is_item_hovered() {
                        let files: Vec<&str> = i.files.iter().take(20).map(String::as_str).collect();
                        gui::set_tooltip(&files.join("\n"));
                    }
                }

                gui::tree_pop();
            }
        }

        waiting
    }

    /// What the pack will be: its place, what is in it, what to know.
    fn draw_pack_report(&mut self, w: &mut Window) -> bool {
        gui::text_disabled("Mod pack");
        if gui::is_item_hovered() {
            gui::set_tooltip("The game loads it from its data folder, once it is ticked in the launcher's mod manager.");
        }

        let browse = format!("{}  Browse##project_pack", icons::FOLDER_OPEN);
        gui::set_next_item_width((gui::content_region_avail().x - gui::button_width(&browse) - gui::item_spacing().x).max(60.0));
        if gui::input_text("##project_pack_path", Some("the .pack file"), &mut w.choices.pack, 1024, 0) {
            (w.replace, w.again) = (false, true);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(&w.choices.pack);
        }

        gui::same_line();
        if gui::button(&browse) {
            let filter = (FILTER.0.to_owned(), FILTER.1.to_owned());
            crate::file_dialogs::ask_file("project_pack.pack", true, Path::new(&w.choices.pack), &[filter]);
        }

        if let Some(p) = crate::file_dialogs::answer("project_pack.pack") {
            w.choices.pack = p.with_extension("pack").display().to_string();
            (w.replace, w.again) = (false, true);
        }

        let mut fine = true;
        if let Some((why, may)) = self.pack_problem(&w.choices) {
            marked_text(if may { Level::Warning } else { Level::Error }, &why);
            if may {
                gui::checkbox("Write over it##project_pack", &mut w.replace);
                if gui::is_item_hovered() {
                    gui::set_tooltip("All that is in it now goes.");
                }
            }

            fine = may && w.replace;
        }

        gui::spacing();
        match &w.check {
            None => gui::text_disabled("Looking at what is used..."),
            Some(c) => {
                let tiles = w.ticked_tiles().len();
                let with = if tiles == 0 { String::new() } else { format!(", and {}", plural(tiles, "tile")) };
                let files = format!("{}, {}", plural(c.files.len(), "file"), size(c.files.values().sum()));
                gui::text(&match (c.files.is_empty(), tiles) {
                    (true, 1..) => plural(tiles, "tile"),
                    _ => format!("{files}{with}"),
                });
                if tiles > 0 && gui::is_item_hovered() {
                    gui::set_tooltip(
                        "What the tiles use is looked at once they are compiled: the notice at the end says what there is to know.",
                    );
                }

                gui::spacing();
                let mut reimport = None;
                for (n, (level, short, all)) in report(c).into_iter().enumerate() {
                    gui::begin_group();
                    marked_text(level, &short);
                    gui::end_group();
                    if gui::is_item_hovered() {
                        gui::set_tooltip(&all);
                    }

                    // The imports come first in the report.
                    if let Some((_, settings, _)) = c.stale.get(n)
                        && gui::small_button(&format!("{}  Reimport##stale{n}", icons::REFRESH_CW))
                    {
                        reimport = Some(settings.clone());
                    }
                }

                if let Some(settings) = reimport {
                    self.reimport_for_pack(settings);
                    w.again = true;
                }
            }
        }

        if !w.failed.is_empty() {
            gui::spacing();
            marked_text(Level::Error, &format!("Not written. {}", crate::imports::sentence(&w.failed)));
        }

        fine
    }

    pub(crate) fn draw_project_pack(&mut self) {
        let Some(mut w) = self.project_pack.window.take() else { return };
        if !gui::is_popup_open(TITLE) && !gui::is_any_popup_open() {
            gui::open_popup(TITLE);
        }

        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5), gui::COND_APPEARING, gui::v2(0.5, 0.5));
        gui::set_next_window_size(gui::v2(860.0, 520.0), gui::COND_APPEARING);
        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_NO_SAVED_SETTINGS) {
            self.project_pack.window = Some(w);
            return;
        }

        let running = self.project_pack.job.as_ref().map(|j| {
            let step = j.step.lock().unwrap_or_else(PoisonError::into_inner).clone();
            (j.done, j.all, step, j.stop.load(Ordering::Relaxed))
        });
        let footer = gui::frame_height_with_spacing() + gui::item_spacing().y;
        let height = gui::content_region_avail().y - footer;
        gui::begin_disabled(running.is_some());
        let mut waiting = vec![];
        if gui::begin_child("##items", gui::v2(360.0, height), gui::CHILD_BORDERS, 0) {
            if w.items.is_empty() && w.tiles.is_empty() {
                gui::text_disabled("The project has nothing for the game yet.");
            }

            waiting = self.draw_pack_items(&mut w);
        }

        gui::end_child();
        gui::same_line();
        let mut fine = true;
        if gui::begin_child("##pack", gui::v2(0.0, height), gui::CHILD_BORDERS, 0) {
            fine = self.draw_pack_report(&mut w);
        }

        gui::end_child();
        gui::end_disabled();

        if let Some((done, all, step, stopping)) = running {
            let cancel = if stopping { "Stopping..." } else { "Cancel" };
            let width = gui::content_region_avail().x - gui::button_width(cancel) - gui::item_spacing().x;
            gui::progress_bar(done as f32 / all as f32, width, &step);
            gui::same_line();
            gui::begin_disabled(stopping);
            if gui::button(&format!("{cancel}##project_pack"))
                && let Some(job) = &self.project_pack.job
            {
                job.stop.store(true, Ordering::Relaxed);
            }

            gui::end_disabled();
            if gui::is_item_hovered() {
                gui::set_tooltip("Stops after the tile it is at. No pack is written.");
            }
        } else {
            let label = format!("{}  Write the pack", icons::PACKAGE);
            let width = gui::button_width(&label).max(120.0);
            let cancel = gui::button_width("Close");
            let nothing = w.ticked().is_empty() && w.ticked_tiles().is_empty();
            let why = waiting.first().map(|why| crate::imports::sentence(why)).or_else(|| nothing.then(|| "Nothing is ticked".to_owned()));
            gui::align_text_to_frame_padding();
            gui::text_disabled(why.as_deref().unwrap_or(if w.checking.is_some() || w.again { "Looking at what is used..." } else { "" }));
            gui::same_line_at(gui::cursor_pos_x() + gui::content_region_avail().x - width - cancel - gui::item_spacing().x);
            let tip = "Saves what is open, compiles the tiles ticked and writes the pack anew.";
            let go = styled::primary_button(&label, width, why.is_none() && fine, tip);
            gui::same_line();
            let escape = gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_popup_over_open() && !gui::is_any_item_active();
            if gui::button("Close##project_pack") || escape {
                self.keep_pack_choices(&w.choices);
                gui::close_current_popup();
                gui::end_popup();
                return;
            }

            if go {
                w.failed = self.start_project_pack(&w, false).err().unwrap_or_default();
            }
        }

        self.project_pack.window = Some(w);
        gui::end_popup();
    }
}

/// The box before a group's name, which ticks all of it or none; what it was set to.
fn group_head(label: &str, on: usize, all: usize) -> Option<bool> {
    let mut ticked = on == all;
    let clicked = gui::checkbox(&format!("##all_{label}"), &mut ticked);
    if gui::is_item_hovered() {
        gui::set_tooltip(if ticked { "Takes all of them out." } else { "Ticks all of them." });
    }

    gui::same_line();
    clicked.then_some(ticked)
}

fn group_open(label: &str, on: usize, all: usize) -> bool {
    let count = if on == all { format!("{all}") } else { format!("{on} of {all}") };
    gui::set_next_item_open(all <= 12, gui::COND_APPEARING);
    gui::tree_node_id(label, &format!("{label}  ({count})"))
}

const USAGE: &str =
    "project_pack list | open | close | tick <name>|all | untick <name>|all | answer <tile> <answer> | check | write <pack> [overwrite]";

/// The window of a command: the one open, or one made for it.
fn with_window<R>(e: &mut Editor, f: impl FnOnce(&mut Editor, &mut Window) -> R) -> R {
    let open = e.project_pack.window.take();
    let shown = open.is_some();
    let mut w = open.unwrap_or_else(|| e.pack_window());
    let r = f(e, &mut w);
    if shown {
        e.project_pack.window = Some(w);
    } else {
        e.keep_pack_choices(&w.choices);
    }

    r
}

/// If a command's word means an item: its path, or one of the folders or the file in it.
fn named(id: &str, word: &str) -> bool {
    id.eq_ignore_ascii_case(word) || id.split('/').any(|p| p.eq_ignore_ascii_case(word))
}

fn tick(e: &mut Editor, name: &str, on: bool) -> CommandResult {
    with_window(e, |_, w| {
        let is = |id: &str, n: &str| name == "all" || n.eq_ignore_ascii_case(name) || named(id, name);
        let items: Vec<String> = w.items.iter().filter(|i| is(&i.id, &i.name)).map(|i| i.id.clone()).collect();
        let tiles: Vec<String> = w.tiles.iter().filter(|(_, t)| is(&t.id, &t.name)).map(|(_, t)| t.id.clone()).collect();
        items.iter().for_each(|id| w.tick(id, on));
        tiles.iter().for_each(|id| w.tick_tile(id, on));
        match items.len() + tiles.len() {
            0 => CommandResult::fail(format!("{name}: nothing of the project is called that (project_pack list)")),
            n => CommandResult::success(format!("{} {}", plural(n, "item"), if on { "ticked" } else { "unticked" })),
        }
    })
}

fn told(said: &[(Level, String, String)]) -> String {
    said.iter().map(|(_, short, all)| format!("\n{short}\n    {}", all.replace('\n', "\n    "))).collect()
}

fn write_command(e: &mut Editor, args: &[String]) -> CommandResult {
    if e.project_pack.job.as_ref().is_some_and(|j| j.waits) {
        let Some(result) = e.step_project_pack() else { return CommandResult::success("").again() };
        return match e.end_project_pack(result) {
            Ok((text, said, _)) => {
                let lines: Vec<String> = std::iter::once(text).chain(said.into_iter().map(|(_, s)| s)).collect();
                CommandResult::success(lines.join("\n"))
            }

            Err(why) => CommandResult::fail(format!("no pack was written: {why}")),
        };
    }

    let overwrite = args.last().is_some_and(|a| a == "overwrite");
    let path = args[..args.len() - usize::from(overwrite)].join(" ");
    if path.is_empty() {
        return CommandResult::fail(USAGE);
    }

    let waits = e.in_script();
    let started = with_window(e, |e, w| {
        w.choices.pack = path;
        w.replace = overwrite;
        e.start_project_pack(w, waits)
    });
    match started {
        Err(why) => CommandResult::fail(why),
        Ok(()) if waits => CommandResult::success("").again(),
        Ok(()) => CommandResult::success("writing the pack"),
    }
}

pub(crate) fn register(c: &mut CommandRegistry<Editor>) {
    c.add("project_pack", USAGE, "all that the project has for the game as one mod pack; a script waits for it", |e, a| {
        if let Some(why) = e.import_blocked() {
            return CommandResult::fail(why);
        }

        let name = a.get(1..).unwrap_or_default().join(" ");
        match a.first().map(String::as_str) {
            Some("list") => with_window(e, |_, w| {
                let mark = |on: bool| if on { "x" } else { " " };
                let tiles = w.tiles.iter().map(|(_, t)| format!("[{}] Tiles: {}", mark(w.choices.tiles.contains(&t.id)), t.id));
                let items =
                    w.items.iter().map(|i| format!("[{}] {}: {}", mark(!w.choices.left_out.contains(&i.id)), i.group.label(), i.id));
                let all: Vec<String> = tiles.chain(items).collect();
                CommandResult::success(if all.is_empty() { "the project has nothing for the game yet".to_owned() } else { all.join("\n") })
            }),
            Some("open") => {
                e.open_project_pack();
                CommandResult::success("").wait(3)
            }

            Some("close") => {
                if let Some(w) = e.project_pack.window.take() {
                    e.keep_pack_choices(&w.choices);
                }

                CommandResult::success("").wait(2)
            }

            Some("tick") => tick(e, &name, true),
            Some("untick") => tick(e, &name, false),
            Some("answer") if a.len() > 2 => with_window(e, |e, w| {
                let (tile, answer) = (a[1..a.len() - 1].join(" "), &a[a.len() - 1]);
                let Some((tool, t)) = w.tiles.iter().find(|(_, t)| named(&t.id, &tile)) else {
                    return CommandResult::fail(format!("no tile {tile}"));
                };
                match e.with_tool_at(*tool, |tool, e| tool.answer_pack_item(e, &t.id, answer)) {
                    Some(Ok(())) => CommandResult::success(""),
                    Some(Err(why)) => CommandResult::fail(why),
                    None => CommandResult::fail("its tool is busy"),
                }
            }),
            Some("check") => with_window(e, |e, w| {
                let Some(vfs) = e.vfs().cloned() else { return CommandResult::fail("the game's packs are not mounted") };
                w.items = Arc::new(items(&e.import_project()));
                let without = e.mounted_name(Path::new(w.choices.pack.trim()));
                let c = check(&e.import_project(), &vfs, &w.items, &w.ticked(), &Made::default(), without.as_deref());
                CommandResult::success(format!("{}{}", plural(c.files.len(), "file"), told(&report(&c))))
            }),
            Some("write") => write_command(e, &a[1..]),
            _ => CommandResult::fail(USAGE),
        }
    });
}
