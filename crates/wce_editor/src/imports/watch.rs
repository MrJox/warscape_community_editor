//! What was imported into the project, and what became of its files since: looked at on a thread every few seconds.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::SystemTime;

use wce_import::settings::{Machine, loose_path};
use wce_import::{ImportFile, Project, State, leftovers, rebuild, state};

use super::notice::{Action, Notice};
use super::{Ask, By, Found, Order, plural};
use crate::editor::Editor;

/// Seconds between two looks.
const EVERY: f64 = 2.0;

/// Every how many looks the project's folders are searched for imports that came from elsewhere (a teammate's).
const SEARCH_EVERY: u32 = 15;

/// Each file's date and size, or that it isn't there.
type Stamps = Vec<(PathBuf, Option<(SystemTime, u64)>)>;

/// Something imported.
#[derive(Clone)]
pub(super) struct Item {
    /// `Project::asset_name`.
    pub name: String,
    pub settings: PathBuf,

    /// None: it can't be read (`state` says why).
    pub file: Option<Arc<ImportFile>>,
    pub state: State,

    /// Its files when `state` was found, and as they were at the last look if they are others: a file being written is not read.
    stamps: Stamps,
    moving: Option<Stamps>,
}

#[derive(Default)]
pub(super) struct Watch {
    /// Someone cares: a user at the editor, or a script that asked.
    pub on: bool,
    pub items: Vec<Arc<Item>>,

    /// The projects folder they are of.
    root: PathBuf,
    worker: Option<JoinHandle<Looked>>,

    /// The editor changed the imports since the last look; and while the one under way ran.
    dirty: bool,
    outdated: bool,
    next: f64,
    looks: u32,

    /// The changes the user was told of, by the asset's name.
    told: BTreeMap<String, Stamps>,

    /// How often [`Watch::changed`] was called.
    pub changes: usize,

    /// Not to be told of at the next look: the user undid their import.
    quiet: BTreeSet<String>,

    /// The deleted imports the user was told have game files left.
    told_left: BTreeSet<String>,
}

/// What a look found.
struct Looked {
    items: Vec<Arc<Item>>,

    /// `wce_import::leftovers`; none when the project wasn't searched.
    left: BTreeMap<String, Vec<String>>,
}

impl Watch {
    /// The editor imported or deleted something.
    pub fn changed(&mut self) {
        self.changes += 1;
        self.dirty = true;
        self.outdated = self.worker.is_some();
    }

    pub fn keep_quiet(&mut self, names: impl Iterator<Item = String>) {
        self.quiet.extend(names);
    }

    /// A look is under way or due, or a file was changing at the last one.
    pub fn busy(&self) -> bool {
        self.worker.is_some() || self.dirty || self.looks == 0 || self.items.iter().any(|i| i.moving.is_some())
    }
}

