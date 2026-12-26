//! Asset import in the editor, over `wce_import`: File > Import..., files dropped on the window, and the commands `import`, `reimport`,
//! `delete_import` and `imports`. The work goes on a thread, one import at a time.
//!
//! What a user asks for is imported at once when nothing about it is unclear or wrong ([`Ask::IfNeeded`]); otherwise the dialog
//! ([`dialog`]) opens. How it ended is a notice ([`notice`]) with what can be done about it. Everything imported is in a panel
//! ([`panel`]), kept up to date by [`watch`]. A command says how it ended in the log and never opens a dialog; a script waits for it.

mod dialog;
mod drop;
mod notice;
mod panel;
mod users;
mod watch;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_foundation::log;
use wce_import::events::{EventFiles, keep};
use wce_import::skeleton::{self, Skeletons};
use wce_import::{
    Asset, Batch, Choices, Kind, Level, Outcome, Owners, Problem, Project, Refused, Wanted, delete, delete_leftovers, find, import_one,
    list, look, names, reimport, undo,
};
use wce_scene::render_scene::DocumentId;

use crate::editor::Editor;
use crate::gui;
use crate::tool::{ImportedAsset, UseAt};
pub(crate) use notice::{Action, Notice, marked_text, sentence};

#[derive(Default)]
pub(crate) struct Imports {
    job: Option<Job>,

    /// What was asked for while an import was running.
    next: VecDeque<Order>,
    dialog: Option<dialog::Dialog>,
    notices: Vec<Notice>,
    watch: watch::Watch,
    panel: panel::Panel,
    drops: drop::Drops,
    users: users::Users,

    /// The mounted files' skeletons, with the mount they are of; None: not asked for yet, or one of them changed.
    skeletons: Option<(u64, Arc<Skeletons>)>,

    /// Something imported whose place the user chooses from a list, which opens in this frame.
    placing: Option<(ImportedAsset, Vec<(String, String)>, bool)>,
    place_filter: String,

    /// The dock the Log is in this frame (0: it is not shown): where the panel goes in a layout that has no place for it.
    pub(crate) dock: crate::gui::ImGuiID,
    pub(crate) no_place: bool,
}

/// What an asset on its way in comes from.
#[derive(Clone, Debug)]
enum Origin {
    Files(Vec<PathBuf>),

    /// The settings file of its last import.
    Settings(PathBuf),
}

/// An asset on its way in: a line of the dialog.
#[derive(Clone, Debug)]
struct Row {
    origin: Origin,
    choices: Choices,

    /// As it was looked at, with the choices.
    asset: Asset,

    /// What the last try to import it said.
    tried: Vec<Problem>,
}

impl Row {
    fn new(origin: Origin, choices: &Choices, asset: Asset) -> Self {
        Self { origin, choices: choices.clone(), asset, tried: vec![] }
    }

    fn problems(&self) -> impl Iterator<Item = &Problem> {
        self.asset.problems.iter().chain(&self.tried)
    }

    fn blocked(&self) -> bool {
        self.problems().any(Problem::blocks)
    }

    /// Looks at its files again, with its choices.
    fn look(&self, project: &Project) -> Self {
        let batch = match &self.origin {
            Origin::Files(files) => look(project, files, &self.choices),
            Origin::Settings(settings) => reimport(project, settings, &self.choices),
        };
        let mut out = Self { tried: vec![], ..self.clone() };
        match batch.assets.into_iter().next() {
            Some(asset) => out.asset = asset,
            None => out.asset.problems = batch.refused.into_iter().map(|r| Problem::error(r.why)).collect(),
        }

        out
    }
}

/// What an import was asked for turned out to be.
#[derive(Default)]
struct Found {
    rows: Vec<Row>,
    refused: Vec<Refused>,
}

impl Found {
    fn files(project: &Project, paths: &[PathBuf], choices: &Choices) -> Self {
        let batch = look(project, paths, choices);
        let row = |a: Asset| Row::new(Origin::Files(a.sources.iter().map(|s| s.from.clone()).collect()), choices, a);
        Self { rows: batch.assets.into_iter().map(row).collect(), refused: batch.refused }
    }

    /// Adds what was imported before.
    fn again(&mut self, project: &Project, settings: &Path, choices: &Choices) {
        let batch = reimport(project, settings, choices);
        self.rows.extend(batch.assets.into_iter().map(|a| Row::new(Origin::Settings(settings.to_path_buf()), choices, a)));
        self.refused.extend(batch.refused);
    }

    /// Adds the textures that models need and only this machine has.
    fn textures(&mut self, project: &Project, wanted: &[Wanted]) {
        for (choices, batch) in wce_import::textures(project, wanted) {
            let row = |a: Asset| Row::new(Origin::Files(a.sources.iter().map(|s| s.from.clone()).collect()), &choices, a);
            self.rows.extend(batch.assets.into_iter().map(row));
            self.refused.extend(batch.refused);
        }
    }

    /// Adds an asset looked at by its settings file.
    fn add(&mut self, batch: Batch, settings: &Path) {
        self.rows.extend(batch.assets.into_iter().map(|a| Row::new(Origin::Settings(settings.to_path_buf()), &Choices::default(), a)));
        self.refused.extend(batch.refused);
    }
}

/// When the dialog opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Never,

    /// When something is unclear or wrong.
    IfNeeded,
    Always,
}

/// Where files were dropped on the 3D view.
#[derive(Clone, Debug)]
struct DropAt {
    tool: String,
    doc: DocumentId,

    at: UseAt,

    /// The game's folder of the models that belong there ([`crate::tool::DropPlace`]); None: the tool can't tell yet.
    near: Option<String>,

    /// The skeleton of what is there.
    skeleton: Option<String>,
}

/// Who asked for an import, which says how its end is told.
#[derive(Default)]
enum By {
    #[default]
    User,

    /// Files the user dropped on the 3D view.
    Drop(DropAt),

    /// Files that changed on disk, with nobody there to answer a dialog.
    Watch,

    /// Game files to make of what came from a teammate.
    Rebuild,

    /// The textures of models that were just imported, which are told of with them.
    Textures(Box<Ended>),

    /// A command: it is said in the status bar and the log. The script line that waits for it.
    Command(Option<(String, Vec<String>)>),
}

