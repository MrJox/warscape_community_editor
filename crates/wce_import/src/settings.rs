//! What an asset is imported with, and where it is kept.
//!
//! The settings of an asset come from the first of these that has them: the caller's choices (a dialog's, a command's), the asset's last
//! import, a `rules.bob` that covers the source, the last choice for its kind in this project (this machine's), and BOB's own default.
//! They are written down whole in `<asset>.wce_import` beside the source, so that everybody who has the project gets the same files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_formats::texture_convert::{TextureOptions, TextureRole};
use wce_foundation::files::write_replacing;

use crate::building::BuildingSettings;
use crate::clip::ClipSettings;
use crate::names;
use crate::part::PartSettings;
use crate::skeleton::Skeletons;

/// The end of a settings file's name.
pub const ENDING: &str = ".wce_import";

/// The version of the settings files written now.
pub const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Texture,

    /// A file the game reads as it is: checked and copied.
    Ready,
    Building,
    SiegeVehicle,
    Ship,
    UnitPart,

    /// A weapon, a shield or another rigid model.
    Prop,
    Clip,
    Skeleton,
    Vegetation,
    CampaignModel,

    /// A tile's own mesh (`custom_mesh.cs2`).
    TileMesh,
}

impl Kind {
    pub const ALL: [Self; 12] = [
        Self::Texture,
        Self::Ready,
        Self::Building,
        Self::SiegeVehicle,
        Self::Ship,
        Self::UnitPart,
        Self::Prop,
        Self::Clip,
        Self::Skeleton,
        Self::Vegetation,
        Self::CampaignModel,
        Self::TileMesh,
    ];

    /// The name in settings files and commands.
    pub fn id(self) -> &'static str {
        match self {
            Self::Texture => "texture",
            Self::Ready => "ready",
            Self::Building => "building",
            Self::SiegeVehicle => "siege_vehicle",
            Self::Ship => "ship",
            Self::UnitPart => "unit_part",
            Self::Prop => "prop",
            Self::Clip => "clip",
            Self::Skeleton => "skeleton",
            Self::Vegetation => "vegetation",
            Self::CampaignModel => "campaign_model",
            Self::TileMesh => "tile_mesh",
        }
    }

    /// The name in a sentence, for many of them.
    pub fn plural(self) -> &'static str {
        match self {
            Self::Texture => "textures",
            Self::Ready => "game files",
            Self::Building => "buildings",
            Self::SiegeVehicle => "siege vehicles",
            Self::Ship => "ships",
            Self::UnitPart => "unit parts",
            Self::Prop => "weapons, shields and props",
            Self::Clip => "animations",
            Self::Skeleton => "skeletons",
            Self::Vegetation => "trees and plants",
            Self::CampaignModel => "campaign models",
            Self::TileMesh => "tile meshes",
        }
    }
}

/// What a texture is for: where it goes when nothing else says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    #[default]
    Building,
    Unit,
    Ship,
    Decal,
    Campaign,
}

impl Purpose {
    pub const ALL: [Self; 5] = [Self::Building, Self::Unit, Self::Ship, Self::Decal, Self::Campaign];

    pub fn id(self) -> &'static str {
        match self {
            Self::Building => "building",
            Self::Unit => "unit",
            Self::Ship => "ship",
            Self::Decal => "decal",
            Self::Campaign => "campaign",
        }
    }

    /// The game's folder for its textures.
    pub fn textures(self) -> &'static str {
        match self {
            Self::Building => "rigidmodels/buildings/textures",
            Self::Unit => "variantmeshes/_variantmodels/imported/tex",
            Self::Ship => "variantmeshes/_variantmodels/ships/textures",
            Self::Decal => "rigidmodels/decals",
            Self::Campaign => "rigidmodels/campaign/imported/textures",
        }
    }

    /// The folder of `raw_data` for their sources.
    fn sources(self) -> &'static str {
        match self {
            Self::Building => "art/battle/land/models/architecture/imported/textures",
            Self::Unit => "art/units/imported/textures",
            Self::Ship => "art/battle/naval/textures",
            Self::Decal => "art/decals/imported/textures",
            Self::Campaign => "art/campaign/imported/textures",
        }
    }

    /// What the textures in a folder of the kits' `raw_data` are for, where it tells.
    pub fn of_folder(folder: &str) -> Option<Self> {
        let folder = format!("{}/", folder.to_ascii_lowercase());
        let folders = [
            ("art/battle/land/models/", Self::Building),
            ("art/battle/naval/", Self::Ship),
            ("art/campaign/", Self::Campaign),
            ("art/units/imported/", Self::Unit),
            ("art/decals/imported/", Self::Decal),
        ];
        folders.into_iter().find(|(f, _)| folder.starts_with(f)).map(|(_, purpose)| purpose)
    }

    /// The folder of `raw_data` for the source of a texture that goes in a folder of the game.
    pub fn sources_of(target: &str) -> String {
        Self::ALL.into_iter().find(|p| p.textures() == target).map_or_else(|| in_art(target), |p| p.sources().to_owned())
    }
}

