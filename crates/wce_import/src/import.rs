//! Converting an asset, checking what came out, and writing it into the project.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use wce_formats::anim_meta::Meta;
use wce_formats::cas2::Cas2File;

use crate::bone_table::BoneTable;
use crate::look::{Asset, Batch, Refused};
use crate::problem::{Answer, Problem};
use crate::publish::{all_or_none, output};
use crate::settings::{Built, Entry, ImportFile, Kind, Original, Project, VERSION, loose_path};
use crate::skeleton::{Skeletons, TABLE};
use crate::wanted::{self, Wanted};
use crate::{GamePacks, building, clip, events, hash, names, part, ready, rig, texture};

/// Which import made each of the project's game files.
#[derive(Clone, Debug, Default)]
pub struct Owners(BTreeMap<String, String>);

impl Owners {
    /// Reads the project's settings files. A file that can't be read owns nothing.
    pub fn of(project: &Project) -> Self {
        let mut out = Self::default();
        for (path, file) in project.imports() {
            if let Ok(file) = file {
                out.set(&project.asset_name(&path), &file.outputs);
            }
        }

        out
    }

    fn set(&mut self, asset: &str, outputs: &[Entry]) {
        self.0.retain(|_, a| a != asset);
        self.0.extend(outputs.iter().map(|o| (o.file.clone(), asset.to_owned())));
    }
}

/// An asset converted and checked, not yet written.
#[derive(Debug)]
pub struct Prepared {
    pub asset: Asset,

    /// The files the game will read, by their paths there.
    pub outputs: Vec<(String, Arc<[u8]>)>,

    /// The last import's files that this one doesn't make.
    pub gone: Vec<String>,
    sources: Vec<(String, Arc<[u8]>)>,

    /// Of a model: the textures it needs and nothing has, and those the game's are used for.
    needs: wanted::Found,

    /// Files a rebuild made that aren't written, as those there were edited.
    left: Vec<(String, Arc<[u8]>)>,
}

/// A file an import wrote or deleted.
#[derive(Clone, Debug)]
pub(crate) struct Change {
    pub(crate) path: PathBuf,
    pub(crate) before: Option<Arc<[u8]>>,

    /// The [`hash()`] of what the import left there; None: it was deleted.
    pub(crate) after: Option<String>,
}

/// How an asset's import ended.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// [`Project::asset_name`].
    pub asset: String,
    pub kind: Option<Kind>,

    /// The game files written, changed or not; empty when it was not imported.
    pub written: Vec<String>,
    pub deleted: Vec<String>,
    pub problems: Vec<Problem>,

    /// Textures it needs that neither the project nor the game has, but this machine: to be imported with [`crate::textures()`].
    pub wanted: Vec<Wanted>,

    /// Textures on this machine that the game has others of, by their names: its own are used.
    pub theirs: Vec<Wanted>,

    /// For [`undo`]: the files it changed, and what this machine remembered of the asset before.
    pub(crate) changes: Vec<Change>,
    pub(crate) originals: Option<BTreeMap<String, Original>>,
    pub(crate) built: Option<Built>,
}

impl Outcome {
    pub fn imported(&self) -> bool {
        !self.problems.iter().any(Problem::blocks)
    }
}

pub(crate) type Files = Vec<(String, Arc<[u8]>)>;

/// A building's files, and the textures they need.
fn building(
    project: &Project,
    asset: &Asset,
    bytes: &[u8],
    packs: GamePacks<'_>,
    needs: &mut wanted::Found,
) -> Result<(Files, Vec<Problem>), Vec<Problem>> {
    let scene = Cas2File::parse(bytes).map_err(|e| vec![Problem::error(format!("it is damaged or cut short ({e}). Export it again."))])?;
    let settings = asset.building.clone().unwrap_or_default();
    let mut problems = settings.check();
    let key = names::game_name(names::split(&asset.name).0);
    let folder = names::below(&asset.folder.join(&asset.name), "architecture").map(|f| names::folder(&f)).filter(|f| !f.is_empty());
    let in_game = packs(&format!("{}/{key}/{key}_tech.cs2.parsed", building::FOLDER)).is_some();
    let made = building::make(&key, folder.as_deref(), &scene, &settings, in_game, &mut problems);
    let loose = |t: &str| loose_path(project, t).is_ok_and(|p| p.is_file());
    *needs = wanted::find(&made.textures, &loose, &|t| packs(t).is_some());
    problems.extend(needs.problem.take());

    if problems.iter().any(Problem::blocks) { Err(problems) } else { Ok((made.files, problems)) }
}

