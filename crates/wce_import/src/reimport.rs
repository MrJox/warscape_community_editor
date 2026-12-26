//! What was imported before: finding it, telling if it is up to date, importing it again, deleting it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::hash;
use crate::import::{Change, Outcome};
use crate::look::{Batch, Choices, Side, look_again};
use crate::problem::{Answer, Problem};
use crate::publish::{all_or_none, output};
use crate::settings::{ENDING, Entry, ImportFile, Project, loose_path};

/// The settings file of an import, by its asset's name, the end of that name, a game file it made, or a path on disk (of the settings
/// file or a source).
///
/// # Errors
///
/// There is none, or more than one.
pub fn find(project: &Project, word: &str) -> Result<PathBuf, String> {
    let clean = |s: &str| s.replace('\\', "/").to_lowercase();
    let word_clean = clean(word);
    let machine = project.machine();
    let mut found: Vec<(PathBuf, String, bool)> = vec![];
    for (path, file) in project.imports() {
        let name = project.asset_name(&path);
        let disk = clean(&path.to_string_lossy());
        let exact = clean(&name) == word_clean
            || disk == word_clean
            || disk.strip_suffix(ENDING) == Some(&word_clean)
            || file.is_ok_and(|f| f.outputs.iter().any(|o| o.file == word_clean))
            || machine.originals.get(&name).is_some_and(|s| s.values().any(|o| clean(&o.path.to_string_lossy()) == word_clean));
        if exact || clean(&name).ends_with(&format!("/{word_clean}")) {
            found.push((path, name, exact));
        }
    }

    if found.iter().any(|f| f.2) {
        found.retain(|f| f.2);
    }

    match &found[..] {
        [] => Err(format!("nothing was imported as '{word}'")),
        [one] => Ok(one.0.clone()),
        many => {
            let names: Vec<&str> = many.iter().take(5).map(|f| f.1.as_str()).collect();
            Err(format!("'{word}' could be {} imports: {}", many.len(), names.join(", ")))
        }
    }
}

/// How an import stands against the files on the disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Why its settings can't be read.
    pub broken: Option<String>,

    /// Sources that changed since, in the project and where they were copied from.
    pub changed: Vec<String>,
    pub changed_originals: Vec<String>,

    /// Sources that are nowhere.
    pub lost: Vec<String>,

    /// Game files that are not there, those edited since, and those this machine made before somebody else imported the asset anew.
    pub missing: Vec<String>,
    pub edited: Vec<String>,
    pub outdated: Vec<String>,

    /// Somebody else imported it anew since this machine made its files, of which some were edited.
    pub newer: bool,
}

impl State {
    pub fn up_to_date(&self) -> bool {
        *self == Self::default()
    }

    /// If importing it again would do something: a file edited by hand is no reason to.
    pub fn stale(&self) -> bool {
        !self.changed.is_empty() || !self.changed_originals.is_empty() || !self.missing.is_empty() || !self.outdated.is_empty()
    }

    /// If only the game files are not what the project's sources and settings make: [`rebuild`] makes them, with nothing to decide.
    pub fn to_rebuild(&self) -> bool {
        let sources = self.changed.is_empty() && self.changed_originals.is_empty() && self.lost.is_empty();
        self.broken.is_none() && sources && (self.newer || !self.missing.is_empty() || !self.outdated.is_empty())
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(why) = &self.broken {
            return write!(f, "its settings can't be read: {why}");
        }

        let mut said: Vec<String> = vec![];
        for (what, files) in [
            ("source changed", &self.changed_originals),
            ("source changed in the project", &self.changed),
            ("source lost", &self.lost),
            ("game file missing", &self.missing),
            ("game file older than the import", &self.outdated),
            ("game file edited", &self.edited),
        ] {
            if !files.is_empty() {
                said.push(format!("{what}: {}", files.join(", ")));
            }
        }

        f.write_str(&if said.is_empty() { "up to date".to_owned() } else { said.join("; ") })
    }
}

fn hash_of(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| hash(&b))
}

/// Compares an import with the files on the disk.
pub fn state(project: &Project, settings: &Path) -> State {
    let file = match ImportFile::load(settings) {
        Ok(file) => file,
        Err(e) => return State { broken: Some(e), ..State::default() },
    };
    state_of(project, settings, &file)
}