/// Where in `art` what a kit has elsewhere in `raw_data` is kept.
const FROM_ELSEWHERE: &str = "art/imported/";

/// The folder of a project's `raw_data` for a source that a kit has in `folder`: always one in `art`, which is what a team shares.
pub fn in_art(folder: &str) -> String {
    let first = folder.split('/').next().unwrap_or_default();
    if first.eq_ignore_ascii_case("art") { folder.to_owned() } else { format!("{FROM_ELSEWHERE}{folder}").trim_end_matches('/').to_owned() }
}

/// The folder a kit has a source in, by the one a project has it in ([`in_art`]).
pub fn in_kit(folder: &str) -> &str {
    folder.get(..FROM_ELSEWHERE.len()).filter(|f| f.eq_ignore_ascii_case(FROM_ELSEWHERE)).map_or(folder, |f| &folder[f.len()..])
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextureSettings {
    pub role: TextureRole,
    #[serde(flatten)]
    pub options: TextureOptions,
}

/// A file and its [`crate::hash()`] when the asset was imported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// A source's name beside the settings file, or the path the game reads an output at.
    pub file: String,
    pub hash: String,
}

/// A settings file (`<asset>.wce_import`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportFile {
    pub version: u32,
    pub kind: Kind,

    /// The game's folder for the outputs.
    pub target: String,

    /// The sources were in the project before they were imported, not copied there: deleting the import leaves them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_place: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<TextureSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building: Option<BuildingSettings>,

    /// Of a unit part, a weapon or a prop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<PartSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipSettings>,
    #[serde(default, rename = "source")]
    pub sources: Vec<Entry>,
    #[serde(default, rename = "output")]
    pub outputs: Vec<Entry>,

    /// What this version doesn't know, written back as it was.
    #[serde(flatten)]
    pub other: toml::Table,
}

impl ImportFile {
    /// # Errors
    ///
    /// The text is no settings file, or a newer version's.
    pub fn parse(text: &str) -> Result<Self, String> {
        // The version first: a newer file may have kinds this one doesn't know.
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| format!("it is not a settings file ({})", e.message()))?;
        let version = table.get("version").and_then(toml::Value::as_integer).unwrap_or(0);
        if version > i64::from(VERSION) {
            return Err("a newer version of the editor wrote it: update this one".to_owned());
        }

        let file: Self = table.try_into().map_err(|e: toml::de::Error| format!("it can't be read ({})", e.message()))?;
        let plain = |e: &Entry| !e.file.is_empty() && e.file != ".." && !e.file.contains(['/', '\\', ':']);
        if let Some(e) = file.sources.iter().find(|e| !plain(e)) {
            return Err(format!("its source '{}' is not the name of a file beside it", e.file));
        }

        Ok(file)
    }

    /// # Errors
    ///
    /// The file can't be read, or [`Self::parse`]'s.
    pub fn load(path: &Path) -> Result<Self, String> {
        std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| Self::parse(&t))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The [`crate::hash()`] of all that decides what the game files are: the sources and the settings.
    pub fn recipe(&self) -> String {
        crate::hash(Self { outputs: vec![], in_place: false, ..self.clone() }.text().as_bytes())
    }

    /// The file's text.
    ///
    /// # Panics
    ///
    /// Never: every value is one TOML has.
    pub fn text(&self) -> String {
        let table = toml::to_string(self).expect("settings are plain values");
        format!(
            "# The import settings of the file beside this one, and what was made from it. Written by the Warscape Community Editor.\n{table}"
        )
    }
}