/// The model of a unit's part or a prop, and the textures it needs.
fn part(
    project: &Project,
    asset: &Asset,
    bytes: &[u8],
    packs: GamePacks<'_>,
    needs: &mut wanted::Found,
) -> Result<(Files, Vec<Problem>), Vec<Problem>> {
    let scene = Cas2File::parse(bytes).map_err(|e| vec![Problem::error(format!("it is damaged or cut short ({e}). Export it again."))])?;
    let settings = asset.part.clone().unwrap_or_default();
    let mut problems = vec![];
    let skeleton = if asset.kind == Some(Kind::UnitPart) {
        let found = project.skeletons().find(&settings.skeleton);
        Some(found.ok_or_else(|| vec![Problem::question(Answer::Skeleton, "choose the skeleton it moves with")])?)
    } else {
        None
    };
    let folder = names::join(&asset.target, &settings.textures);
    let made = part::make(&scene, folder.trim_end_matches('/'), &settings, skeleton, &mut problems);
    let loose = |t: &str| loose_path(project, t).is_ok_and(|p| p.is_file());
    *needs = wanted::find(&made.textures, &loose, &|t| packs(t).is_some());
    problems.extend(needs.problem.take());
    let name = format!("{}.rigid_model_v2", names::game_name(names::split(&asset.name).0));
    match made.file {
        Some(file) if !problems.iter().any(Problem::blocks) => Ok((vec![(name, file)], problems)),
        _ => Err(problems),
    }
}

/// An animation's file.
fn animation(project: &Project, asset: &Asset, sources: &Files) -> Result<(Files, Vec<Problem>), Vec<Problem>> {
    let bytes = &sources[0].1;
    let scene = Cas2File::parse(bytes).map_err(|e| vec![Problem::error(format!("it is damaged or cut short ({e}). Export it again."))])?;
    let settings = asset.clip.clone().unwrap_or_default();
    let found = project.skeletons().for_clips(&settings.skeleton);
    let skeleton = found.ok_or_else(|| vec![Problem::question(Answer::Skeleton, "choose the skeleton it was made on")])?;
    let mut problems = vec![];
    let made = clip::make(&scene, &skeleton, &settings, &mut problems);
    let name = format!("{}.anim", names::game_name(names::split(&asset.name).0));
    match made {
        Some(anim) if !problems.iter().any(Problem::blocks) => {
            let mut files = vec![(name, anim.encode().into())];
            match with_events(&mut files, sources) {
                Ok(()) => Ok((files, problems)),
                Err(e) => {
                    problems.push(e);
                    Err(problems)
                }
            }
        }

        _ => Err(problems),
    }
}

/// Adds the files of a clip's events, the sources after its own, to its file: they are the game's as they are.
fn with_events(files: &mut Files, sources: &Files) -> Result<(), Problem> {
    let stem = names::split(&files[0].0).0.to_owned();
    for (name, bytes) in sources.iter().skip(1) {
        let Some(k) = events::which(name) else { continue };
        if Meta::decode(bytes).is_none() {
            let text = format!("`{name}`, its sounds or events, is damaged. Get it again, or take it away from beside the animation.");
            return Err(Problem::error(text));
        }

        files.push((format!("{stem}{}", events::ENDINGS[k]), bytes.clone()));
    }

    Ok(())
}

