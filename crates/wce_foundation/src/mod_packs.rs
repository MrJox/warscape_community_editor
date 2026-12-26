//! Where a game's mod packs are: its data folder, the Steam Workshop's folder of each mod one has subscribed to, and the working
//! directories of the launcher's list. A mod is chosen by its file name (the settings, the launcher's `mod "<name>.pack";`), and the
//! data folder's pack wins over one of the same name elsewhere, as in Three Kingdoms (the other games were not tried).

use std::path::{Path, PathBuf};

use crate::game::{GameProfile, pack_type};

/// The types of a game's own packs in their header (`PFHFileType` in rpfm: boot, release, patch); a mod is of type 3, or 4 (a movie pack).
const OWN_PACK_TYPES: [u32; 3] = [0, 1, 2];
const MOVIE_PACK_TYPE: u32 = 4;

/// A folder with mod packs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModSource {
    /// The game's data folder.
    Data(PathBuf),

    /// The folder of a Steam Workshop item, with its id.
    Workshop(u64, PathBuf),

    /// Another working directory of the launcher's list.
    Folder(PathBuf),
}

impl ModSource {
    /// A working directory: a Workshop item's folder, or another one.
    fn working(dir: PathBuf) -> Self {
        match workshop_item(&dir) {
            Some(id) => Self::Workshop(id, dir),
            None => Self::Folder(dir),
        }
    }

    pub fn dir(&self) -> &Path {
        match self {
            Self::Data(dir) | Self::Workshop(_, dir) | Self::Folder(dir) => dir,
        }
    }

    /// The folder the game has to be given to find a pack there (`add_working_directory`); none for the data folder.
    pub fn working_dir(&self) -> Option<&Path> {
        (!matches!(self, Self::Data(_))).then(|| self.dir())
    }
}

/// A mod pack on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModPack {
    /// File name of the pack.
    pub name: String,

    /// Path of the pack on disk.
    pub path: PathBuf,

    /// The folder it was found in.
    pub source: ModSource,

    /// The game loads it whatever the mod list says: a movie-type pack in the data folder (docs/re/game_command_line.md, "What loads before
    /// the mods").
    pub always_loaded: bool,
}

impl ModPack {
    /// The pack `name` of a folder.
    pub fn new(name: &str, source: ModSource) -> Self {
        let path = source.dir().join(name);
        let always_loaded = source.working_dir().is_none() && pack_type(&path) == Some(MOVIE_PACK_TYPE);
        Self { name: name.to_owned(), path, source, always_loaded }
    }
}

/// The Steam Workshop item a path belongs to (`.../workshop/content/<game>/<item>/...`), if it's in a Workshop folder. Steam puts such a
/// folder back as the mod's author left it whenever it updates the item.
pub fn workshop_item(path: &Path) -> Option<u64> {
    let parts = path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>();
    let at = parts.windows(4).find(|w| w[0].eq_ignore_ascii_case("workshop") && w[1].eq_ignore_ascii_case("content"))?;
    at[3].parse().ok()
}

impl GameProfile {
    /// The folders the game's mod packs are in, the first with a pack's name wins: the data folder, the working directories of the
    /// launcher's list in its order, then the Workshop's folders of the game.
    pub fn mod_sources(&self, game_dir: &Path) -> Vec<ModSource> {
        let mut sources = vec![ModSource::Data(game_dir.join(self.data_dir))];
        let key = |dir: &Path| dir.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
        let mut seen = vec![key(sources[0].dir())];
        let listed = read_lines(&game_dir.join(self.used_mods_file));
        let listed = listed.iter().filter_map(|line| quoted_argument(line, "add_working_directory")).map(|dir| {
            // Proton's drive for the whole disk.
            let dir = if cfg!(windows) { dir } else { dir.strip_prefix("Z:").unwrap_or(dir) };
            game_dir.join(dir)
        });
        for dir in listed.chain(self.workshop_folders(game_dir)) {
            let key = key(&dir);
            if !seen.contains(&key) && dir.is_dir() {
                seen.push(key);
                sources.push(ModSource::working(dir));
            }
        }

        sources
    }

