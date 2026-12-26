//! The whole project as a mod pack: what there is to put in one ([`items`]), what goes along with it and what players need besides
//! ([`check`]), and writing it ([`write`]).
//!
//! A pack has all that its files use and only the project has. What another mod has is named, not copied: it is that mod's, and its players
//! get its updates with it. What nothing has is told of, but stops nobody: a model may name a texture its material doesn't use.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use wce_vfs::uses::{ANIMATION_TABLES, asset_paths, followed, table_words, uses};
use wce_vfs::{GameProfile, Vfs, mod_pack, normalize};

use crate::settings::{ImportFile, Kind, Project, loose_path};
use crate::{State, state};

/// What an [`Item`] is listed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Buildings,
    Parts,
    Textures,
    Ready,
    Units,
    Weather,
    Interface,
    Tables,
    Effects,
    Other,
}

impl Group {
    pub const ALL: [Self; 10] = [
        Self::Buildings,
        Self::Parts,
        Self::Textures,
        Self::Ready,
        Self::Units,
        Self::Weather,
        Self::Interface,
        Self::Tables,
        Self::Effects,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Buildings => "Imported buildings",
            Self::Parts => "Imported unit parts",
            Self::Textures => "Imported textures",
            Self::Ready => "Other imports",
            Self::Units => "Units",
            Self::Weather => "Weather",
            Self::Interface => "Interface",
            Self::Tables => "Tables and texts",
            Self::Effects => "Effects",
            Self::Other => "Other files",
        }
    }

    fn of(path: &str) -> Self {
        match path.split('/').next().unwrap_or_default() {
            "variantmeshes" | "animations" => Self::Units,
            "weather" => Self::Weather,
            "ui" => Self::Interface,
            "db" | "text" => Self::Tables,
            "vfx" | "fxc" => Self::Effects,
            _ => Self::Other,
        }
    }
}

/// Something of the project that goes into a pack whole: an import's game files, or a file made otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// [`Project::asset_name`] of an import, a file's path in the game: the same on every machine.
    pub id: String,
    pub group: Group,
    pub name: String,

    /// Its files, by their paths in the game.
    pub files: Vec<String>,

    /// An import's settings file.
    pub import: Option<PathBuf>,
}

/// If a file of the project's loose folder is no game file: hidden, a pack, a copy some program left.
fn left_out(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    path.split('/').any(|p| p.starts_with('.')) || [".pack", ".bak", ".tmp", ".wce-saving"].iter().any(|x| name.ends_with(x))
}

/// All there is to put in a pack, sorted by group and name; the tiles, which have to be compiled first, are not in it.
pub fn items(project: &Project) -> Vec<Item> {
    let mut out = vec![];
    let mut imported = BTreeSet::new();
    for (settings, file) in project.imports() {
        let Ok(file) = file else { continue };
        let id = project.asset_name(&settings);
        let group = match file.kind {
            Kind::Building => Group::Buildings,
            Kind::UnitPart | Kind::Prop => Group::Parts,
            Kind::Clip | Kind::Skeleton => Group::Units,
            Kind::Texture => Group::Textures,
            _ => Group::Ready,
        };
        let files: Vec<String> = file.outputs.iter().map(|o| normalize(&o.file)).collect();
        imported.extend(files.iter().cloned());
        let name = id.rsplit('/').next().unwrap_or_default().to_owned();
        out.push(Item { id, group, name, files, import: Some(settings) });
    }

    let root = project.loose_dir();
    crate::look::walk(&root, &mut |p| {
        let path = normalize(&p.strip_prefix(&root).unwrap_or(p).to_string_lossy());
        if !left_out(&path) && !imported.contains(&path) {
            let name = path.split_once('/').map_or(path.as_str(), |(_, rest)| rest).to_owned();
            out.push(Item { id: path.clone(), group: Group::of(&path), name, files: vec![path], import: None });
        }

        true
    });
    out.sort_by(|a, b| (a.group, &a.name, &a.id).cmp(&(b.group, &b.name, &b.id)));
    out
}

