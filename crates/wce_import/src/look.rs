//! What the files given to an import are: one [`Asset`] for each thing the game will get, with everything it is imported with.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use wce_formats::cas2::Cas2File;
use wce_formats::texture_convert::{TextureName, TextureRole};

use crate::building::{self, BuildingSettings};
use crate::names;
use crate::part::{self, PartSettings};
use crate::problem::{Answer, Problem};
use crate::rules::Rules;
use crate::settings::{ImportFile, Kind, Original, Project, Purpose, TextureSettings, settings_path};
use crate::{ready, scene, texture};

/// The most assets one import takes: more is a drive or a kit dropped by mistake.
const MOST: usize = 5000;

/// Which of a source's two copies a reimport reads when both changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The file it was copied from.
    Original,

    /// The project's copy.
    Project,
}

/// What somebody chose, over every default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choices {
    pub kind: Option<Kind>,
    pub purpose: Option<Purpose>,
    pub role: Option<TextureRole>,

    /// The game's folder for the files.
    pub target: Option<String>,

    /// The largest size of a texture; 0: as large as the source.
    pub max_size: Option<u32>,

    pub building: BuildingChoices,
    pub part: PartChoices,

    /// Files somebody else made, or edited since, are written over (and deleted).
    pub overwrite: bool,
    pub side: Option<Side>,
}

/// What somebody chose for a building.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuildingChoices {
    pub category: Option<String>,
    pub sound: Option<String>,
    pub hit_points: Option<i32>,
    pub can_burn: Option<bool>,
    pub collision_3d: Option<bool>,
    pub joiner: Option<bool>,
    pub auxiliary: Option<bool>,

    /// Empty: none.
    pub gun_type: Option<String>,
    pub fire_spacing: Option<f32>,
    pub fps: Option<f32>,
}

/// What somebody chose for a unit's part, or showed by dropping it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartChoices {
    pub skeleton: Option<String>,

    /// It was dropped on a unit: the game's folder of what is worn there, empty when nothing tells. For a file that no folder of a kit
    /// and no last import places.
    pub near: Option<String>,
}

impl BuildingChoices {
    fn put_in(&self, s: &mut BuildingSettings) {
        fn put<T: Clone>(from: &Option<T>, to: &mut T) {
            if let Some(v) = from {
                to.clone_from(v);
            }
        }

        put(&self.category, &mut s.category);
        put(&self.sound, &mut s.sound);
        put(&self.hit_points, &mut s.hit_points);
        put(&self.can_burn, &mut s.can_burn);
        put(&self.collision_3d, &mut s.collision_3d);
        put(&self.joiner, &mut s.joiner);
        put(&self.auxiliary, &mut s.auxiliary);
        put(&self.fire_spacing, &mut s.fire_spacing);
        put(&self.fps, &mut s.fps);
        if let Some(gun) = &self.gun_type {
            s.gun_type = Some(gun.clone()).filter(|g| !g.is_empty());
        }
    }
}

/// A source file of an asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Which of a texture's parts it is.
    pub part: usize,

    /// Its name in the project.
    pub name: String,

    /// Where it is read from: outside the project, or the project's copy itself.
    pub from: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Asset {
    /// The source's file name, or the name of the texture several of them make.
    pub name: String,

    /// None: nothing tells (a problem says so).
    pub kind: Option<Kind>,

    /// The folder of the project that has the sources and the settings file.
    pub folder: PathBuf,
    pub sources: Vec<Source>,

    /// The game's folder for the outputs.
    pub target: String,
    pub texture: Option<TextureSettings>,
    pub building: Option<BuildingSettings>,
    pub part: Option<PartSettings>,

    /// The skeletons that have all the bones it moves with, the likeliest first.
    pub fits: Vec<String>,

    /// The sources were in the project already.
    pub in_place: bool,

    /// The purpose somebody chose: the next texture without a place of its own gets it too.
    pub purpose: Option<Purpose>,

    /// Its last import.
    pub last: Option<ImportFile>,
    pub overwrite: bool,

    /// The project's copies of the sources are written over, whatever became of them.
    pub(crate) overwrite_sources: bool,

    /// Only the game files are made, from the project's own sources, and none that was edited is touched ([`crate::rebuild`]).
    pub(crate) rebuild: bool,
    pub problems: Vec<Problem>,
}