/// A skeleton's files.
pub(crate) fn skeleton(asset: &Asset, sources: &Files) -> Result<(Files, Vec<Problem>), Vec<Problem>> {
    let bytes = &sources[0].1;
    let scene = Cas2File::parse(bytes).map_err(|e| vec![Problem::error(format!("it is damaged or cut short ({e}). Export it again."))])?;
    let table = match sources.get(1) {
        Some((name, bytes)) => {
            let read = BoneTable::parse(&String::from_utf8_lossy(bytes));
            Some(read.map_err(|e| vec![Problem::error(format!("{name}: {e}"))])?)
        }

        None => None,
    };
    let name = names::game_name(names::split(&asset.name).0);
    let mut problems = vec![];
    match rig::make(&name, &scene, table, &mut problems) {
        Some(made) => {
            let files = vec![(format!("{name}.anim"), made.anim), (format!("{name}.bone_inv_trans_mats"), made.inverse)];
            Ok((files, problems))
        }

        None => Err(problems),
    }
}

/// The game files of an asset from its sources' bytes.
fn convert(
    project: &Project,
    asset: &Asset,
    sources: &Files,
    packs: GamePacks<'_>,
    needs: &mut wanted::Found,
    problems: &mut Vec<Problem>,
) -> Files {
    let below = |files: Files| -> Files { files.into_iter().map(|(n, b)| (names::join(&asset.target, &n), b)).collect() };
    let found = match (asset.kind, &asset.texture) {
        (Some(Kind::Texture), Some(settings)) => {
            let mut parts: Vec<Option<(&str, &[u8])>> = vec![None; settings.role.parts().len().max(1)];
            for (source, (name, bytes)) in asset.sources.iter().zip(sources) {
                if let Some(part) = parts.get_mut(source.part) {
                    *part = Some((name, bytes));
                }
            }

            let stem = if settings.role.parts().is_empty() { names::game_name(names::split(&asset.name).0) } else { asset.name.clone() };
            texture::make(&parts, settings).map(|(dds, p)| (below(vec![(format!("{stem}.dds"), dds.into())]), p))
        }

        (Some(Kind::Ready), _) => {
            let (name, bytes) = &sources[0];
            let (stem, ending) = names::split(name);
            let mut found = ready::check(&ending, bytes);
            let mut files = vec![(format!("{}.{ending}", names::game_name(stem)), bytes.clone())];
            found.extend(with_events(&mut files, sources).err());
            if found.iter().any(Problem::blocks) { Err(found) } else { Ok((below(files), found)) }
        }

        (Some(Kind::Building), _) => building(project, asset, &sources[0].1, packs, needs),
        (Some(Kind::UnitPart | Kind::Prop), _) => part(project, asset, &sources[0].1, packs, needs).map(|(f, p)| (below(f), p)),
        (Some(Kind::Clip), _) => animation(project, asset, sources).map(|(f, p)| (below(f), p)),
        (Some(Kind::Skeleton), _) => skeleton(asset, sources).map(|(f, p)| (below(f), p)),
        (Some(kind), _) => Err(vec![Problem::error(format!("{} can't be converted yet", kind.plural()))]),
        (None, _) => Err(vec![]),
    };
    let (files, found) = found.unwrap_or_else(|p| (vec![], p));
    problems.extend(found);
    files
}

/// Converts and checks an asset. Nothing is written; what keeps it from being is among its problems.
pub fn prepare(project: &Project, owners: &Owners, mut asset: Asset, packs: GamePacks<'_>) -> Prepared {
    let mut out =
        Prepared { outputs: vec![], gone: vec![], sources: vec![], needs: Default::default(), left: vec![], asset: asset.clone() };
    if asset.blocked() {
        return out;
    }

    for s in &asset.sources {
        match std::fs::read(&s.from) {
            Ok(bytes) if bytes.starts_with(b"version https://git-lfs") => asset.problems.push(Problem::error(format!(
                "`{}` is not downloaded yet: Git LFS only left its address. Install Git LFS and update the art resources again",
                s.name
            ))),
            Ok(bytes) => out.sources.push((s.name.clone(), bytes.into())),
            Err(e) => asset.problems.push(Problem::error(format!("{}: {e}", s.from.display()))),
        }
    }

    if !asset.blocked() {
        let mut problems = vec![];
        let mut needs = wanted::Found::default();

        // Whatever a file holds, it can't take the editor down.
        match catch_unwind(AssertUnwindSafe(|| convert(project, &asset, &out.sources, packs, &mut needs, &mut problems))) {
            Ok(files) => out.outputs = files,
            Err(_) => problems.push(Problem::error("the importer failed on it: please report this, with the file")),
        }

        out.needs = needs;
        asset.problems.extend(problems);
    }

    if !asset.blocked() {
        let found = check_places(project, owners, &asset, &mut out, packs);
        asset.problems.extend(found);
    }

    out.asset = asset;
    out
}