    /// The Workshop's folders of this game's mods, by their number: beside the game in its Steam library
    /// (`steamapps/workshop/content/<app id>/<item>`, the game being in `steamapps/common/<game>`).
    fn workshop_folders(&self, game_dir: &Path) -> Vec<PathBuf> {
        let named = |dir: &Path, name: &str| dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name));
        let Some(common) = game_dir.parent().filter(|d| named(d, "common")) else { return vec![] };
        let Some(steamapps) = common.parent().filter(|d| named(d, "steamapps")) else { return vec![] };
        let items = steamapps.join("workshop/content").join(self.steam_app_id.to_string());
        let numbered = |entry: std::fs::DirEntry| Some((entry.file_name().to_string_lossy().parse::<u64>().ok()?, entry.path()));
        let mut folders = std::fs::read_dir(items).into_iter().flatten().flatten().filter_map(numbered).collect::<Vec<_>>();
        folders.sort();
        folders.into_iter().map(|(_, dir)| dir).collect()
    }

    /// The mod packs of the given names, in that order (a repeated name, ignoring case, keeps its first place), and the names found nowhere.
    pub fn find_mods(&self, game_dir: &Path, names: &[String]) -> (Vec<ModPack>, Vec<String>) {
        let data = ModSource::Data(game_dir.join(self.data_dir));
        let mut elsewhere = None;
        let (mut found, mut missing) = (Vec::<ModPack>::new(), vec![]);
        for name in names {
            let mut pack = Some(ModPack::new(name, data.clone())).filter(|p| p.path.is_file());
            if pack.is_none() {
                let sources = elsewhere.get_or_insert_with(|| self.mod_sources(game_dir));
                pack = sources.iter().map(|s| ModPack::new(name, s.clone())).find(|p| p.path.is_file());
            }

            match pack {
                Some(pack) if !found.iter().any(|f| f.name.eq_ignore_ascii_case(name)) => found.push(pack),
                Some(_) => {}
                None => missing.push(name.clone()),
            }
        }

        (found, missing)
    }

    /// The mod packs one can choose from, by file name: the packs of every source that are not the game's own (part of its release, or of a
    /// release's type: the other languages' packs). Of two packs of a name only the one the game would take is listed.
    pub fn available_mod_packs(&self, game_dir: &Path) -> Vec<ModPack> {
        self.packs_of(game_dir, self.mod_sources(game_dir))
    }

    /// The mod packs of the data folder alone, by file name.
    pub fn data_mod_packs(&self, game_dir: &Path) -> Vec<String> {
        let data = ModSource::Data(game_dir.join(self.data_dir));
        self.packs_of(game_dir, vec![data]).into_iter().map(|p| p.name).collect()
    }

    fn packs_of(&self, game_dir: &Path, sources: Vec<ModSource>) -> Vec<ModPack> {
        let mut seen = self.release_pack_names(game_dir).iter().map(|n| n.to_ascii_lowercase()).collect::<std::collections::HashSet<_>>();
        let mut packs = vec![];
        for source in sources {
            for entry in std::fs::read_dir(source.dir()).into_iter().flatten().flatten() {
                let pack = ModPack::new(&entry.file_name().to_string_lossy(), source.clone());
                let key = pack.name.to_ascii_lowercase();
                if key.ends_with(".pack") && seen.insert(key) && !pack_type(&pack.path).is_some_and(|t| OWN_PACK_TYPES.contains(&t)) {
                    packs.push(pack);
                }
            }
        }

        packs.sort_by_key(|p| p.name.to_ascii_lowercase());
        packs
    }

    /// The mods of the launcher's list (`used_mods_file`), in its order: the first wins.
    pub fn launcher_mods(&self, game_dir: &Path) -> Vec<String> {
        let lines = read_lines(&game_dir.join(self.used_mods_file));
        lines.iter().filter_map(|line| quoted_argument(line, "mod")).map(str::to_owned).collect()
    }

    /// The language the game shows its texts in, as its packs name it (`local_<language>.pack`, lower case): the player's `language_text`,
    /// else the installation's (`language.txt` in the data folder), else `en`. Known for Three Kingdoms alone: `en` for the other games,
    /// whose lists of packs say what is read (Attila's preferences have no `language_text`).
    pub fn text_language(&self, game_dir: &Path) -> String {
        if self.key != Self::THREE_KINGDOMS.key {
            return "en".to_owned();
        }

        let preferences = self.preferences_file().map(|path| read_lines(&path)).unwrap_or_default();
        language_of(&preferences, &read_lines(&game_dir.join(self.data_dir).join("language.txt")))
    }
}

/// The language of the texts, as the packs name it, from the lines of the player's preferences and of the installation's `language.txt`.
fn language_of(preferences: &[String], installed: &[String]) -> String {
    let chosen = preferences.iter().find_map(|line| quoted_argument(line, "language_text"));
    let chosen = chosen.or(installed.first().map(String::as_str)).unwrap_or_default().trim().to_ascii_lowercase();
    match chosen.as_str() {
        "" => "en".to_owned(),
        // The game's codes for German and Spanish (`subtitle_timings` has them) are not their packs' names.
        "de" => "ge".to_owned(),
        "es" => "sp".to_owned(),
        _ => chosen,
    }
}

/// Lines of a text file, or none if it can't be read.
pub(crate) fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).lines().map(|line| line.to_owned()).collect()).unwrap_or_default()
}

/// The argument of a `<command> "<argument>";` line of the launcher's list or the preferences, if the line is one and has one.
fn quoted_argument<'a>(line: &'a str, command: &str) -> Option<&'a str> {
    let rest = line.trim_start().strip_prefix(command)?;
    let (argument, rest) = rest.strip_prefix(char::is_whitespace)?.trim_start().strip_prefix('"')?.split_once('"')?;
    (!argument.is_empty() && rest.trim_start().starts_with(';')).then_some(argument)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_texts_language_is_the_players_else_the_installations() {
        let language = |preferences: &str, installed: &str| {
            let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
            language_of(&lines(preferences), &lines(installed))
        };
        let line = |code: &str| format!("x_res 1920; # x_res <int> #\nlanguage_text \"{code}\"; # language_text <language-code> #\n");
        assert_eq!(language(&line("fr"), "EN"), "fr");
        assert_eq!((language(&line("de"), "EN"), language(&line("ES"), "EN")), ("ge".to_owned(), "sp".to_owned()));

        // Left blank it is the installation's, and English without one.
        assert_eq!(language(&line(""), "FR\r\n"), "fr");
        assert_eq!(language("", "PL\n"), "pl");
        assert_eq!((language(&line(""), ""), language("", "\n")), ("en".to_owned(), "en".to_owned()));
    }

    #[test]
    fn only_three_kingdoms_language_is_read() {
        let game = tempfile::tempdir().unwrap();
        std::fs::create_dir(game.path().join("data")).unwrap();
        std::fs::write(game.path().join("data/language.txt"), "FR").unwrap();
        for profile in [GameProfile::ATTILA, GameProfile::ROME_2, GameProfile::THRONES_OF_BRITANNIA] {
            assert_eq!(profile.text_language(game.path()), "en", "{}", profile.key);
        }
    }
}