fn state_of(project: &Project, settings: &Path, file: &ImportFile) -> State {
    let mut out = State::default();
    let (name, mut machine) = (project.asset_name(settings), project.machine());
    let originals = machine.originals.remove(&name).unwrap_or_default();
    let built = machine.built.remove(&name).unwrap_or_default();
    for s in &file.sources {
        let ours = hash_of(&settings.with_file_name(&s.file));
        let original = originals.get(&s.file);
        let theirs = original.and_then(|o| hash_of(&o.path));
        if ours.is_none() && theirs.is_none() {
            out.lost.push(s.file.clone());
        }

        // An original that is what the project has now is no other change.
        if theirs.as_ref().is_some_and(|h| original.is_some_and(|o| o.seen != *h) && ours.as_ref() != Some(h)) {
            out.changed_originals.push(s.file.clone());
        }

        if ours.is_some_and(|h| h != s.hash) {
            out.changed.push(s.file.clone());
        }
    }

    // Made here from the same sources and settings, the files are right even if they differ from the ones made elsewhere (by another
    // version of the editor, on another system).
    let current = built.recipe == file.recipe();
    let theirs: BTreeMap<&String, &String> = file.outputs.iter().map(|o| (&o.file, &o.hash)).collect();
    let expected: Vec<&String> = if current { built.files.keys().collect() } else { theirs.keys().copied().collect() };
    for f in expected {
        let now = loose_path(project, f).ok().and_then(|p| hash_of(&p));
        let made_here = now.is_some() && now.as_ref() == built.files.get(f);
        match now {
            None => out.missing.push(f.clone()),
            Some(h) if theirs.get(f) == Some(&&h) || current && made_here => {}
            Some(_) if made_here => out.outdated.push(f.clone()),
            Some(_) => out.edited.push(f.clone()),
        }
    }

    out.newer = !current && !built.recipe.is_empty() && !out.edited.is_empty();

    // Files of before that aren't made any more.
    for (f, h) in built.files.iter().filter(|(f, _)| !current && !theirs.contains_key(f)) {
        if loose_path(project, f).ok().and_then(|p| hash_of(&p)).as_ref() == Some(h) {
            out.outdated.push(f.clone());
        }
    }

    out
}

/// Looks at an import again, for [`crate::import()`]: with the settings of the last time and its sources as they are now. They are the
/// project's copies, or the files they were copied from when those changed since. When both changed, somebody has to choose.
pub fn reimport(project: &Project, settings: &Path, choices: &Choices) -> Batch {
    let refuse = |why: String| Batch { refused: vec![crate::Refused { path: settings.to_path_buf(), why }], ..Batch::default() };
    let file = match ImportFile::load(settings) {
        Ok(file) => file,
        Err(e) => return refuse(e),
    };
    let state = state_of(project, settings, &file);
    if !state.lost.is_empty() {
        return refuse(format!("Its source is gone, here and where it came from: {}.", state.lost.join(", ")));
    }

    let originals = project.machine().originals.remove(&project.asset_name(settings)).unwrap_or_default();

    // The project's copy also changed when somebody else imported another file, and the project came from them.
    // A clip's events are edited here: they stay when only the clip itself changed where it came from ([`crate::events`]).
    let edited_here = |s: &Entry| crate::events::of_clip(file.kind, &s.file) && !state.changed_originals.contains(&s.file);
    let changed = |s: &Entry| state.changed.contains(&s.file) || originals.get(&s.file).is_some_and(|o| o.seen != s.hash);
    let apart = |s: &Entry| changed(s) && !edited_here(s);
    let both = !state.changed_originals.is_empty() && file.sources.iter().any(apart);
    let side = choices.side.unwrap_or(if state.changed_originals.is_empty() { Side::Project } else { Side::Original });
    let ours = |s: &Entry| Some(settings.with_file_name(&s.file)).filter(|p| p.is_file());
    let theirs = |s: &Entry| originals.get(&s.file).map(|o| o.path.clone()).filter(|p| p.is_file());
    let mut paths: Vec<PathBuf> = match side {
        Side::Original => file.sources.iter().filter_map(&theirs).collect(),
        Side::Project => file.sources.iter().filter_map(&ours).collect(),
    };
    if paths.is_empty() {
        paths = file.sources.iter().filter_map(|s| ours(s).or_else(|| theirs(s))).collect();
    }

    let mut batch = look_again(project, settings, &paths, choices);
    if both && choices.side.is_none() {
        for a in &mut batch.assets {
            let text = "its source was edited both in the project and where it came from. Take which one?";
            a.problems.push(Problem::question(Answer::Side, text));
        }
    }

    // The project's copies give way to what they are replaced by only when somebody said so.
    if choices.side == Some(Side::Original) {
        batch.assets.iter_mut().for_each(|a| a.overwrite_sources = true);
    }

    batch
}