/// What the files would replace.
fn check_places(project: &Project, owners: &Owners, asset: &Asset, out: &mut Prepared, packs: GamePacks<'_>) -> Vec<Problem> {
    let mut problems = vec![];
    let me = project.asset_name(&asset.settings_path());
    let built = project.machine().built.remove(&me).unwrap_or_default();
    let mut left = vec![];
    let recorded = |list: fn(&ImportFile) -> &Vec<Entry>, file: &str| {
        asset.last.as_ref().and_then(|l| list(l).iter().find(|e| e.file.eq_ignore_ascii_case(file))).map(|e| e.hash.clone())
    };
    let ask = |text: String| {
        if asset.overwrite {
            Problem::note(format!("{text}: it is written over"))
        } else {
            Problem::question(Answer::Overwrite, format!("{text}. Write over it?"))
        }
    };

    for (name, bytes) in &out.outputs {
        let path = match loose_path(project, name) {
            Ok(path) => path,
            Err(e) => {
                problems.push(Problem::error(format!("{e}: rename it")));
                continue;
            }
        };
        if let Some(other) = owners.0.get(name).filter(|o| **o != me) {
            problems.push(Problem::error(format!("`{name}` is made from another import, {other}: rename this one, or delete that one")));
        } else if let Ok(now) = std::fs::read(&path)
            && now[..] != bytes[..]
        {
            let now = hash(&now);
            match recorded(|l| &l.outputs, name).or_else(|| built.files.get(name).cloned()) {
                Some(h) if h == now || built.files.get(name) == Some(&now) => {}
                _ if asset.rebuild => {
                    problems.push(Problem::warning(format!("`{name}` was edited here: it is left as it is")));
                    left.push(name.clone());
                }

                Some(_) => problems.push(ask(format!("`{name}` was edited after it was imported"))),
                None => problems.push(ask(format!("the project has another `{name}`, which wasn't imported"))),
            }
        }

        if recorded(|l| &l.outputs, name).is_none()
            && let Some(pack) = packs(name)
        {
            problems.push(Problem::warning(format!("it replaces the game's own `{name}` ({pack}) wherever that is used")));
        }
    }

    // The project's copies of the sources.
    for (source, (name, bytes)) in asset.sources.iter().zip(&out.sources) {
        let path = asset.folder.join(name);
        if source.from != path
            && let Ok(now) = std::fs::read(&path)
            && now[..] != bytes[..]
            && !asset.overwrite_sources
            && recorded(|l| &l.sources, name) != Some(hash(&now))
        {
            problems.push(ask(format!("the project has another `{name}` (or it was edited there)")));
        }
    }

    // What the last import made, here or elsewhere, and this one doesn't.
    let mut old: BTreeMap<&String, Vec<&String>> = BTreeMap::new();
    built.files.iter().for_each(|(f, h)| old.entry(f).or_default().push(h));
    asset.last.iter().flat_map(|l| &l.outputs).for_each(|o| old.entry(&o.file).or_default().push(&o.hash));
    for (file, hashes) in old {
        if out.outputs.iter().any(|(n, _)| n == file) || owners.0.get(file).is_some_and(|o| *o != me) {
            continue;
        }

        let Ok(path) = loose_path(project, file) else { continue };
        match std::fs::read(path) {
            Ok(now) if hashes.contains(&&hash(&now)) || asset.overwrite => out.gone.push(file.clone()),
            Ok(_) => problems.push(Problem::warning(format!("`{file}` isn't made any more, but was edited: it is left there"))),
            Err(_) => {}
        }
    }

    let (left, outputs) = std::mem::take(&mut out.outputs).into_iter().partition(|(n, _)| left.contains(n));
    (out.left, out.outputs) = (left, outputs);

    problems
}