impl Asset {
    pub fn settings_path(&self) -> PathBuf {
        settings_path(&self.folder, &self.name)
    }

    /// Takes the choices that need no other look at its files: a building's settings, a texture's largest size, writing over.
    pub fn choose(&mut self, choices: &Choices) {
        if let Some(b) = &mut self.building {
            choices.building.put_in(b);
        }

        if let (Some(p), Some(skeleton)) = (&mut self.part, &choices.part.skeleton) {
            p.skeleton.clone_from(skeleton);
        }

        if let (Some(t), Some(size)) = (&mut self.texture, choices.max_size) {
            t.options.max_size = (size > 0).then_some(size);
        }

        self.overwrite = choices.overwrite;
        self.overwrite_sources |= choices.overwrite;
    }

    /// If something keeps it from being imported.
    pub fn blocked(&self) -> bool {
        self.problems.iter().any(Problem::blocks)
    }
}

/// A file that is not imported, and what to do instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub path: PathBuf,
    pub why: String,
}

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub assets: Vec<Asset>,
    pub refused: Vec<Refused>,
}

/// Calls `f` for every file below a folder, in the order of their names, until it returns false. Links to folders are not followed.
pub(crate) fn walk(dir: &Path, f: &mut dyn FnMut(&Path) -> bool) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return true };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    entries.iter().all(|e| match e.file_type() {
        Ok(t) if t.is_dir() => walk(&e.path(), f),
        Ok(t) if t.is_file() => f(&e.path()),
        _ => true,
    })
}

enum Type {
    Texture,
    Scene,
    Ready,
    Advice(&'static str),
    Unknown,
}

fn type_of(name: &str) -> Type {
    let (_, ending) = names::split(name);
    match ending.as_str() {
        "tga" => Type::Texture,
        "cs2" => Type::Scene,
        e if ready::ENDINGS.contains(&e) => Type::Ready,
        "max" | "fbx" | "blend" | "obj" | "dae" | "gltf" | "glb" | "3ds" | "ma" | "mb" => Type::Advice("Export it as CS2 first."),
        "png" | "jpg" | "jpeg" | "bmp" | "tif" | "tiff" | "psd" | "xcf" | "kra" => Type::Advice("Save it as TGA first."),
        "wav" | "ogg" | "wem" | "mp3" | "flac" => Type::Advice("Sounds are replaced in the Audio tool."),
        _ => Type::Unknown,
    }
}

/// Looks at files and folders. Nothing is written.
pub fn look(project: &Project, paths: &[PathBuf], choices: &Choices) -> Batch {
    look_at(project, None, paths, choices)
}

/// Looks at the sources of what was imported with a settings file.
pub(crate) fn look_again(project: &Project, settings: &Path, paths: &[PathBuf], choices: &Choices) -> Batch {
    look_at(project, Some(settings), paths, choices)
}

fn look_at(project: &Project, settings: Option<&Path>, paths: &[PathBuf], choices: &Choices) -> Batch {
    let mut look = Look { project, settings, choices, batch: Batch::default(), folders: HashMap::new(), textures: BTreeMap::new() };
    for path in paths {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        if path.is_dir() {
            look.folder(&path);
        } else if path.is_file() {
            look.file(&path, true);
        } else {
            look.refuse(&path, "There is no such file.");
        }
    }

    look.finish()
}

struct Look<'a> {
    project: &'a Project,

    /// The settings file of the asset the files are the sources of, when it is known.
    settings: Option<&'a Path>,
    choices: &'a Choices,
    batch: Batch,

    /// The names of the files in a folder, by their lower case.
    folders: HashMap<PathBuf, HashMap<String, String>>,

    /// The files of each texture: their folder and its name.
    textures: BTreeMap<(PathBuf, String), (TextureName, Vec<PathBuf>)>,
}

/// Where an asset goes, before its own settings.
struct Place {
    folder: PathBuf,
    in_place: bool,
    last: Option<ImportFile>,

    /// The source's folder below its `raw_data`.
    inner: Option<String>,
    problems: Vec<Problem>,
}