/// An import that was asked for.
struct Order {
    find: Box<dyn FnOnce(&Project) -> Found + Send>,
    ask: Ask,
    by: By,
}

/// Where a dropped model went.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed {
    doc: DocumentId,

    /// The document's version with it; None: it was there already.
    version: Option<u64>,
}

/// An import that ended, until it is told of.
struct Ended {
    done: Done,
    by: By,

    /// The document that the one dropped was placed in, and that one's version then; or why it was not.
    placed: Option<Result<Placed, String>>,

    /// When it began, by the editor's clock.
    began: f64,
}

struct Job {
    worker: JoinHandle<Done>,
    progress: Arc<Progress>,
    by: By,

    /// The editor's clock when it began.
    began: f64,
}

/// What the import's thread tells while it works.
#[derive(Default)]
struct Progress {
    /// How many are done, of how many, and which is next.
    at: Mutex<(usize, usize, String)>,

    /// Game files of textures made since the editor last took them: what draws with them needn't wait for the others.
    ready: Mutex<Vec<String>>,
    stop: AtomicBool,
}

#[derive(Default)]
struct Done {
    /// Each with its outcome; None: it wasn't tried.
    rows: Vec<(Row, Option<Outcome>)>,
    refused: Vec<Refused>,

    /// The dialog has to open first.
    asks: bool,
}

impl Done {
    fn outcomes(&self) -> impl Iterator<Item = &Outcome> {
        self.rows.iter().filter_map(|(_, o)| o.as_ref())
    }
}

impl Imports {
    /// Cards are at the bottom right of the window, or an import that shows one is under way.
    pub(crate) fn shows_cards(&self) -> bool {
        !self.notices.is_empty() || self.job.is_some()
    }

    /// Quitting waits for it.
    pub(crate) fn writing(&self) -> Option<&'static str> {
        self.job.as_ref().map(|_| "the import")
    }
}

pub(crate) fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The game files an outcome touched.
fn touched<'a>(outcomes: impl IntoIterator<Item = &'a Outcome>) -> Vec<String> {
    outcomes.into_iter().flat_map(|o| o.written.iter().chain(&o.deleted)).cloned().collect()
}

/// What an import says in the log.
fn log_outcomes(done: &Done) {
    for o in done.outcomes() {
        for p in &o.problems {
            let line = format!("{}: {p}", o.asset);
            match p.level {
                Level::Note => log::info(line),
                Level::Warning => log::warn(line),
                Level::Question | Level::Error => log::error(line),
            }
        }
    }

    for r in &done.refused {
        log::error(format!("{}: {}", r.path.display(), r.why));
    }
}

/// An import's one line summary; false when something was not imported.
fn summary(done: &Done) -> (bool, String) {
    let imported = done.outcomes().filter(|o| o.imported()).count();
    let mut said = format!("{} imported", plural(imported, "asset"));
    let failed = done.outcomes().filter(|o| !o.imported()).map(|o| {
        let why = o.problems.iter().find(|p| p.blocks()).map_or(String::new(), ToString::to_string);
        format!("{}: {why}", o.asset)
    });
    let failed: Vec<String> = failed.chain(done.refused.iter().map(|r| format!("{}: {}", r.path.display(), r.why))).collect();
    if let Some(first) = failed.first() {
        let more = if failed.len() > 1 { format!(" (and {} more, in the log)", failed.len() - 1) } else { String::new() };
        said = format!("{said}, {} not. {first}{more}", failed.len());
    }

    (failed.is_empty(), said)
}

/// The warnings of a user's import, those that say the same of several assets in one line.
fn warnings<'a>(outcomes: impl ExactSizeIterator<Item = &'a Outcome>) -> Vec<String> {
    let many = outcomes.len() > 1;

    // What it says, without the paths and packs in it.
    let kin = |text: &str| {
        let words: String = text.split('`').step_by(2).collect();
        let words = words.split('(').map(|w| w.rsplit(')').next().unwrap_or_default()).collect::<String>();
        words.rsplit_once(": ").map_or(words.clone(), |(before, _)| before.to_owned())
    };
    let mut said: Vec<(String, String, &str, usize)> = vec![];
    for o in outcomes {
        let name = o.asset.rsplit('/').next().unwrap_or_default();
        for p in o.problems.iter().filter(|p| p.level == Level::Warning) {
            let kin = kin(&p.text);
            match said.iter_mut().find(|s| s.0 == kin) {
                Some(s) => s.3 += 1,
                None => said.push((kin, name.to_owned(), &p.text, 0)),
            }
        }
    }

    let line = |(_, name, text, more): (String, String, &str, usize)| match (many, more) {
        (false, _) => notice::sentence(text),
        (true, 0) => format!("{name}: {text}"),
        (true, more) => format!("{name}, and {more} more like it: {text}"),
    };
    said.into_iter().map(line).collect()
}

/// Finds what was asked for and imports it, unless the dialog has to open first.
///
/// `along`: the textures that its models need are imported too, before it ends.
fn work(
    project: &Project,
    packs: wce_import::GamePacks<'_>,
    find: impl FnOnce(&Project) -> Found,
    ask: Ask,
    along: bool,
    progress: &Progress,
) -> Done {
    let mut found = find(project);

    // The skeletons first, for what moves on them; the textures before the models: one says which of its own are nowhere.
    found.rows.sort_by_key(|r| match r.asset.kind {
        Some(Kind::Skeleton) => 0,
        Some(Kind::Building | Kind::UnitPart | Kind::Prop) => 2,
        _ => 1,
    });
    let unclear = || found.rows.iter().any(Row::blocked);
    if !found.rows.is_empty() && (ask == Ask::Always || ask == Ask::IfNeeded && unclear()) {
        return Done { rows: found.rows.into_iter().map(|r| (r, None)).collect(), refused: found.refused, asks: true };
    }

    let mut owners = Owners::of(project);
    let mut rows = import_all(project, packs, found.rows, &mut owners, progress);
    let wanted: Vec<Wanted> = rows.iter().filter_map(|(_, o)| o.as_ref()).flat_map(|o| o.wanted.iter().cloned()).collect();
    if along && !wanted.is_empty() {
        let mut textures = Found::default();
        textures.textures(project, &wanted);
        found.refused.extend(textures.refused);
        rows.extend(import_all(project, packs, textures.rows, &mut owners, progress));
    }

    Done { rows, refused: found.refused, asks: false }
}