impl Prepared {
    /// Writes the sources, the game files and the settings file: all of them, or none when there is a problem that says why.
    pub fn publish(self, project: &Project, owners: &mut Owners) -> Outcome {
        let asset = &self.asset;
        let name = project.asset_name(&asset.settings_path());
        let mut outcome = Outcome { asset: name.clone(), kind: asset.kind, problems: asset.problems.clone(), ..Outcome::default() };
        let (Some(kind), false) = (asset.kind, asset.blocked()) else { return outcome };

        let entries = |files: &Files| files.iter().map(|(f, b)| Entry { file: f.clone(), hash: hash(b) }).collect::<Vec<_>>();
        let last = asset.last.as_ref();
        let file = ImportFile {
            version: VERSION,
            kind,
            target: asset.target.clone(),

            // Copied once, they stay the import's own.
            in_place: last.map_or(asset.in_place, |l| l.in_place && asset.in_place),
            texture: asset.texture,
            building: asset.building.clone(),
            part: asset.part.clone(),
            clip: asset.clip.clone(),
            sources: entries(&self.sources),
            outputs: entries(&self.outputs),
            other: last.map(|l| l.other.clone()).unwrap_or_default(),
        };

        let mut writes = vec![];
        for (source, (n, bytes)) in asset.sources.iter().zip(&self.sources) {
            let path = asset.folder.join(n);
            if source.from != path {
                writes.push(output(path, Some(bytes.clone()), 0));
            }
        }

        let games = self.outputs.iter().map(|(n, b)| (n, Some(b.clone()))).chain(self.gone.iter().map(|n| (n, None)));
        for (n, bytes) in games {
            match loose_path(project, n) {
                Ok(path) => writes.push(output(path, bytes, 1)),
                Err(e) => outcome.problems.push(Problem::error(e)),
            }
        }

        // What the team shares is not changed by making the game files of it.
        if !asset.rebuild {
            writes.push(output(asset.settings_path(), Some(file.text().into_bytes().into()), 2));
        }

        if !outcome.imported() {
            return outcome;
        }

        let after: Vec<Option<String>> = writes
            .iter()
            .map(|w| match &w.source {
                wce_foundation::publication::Source::Bytes(b) => Some(hash(b)),
                _ => None,
            })
            .collect();
        match all_or_none(writes, project) {
            Ok(before) => {
                let changes = before.0.into_iter().zip(after);
                outcome.changes = changes.map(|((path, before), after)| Change { path, before, after }).collect();
            }

            Err(e) => {
                outcome.problems.push(Problem::error(format!("nothing was written: {e}")));
                return outcome;
            }
        }

        owners.set(&name, &file.outputs);
        outcome.written = self.outputs.iter().map(|(n, _)| n.clone()).collect();
        outcome.deleted.clone_from(&self.gone);
        outcome.wanted = self.needs.wanted;
        outcome.theirs = self.needs.theirs;
        let made = self.outputs.iter().chain(&self.left).map(|(n, b)| (n.clone(), hash(b))).collect();
        let remembered = project.remember(|m| {
            outcome.built = m.built.insert(name.clone(), Built { recipe: file.recipe(), files: made });
            m.purpose = asset.purpose.or(m.purpose);
            outcome.originals = m.originals.remove(&name);
            let mut known = outcome.originals.clone().unwrap_or_default();
            known.retain(|n, _| self.sources.iter().any(|(s, _)| s == n));
            for o in known.values_mut() {
                if let Ok(now) = std::fs::read(&o.path) {
                    o.seen = hash(&now);
                }
            }

            for (source, (n, bytes)) in asset.sources.iter().zip(&self.sources) {
                if source.from != asset.folder.join(n) {
                    known.insert(n.clone(), Original { path: source.from.clone(), seen: hash(bytes) });
                }
            }

            if !known.is_empty() {
                m.originals.insert(name, known);
            }
        });
        if let Err(e) = remembered {
            outcome.problems.push(Problem::warning(format!("where it came from can't be remembered: {e}")));
        }

        outcome
    }
}