impl Look<'_> {
    fn refuse(&mut self, path: &Path, why: impl Into<String>) {
        self.batch.refused.push(Refused { path: path.to_path_buf(), why: why.into() });
    }

    fn folder(&mut self, dir: &Path) {
        let mut found = vec![];
        let whole = walk(dir, &mut |p| {
            if !matches!(type_of(&p.to_string_lossy()), Type::Unknown) {
                found.push(p.to_path_buf());
            }

            found.len() <= MOST
        });
        if !whole {
            return self.refuse(dir, format!("It has more than {MOST} files to import. Take a folder inside it."));
        }

        // The file an artist works on, beside the one exported from it, needs no advice.
        let exported = |p: &Path| p.with_extension("tga").is_file() || p.with_extension("cs2").is_file();
        found.retain(|p| !(matches!(type_of(&p.to_string_lossy()), Type::Advice(_)) && exported(p)));
        if found.is_empty() {
            return self.refuse(dir, "There is nothing to import in it.");
        }

        for p in found {
            self.file(&p, false);
        }
    }

    fn file(&mut self, path: &Path, given: bool) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if path.starts_with(self.project.loose_dir()) {
            return self.refuse(path, "It is one of the project's game files already.");
        }

        match type_of(&name) {
            Type::Texture => {
                let texture = TextureName::of(&names::game_name(names::split(&name).0));
                let key = (path.parent().unwrap_or(path).to_path_buf(), texture.output.clone());
                let files = &mut self.textures.entry(key).or_insert_with(|| (texture, vec![])).1;
                if !files.iter().any(|f| f == path) {
                    files.push(path.to_path_buf());
                }
            }

            Type::Scene => self.scene(path, &name),
            Type::Ready => self.ready(path, &name),
            Type::Advice(advice) => self.refuse(path, advice),
            Type::Unknown if given => {
                let ending = names::split(&name).1;
                let what = if ending.is_empty() { "Files without an ending".to_owned() } else { format!(".{ending} files") };
                self.refuse(path, format!("{what} can't be imported."));
            }

            Type::Unknown => {}
        }
    }

    /// A file of a folder by its name, whatever its case.
    fn find(&mut self, folder: &Path, name: &str) -> Option<PathBuf> {
        let names = self.folders.entry(folder.to_path_buf()).or_insert_with(|| {
            let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
            files.map(|e| e.file_name().to_string_lossy().into_owned()).map(|n| (n.to_ascii_lowercase(), n)).collect()
        });
        names.get(&name.to_ascii_lowercase()).map(|n| folder.join(n))
    }

    /// Where the sources of an asset are kept; `otherwise` is the folder for one that no folder of a kit and no last import places.
    fn place(&self, first: &Path, asset: &str, root: &Path, inner: Option<String>, otherwise: impl FnOnce() -> String) -> Place {
        let folder = first.parent().unwrap_or(first);
        let in_place = folder.starts_with(root);
        let mut problems = vec![];
        let mut load = |settings: &Path| {
            let last = settings.is_file().then(|| ImportFile::load(settings));
            last.and_then(|l| l.map_err(|e| problems.push(Problem::error(format!("its import settings: {e}")))).ok())
        };
        let kept = if let Some(settings) = self.settings {
            settings.parent().unwrap_or(root).to_path_buf()
        } else if in_place {
            folder.to_path_buf()
        } else if let Some(settings) = self.imported_from(first, asset) {
            settings.parent().unwrap_or(root).to_path_buf()
        } else {
            root.join(inner.as_deref().map_or_else(otherwise, crate::settings::in_art))
        };
        let last = load(&settings_path(&kept, asset));
        Place { folder: kept, in_place, last, inner, problems }
    }

    /// The settings file of what was imported from a path on this machine before.
    fn imported_from(&self, path: &Path, asset: &str) -> Option<PathBuf> {
        let kit = self.project.raw_dir().parent()?.to_path_buf();
        let machine = self.project.machine();
        let from = |sources: &BTreeMap<String, Original>| sources.values().any(|o| o.path == path);
        let ends = |name: &str| name.rsplit('/').next().is_some_and(|n| n == asset);
        let (name, _) = machine.originals.iter().find(|(name, sources)| ends(name) && from(sources))?;
        let settings = kit.join(format!("{name}{}", crate::settings::ENDING));
        settings.is_file().then_some(settings)
    }

    fn texture(&mut self, folder: &Path, name: TextureName, files: &[PathBuf]) {
        let first = files[0].clone();
        let grouped = !name.role.parts().is_empty();
        let file_name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let asset = if grouped { name.output.clone() } else { file_name(&first) };
        let chosen = self.choices.target.as_deref().map(names::folder).or_else(|| self.choices.purpose.map(|p| p.textures().to_owned()));
        let inner = names::below(&first, "raw_data").map(|f| crate::settings::in_kit(&f).to_owned());
        let told = inner.as_deref().and_then(Purpose::of_folder);
        let purpose = self.choices.purpose.or(told).or(self.project.machine().purpose).unwrap_or_default();
        let otherwise = || Purpose::sources_of(chosen.as_deref().unwrap_or_else(|| purpose.textures()));
        let Place { folder: kept, in_place, last, inner, mut problems } =
            self.place(&first, &asset, &self.project.raw_dir(), inner, otherwise);

        // Its parts: the files given, those beside them, those already in the project.
        let mut sources = vec![];
        for part in 0..name.role.parts().len().max(1) {
            let is_part = |f: &&PathBuf| TextureName::of(&names::game_name(names::split(&file_name(f)).0)).part == part;
            let beside = |look: &mut Self, dir: &Path| {
                let part = name.role.parts().get(part)?;
                let stem = file_name(&first);
                let base = names::split(&stem).0.trim();
                let own = name.role.parts()[name.part].len();
                look.find(dir, &format!("{}{part}.tga", base.get(..base.len() - own)?))
            };
            let given = files.iter().find(is_part).cloned();
            let from = given.or_else(|| beside(self, folder)).or_else(|| beside(self, &kept));
            sources.extend(from.map(|from| Source { part, name: file_name(&from), from }));
        }

        let rules = Rules::covering(&first).section("Texture");
        let role = self.choices.role.or(last.as_ref().and_then(|l| l.texture).map(|t| t.role)).unwrap_or(name.role);
        if role != name.role && !(role.parts().is_empty() && name.role.parts().is_empty()) {
            problems.push(Problem::error(
                "a gloss map, or a mask of faction colours, is told by its name: end it with _gloss, _level or _mask1 to _mask3",
            ));
        }

        let mut settings = TextureSettings { role, options: role.options() };
        if let Some(t) = last.as_ref().and_then(|l| l.texture).filter(|t| t.role == role) {
            settings = t;
        } else if let Some(rules) = rules.as_ref().filter(|r| role == name.role && r.get("CompressionFormat").is_some()) {
            let (options, found) = texture::options(role, rules);
            settings.options = options;
            problems.extend(found);
        } else if role == TextureRole::Plain && self.choices.role.is_none() && rules.is_none() {
            let text = "its name doesn't say what it is. End it with _diffuse, _normal, _specular, _gloss or _mask1, or choose";
            problems.push(Problem::question(Answer::Role, text));
        }

        // The largest size of a folder counts whatever the format.
        if last.is_none() && settings.options.max_size.is_none() {
            let size = rules.as_ref().and_then(|r| r.get("MaxSize"));
            settings.options.max_size = size.and_then(|s| s.parse().ok()).filter(|&s| s > 0);
        }

        if let Some(size) = self.choices.max_size {
            settings.options.max_size = (size > 0).then_some(size);
        }

        // The kits' folders are the game's, but for `art`, whose rules say where its textures go: the game looks for none there.
        let mirrored = inner.as_deref().map(names::folder).filter(|f| !format!("{f}/").starts_with("art/"));
        let by_rules = rules.as_ref().and_then(|r| r.target(&first)).or(mirrored);
        let target = chosen.or_else(|| last.as_ref().map(|l| l.target.clone())).or(by_rules).unwrap_or_else(|| {
            if told.is_none() {
                let text = format!("kept with the textures of a {}, as nothing says what it is for", purpose.id());
                problems.push(Problem::note(text).answered_by(Answer::Purpose));
            }

            purpose.textures().to_owned()
        });

        self.batch.assets.push(Asset {
            name: asset,
            kind: Some(Kind::Texture),
            folder: kept,
            sources,
            target,
            texture: Some(settings),
            building: None,
            part: None,
            fits: vec![],
            in_place,
            purpose: self.choices.purpose,
            last,
            overwrite: self.choices.overwrite,
            overwrite_sources: self.choices.overwrite,
            rebuild: false,
            problems,
        });
    }

    fn scene(&mut self, path: &Path, name: &str) {
        let mut problems = vec![];
        let mut kind = self.choices.kind;
        let read = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| Cas2File::parse(&b).map_err(|e| e.to_string()));
        let near = self.choices.part.near.as_deref();
        let mesh = |scene: &Cas2File| near.is_some() && !scene.meshes.is_empty();
        let found = read.as_ref().ok().and_then(|scene| scene::kind(scene, path).or_else(|| mesh(scene).then_some(Kind::Prop)));
        let folder = match kind.or(found) {
            Some(Kind::Building) => "art/battle/land/models/architecture/imported",
            Some(Kind::UnitPart | Kind::Prop) => "art/units/imported",
            _ => "art/imported",
        };
        let inner = names::below(path, "raw_data");
        let place = self.place(path, name, &self.project.raw_dir(), inner, || folder.to_owned());
        problems.extend(place.problems);
        match &read {
            Ok(scene) => {
                kind = kind.or(place.last.as_ref().map(|l| l.kind)).or(found);
                problems.extend(scene::check(scene));
                if kind.is_none() {
                    problems.push(Problem::question(Answer::Kind, "nothing in it tells what it is"));
                }
            }

            Err(e) => problems.push(Problem::error(format!("it is damaged or cut short ({e}). Export it again."))),
        }

        let rules = Rules::covering(path);
        let target = ["RigidModelV2", "Animation"].iter().find_map(|s| rules.section(s)?.target(path));
        let mut target = self.choices.target.as_deref().map(names::folder).or(target).unwrap_or_default();
        let (mut building, mut part, mut fits) = (None, None, vec![]);
        if let (Some(k @ (Kind::UnitPart | Kind::Prop)), Ok(scene)) = (kind, &read) {
            let rules = rules.section("RigidModelV2");
            let by_kit = || part::kit_target(crate::settings::in_kit(place.inner.as_deref()?));
            let chosen = self.choices.target.is_some().then(|| target.clone());
            let last = place.last.as_ref().map(|l| l.target.clone());
            let by_folder = || rules.as_ref().and_then(|r| r.target(path)).or_else(by_kit).or_else(|| near.map(str::to_owned));
            target = chosen.or(last).or_else(by_folder).unwrap_or_default();
            if target.is_empty() {
                let text = "nothing says what it is part of: choose the game's folder of others like it";
                problems.push(Problem::question(Answer::Target, text));
            }

            let settings = place.last.as_ref().and_then(|l| l.part.clone());
            let mut settings = settings.unwrap_or_else(|| rules.as_ref().map(PartSettings::of_rules).unwrap_or_default());
            if k == Kind::UnitPart {
                fits = self.skeleton(scene, &mut settings, &mut problems);
            } else {
                settings.skeleton.clear();
            }

            part = Some(settings);
        }

        if kind == Some(Kind::Building) {
            // The game looks for a building's files nowhere else.
            let own = format!("{}/{}", building::FOLDER, names::game_name(names::split(name).0));
            if self.choices.target.is_some() && target != own {
                problems.push(Problem::error(format!("a building's files can only go in {own}: leave `to` out")));
            }

            target = own;
            let by_rules = |p: &mut Vec<Problem>| rules.section("Building").map(|r| BuildingSettings::of_rules(&r, p));
            let last = place.last.as_ref().and_then(|l| l.building.clone());
            let mut settings = last.or_else(|| by_rules(&mut problems)).unwrap_or_default();
            self.choices.building.put_in(&mut settings);
            building = Some(settings);
        }

        self.batch.assets.push(Asset {
            name: name.to_owned(),
            kind,
            folder: place.folder,
            sources: vec![Source { part: 0, name: name.to_owned(), from: path.to_path_buf() }],
            target,
            texture: None,
            building,
            part,
            fits,
            in_place: place.in_place,
            purpose: None,
            last: place.last,
            overwrite: self.choices.overwrite,
            overwrite_sources: self.choices.overwrite,
            rebuild: false,
            problems,
        });
    }

    /// Finds the skeleton of a part where nothing names it. Returns all that fit.
    fn skeleton(&self, scene: &Cas2File, settings: &mut PartSettings, problems: &mut Vec<Problem>) -> Vec<String> {
        let known = self.project.skeletons();
        let rig = part::rig(scene);
        let (fits, sure) = known.fitting(&rig);
        let fits: Vec<String> = fits.iter().map(|s| s.name.clone()).collect();
        if let Some(chosen) = &self.choices.part.skeleton {
            settings.skeleton.clone_from(chosen);
        }

        if !settings.skeleton.is_empty() {
            if known.find(&settings.skeleton).is_none() {
                let text = format!("the game has no skeleton called {}: choose another, or enable the mod that has it", settings.skeleton);
                problems.push(Problem::question(Answer::Skeleton, text));
            }

            return fits;
        }

        match fits.first() {
            Some(best) if sure => settings.skeleton.clone_from(best),
            Some(best) => problems.push(Problem::question(
                Answer::Skeleton,
                format!(
                    "several skeletons have the bones it moves with, {best} and {} more: choose the one it was made for",
                    fits.len() - 1
                ),
            )),
            None => problems.push(Problem::question(
                Answer::Skeleton,
                "no skeleton of the game has all the bones it moves with: enable the mod that has it, or choose the one it was meant for \
                 to see which bones are missing",
            )),
        }

        fits
    }

    fn ready(&mut self, path: &Path, name: &str) {
        let chosen = self.choices.target.as_deref().map(names::folder);
        let dds = names::split(name).1 == "dds";
        let by_purpose = self.choices.purpose.filter(|_| dds).map(|p| p.textures().to_owned());
        let wanted = chosen.or(by_purpose);
        let by_folder = ready::target(path);
        let guess = || format!("art/ready/{}", wanted.as_ref().or(by_folder.as_ref()).cloned().unwrap_or_default());
        let by_hand = self.project.ready_dir();
        let root = if path.starts_with(&by_hand) { by_hand } else { self.project.raw_dir() };
        let place = self.place(path, name, &root, None, guess);
        let mut problems = place.problems;
        let target = wanted.or_else(|| place.last.as_ref().map(|l| l.target.clone())).or(by_folder).unwrap_or_else(|| {
            problems.push(Problem::question(Answer::Target, "nothing says which folder of the game it goes in"));
            String::new()
        });
        self.batch.assets.push(Asset {
            name: name.to_owned(),
            kind: Some(Kind::Ready),
            folder: place.folder,
            sources: vec![Source { part: 0, name: name.to_owned(), from: path.to_path_buf() }],
            target,
            texture: None,
            building: None,
            part: None,
            fits: vec![],
            in_place: place.in_place,
            purpose: self.choices.purpose.filter(|_| dds),
            last: place.last,
            overwrite: self.choices.overwrite,
            overwrite_sources: self.choices.overwrite,
            rebuild: false,
            problems,
        });
    }

    fn finish(mut self) -> Batch {
        for ((folder, _), (name, files)) in std::mem::take(&mut self.textures) {
            self.texture(&folder, name, &files);
        }

        // Two files of the same name, from two folders, would be one asset. The same path given twice is no clash.
        let mut seen: HashMap<String, PathBuf> = HashMap::new();
        let mut assets: Vec<Asset> = vec![];
        for mut a in std::mem::take(&mut self.batch.assets) {
            let from = a.sources.first().map(|s| s.from.clone()).unwrap_or_default();
            match seen.get(&a.settings_path().to_string_lossy().to_lowercase()) {
                Some(other) if *other == from => continue,
                Some(other) => {
                    let text = format!(
                        "{} would be the same file of the project. Import them one after the other, to two places.",
                        other.display()
                    );
                    a.problems.push(Problem::error(text));
                }

                None => {
                    seen.insert(a.settings_path().to_string_lossy().to_lowercase(), from);
                }
            }

            // Capitals make no difference in the game; what a model names a file by does.
            for s in &a.sources {
                let stem = names::split(&s.name).0;
                let game = names::game_name(stem);
                if game != stem.to_ascii_lowercase() {
                    a.problems.push(Problem::note(format!("'{stem}' is called '{game}' in the game, which has no such names")));
                }
            }

            assets.push(a);
        }

        self.batch.assets = assets;
        self.batch
    }
}