/// What was compiled for the pack (the tiles).
#[derive(Clone, Debug, Default)]
pub struct Made {
    /// Its files, spelled as they go into the pack.
    pub files: Vec<(String, Vec<u8>)>,

    /// The game files it places, each with the name of what places it.
    pub uses: Vec<(String, String)>,
}

/// A pack as it would be written, and what there is to say about it.
#[derive(Clone, Debug, Default)]
pub struct Check {
    /// The project's files in it, by their paths in the game, and their sizes. What was compiled is not among them.
    pub files: BTreeMap<String, u64>,

    /// What goes along unasked, as it is used: an item's name and the file that names it.
    pub taken: BTreeMap<String, String>,

    /// The other mod packs players need: of each, the files used and by what.
    pub mods: BTreeMap<String, BTreeMap<String, String>>,

    /// What is used and nothing has, and by what.
    pub missing: BTreeMap<String, String>,

    /// Imports whose game files are not up to date, or can't be told.
    pub stale: Vec<(String, PathBuf, State)>,

    /// Files that take the place of the game's own.
    pub replaces: Vec<String>,

    /// Files the game doesn't take from a mod pack (docs/re/game_command_line.md): effects and shaders.
    pub not_read: Vec<String>,

    /// Files with nothing in them, which are left out: in a pack one removes the game's file of its path.
    pub empty: Vec<String>,
}

/// If anything says that a building's rows are in a file.
fn has(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// What a pack with the `ticked` ones (by [`Item::id`]) of `all` and with `made` has in it, and lacks. `without`: the pack it replaces, by
/// its file name.
pub fn check(project: &Project, vfs: &Vfs, all: &[Item], ticked: &BTreeSet<String>, made: &Made, without: Option<&str>) -> Check {
    let mut out = Check::default();
    let by_file: BTreeMap<&String, usize> = all.iter().enumerate().flat_map(|(i, item)| item.files.iter().map(move |f| (f, i))).collect();
    let mut chosen: BTreeSet<usize> = all.iter().enumerate().filter(|(_, i)| ticked.contains(&i.id)).map(|(i, _)| i).collect();
    let mut read: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    // A file that is used brings its item along, whose files use others.
    loop {
        let files: BTreeSet<&String> = chosen.iter().flat_map(|&i| &all[i].files).collect();
        for path in files {
            if !read.contains_key(path) {
                let bytes = if followed(path) { loose_path(project, path).ok().and_then(|p| std::fs::read(p).ok()) } else { None };
                read.insert(path.clone(), bytes.unwrap_or_default());
            }
        }

        // A tile database is the game's with the tiles' entries: what the game's own name is no matter of the project's.
        let made_files = made.files.iter().filter(|(p, _)| !p.ends_with("/tile_database.bin")).map(|(p, b)| (p.as_str(), b.as_slice()));
        let all_files: Vec<(&str, &[u8])> = made_files.chain(read.iter().map(|(p, b)| (p.as_str(), b.as_slice()))).collect();
        let found = uses(vfs, &all_files, &made.uses, without);
        let mut more: Vec<(usize, String)> = found.own.iter().filter_map(|(p, by)| Some((*by_file.get(p)?, by.clone()))).collect();
        more.extend(rows_of(project, all, &found.own));
        more.extend(animations_of(project, all, &chosen, made));
        let before = chosen.len();
        for (i, by) in more {
            if chosen.insert(i) {
                out.taken.insert(all[i].name.clone(), by);
            }
        }

        if chosen.len() == before {
            out.mods = found.mods;
            out.missing = found.missing;
            break;
        }
    }

    let game = vfs.packs();
    for &i in &chosen {
        let item = &all[i];
        for path in &item.files {
            match loose_path(project, path).ok().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()) {
                Some(0) => out.empty.push(path.clone()),
                Some(size) => {
                    out.files.insert(path.clone(), size);
                }

                // An import's that is not there: its state says so.
                None => {}
            }
        }

        if let Some(settings) = &item.import {
            let state = state(project, settings);
            if state.stale() || state.broken.is_some() || !state.lost.is_empty() {
                out.stale.push((item.name.clone(), settings.clone(), state));
            }
        }
    }

    out.replaces = out.files.keys().filter(|p| vfs.owners(p).iter().any(|&i| !game[i].loose && !game[i].is_mod)).cloned().collect();
    out.not_read = out.files.keys().filter(|p| p.starts_with("vfx/") || p.starts_with("fxc/")).cloned().collect();
    out
}