/// Imports assets one after the other, until it is told to stop.
fn import_all(
    project: &Project,
    packs: wce_import::GamePacks<'_>,
    found: Vec<Row>,
    owners: &mut Owners,
    progress: &Progress,
) -> Vec<(Row, Option<Outcome>)> {
    let all = found.len();
    let mut project = project.clone();
    let mut rows = vec![];
    for (i, mut row) in found.into_iter().enumerate() {
        if progress.stop.load(Ordering::Relaxed) {
            rows.push((row, None));
            continue;
        }

        log::info(format!("importing {} of {all}: {}", i + 1, row.asset.name));
        *progress.at.lock().unwrap_or_else(PoisonError::into_inner) = (i, all, row.asset.name.clone());
        let known = row.asset.problems.len();
        let outcome = import_one(&mut project, owners, row.asset.clone(), packs);
        if !outcome.imported() {
            row.tried = outcome.problems.get(known..).unwrap_or_default().to_vec();
        }

        if row.asset.kind == Some(Kind::Texture) {
            progress.ready.lock().unwrap_or_else(PoisonError::into_inner).extend(outcome.written.iter().cloned());
        }

        rows.push((row, Some(outcome)));
    }

    rows
}

/// What the tools and the notices know of something imported.
fn imported_asset(settings: &Path, kind: Kind, target: &str) -> ImportedAsset {
    let file = settings.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = file.strip_suffix(wce_import::settings::ENDING).unwrap_or(&file).to_owned();
    let folder = format!("{}/", wce_import::building::FOLDER);
    let building = if kind == Kind::Building { target.strip_prefix(&folder).map(str::to_owned) } else { None };
    let (stem, ending) = names::split(&name);
    let model = match kind {
        Kind::UnitPart | Kind::Prop => Some(format!("{target}/{}.rigid_model_v2", names::game_name(stem))),
        Kind::Ready if ending == "rigid_model_v2" && target.starts_with("variantmeshes/") => {
            Some(format!("{target}/{}.{ending}", names::game_name(stem)))
        }

        _ => None,
    };
    let skinned = matches!(kind, Kind::UnitPart | Kind::Prop).then_some(kind == Kind::UnitPart);
    let clip = match kind {
        Kind::Clip => Some(format!("{target}/{}.anim", names::game_name(stem))),
        Kind::Ready if ending == "anim" && !target.starts_with(skeleton::FOLDER) => {
            Some(format!("{target}/{}.anim", names::game_name(stem)))
        }
        _ => None,
    };
    ImportedAsset { name, building, model, skinned, clip }
}

/// The model or animation of an import with one, when it was imported.
fn one_model(done: &Done) -> Option<ImportedAsset> {
    let asset = |r: &Row| imported_asset(&r.asset.settings_path(), r.asset.kind.unwrap_or(Kind::Ready), &r.asset.target);
    let mut models =
        done.rows.iter().map(|(r, o)| (asset(r), o)).filter(|(a, _)| a.building.is_some() || a.model.is_some() || a.clip.is_some());
    let ((asset, outcome), None) = (models.next()?, models.next()) else { return None };
    outcome.as_ref().is_some_and(Outcome::imported).then_some(asset)
}

/// The textures of new models that the game has others of by the same names, and what to say of them.
fn theirs<'a>(outcomes: impl Iterator<Item = &'a Outcome>) -> Option<(Vec<Wanted>, String)> {
    let mut found: Vec<Wanted> = vec![];
    for w in outcomes.flat_map(|o| &o.theirs) {
        if !found.iter().any(|f| f.game == w.game) {
            found.push(w.clone());
        }
    }

    let names: Vec<&str> = found.iter().map(|w| w.game.rsplit('/').next().unwrap_or_default()).collect();
    let note = format!("The game has textures of these names, and its own are used, not your files: {}", names.join(", "));
    (!found.is_empty()).then_some((found, note))
}

/// The textures imported for models, and a line for each that was not.
fn textures_said(done: Done) -> (Vec<(ImportedAsset, PathBuf, Outcome)>, Vec<(Level, String)>) {
    let (mut ended, mut said, mut stopped) = (vec![], vec![], 0);
    said.extend(
        warnings(done.outcomes().filter(|o| o.imported()).collect::<Vec<_>>().into_iter()).into_iter().map(|w| (Level::Warning, w)),
    );
    for (row, outcome) in done.rows {
        match outcome {
            Some(o) if o.imported() => {
                let settings = row.asset.settings_path();
                ended.push((imported_asset(&settings, Kind::Texture, &row.asset.target), settings, o));
            }

            Some(_) => {
                let why = row.problems().find(|p| p.blocks()).map_or("", |p| &p.text);
                said.push((Level::Warning, format!("{} was not imported: {why}", row.asset.name)));
            }

            None => stopped += 1,
        }
    }

    if stopped > 0 {
        said.push((Level::Warning, format!("{} not imported: stopped", plural(stopped, "texture"))));
    }

    said.extend(done.refused.iter().map(|r| (Level::Warning, format!("{}: {}", r.path.display(), r.why))));
    (ended, said)
}

impl Editor {
    pub(crate) fn import_project(&self) -> Project {
        Project::new(self.projects_dir(), self.settings_ref().paths().config_dir())
    }