fn stamp(path: PathBuf) -> (PathBuf, Option<(SystemTime, u64)>) {
    let found = std::fs::metadata(&path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    (path, found)
}

fn stamps(project: &Project, machine: &Machine, name: &str, settings: &Path, file: Option<&ImportFile>) -> Stamps {
    let mut paths = vec![settings.to_path_buf()];
    if let Some(file) = file {
        paths.extend(file.sources.iter().map(|s| settings.with_file_name(&s.file)));
        paths.extend(machine.originals.get(name).into_iter().flatten().map(|(_, o)| o.path.clone()));
        paths.extend(file.outputs.iter().filter_map(|o| loose_path(project, &o.file).ok()));
    }

    paths.into_iter().map(stamp).collect()
}

/// Looks at the imports known, or searches the project for all of them. `now`: what changed is read at once, not when it is still for a while.
fn look(project: &Project, known: &[Arc<Item>], search: bool, now: bool) -> Looked {
    let machine = project.machine();
    let paths: Vec<(PathBuf, Option<Arc<ImportFile>>)> = if search {
        project.imports().into_iter().map(|(p, f)| (p, f.ok().map(Arc::new))).collect()
    } else {
        known.iter().filter(|i| i.settings.is_file()).map(|i| (i.settings.clone(), i.file.clone())).collect()
    };
    let known: BTreeMap<&PathBuf, &Arc<Item>> = known.iter().map(|i| (&i.settings, i)).collect();
    let look_at = |(settings, file): (PathBuf, Option<Arc<ImportFile>>)| {
        let name = project.asset_name(&settings);
        let found = stamps(project, &machine, &name, &settings, file.as_deref());
        if let Some(&item) = known.get(&settings) {
            if item.stamps == found && item.moving.is_none() {
                return item.clone();
            }

            if item.stamps == found {
                return Arc::new(Item { moving: None, ..(**item).clone() });
            }

            if !now && item.moving.as_ref() != Some(&found) {
                return Arc::new(Item { moving: Some(found), ..(**item).clone() });
            }
        }

        // The settings file itself may be what changed.
        let file = ImportFile::load(&settings).ok().map(Arc::new);
        let stamps = stamps(project, &machine, &name, &settings, file.as_deref());
        Arc::new(Item { state: state(project, &settings), name, settings, file, stamps, moving: None })
    };
    let items = paths.into_iter().map(look_at).collect();
    Looked { items, left: if search { leftovers(project) } else { BTreeMap::new() } }
}

impl Editor {
    /// Per frame: starts and ends the looks, and tells of sources that changed.
    pub(super) fn watch_imports(&mut self) {
        if !self.imports.watch.on && !self.interactive() || self.import_blocked().is_some() {
            return;
        }

        let root = self.projects_dir();
        let now = self.clock.time();

        // A half-done update of the art folder has sources without their settings.
        let working = self.imports.job.is_some() || self.art.writing().is_some();
        let project = self.import_project();
        let w = &mut self.imports.watch;
        if w.root != root {
            *w = super::watch::Watch { on: w.on, root, ..Default::default() };
        }

        if w.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let found = w.worker.take().and_then(|j| j.join().ok());
            w.next = now + EVERY;
            if !std::mem::take(&mut w.outdated)
                && let Some(found) = found
            {
                w.items = found.items;
                w.looks += 1;
                self.rebuild_outdated();
                self.tell_of_leftovers(&found.left);
                self.tell_of_changes();
            }

            return;
        }

        if w.worker.is_none() && !working && (w.dirty || now >= w.next) {
            let search = w.dirty || w.looks.is_multiple_of(SEARCH_EVERY);
            let (known, dirty) = (w.items.clone(), std::mem::take(&mut w.dirty));
            w.worker = Some(std::thread::spawn(move || look(&project, &known, search, dirty)));
        }
    }

    /// Makes the game files of imports whose sources and settings came from a teammate, once for each change. There is nothing to ask: they
    /// say all, and a file edited here is left.
    fn rebuild_outdated(&mut self) {
        let w = &mut self.imports.watch;
        let mut found = vec![];
        for i in w.items.iter().filter(|i| i.moving.is_none() && i.state.to_rebuild()) {
            if w.told.get(&i.name) != Some(&i.stamps) {
                w.told.insert(i.name.clone(), i.stamps.clone());
                if !w.quiet.contains(&i.name) {
                    found.push(i.settings.clone());
                }
            }
        }

        if !found.is_empty() {
            let find = move |project: &Project| {
                let mut all = Found::default();
                found.iter().for_each(|s| all.add(rebuild(project, s), s));
                all
            };
            self.order_import(Order { find: Box::new(find), ask: Ask::Never, by: By::Rebuild });
        }
    }

    /// Offers to delete the game files of imports that are not in the project any more.
    fn tell_of_leftovers(&mut self, left: &BTreeMap<String, Vec<String>>) {
        let told = &mut self.imports.watch.told_left;
        let new: Vec<(&String, &Vec<String>)> = left.iter().filter(|(name, _)| told.insert((*name).clone())).collect();
        let Some((first, _)) = new.first() else { return };
        let files: Vec<&str> = new.iter().flat_map(|(_, f)| f.iter().map(String::as_str)).collect();
        let whose = match new.len() {
            1 => first.rsplit('/').next().unwrap_or_default().to_owned(),
            many => format!("{many} imports"),
        };
        let text = format!(
            "{whose} is not in the project any more: {} still there",
            if files.len() == 1 { "its game file is" } else { "its game files are" }
        );
        let text = if new.len() > 1 { text.replace(" is not", " are not").replace(": its ", ": their ") } else { text };
        let said = vec![(wce_import::Level::Note, files.join(", "))];
        let names = new.iter().map(|(name, _)| (*name).clone()).collect();
        self.notify(Notice::new(text, said, vec![Action::Remove(names)]).lasting(30.0));
    }

    /// Offers to import sources again that changed, once for each change; or does it, as the settings say.
    fn tell_of_changes(&mut self) {
        let w = &mut self.imports.watch;
        let quiet = std::mem::take(&mut w.quiet);
        w.told.retain(|name, _| w.items.iter().any(|i| i.name == *name));
        let mut changed = vec![];
        for i in &w.items {
            let sources = !i.state.changed.is_empty() || !i.state.changed_originals.is_empty();
            if !sources || w.told.get(&i.name) == Some(&i.stamps) {
                continue;
            }

            w.told.insert(i.name.clone(), i.stamps.clone());
            if !quiet.contains(&i.name) {
                changed.push(i.clone());
            }
        }

        if changed.is_empty() {
            return;
        }

        let settings: Vec<PathBuf> = changed.iter().map(|i| i.settings.clone()).collect();
        if self.settings_ref().imports.reimport_changed {
            return self.import_again(settings, Ask::Never, By::Watch);
        }

        let text = match &changed[..] {
            [one] => format!("{} changed since it was imported", one.name.rsplit('/').next().unwrap_or_default()),
            many => format!("{} changed since they were imported", plural(many.len(), "file")),
        };

        // One offer for everything that changed: an earlier one is in it.
        let mut all = settings;
        self.imports.notices.retain(|n| match &n.actions[..] {
            [Action::Reimport(before)] => {
                all.extend(before.iter().filter(|s| !all.contains(s)).cloned().collect::<Vec<_>>());
                false
            }

            _ => true,
        });
        self.notify(Notice::new(text, vec![], vec![Action::Reimport(all)]).lasting(30.0));
    }
}