/// Looks at an import for [`crate::import()`] to make its game files anew from the project's own sources and settings, as after an update
/// from the team ([`State::to_rebuild`]). The settings file stays as it is, and so does a game file that was edited here.
pub fn rebuild(project: &Project, settings: &Path) -> Batch {
    let choices = Choices { side: Some(Side::Project), ..Choices::default() };
    let mut batch = reimport(project, settings, &choices);
    for a in &mut batch.assets {
        a.rebuild = true;
    }

    batch
}

/// The game files this machine made of imports that are not in the project any more (somebody deleted them), by the asset's name.
pub fn leftovers(project: &Project) -> BTreeMap<String, Vec<String>> {
    if !project.raw_dir().is_dir() {
        return BTreeMap::new();
    }

    let owned: BTreeSet<String> =
        project.imports().into_iter().filter_map(|(_, f)| f.ok()).flat_map(|f| f.outputs).map(|o| o.file).collect();
    let mut out = BTreeMap::new();
    for (name, built) in project.machine().built.into_iter().filter(|(name, _)| !project.settings_of(name).exists()) {
        let same = |f: &String, h: &String| loose_path(project, f).ok().and_then(|p| hash_of(&p)).as_ref() == Some(h);
        let files: Vec<String> = built.files.iter().filter(|(f, h)| !owned.contains(*f) && same(f, h)).map(|(f, _)| f.clone()).collect();
        if !files.is_empty() {
            out.insert(name, files);
        }
    }

    out
}

/// Deletes [`leftovers`] of these assets.
pub fn delete_leftovers(project: &Project, assets: &[String]) -> Outcome {
    let mut out = Outcome { asset: assets.join(", "), ..Outcome::default() };
    let files: Vec<String> = leftovers(project).into_iter().filter(|(name, _)| assets.contains(name)).flat_map(|(_, f)| f).collect();
    let writes = files.iter().filter_map(|f| loose_path(project, f).ok()).map(|p| output(p, None, 1)).collect();
    match all_or_none(writes, project) {
        Ok(_) => {
            out.deleted = files;
            if let Err(e) = project.remember(|m| m.built.retain(|name, _| !assets.contains(name))) {
                out.problems.push(Problem::warning(e));
            }
        }

        Err(e) => out.problems.push(Problem::error(format!("nothing was deleted: {e}"))),
    }

    out
}

/// Deletes an import: its game files, its copies of the sources and its settings file. What was edited since stays, and so do sources that
/// were in the project before, unless `overwrite`: then only the latter do.
pub fn delete(project: &Project, settings: &Path, overwrite: bool) -> Outcome {
    let name = project.asset_name(settings);
    let mut out = Outcome { asset: name.clone(), ..Outcome::default() };
    let file = match ImportFile::load(settings) {
        Ok(file) => file,
        Err(e) => {
            out.problems.push(Problem::error(e));
            return out;
        }
    };
    out.kind = Some(file.kind);
    let built = project.machine().built.remove(&name).unwrap_or_default();
    let mut writes = vec![output(settings.to_path_buf(), None, 2)];
    let mut take = |path: PathBuf, e: &Entry| match hash_of(&path) {
        Some(h) if h == e.hash || built.files.get(&e.file) == Some(&h) || overwrite => {
            writes.push(output(path, None, 1));
            true
        }

        Some(_) => {
            out.problems.push(Problem::warning(format!("`{}` was edited after it was imported: it is left there", e.file)));
            false
        }

        None => false,
    };
    let made_here = built.files.iter().map(|(file, hash)| Entry { file: file.clone(), hash: hash.clone() });
    let made_here: Vec<Entry> = made_here.filter(|b| !file.outputs.iter().any(|o| o.file == b.file)).collect();
    for o in file.outputs.iter().chain(&made_here) {
        if loose_path(project, &o.file).is_ok_and(|path| take(path, o)) {
            out.deleted.push(o.file.clone());
        }
    }

    if !file.in_place {
        for s in &file.sources {
            take(settings.with_file_name(&s.file), s);
        }
    }

    match all_or_none(writes, project) {
        Ok(before) => out.changes = before.0.into_iter().map(|(path, before)| Change { path, before, after: None }).collect(),
        Err(e) => {
            out.deleted.clear();
            out.problems.push(Problem::error(format!("nothing was deleted: {e}")));
            return out;
        }
    }

    let (mut originals, mut built) = (None, None);
    if let Err(e) = project.remember(|m| (originals, built) = (m.originals.remove(&name), m.built.remove(&name))) {
        out.problems.push(Problem::warning(e));
    }

    (out.originals, out.built) = (originals, built);

    out
}

/// Every import with its state, by the asset's name.
pub fn list(project: &Project) -> BTreeMap<String, (PathBuf, State)> {
    project.imports().into_iter().map(|(path, _)| (project.asset_name(&path), (path.clone(), state(project, &path)))).collect()
}