    /// The project with the skeletons that parts of units can have, which are read when one needs them.
    fn importer(&mut self) -> Project {
        let project = self.import_project();
        let Some(vfs) = self.vfs().cloned() else { return project };
        let mount = self.renderer_generation;
        let known = self.imports.skeletons.as_ref().filter(|(of, _)| *of == mount).map(|(_, s)| s.clone());
        let skeletons = known.unwrap_or_else(|| {
            let (mounted, own) = (vfs.clone(), project.clone());
            let read = move || {
                let name = |p: &str| names::split(p.rsplit('/').next().unwrap_or_default()).0.to_owned();
                let mut all: Vec<(String, Vec<u8>)> =
                    vfs.list(skeleton::FOLDER, ".anim").iter().filter_map(|p| Some((name(p), vfs.read(p).ok()?))).collect();

                // The bone tables of the project's own, which no game file has.
                for (settings, file) in
                    own.imports().into_iter().filter_map(|(s, f)| Some((s, f.ok()?))).filter(|(_, f)| f.kind == Kind::Skeleton)
                {
                    for source in file.sources.iter().filter(|s| s.file.to_ascii_lowercase().ends_with(skeleton::TABLE)) {
                        let bytes = std::fs::read(settings.with_file_name(&source.file));
                        all.extend(bytes.ok().map(|b| (source.file.to_ascii_lowercase(), b)));
                    }
                }

                all
            };
            let clips = move |show: &mut dyn FnMut(&[u8])| {
                for path in mounted.list("animations/", ".anim").into_iter().filter(|p| !p.starts_with(skeleton::FOLDER)) {
                    if let Ok(bytes) = mounted.read(path) {
                        show(&bytes);
                    }
                }
            };
            Arc::new(Skeletons::new(read).with_clips(clips))
        });
        self.imports.skeletons = Some((mount, skeletons.clone()));
        project.with_skeletons(skeletons)
    }

    /// Files of the loose folders changed: the skeletons may have.
    pub(crate) fn import_files_changed(&mut self, paths: &[String]) {
        if paths.iter().any(|p| p.starts_with(skeleton::FOLDER)) {
            self.imports.skeletons = None;
        }
    }

    /// Why nothing can be imported now: the files made are Attila's.
    pub(crate) fn import_blocked(&self) -> Option<String> {
        let game = self.game();
        let attila = game.key == wce_vfs::GameProfile::ATTILA.key;
        if self.first_run {
            Some("The game folder is not set".to_owned())
        } else {
            (!attila).then(|| format!("Import makes files for Total War: Attila only so far, not for {}", game.display_name))
        }
    }

    /// When an import a user asks for opens the dialog.
    fn import_ask(&self) -> Ask {
        if self.settings_ref().imports.always_ask { Ask::Always } else { Ask::IfNeeded }
    }

    fn order_import(&mut self, order: Order) {
        if self.imports.job.is_some() {
            self.imports.next.push_back(order);
            return;
        }

        let project = self.importer();
        let vfs = self.vfs().cloned();
        let progress = Arc::new(Progress::default());
        let Order { find, ask, by } = order;
        let along = matches!(by, By::Command(_));
        let began = if let By::Textures(e) = &by { e.began } else { self.clock.time() };
        let own = self.loose_dir();
        let worker = std::thread::spawn({
            let progress = progress.clone();
            move || {
                let packs = |path: &str| {
                    let vfs = vfs.as_ref()?;
                    vfs.owners(path).iter().map(|&i| &vfs.packs()[i]).find(|p| !p.loose || p.path != own).map(|p| p.name.clone())
                };
                work(&project, &packs, find, ask, along, &progress)
            }
        });
        self.imports.job = Some(Job { worker, progress, by, began });
    }

    /// Imports files and folders for the user; `at`: where they were dropped on the 3D view.
    fn import_files(&mut self, files: Vec<PathBuf>, at: Option<DropAt>) {
        if let Some(why) = self.import_blocked() {
            return self.notify(Notice::error(&why));
        }

        let ask = self.import_ask();
        let mut choices = Choices::default();
        choices.part.near = at.as_ref().and_then(|at| at.near.clone());
        choices.clip.near = at.as_ref().and_then(|at| at.skeleton.clone());
        let find = move |project: &Project| Found::files(project, &files, &choices);
        self.order_import(Order { find: Box::new(find), ask, by: at.map_or(By::User, By::Drop) });
    }

    /// Imports again what was imported before, by its settings files.
    fn import_again(&mut self, settings: Vec<PathBuf>, ask: Ask, by: By) {
        let find = move |project: &Project| {
            let mut found = Found::default();
            settings.iter().for_each(|s| found.again(project, s, &Choices::default()));
            found
        };
        self.order_import(Order { find: Box::new(find), ask, by });
    }

    /// Imports the user's textures in the place of the game's.
    fn import_mine(&mut self, wanted: Vec<Wanted>) {
        let find = move |project: &Project| {
            let mut found = Found::default();
            found.textures(project, &wanted);
            found
        };
        self.order_import(Order { find: Box::new(find), ask: Ask::IfNeeded, by: By::User });
    }

    /// Imports lines of the dialog.
    fn import_rows(&mut self, rows: Vec<Row>, at: Option<DropAt>) {
        let find = move |_: &Project| Found { rows, refused: vec![] };
        self.order_import(Order { find: Box::new(find), ask: Ask::Never, by: at.map_or(By::User, By::Drop) });
    }

    /// File > Import...: asks for the files.
    pub(crate) fn ask_import(&mut self) {
        let filters = [
            ("Everything that can be imported".to_owned(), "*.cs2 *.tga *.dds *.rigid_model_v2 *.anim *.parsed".to_owned()),
            ("CS2 models".to_owned(), "*.cs2".to_owned()),
            ("Textures (TGA, DDS)".to_owned(), "*.tga *.dds".to_owned()),
            ("All files".to_owned(), "*.*".to_owned()),
        ];
        self.files_dialog(Path::new(""), &filters, |e, files| e.import_files(files, None));
    }

    /// Runs an import command.
    fn run_import(&mut self, name: &str, args: &[String], find: impl FnOnce(&Project) -> Found + Send + 'static) -> CommandResult {
        let line = (name.to_owned(), args.to_vec());
        if let Some(job) = &self.imports.job {
            if !matches!(&job.by, By::Command(Some(l)) if *l == line) {
                return CommandResult::fail("another import is still running");
            }

            if !job.worker.is_finished() {
                return CommandResult::success("").again();
            }

            return match self.finish_import() {
                Some((done, ..)) => {
                    let (ok, said) = summary(&done);
                    if ok { CommandResult::success(said) } else { CommandResult::fail(said) }
                }

                None => CommandResult::fail("the import stopped: please report this"),
            };
        }

        if let Some(why) = self.import_blocked() {
            return CommandResult::fail(why);
        }

        let waits = self.in_script();
        self.order_import(Order { find: Box::new(find), ask: Ask::Never, by: By::Command(waits.then_some(line)) });
        if waits { CommandResult::success("").again() } else { CommandResult::success("importing") }
    }