/// The folders of a project that imports read and write.
#[derive(Clone, Debug)]
pub struct Project {
    root: PathBuf,

    /// This machine's [`Machine`] file.
    machine: PathBuf,

    /// The skeletons a unit's parts can move with: the game's and the project's.
    skeletons: Arc<Skeletons>,
}

impl Project {
    /// `root`: the projects folder. `config`: the folder of this machine's settings.
    pub fn new(root: impl Into<PathBuf>, config: &Path) -> Self {
        Self { root: root.into(), machine: config.join("imports.toml"), skeletons: Arc::default() }
    }

    #[must_use]
    pub fn with_skeletons(self, skeletons: Arc<Skeletons>) -> Self {
        Self { skeletons, ..self }
    }

    pub fn skeletons(&self) -> &Skeletons {
        &self.skeletons
    }

    /// The sources of what is converted, in the Assembly Kit's layout.
    pub fn raw_dir(&self) -> PathBuf {
        self.root.join("assembly_kit").join("raw_data")
    }

    /// Where a kit has what is copied; a project may have sources there that were put there by hand.
    pub fn ready_dir(&self) -> PathBuf {
        self.root.join("assembly_kit").join("working_data")
    }

    /// Where the game's files go: read before every pack.
    pub fn loose_dir(&self) -> PathBuf {
        self.root.join("loose")
    }

    /// The settings files of everything imported, sorted, each with its contents or why they can't be read.
    pub fn imports(&self) -> Vec<(PathBuf, Result<ImportFile, String>)> {
        let mut found = vec![];
        for dir in [self.raw_dir(), self.ready_dir()] {
            crate::look::walk(&dir, &mut |p| {
                if p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(ENDING)) {
                    found.push(p.to_path_buf());
                }

                true
            });
        }

        found.sort();
        found.into_iter().map(|p| (p.clone(), ImportFile::load(&p))).collect()
    }

    /// The name an asset goes by: its settings file's path below the kit folder, without the ending.
    pub fn asset_name(&self, settings: &Path) -> String {
        let inner = settings.strip_prefix(self.root.join("assembly_kit")).unwrap_or(settings);
        let name = inner.to_string_lossy().replace('\\', "/");
        name.strip_suffix(ENDING).unwrap_or(&name).to_owned()
    }

    /// The settings file of the asset of a name.
    pub fn settings_of(&self, name: &str) -> PathBuf {
        self.root.join("assembly_kit").join(format!("{name}{ENDING}"))
    }

    fn key(&self) -> String {
        self.root.to_string_lossy().replace('\\', "/")
    }

    /// What this machine remembers about the project.
    pub fn machine(&self) -> Machine {
        self.machines().remove(&self.key()).unwrap_or_default()
    }

    fn machines(&self) -> BTreeMap<String, Machine> {
        std::fs::read_to_string(&self.machine).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    /// Changes what this machine remembers.
    ///
    /// # Errors
    ///
    /// The file can't be written.
    pub fn remember(&self, change: impl FnOnce(&mut Machine)) -> Result<(), String> {
        let mut all = self.machines();
        let mine = all.entry(self.key()).or_default();
        let before = mine.clone();
        change(mine);
        if *mine == before {
            return Ok(());
        }

        let text = toml::to_string(&all).map_err(|e| e.to_string())?;
        let folder = self.machine.parent().map_or(Ok(()), std::fs::create_dir_all);
        folder.and_then(|()| write_replacing(&self.machine, text)).map_err(|e| format!("{}: {e}", self.machine.display()))
    }
}

/// What one machine remembers about a project's imports. It is not part of the project: another machine has other folders.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    /// What the last texture without a place of its own was for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<Purpose>,

    /// Where each asset's ([`Project::asset_name`]) sources were copied from, by their names in the project.
    #[serde(default)]
    pub originals: BTreeMap<String, BTreeMap<String, Original>>,

    /// The game files each asset was made into on this machine. The settings file has those of whoever imported it last.
    #[serde(default)]
    pub built: BTreeMap<String, Built>,
}

/// The game files made from an asset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
    /// [`ImportFile::recipe`] of what they were made from.
    pub recipe: String,

    /// The [`crate::hash()`] of each, by its path in the game.
    pub files: BTreeMap<String, String>,
}