/// Takes imports back: every file they wrote or deleted is as it was before them. Returns the game files that changed.
///
/// # Errors
///
/// A file was changed since, or can't be written: nothing is taken back.
pub fn undo(project: &Project, outcomes: &[Outcome]) -> Result<Vec<String>, String> {
    let mut files: BTreeMap<&PathBuf, (&Option<Arc<[u8]>>, &Option<String>)> = BTreeMap::new();
    for c in outcomes.iter().flat_map(|o| &o.changes) {
        files.entry(&c.path).or_insert((&c.before, &c.after)).1 = &c.after;
    }

    for (path, (_, after)) in &files {
        if std::fs::read(path).ok().map(|b| hash(&b)) != **after {
            return Err(format!("{} was changed after the import", path.display()));
        }
    }

    // The settings files last, as when they were written.
    let settings = |p: &PathBuf| p.to_string_lossy().ends_with(crate::settings::ENDING);
    let writes = files.into_iter().map(|(p, (before, _))| output(p.clone(), before.clone(), u8::from(settings(p))));
    all_or_none(writes.collect(), project)?;
    project.remember(|m| {
        for o in outcomes.iter().rev().filter(|o| o.imported()) {
            match &o.originals {
                Some(before) => m.originals.insert(o.asset.clone(), before.clone()),
                None => m.originals.remove(&o.asset),
            };
            match &o.built {
                Some(before) => m.built.insert(o.asset.clone(), before.clone()),
                None => m.built.remove(&o.asset),
            };
        }
    })?;
    Ok(outcomes.iter().flat_map(|o| o.written.iter().chain(&o.deleted)).cloned().collect())
}

/// These skeletons with one made of its sources.
pub(crate) fn with_skeleton(known: &Skeletons, files: &Files, sources: &Files) -> Option<Skeletons> {
    let (path, anim) = files.first()?;
    let name = names::split(path.rsplit('/').next().unwrap_or_default()).0;
    let table = sources.iter().find(|s| s.0.to_ascii_lowercase().ends_with(TABLE));
    let table = table.and_then(|(_, t)| BoneTable::parse(&String::from_utf8_lossy(t)).ok());
    Some(known.and(name, anim, table.as_ref()))
}

/// Imports one asset. A skeleton is there, in the project, for the animations that come after it.
pub fn import_one(project: &mut Project, owners: &mut Owners, asset: Asset, packs: GamePacks<'_>) -> Outcome {
    let prepared = prepare(project, owners, asset, packs);
    let made = (prepared.asset.kind == Some(Kind::Skeleton)).then(|| (prepared.outputs.clone(), prepared.sources.clone()));
    let outcome = prepared.publish(project, owners);
    if let Some((files, sources)) = made.filter(|_| outcome.imported())
        && let Some(skeletons) = with_skeleton(project.skeletons(), &files, &sources)
    {
        *project = project.clone().with_skeletons(Arc::new(skeletons));
    }

    outcome
}

/// Imports the assets of a batch one after the other (each uses every core), and tells `progress` how many are done and which is next:
/// false stops there. An asset that can't be imported keeps none of the others back.
pub fn import(
    project: &Project,
    batch: Batch,
    packs: GamePacks<'_>,
    mut progress: impl FnMut(usize, usize, &str) -> bool,
) -> (Vec<Outcome>, Vec<Refused>) {
    let mut owners = Owners::of(project);

    let mut project = project.clone();
    let all = batch.assets.len();
    let mut out = vec![];
    for (i, asset) in batch.assets.into_iter().enumerate() {
        if !progress(i, all, &asset.name) {
            break;
        }

        out.push(import_one(&mut project, &mut owners, asset, packs));
    }

    (out, batch.refused)
}