    /// Takes a finished import's outcome: the editor reads the new files from then on. None: its thread died.
    fn finish_import(&mut self) -> Option<(Done, By, f64)> {
        self.take_ready_textures();
        let job = self.imports.job.take()?;
        let done = match job.worker.join() {
            Ok(done) => done,

            // The models are there all the same.
            Err(_) if matches!(job.by, By::Textures(_)) => {
                log::error("importing the textures stopped: please report this");
                Done::default()
            }

            Err(_) => return None,
        };

        // The editor has the textures already.
        let told = |o: &&Outcome| o.kind == Some(Kind::Texture) && o.deleted.is_empty();
        self.loose_changed_all(&touched(done.outcomes().filter(|o| !told(o))));
        self.imports.watch.changed();
        log_outcomes(&done);

        Some((done, job.by, job.began))
    }

    /// The textures an import has made so far are drawn from now on.
    fn take_ready_textures(&mut self) {
        let Some(job) = &self.imports.job else { return };
        let ready = std::mem::take(&mut *job.progress.ready.lock().unwrap_or_else(PoisonError::into_inner));
        self.loose_changed_all(&ready);
    }

    /// Per frame: an import no script waits for, what was dropped, and the files that changed.
    pub(crate) fn poll_import(&mut self) {
        self.take_ready_textures();
        self.tell_changed_files();
        let script_waits = |j: &Job| matches!(j.by, By::Command(Some(_))) && self.running_script();
        if self.imports.job.as_ref().is_some_and(|j| j.worker.is_finished() && !script_waits(j)) {
            match self.finish_import() {
                Some((done, By::Command(_), _)) => {
                    let (ok, said) = summary(&done);
                    self.status(&said, !ok);
                }

                Some((done, by, began)) => {
                    // Before a model is placed.
                    self.tell_changed_files();
                    self.import_done(done, by, began);
                }

                None => self.notify(Notice::error("The import stopped: please report this.")),
            }
        }

        if self.imports.job.is_none()
            && let Some(order) = self.imports.next.pop_front()
        {
            self.order_import(order);
        }

        self.take_drops();
        self.watch_imports();
        self.poll_delete();
    }

    /// An import that a user asked for ended: puts a dropped model where it was dropped, and goes on with the textures it needs. How it
    /// ended is said when they are done.
    fn import_done(&mut self, done: Done, by: By, began: f64) {
        if let By::Textures(first) = by {
            return self.tell_import(*first, Some(done));
        }

        if done.asks {
            let at = if let By::Drop(at) = by { Some(at) } else { None };
            let rows = done.rows.into_iter().map(|(r, _)| r).collect();
            return self.open_import_dialog(rows, done.refused, at);
        }

        // The one model that was dropped goes where it was dropped.
        let mut placed = None;
        if let (By::Drop(at), Some(asset)) = (&by, one_model(&done)) {
            placed = Some(self.place_dropped(&asset, at));
        }

        // Not of what came from a teammate: it says where the textures are on another machine.
        let wanted: Vec<Wanted> = done.outcomes().flat_map(|o| o.wanted.iter().cloned()).collect();
        let first = Ended { done, by, placed, began };
        if wanted.is_empty() || matches!(first.by, By::Rebuild) {
            return self.tell_import(first, None);
        }

        let find = move |project: &Project| {
            let mut found = Found::default();
            found.textures(project, &wanted);
            found
        };
        self.order_import(Order { find: Box::new(find), ask: Ask::Never, by: By::Textures(Box::new(first)) });
    }

    /// Says how an import ended, with the textures that were imported for its models.
    fn tell_import(&mut self, first: Ended, textures: Option<Done>) {
        let Ended { done, by, placed, .. } = first;
        let one = one_model(&done);
        let alone = matches!(by, By::Watch);
        let rebuilt = matches!(by, By::Rebuild);
        let at = if let By::Drop(at) = by { Some(at) } else { None };
        let mut ended: Vec<(ImportedAsset, PathBuf, Outcome)> = vec![];
        let (mut failed, mut stopped) = (vec![], 0);
        for (row, outcome) in done.rows {
            match outcome {
                Some(o) if o.imported() => {
                    let settings = row.asset.settings_path();
                    let asset = imported_asset(&settings, row.asset.kind.unwrap_or(Kind::Ready), &row.asset.target);
                    ended.push((asset, settings, o));
                }

                Some(_) => failed.push(row),
                None => stopped += 1,
            }
        }

        let mut said = vec![];
        let worn = one.as_ref().is_some_and(|a| a.model.is_some());
        let plays = one.as_ref().is_some_and(|a| a.clip.is_some());
        let placed = placed
            .and_then(|p| p.map_err(|why| said.push((if worn { Level::Question } else { Level::Warning }, notice::sentence(&why)))).ok());

        if !ended.is_empty() || !done.refused.is_empty() || stopped > 0 {
            let mut text = match (&ended[..], placed.is_some()) {
                ([], _) => "Nothing was imported".to_owned(),
                ([(a, ..)], true) if worn => format!("Imported {}, and the unit wears it", a.name),
                ([(a, ..)], true) if plays => format!("Imported {}, and the unit plays it", a.name),
                ([(a, ..)], true) => format!("Imported and placed {}", a.name),
                ([(a, ..)], false) => format!("Imported {}", a.name),
                (many, true) if worn => format!("Imported {}, and the unit wears the model", plural(many.len(), "asset")),
                (many, true) if plays => format!("Imported {}, and the unit plays the animation", plural(many.len(), "asset")),
                (many, true) => format!("Imported {}, and placed the building", plural(many.len(), "asset")),
                (many, false) => format!("Imported {}", plural(many.len(), "asset")),
            };
            if alone && !ended.is_empty() {
                text = format!("{text} again: the source changed");
            } else if rebuilt && !ended.is_empty() {
                let what = if let [(a, ..)] = &ended[..] { a.name.clone() } else { plural(ended.len(), "asset") };
                text = format!("Made the game files of {what} from the project's sources");
            }

            if stopped > 0 {
                text = format!("{text}, {stopped} not: stopped");
            }

            // What the textures are for says enough of them: a model's own trouble comes first.
            said.extend(warnings(ended.iter().map(|(_, _, o)| o)).into_iter().map(|w| (Level::Warning, w)));
            let theirs = theirs(ended.iter().map(|(_, _, o)| o)).filter(|_| !alone && !rebuilt);
            if let Some(textures) = textures {
                let (more, trouble) = textures_said(textures);
                if !more.is_empty() {
                    text = format!("{text}, with {}", plural(more.len(), "texture"));
                }

                said.extend(trouble);
                ended.extend(more);
            }

            said.extend(theirs.as_ref().map(|(_, note)| (Level::Note, note.clone())));
            said.extend(done.refused.iter().map(|r| {
                let name = r.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                (Level::Error, format!("{name}: {}", r.why))
            }));

            let mut actions = vec![];
            if done.refused.iter().any(|r| r.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("blend"))) {
                actions.push(Action::Blender);
            }

            if !ended.is_empty() && !rebuilt {
                if (placed.is_none() || plays)
                    && let Some(asset) = one
                {
                    actions.push(Action::Use(asset));
                }

                if let Some((mine, _)) = theirs {
                    actions.push(Action::Mine(mine));
                }

                actions.push(Action::Settings(ended.iter().map(|(_, s, _)| s.clone()).collect()));
                actions.push(Action::Undo(Box::new(notice::Taken { outcomes: ended.into_iter().map(|(_, _, o)| o).collect(), placed })));
            }

            self.notify(Notice::new(text, said, actions));
        }