/// The file a source was copied from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub path: PathBuf,

    /// Its [`crate::hash()`] at the last import, whether that read it or the project's copy: another one now is a change to import.
    pub seen: String,
}

/// The file beside the source that has an asset's settings.
pub fn settings_path(folder: &Path, asset: &str) -> PathBuf {
    folder.join(format!("{asset}{ENDING}"))
}

/// The path of a game file in the project.
///
/// # Errors
///
/// The path has a name that Windows can't store, or leads out of the folder.
pub fn loose_path(project: &Project, game: &str) -> Result<PathBuf, String> {
    let path = wce_foundation::publication::resource_path(&project.loose_dir(), &names::folder(game))?;

    // A file put there by hand may have capitals, which only some systems overlook.
    if cfg!(windows) || path.exists() {
        return Ok(path);
    }

    let game = names::folder(game);
    Ok(spelled(&project.loose_dir(), &game.split('/').collect::<Vec<_>>()).unwrap_or(path))
}

/// The file of a path below a folder, whatever its case.
fn spelled(dir: &Path, parts: &[&str]) -> Option<PathBuf> {
    let Some((first, rest)) = parts.split_first() else { return dir.exists().then(|| dir.to_path_buf()) };
    let entries = std::fs::read_dir(dir).ok()?.flatten();
    entries.filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(first)).find_map(|e| spelled(&e.path(), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ImportFile {
        ImportFile {
            version: VERSION,
            kind: Kind::Texture,
            target: "rigidmodels/decals".to_owned(),
            in_place: false,
            texture: Some(TextureSettings { role: TextureRole::Colour, options: TextureRole::Colour.options() }),
            building: None,
            part: None,
            clip: None,
            sources: vec![Entry { file: "a_diffuse.tga".to_owned(), hash: "1-2".to_owned() }],
            outputs: vec![Entry { file: "rigidmodels/decals/a_diffuse.dds".to_owned(), hash: "3-4".to_owned() }],
            other: toml::Table::new(),
        }
    }

    #[test]
    fn a_settings_file_is_read_back_with_what_it_doesnt_know() {
        let mut file = sample();
        assert_eq!(ImportFile::parse(&file.text()).unwrap(), file);
        file.building = Some(BuildingSettings { can_burn: false, fire_spacing: 4.5, ..BuildingSettings::default() });
        assert_eq!(ImportFile::parse(&file.text()).unwrap(), file);
        file.part = Some(PartSettings { skeleton: "rome_man_game".to_owned(), ..PartSettings::default() });
        assert_eq!(ImportFile::parse(&file.text()).unwrap(), file);
        file.other.insert("later".to_owned(), toml::Value::Integer(7));
        file.other.insert("table".to_owned(), toml::Value::Table([("x".to_owned(), toml::Value::Boolean(true))].into_iter().collect()));
        assert_eq!(ImportFile::parse(&file.text()).unwrap(), file);
        for role in ["Colour", "Gloss"] {
            assert!(!file.text().contains(role), "names are in lower case");
        }
    }

    #[test]
    fn a_bad_settings_file_says_why() {
        let with = |a: &str, b: &str| ImportFile::parse(&sample().text().replace(a, b)).unwrap_err();
        assert!(with("version = 1", "version = 2").contains("newer"));
        assert!(with("\"texture\"", "\"spaceship\"").contains("spaceship"));
        assert!(with("a_diffuse.tga", "../a.tga").contains("beside"));
        assert!(ImportFile::parse("not toml [").is_err());
    }

    #[test]
    fn kinds_have_the_same_name_everywhere() {
        for kind in Kind::ALL {
            assert_eq!(toml::Value::try_from(kind).unwrap().as_str(), Some(kind.id()));
        }

        for p in Purpose::ALL {
            assert_eq!(toml::Value::try_from(p).unwrap().as_str(), Some(p.id()));
        }
    }

    #[test]
    fn a_machine_remembers_each_project_apart() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (Project::new("p/a", dir.path()), Project::new("p/b", dir.path()));
        a.remember(|m| m.purpose = Some(Purpose::Ship)).unwrap();
        b.remember(|m| m.purpose = Some(Purpose::Unit)).unwrap();
        assert_eq!((a.machine().purpose, b.machine().purpose), (Some(Purpose::Ship), Some(Purpose::Unit)));
    }
}