/// The settings files and sources of the imports among what `uses` (path, what uses it) names, and what those use: what another project needs
/// to make their game files itself. Their paths, in the project's `raw_data`.
pub fn sources_used(project: &Project, vfs: &Vfs, uses: Vec<(String, String)>) -> Vec<PathBuf> {
    let all = items(project);
    let made = Made { files: vec![], uses };
    let used = check(project, vfs, &all, &BTreeSet::new(), &made, None).files;
    let mut out = vec![];
    for item in all.iter().filter(|i| i.files.iter().any(|f| used.contains_key(f))) {
        if let Some(settings) = &item.import
            && let Ok(file) = ImportFile::load(settings)
        {
            out.extend(file.sources.iter().map(|s| settings.with_file_name(&s.file)));
            out.push(settings.clone());
        }
    }

    out.retain(|p| p.is_file());
    out
}

/// What of the project uses each import, by its name ([`Project::asset_name`]): the project's own files, and what `named` (path, what uses
/// it) has.
pub fn used_by(project: &Project, named: &[(String, String)]) -> BTreeMap<String, BTreeSet<String>> {
    let all = items(project);
    let by_file: BTreeMap<&String, &Item> =
        all.iter().filter(|i| i.import.is_some()).flat_map(|i| i.files.iter().map(move |f| (f, i))).collect();
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (path, by) in named {
        if let Some(item) = by_file.get(&normalize(path)) {
            out.entry(item.id.clone()).or_default().insert(by.clone());
        }
    }

    for user in &all {
        for path in user.files.iter().filter(|p| followed(p) && !p.ends_with(".dds")) {
            let bytes = loose_path(project, path).ok().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
            for used in asset_paths(path, &bytes).iter().filter_map(|p| by_file.get(p)).filter(|i| i.id != user.id) {
                out.entry(used.id.clone()).or_default().insert(user.name.clone());
            }
        }
    }

    out
}

/// Adds to a pack that a tool has just written what that uses of the project's own files, with all that goes with them (a building's table
/// rows); what the pack has besides stays. The check says what was taken, and what players need besides.
///
/// # Errors
///
/// A file can't be read, or the pack can't be written.
pub fn add_used(game: &GameProfile, pack: &Path, project: &Project, vfs: &Vfs, made: &Made) -> Result<Check, String> {
    let mut check = check(project, vfs, &items(project), &BTreeSet::new(), made, None);
    let mut files = vec![];
    for path in check.files.keys() {
        let bytes = loose_path(project, path).and_then(|p| std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display())))?;
        files.push((path.clone(), bytes));
    }

    if !files.is_empty() {
        mod_pack::write_files(game, pack, &[], &files)?;
    }

    // What the pack itself has is there.
    if let Some(name) = pack.file_name() {
        check.mods.remove(name.to_string_lossy().as_ref());
    }

    Ok(check)
}