        if !failed.is_empty() {
            if alone || rebuilt {
                let settings = failed.iter().map(|r| r.asset.settings_path()).collect();
                let why = failed.iter().flat_map(Row::problems).find(|p| p.blocks()).map_or(String::new(), |p| p.text.clone());
                let text = if rebuilt {
                    format!("The game files of {} could not be made", plural(failed.len(), "asset"))
                } else {
                    format!("{} could not be imported again", plural(failed.len(), "changed file"))
                };
                self.notify(Notice::new(text, vec![(Level::Error, why)], vec![Action::Settings(settings)]));
            } else {
                self.open_import_dialog(failed, vec![], at);
            }
        }
    }

    /// Puts a model where it was dropped.
    fn place_dropped(&mut self, asset: &ImportedAsset, at: &DropAt) -> Result<Placed, String> {
        if self.active_tool_id() != at.tool || self.docs.active_id() != at.doc {
            return Err("it was not placed: another document is open now".to_owned());
        }

        let version = |e: &Self| e.docs.find(at.doc).map(|d| d.history().version());
        let before = version(self);
        self.use_import(asset, &at.at)?;
        Ok(Placed { doc: at.doc, version: version(self).filter(|v| Some(*v) != before) })
    }

    /// Has the active tool use something imported.
    fn use_import(&mut self, asset: &ImportedAsset, at: &UseAt) -> Result<String, String> {
        self.with_active_tool(|t, e| match t.import_use(e, asset) {
            Some(_) => t.use_import(e, asset, at),
            None => Err(format!("{} has no use for it", t.title())),
        })
        .unwrap_or_else(|| Err("no tool is active".to_owned()))
    }

    /// What the active tool would do with something imported.
    fn import_use(&mut self, asset: &ImportedAsset) -> Option<&'static str> {
        self.with_active_tool(|t, e| t.import_use(e, asset)).flatten()
    }

    /// A button that uses something imported was pressed: the user is asked for its place, when the tool has several.
    fn use_or_ask(&mut self, asset: ImportedAsset) {
        let places = self.with_active_tool(|t, e| t.import_places(e, &asset)).unwrap_or_default();
        self.imports.place_filter.clear();
        if places.is_empty() {
            let said = self.use_import(&asset, &UseAt::Click);
            let failed = said.is_err();
            self.status(&said.unwrap_or_else(|e| e), failed);
        } else {
            self.imports.placing = Some((asset, places, true));
        }
    }

    /// Puts what the user was asked about at one of the places.
    fn place_at(&mut self, asset: &ImportedAsset, id: String) {
        let said = self.use_import(asset, &UseAt::Place(id));
        let failed = said.is_err();
        self.status(&said.unwrap_or_else(|e| e), failed);
    }

    /// The list of places for something imported.
    fn draw_places(&mut self) {
        const LIST: &str = "##import_places";
        const MOST: usize = 14;
        let Some((asset, places, opens)) = self.imports.placing.take() else { return };
        if opens {
            gui::open_popup(LIST);
        }

        if !gui::begin_popup(LIST) {
            return;
        }

        gui::text_disabled(&format!("{} {}", asset.name, if asset.clip.is_some() { "plays for" } else { "goes in" }));
        gui::separator();

        // The likeliest are in sight; the others are found by their names.
        let long = places.len() > MOST;
        let filter = &mut self.imports.place_filter;
        if long {
            if gui::is_window_appearing() {
                gui::set_keyboard_focus_here(0);
            }

            gui::input_text("##import_place_filter", Some("filter"), filter, 128, 0);
            gui::begin_child("##import_place_list", gui::v2(0.0, gui::text_line_height_with_spacing() * MOST as f32), 0, 0);
        }

        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let mut shown = places.iter().filter(|(_, name)| crate::pickers::matches(name, &words));
        let picked = shown.find(|(id, name)| gui::selectable(&format!("{name}##{id}"), false, 0)).map(|p| p.0.clone());
        if long {
            gui::end_child();
            if picked.is_some() {
                gui::close_current_popup();
            }
        }

        gui::end_popup();
        match picked {
            Some(id) => self.place_at(&asset, id),
            None => self.imports.placing = Some((asset, places, false)),
        }
    }

    /// Takes back an import (and the model it placed).
    fn undo_import(&mut self, taken: &notice::Taken) {
        match undo(&self.import_project(), &taken.outcomes) {
            Ok(files) => {
                let mut said = vec![];
                if let Some(Placed { doc, version: Some(version) }) = taken.placed {
                    let placed = self.docs.find_mut(doc).filter(|d| d.history().version() == version);
                    if !placed.is_some_and(|d| d.history_mut().undo()) {
                        said.push((Level::Warning, "What it placed stays there: the document was edited since.".to_owned()));
                    }
                }

                self.loose_changed_all(&files);
                self.imports.watch.changed();
                self.imports.watch.keep_quiet(taken.outcomes.iter().map(|o| o.asset.clone()));
                self.notify(Notice::new("Import undone", said, vec![]));
            }

            Err(why) => self.notify(Notice::error(&format!("The import can't be undone: {why}"))),
        }
    }

    /// Deletes the game files left of imports that are gone.
    fn remove_leftovers(&mut self, names: &[String]) {
        let out = delete_leftovers(&self.import_project(), names);
        self.loose_changed_all(&out.deleted);
        self.imports.watch.changed();
        let said = out.problems.iter().map(|p| (p.level, p.text.clone())).collect();
        self.notify(Notice::new(format!("Deleted {}", plural(out.deleted.len(), "game file")), said, vec![]));
    }

    /// Imports again what is not up to date in a pack to be written.
    pub(crate) fn reimport_for_pack(&mut self, settings: PathBuf) {
        self.import_again(vec![settings], Ask::Never, By::User);
    }

    /// Keeps the events of a clip in the project, in the files the game reads them from (`paths`: the clip's, those of its events). An
    /// import's stay beside its source too. Those of the game's own clips are copies in the project, which go when they are the game's
    /// again.
    ///
    /// # Errors
    ///
    /// A file can't be written.
    pub fn keep_events(&mut self, paths: &[String; 3], files: &EventFiles) -> Result<(), String> {
        let changed = if let Some(done) = keep(&self.import_project(), &paths[0], files)? {
            self.imports.watch.changed();
            done.written.into_iter().chain(done.deleted).collect()
        } else {
            let loose = self.loose_dir();
            let mut changed = vec![];
            for (path, bytes) in paths[1..].iter().zip(files).filter(|(p, _)| !p.is_empty()) {
                let theirs = self.vfs().and_then(|v| {
                    let pack = v.owners(path).iter().copied().find(|&p| !v.packs()[p].path.is_dir())?;
                    v.read_from(pack, path).ok()
                });
                let file = loose.join(path);
                let failed = |e: std::io::Error| format!("{}: {e}", file.display());
                match bytes.as_ref().filter(|b| theirs.as_ref().is_none_or(|t| t[..] != b[..])) {
                    Some(b) => {
                        std::fs::create_dir_all(file.parent().unwrap_or(&loose)).map_err(failed)?;
                        wce_foundation::files::write_replacing(&file, b).map_err(failed)?;
                    }

                    None if file.exists() => std::fs::remove_file(&file).map_err(failed)?,
                    None => continue,
                }

                changed.push(path.clone());
            }

            changed
        };
        self.loose_changed_all(&changed);
        Ok(())
    }

    /// The art folder is as the team has it now: what was imported there is looked at anew.
    pub fn imports_came(&mut self) {
        self.imports.watch.changed();
        self.imports.users.changed();
    }

    /// Grows whenever the project's imports change.
    pub(crate) fn imports_count(&self) -> usize {
        self.imports.watch.changes
    }

    /// Deletes what was imported.
    fn delete_imports(&mut self, settings: &[PathBuf]) {
        let project = self.import_project();
        let (done, failed): (Vec<Outcome>, Vec<Outcome>) = settings.iter().map(|s| delete(&project, s, false)).partition(Outcome::imported);
        self.loose_changed_all(&touched(&done));
        self.imports_came();
        let name = |o: &Outcome| o.asset.rsplit('/').next().unwrap_or_default().to_owned();
        let said = failed.iter().chain(&done).flat_map(|o| o.problems.iter().map(move |p| (p.level, format!("{}: {}", name(o), p.text))));
        let said = said.collect();
        let text = match &done[..] {
            [] => "Nothing was deleted".to_owned(),
            [one] => format!("Deleted {}", name(one)),
            many => format!("Deleted {}", plural(many.len(), "asset")),
        };
        let taken = notice::Taken { outcomes: done, placed: None };
        let actions = if taken.outcomes.is_empty() { vec![] } else { vec![Action::Undo(Box::new(taken))] };
        self.notify(Notice::new(text, said, actions));
    }

    /// The dialog, the notices and what shows while files are dragged over the window.
    pub(crate) fn draw_imports(&mut self) {
        self.draw_import_dialog();
        self.draw_delete_question();
        self.draw_import_notices();
        self.draw_places();
        self.draw_drop_overlay();
    }
}

pub(crate) use panel::{draw as draw_panel, has_no_place};

pub(crate) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "import",
        &format!("import <file or folder>... {}", wce_import::words::USAGE),
        "convert buildings, unit parts, weapons, animations, skeletons and textures, and copy files the game reads as they are, into the project; a script waits for it",
        |e, a| match Choices::of(a) {
            Err(why) => CommandResult::fail(why),
            Ok((_, paths)) if paths.is_empty() => CommandResult::fail("usage: import <file or folder>..."),
            Ok((choices, paths)) => {
                let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
                e.run_import("import", a, move |project| Found::files(project, &paths, &choices))
            }
        },
    );

    c.add(
        "reimport",
        &format!("reimport <asset>...|changed|all [from=original|project] {}", wce_import::words::USAGE),
        "import again what was imported before, with its settings (`imports` lists the names)",
        |e, a| {
            let (choices, names) = match Choices::of(a) {
                Err(why) => return CommandResult::fail(why),
                Ok((_, names)) if names.is_empty() => return CommandResult::fail("usage: reimport <asset>...|changed|all"),
                Ok(found) => found,
            };
            e.run_import("reimport", a, move |project| {
                let mut out = Found::default();
                for name in &names {
                    if name == "all" || name == "changed" {
                        let all = list(project).into_values().filter(|(_, state)| name == "all" || state.stale() || state.broken.is_some());
                        all.for_each(|(settings, _)| out.again(project, &settings, &choices));
                    } else {
                        match find(project, name) {
                            Ok(settings) => out.again(project, &settings, &choices),
                            Err(why) => out.refused.push(Refused { path: name.into(), why }),
                        }
                    }
                }

                out
            })
        },
    );

    c.add(
        "delete_import",
        "delete_import <asset> [overwrite]",
        "delete what an import made, and the project's copies of its sources; files edited since stay unless overwrite",
        |e, a| {
            let (choices, names) = match Choices::of(a) {
                Err(why) => return CommandResult::fail(why),
                Ok(found) => found,
            };
            let [name] = &names[..] else { return CommandResult::fail("usage: delete_import <asset> [overwrite]") };
            if e.imports.job.is_some() {
                return CommandResult::fail("an import is still running");
            }

            let project = e.import_project();
            let settings = match find(&project, name) {
                Ok(settings) => settings,
                Err(why) => return CommandResult::fail(why),
            };
            let used = e.users_of(std::slice::from_ref(&settings));
            let outcome = delete(&project, &settings, choices.overwrite);
            e.loose_changed_all(&touched([&outcome]));
            e.imports.watch.changed();
            let mut said = outcome.problems.iter().map(ToString::to_string).collect::<Vec<_>>();
            if outcome.imported() {
                said.insert(0, format!("{} deleted, with {} game file(s)", outcome.asset, outcome.deleted.len()));
                said.extend(used.iter().map(|(_, by)| format!("it was used by {by}")));
                CommandResult::success(said.join("; "))
            } else {
                CommandResult::fail(said.join("; "))
            }
        },
    );

    c.add("imports", "imports", "what was imported into the project, and whether it is up to date", |e, _| {
        let all = list(&e.import_project());
        let lines: Vec<String> = all.iter().map(|(name, (_, state))| format!("{name}: {state}")).collect();
        CommandResult::success(if lines.is_empty() { "nothing was imported".to_owned() } else { lines.join("\n") })
    });

    register_ui(c);
}