/// The items with the table rows of the project's buildings among `files`, which no file names: an import's are in the import.
fn rows_of(project: &Project, all: &[Item], files: &BTreeMap<String, String>) -> Vec<(usize, String)> {
    let key = |p: &String| Some(p.strip_prefix("rigidmodels/buildings/")?.split_once('/')?.0.to_owned());
    let keys: BTreeSet<String> = files.keys().filter_map(key).collect();
    if keys.is_empty() {
        return vec![];
    }

    let mut out = vec![];
    for (i, item) in all.iter().enumerate().filter(|(_, i)| i.import.is_none() && i.id.starts_with("db/")) {
        let Some(bytes) = loose_path(project, &item.id).ok().and_then(|p| std::fs::read(p).ok()) else { continue };
        if let Some(key) = keys.iter().find(|k| has(&bytes, k.as_bytes())) {
            out.push((i, format!("rigidmodels/buildings/{key}")));
        }
    }

    out
}

/// The items that go with the units' own animation tables: a table with the rows that name it, and the rows with the tables they name.
fn animations_of(project: &Project, all: &[Item], chosen: &BTreeSet<usize>, made: &Made) -> Vec<(usize, String)> {
    let bytes = |path: &String| loose_path(project, path).ok().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let tables = all.iter().enumerate().filter(|(_, i)| i.import.is_none() && i.id.starts_with(ANIMATION_TABLES));
    let tables: Vec<(usize, Vec<String>)> = tables.map(|(i, item)| (i, table_words(&bytes(&item.id), "animation_table"))).collect();
    if tables.is_empty() {
        return vec![];
    }

    // A name in a row has its length before it.
    let names = |rows: &[u8], name: &String| {
        let mut whole = u16::try_from(name.len()).unwrap_or_default().to_le_bytes().to_vec();
        whole.extend(name.as_bytes());
        has(rows, &whole)
    };
    let mut out = vec![];
    for (i, item) in all.iter().enumerate().filter(|(_, i)| i.import.is_none() && i.id.starts_with("db/")) {
        let rows = bytes(&item.id);
        for (table, _) in tables.iter().filter(|(_, own)| own.iter().any(|n| names(&rows, n))) {
            if chosen.contains(table) {
                out.push((i, all[*table].id.clone()));
            } else if chosen.contains(&i) {
                out.push((*table, item.id.clone()));
            }
        }
    }

    for (path, rows) in made.files.iter().filter(|(p, _)| p.starts_with("db/")) {
        out.extend(tables.iter().filter(|(_, own)| own.iter().any(|n| names(rows, n))).map(|(table, _)| (*table, path.clone())));
    }

    out
}

/// Writes a new mod pack with the files of a check and what was compiled, and reads it back. Returns how many files it has.
///
/// # Errors
///
/// There is nothing to write, two files want the same place, a file can't be read, or the pack can't be written or is not what was written.
pub fn write(game: &GameProfile, pack: &Path, project: &Project, check: &Check, made: &Made) -> Result<usize, String> {
    let mut files: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    for (path, bytes) in &made.files {
        files.insert(normalize(path), (path.clone(), bytes.clone()));
    }

    for path in check.files.keys() {
        let bytes = loose_path(project, path).and_then(|p| std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display())))?;
        if files.get(path).is_some_and(|(_, other)| *other != bytes) {
            return Err(format!("`{path}` is in the project and a tile makes another one: take one of them out"));
        }

        files.insert(path.clone(), (path.clone(), bytes));
    }

    if files.is_empty() {
        return Err("there is nothing to put in the pack".to_owned());
    }

    let list: Vec<(String, Vec<u8>)> = files.into_values().collect();
    mod_pack::write_new(game, pack, &list)?;
    let mut back: BTreeMap<String, Vec<u8>> =
        mod_pack::read_files(game, pack, &|_| true)?.into_iter().map(|(p, b)| (normalize(&p), b)).collect();
    for (path, bytes) in &list {
        if back.remove(&normalize(path)).as_ref() != Some(bytes) {
            return Err(format!("{}: `{path}` reads back otherwise than it was written: don't use this pack", pack.display()));
        }
    }

    Ok(list.len())
}