/// The commands that do what the mouse does, for scripts.
fn register_ui(c: &mut CommandRegistry<Editor>) {
    c.add("import_files", "import_files <file or folder>...", "script: File > Import... with these files (then import_wait)", |e, a| {
        e.import_files(a.iter().map(PathBuf::from).collect(), None);
        CommandResult::success("")
    });

    c.add("import_wait", "import_wait", "script: wait until no import runs and what changed on disk was looked at", |e, _| {
        if let Some(why) = e.import_blocked() {
            return CommandResult::fail(why);
        }

        e.imports.watch.on = true;
        let busy = e.imports.job.is_some() || !e.imports.next.is_empty() || e.imports.watch.busy() || e.import_dialog_busy();
        let r = CommandResult::success("");
        if busy { r.again() } else { r }
    });

    c.add(
        "drop",
        "drop hover <x> <y> | <x> <y> <file or folder>... | off",
        "script: files dragged over the 3D view, or dropped on it (pixels of its image)",
        |e, a| {
            let number = |i: usize| a.get(i).and_then(|v: &String| v.parse::<f32>().ok());
            match a.first().map(String::as_str) {
                Some("off") => e.drop_end(),
                Some("hover") => {
                    let (Some(x), Some(y)) = (number(1), number(2)) else { return CommandResult::fail("usage: drop hover <x> <y>") };
                    let (x, y) = e.window_point(x, y);
                    e.drop_over(x, y);
                }

                _ => {
                    let (Some(x), Some(y), true) = (number(0), number(1), a.len() > 2) else {
                        return CommandResult::fail("usage: drop <x> <y> <file or folder>...");
                    };
                    let (x, y) = e.window_point(x, y);
                    e.drop_over(x, y);
                    a[2..].iter().for_each(|f| e.drop_file(PathBuf::from(f)));
                    e.drop_end();
                }
            }

            CommandResult::success("").wait(2)
        },
    );

    c.add(
        "import_dialog",
        "import_dialog [open <asset> | import | cancel | select <name>|all | set <choice>...]",
        "script: the import dialog's buttons, and choices for the lines selected; without one, what it shows",
        |e, a| {
            let result = match a.first().map(String::as_str) {
                None => e.describe_import_dialog(),
                Some("import") => e.press_import().map(|()| String::new()),
                Some("cancel") => e.imports.dialog.take().map(|_| String::new()).ok_or_else(|| "the dialog is not open".to_owned()),
                Some("open") => find(&e.import_project(), &a[1..].join(" ")).map(|settings| {
                    e.import_again(vec![settings], Ask::Always, By::User);
                    String::new()
                }),
                Some("select") => e.select_in_dialog(&a[1..].join(" ")),
                Some("set") => e.set_in_dialog(&a[1..]).map(|()| String::new()),
                Some(_) => Err("usage: import_dialog [open <asset> | import | cancel | select <name>|all | set <choice>...]".to_owned()),
            };
            result.map_or_else(CommandResult::fail, |said| CommandResult::success(said).wait(2))
        },
    );

    c.add("import_place", "import_place [name]", "script: a place of the list a notice's `use` opened; without one, the list", |e, a| {
        let Some((asset, places, _)) = e.imports.placing.clone() else { return CommandResult::fail("no list of places is open") };
        let Some(name) = a.first() else {
            return CommandResult::success(places.into_iter().map(|p| p.1).collect::<Vec<_>>().join("\n"));
        };
        match places.into_iter().find(|p| p.1 == *name) {
            Some((id, _)) => {
                e.imports.placing = None;
                e.place_at(&asset, id);
                CommandResult::success("").wait(2)
            }

            None => CommandResult::fail(format!("no place '{name}'")),
        }
    });

    c.add(
        "import_notice",
        "import_notice [undo | settings | use | mine | reimport | remove | blender | close]",
        "script: a button of the newest import notice; without one, what it says",
        |e, a| {
            let Some(n) = e.imports.notices.len().checked_sub(1) else { return CommandResult::fail("no notice") };
            let Some(word) = a.first() else { return CommandResult::success(e.imports.notices[n].describe()) };
            if word == "close" {
                e.imports.notices.remove(n);
                return CommandResult::success("");
            }

            match e.imports.notices[n].actions.iter().position(|x| x.word() == word) {
                Some(i) => {
                    e.press_notice(n, i);
                    CommandResult::success("").wait(2)
                }

                None => CommandResult::fail(format!("the notice has no '{word}'")),
            }
        },
    );
}
