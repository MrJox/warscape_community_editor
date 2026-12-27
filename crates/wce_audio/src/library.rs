//! Every bank the game sees, indexed: objects by ID across banks, media by ID, names. [`SoundLibrary::resolve`] turns an event (or
//! any object) into the tree of what it plays: actions, containers, switches, dialogue trees, music, down to each sound's media.

use std::collections::HashMap;

use wce_audio_format::bank::{Bank, HircObject, kind_name_in};
use wce_audio_format::fnv;
use wce_audio_format::hirc::{self, Object, Source};
use wce_vfs::GameProfile;
use wce_vfs::files::Files;

use crate::names::{NameSource, Names};

/// One bank file of the game.
pub struct BankEntry {
    /// The path the game looks for the bank at first, where an edit of it is written ([`voice_path`] for a language pack's).
    pub path: String,
    /// The file name without `.bnk`.
    pub name: String,
    pub bank: Bank,
    pub version: u32,
    /// The typed view of each object (`None`: not typed for this version or kind, or it failed to parse).
    pub typed: Vec<Option<Object>>,
}

impl BankEntry {
    /// The language the bank belongs to, where the game keeps a set of banks per language (Three Kingdoms' `audio/wwise/english/`).
    pub fn language(&self) -> Option<&str> {
        bank_language(&self.path)
    }

    /// What the user reads: the name, with the language of a bank there is one of per language (`global_movies__core (english)`).
    pub fn label(&self) -> String {
        match self.language() {
            Some(language) => format!("{} ({language})", self.name),
            None => self.name.clone(),
        }
    }
}

/// The folder between `audio/wwise/` and a bank's file.
fn bank_language(path: &str) -> Option<&str> {
    let mut parts = path.rsplit('/').skip(1);
    let language = parts.next()?;
    let above = [parts.next()?, parts.next()?];
    (above[0].eq_ignore_ascii_case("wwise") && above[1].eq_ignore_ascii_case("audio")).then_some(language)
}

/// Where a sound's media is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaRef {
    /// Inside a bank's `DATA`.
    InBank { bank: usize, id: u32 },
    /// A loose file of the packs (`<sound folder><id>.wem`, [`sound_folder`]).
    Loose { path: String, id: u32 },
    /// Neither found.
    Missing { id: u32 },
}

impl MediaRef {
    pub fn id(&self) -> u32 {
        match self {
            MediaRef::InBank { id, .. } | MediaRef::Loose { id, .. } | MediaRef::Missing { id } => *id,
        }
    }
}

/// A node of a "what plays" tree.
#[derive(Clone, Debug)]
pub struct PlayNode {
    pub id: u32,
    /// The hierarchy kind, 0 for a node that is not an object (a switch value, a media file).
    pub kind: u8,
    pub label: String,
    pub children: Vec<PlayNode>,
    pub media: Option<MediaRef>,
}

#[derive(Default)]
pub struct SoundLibrary {
    pub banks: Vec<BankEntry>,
    pub names: Names,
    /// Object ID -> every (bank, object index) holding it.
    objects: HashMap<u32, Vec<(usize, usize)>>,
    /// Media ID -> the banks holding it in `DATA`.
    media: HashMap<u32, Vec<usize>>,
    /// Bank load failures: (path, why).
    pub failures: Vec<(String, String)>,
    /// The game's [`sound_folder`] (`None`: not loaded from a game, `audio/`).
    pub folder: Option<&'static str>,
    /// The audio language whose banks and voices come first (empty: the game has none).
    pub language: String,
}

const MAX_DEPTH: usize = 24;

/// The folder of the game's banks, streamed WEMs and `event_data.dat`: `audio/wwise/` where the game's `init.bnk` is (Thrones of
/// Britannia, Three Kingdoms), else `audio/` (Attila, Rome 2).
pub fn sound_folder(files: &dyn Files) -> &'static str {
    if files.exists("audio/wwise/init.bnk") { "audio/wwise/" } else { "audio/" }
}

/// Where the game looks for a bank or a media file of a language first; then it takes the one directly in `audio/wwise/`.
pub(crate) fn voice_path(language: &str, file: &str) -> String {
    format!("audio/wwise/{language}/{file}")
}

/// The language the game speaks with the language pack among the files (`GameProfile::voice_packs`), else its first.
fn spoken_language(files: &dyn Files, banks: &[String]) -> Option<&'static str> {
    let game = files.game()?;
    // The pack is told by any file of it that no mod has in its place: the game's texts, its voice banks.
    let pack_language = |path: &str| {
        let (_, pack) = files.source(path)?;
        game.voice_packs.iter().find(|(name, _)| pack.eq_ignore_ascii_case(name)).map(|(_, language)| *language)
    };
    let mut probes = std::iter::once("text/localisation__.loc").chain(banks.iter().map(String::as_str));
    if game.voice_packs.is_empty() { None } else { probes.find_map(pack_language) }.or(game.audio_languages.first().copied())
}

impl SoundLibrary {
    /// Reads every bank of the files (the game's packs and mods, the project's loose files) and the names, with the audio language
    /// of the settings (`Settings::audio_language`).
    pub fn load(files: &dyn Files) -> Self {
        let language = files.game().and_then(|game| wce_foundation::settings::Settings::load_default().audio_language(game));
        Self::load_in(files, language.unwrap_or_default())
    }

    /// As [`Self::load`], the `language`'s banks first where the game keeps a bank per language (empty: the language it speaks).
    pub fn load_in(files: &dyn Files, language: &str) -> Self {
        let banks = files.list("", ".bnk");
        let spoken = spoken_language(files, &banks).unwrap_or_default();
        let language = if language.is_empty() { spoken } else { language };
        let mut lib =
            Self { names: Names::from_game(files), folder: Some(sound_folder(files)), language: language.to_owned(), ..Self::default() };
        // Three Kingdoms keeps a bank per language (`audio/wwise/english/`, `audio/wwise/chinese/`) holding the same objects: the
        // first copy is the one read and edited, so the chosen language's come before the other languages'.
        // A language pack's own voice banks have the names of those in the languages' folders but lie beside the shared ones, so that
        // every such pack's are at the same paths: the game's place for one language alone is that language's folder, where such a bank,
        // written by a mod, comes before the pack's.
        let in_a_folder = files.game().is_none_or(|g| g.voice_packs.is_empty() || g.audio_languages.contains(&spoken));
        let in_the_folders = |file: &str| banks.iter().any(|b| bank_language(b).is_some() && b.ends_with(&format!("/{file}")));
        let place = |path: &String| match path.strip_prefix("audio/wwise/").filter(|file| !in_a_folder && !file.contains('/')) {
            Some(file) if in_the_folders(file) => voice_path(spoken, file),
            _ => path.clone(),
        };
        let mut paths: Vec<(String, String)> = banks.iter().map(|p| (p.clone(), place(p))).collect();
        paths.retain(|(path, place)| path == place || !banks.contains(place));
        paths.sort_by_key(|(_, p)| bank_language(p).is_some_and(|l| !l.eq_ignore_ascii_case(language)));
        for (path, place) in paths {
            let bytes = match files.read(&path) {
                Ok(b) if !b.is_empty() => b,
                Ok(_) => continue,
                Err(e) => {
                    lib.failures.push((path, e));
                    continue;
                }
            };
            match Bank::read(&bytes) {
                Ok(bank) => lib.add_bank(place, bank),
                Err(e) => lib.failures.push((path, e.to_string())),
            }
        }

        lib
    }

    /// Adds a bank (also used for a bank opened from disk).
    pub fn add_bank(&mut self, path: String, bank: Bank) {
        let index = self.banks.len();
        let name = path.rsplit('/').next().unwrap_or(&path).trim_end_matches(".bnk").to_owned();
        let version = bank.header().map_or(0, |h| h.version);
        for c in &bank.chunks {
            if let wce_audio_format::bank::Chunk::BankNames(n) = c {
                for (id, name) in &n.names {
                    self.names.add_id(*id, &String::from_utf8_lossy(name), NameSource::Bank);
                }
            }
        }

        let typed = bank.objects().iter().map(|o| hirc::parse(version, o.kind, &o.body).and_then(Result::ok)).collect();
        for (i, o) in bank.objects().iter().enumerate() {
            self.objects.entry(o.id).or_default().push((index, i));
        }
        for m in bank.media_index() {
            self.media.entry(m.id).or_default().push(index);
        }

        self.banks.push(BankEntry { path, name, bank, version, typed });
    }

    /// An object's first copy: its bank, raw object and typed view.
    pub fn object(&self, id: u32) -> Option<(usize, &HircObject, Option<&Object>)> {
        let &(b, i) = self.objects.get(&id)?.first()?;
        let entry = &self.banks[b];
        Some((b, &entry.bank.objects()[i], entry.typed[i].as_ref()))
    }

    /// An object as the banks have it together: a switch's values, children and child settings, and an event's actions, joined over
    /// every copy (each bank of a voice set holds a partial copy of the switches above its own, with only its branch; a mod's bank
    /// may hold the event again playing its own switch); any other object its first copy.
    pub fn merged(&self, id: u32) -> Option<Object> {
        let mut object = self.object(id)?.2?.clone();
        if let Object::Event(e) = &mut object {
            for &(b, i) in self.locations(id).iter().skip(1) {
                let Some(Object::Event(other)) = &self.banks[b].typed[i] else { continue };
                for a in &other.actions {
                    if !e.actions.contains(a) {
                        e.actions.push(*a);
                    }
                }
            }
        }
        if let Object::Switch(s) = &mut object {
            for &(b, i) in self.locations(id).iter().skip(1) {
                let Some(Object::Switch(other)) = &self.banks[b].typed[i] else { continue };
                for (value, children) in &other.assignments {
                    match s.assignments.iter_mut().find(|(v, _)| v == value) {
                        Some((_, mine)) => {
                            for c in children {
                                if !mine.contains(c) {
                                    mine.push(*c);
                                }
                            }
                        }
                        None => {
                            let at = s.assignments.partition_point(|(v, _)| v < value);
                            s.assignments.insert(at, (*value, children.clone()));
                        }
                    }
                }
                for c in &other.children {
                    if let Err(at) = s.children.binary_search(c) {
                        s.children.insert(at, *c);
                    }
                }
                for p in &other.child_params {
                    if !s.child_params.iter().any(|q| q.node_id == p.node_id) {
                        let at = s.child_params.partition_point(|q| q.node_id < p.node_id);
                        s.child_params.insert(at, p.clone());
                    }
                }
            }
        }
        Some(object)
    }

    /// If any bank has an object with this ID.
    pub fn has_object(&self, id: u32) -> bool {
        self.objects.contains_key(&id)
    }

    /// The ID of the event or dialogue event with this name, if a bank has it: what the game's data names. An ID is a hash, so that any
    /// word can have an object's by chance: a bus's or a sound's is no event, and neither is one `event_data.dat` has another name for.
    pub fn event_named(&self, name: &str) -> Option<u32> {
        let id = fnv::id(name);
        let is_event = self.locations(id).iter().any(|&(b, i)| matches!(self.banks[b].bank.objects()[i].kind, 4 | 15));
        let another =
            self.names.source(id) == Some(NameSource::EventData) && !self.names.get(id).is_some_and(|n| n.eq_ignore_ascii_case(name));
        (is_event && !another).then_some(id)
    }

    /// If any bank has an auxiliary bus with this ID.
    pub fn is_aux_bus(&self, id: u32) -> bool {
        self.locations(id).iter().any(|&(b, i)| matches!(&self.banks[b].typed[i], Some(Object::Bus(bus)) if bus.aux))
    }

    /// If any bank holds media with this ID.
    pub fn has_media(&self, id: u32) -> bool {
        self.media.contains_key(&id)
    }

    /// The bank with this name or label; a name alone is the audio language's bank, the first of the copies.
    pub fn bank_named(&self, name: &str) -> Option<usize> {
        self.banks.iter().position(|b| b.name.eq_ignore_ascii_case(name) || b.label().eq_ignore_ascii_case(name))
    }

    /// The bank with this bank ID (its `BKHD` ID).
    pub fn bank_by_id(&self, bank_id: u32) -> Option<usize> {
        self.banks.iter().position(|b| b.bank.header().is_some_and(|h| h.bank_id == bank_id))
    }

    /// Every (bank, object index) holding an object.
    pub fn locations(&self, id: u32) -> &[(usize, usize)] {
        self.objects.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Every bank holding an object.
    pub fn banks_of(&self, id: u32) -> Vec<usize> {
        self.objects.get(&id).map(|v| v.iter().map(|(b, _)| *b).collect()).unwrap_or_default()
    }

    /// A readable name: the name if known, else the kind and the ID.
    pub fn label(&self, id: u32, kind: u8) -> String {
        match self.names.get(id) {
            Some(name) => name.to_owned(),
            None if kind == 0 => format!("#{id}"),
            None => format!("{} #{id}", self.kind_label(kind)),
        }
    }

    /// A hierarchy kind's name in these banks' layout.
    pub fn kind_label(&self, kind: u8) -> &'static str {
        kind_name_in(self.three_kingdoms().then_some(hirc::Layout::V129), kind)
    }

    /// Whether the banks are Three Kingdoms' (bank version 129).
    pub fn three_kingdoms(&self) -> bool {
        self.banks.iter().any(|b| hirc::Layout::of(b.version) == Some(hirc::Layout::V129))
    }

    /// The object layout of the bank holding an object (its first copy).
    pub fn layout_of(&self, id: u32) -> Option<hirc::Layout> {
        let &(bank, _) = self.objects.get(&id)?.first()?;
        hirc::Layout::of(self.banks[bank].version)
    }

    /// The path of a streamed (loose) media file.
    pub fn wem_path(&self, id: u32) -> String {
        format!("{}{id}.wem", self.folder.unwrap_or("audio/"))
    }

    /// The language whose voices a bank's sources play: its own, a shared bank's the audio language.
    pub fn language_of(&self, bank: usize) -> &str {
        self.banks[bank].language().unwrap_or(&self.language)
    }

    /// The language whose voices an object's sources play: that of its bank (its first copy's).
    pub fn language_at(&self, id: u32) -> &str {
        self.object(id).map_or(self.language.as_str(), |(bank, _, _)| self.language_of(bank))
    }

    /// Where the game looks for a source's streamed (loose) media first, playing `language`: a voice (the source's language bit) in the
    /// language's folder, any other sound beside the shared banks.
    pub fn media_path(&self, language: &str, source: &Source) -> String {
        if source.source_bits & 1 != 0 && !language.is_empty() {
            voice_path(language, &format!("{}.wem", source.source_id))
        } else {
            self.wem_path(source.source_id)
        }
    }

    /// Where a sound source's media is, for the game playing `language` ([`Self::language_of`] its bank).
    pub fn media_of(&self, source: &Source, language: &str, files: &dyn Files) -> MediaRef {
        let id = source.source_id;
        if source.stream_type == 0
            && let Some(&bank) = self.media.get(&id).and_then(|v| v.first())
        {
            return MediaRef::InBank { bank, id };
        }

        // The game's two places, then, so that a line the language lacks can still be heard here, the other languages' folders.
        let mut paths = vec![self.media_path(language, source), self.wem_path(id)];
        if self.three_kingdoms() {
            paths.extend(GameProfile::THREE_KINGDOMS.audio_languages.iter().map(|l| voice_path(l, &format!("{id}.wem"))));
        }
        if let Some(path) = paths.into_iter().find(|p| files.exists(p)) {
            return MediaRef::Loose { path, id };
        }

        match self.media.get(&id).and_then(|v| v.first()) {
            Some(&bank) => MediaRef::InBank { bank, id },
            None => MediaRef::Missing { id },
        }
    }

    /// The bytes of a media file.
    pub fn media_bytes(&self, media: &MediaRef, files: &dyn Files) -> Option<Vec<u8>> {
        match media {
            MediaRef::InBank { bank, id } => self.banks.get(*bank)?.bank.media(*id).map(<[u8]>::to_vec),
            MediaRef::Loose { path, .. } => files.read(path).ok(),
            MediaRef::Missing { .. } => None,
        }
    }

    /// The tree of what an object plays.
    pub fn resolve(&self, id: u32, files: &dyn Files) -> PlayNode {
        self.resolve_edited(id, files, &|_| None)
    }

    /// As [`Self::resolve`], with objects as edited where `edited` has them (unsaved edits shown in the trees).
    pub fn resolve_edited(&self, id: u32, files: &dyn Files, edited: &dyn Fn(u32) -> Option<Object>) -> PlayNode {
        let mut stack = vec![];
        self.resolve_inner(id, files, edited, &mut stack)
    }

    fn resolve_inner(&self, id: u32, files: &dyn Files, edited: &dyn Fn(u32) -> Option<Object>, stack: &mut Vec<u32>) -> PlayNode {
        let owned = edited(id).or_else(|| self.merged(id));
        // Its bank's own kind: `Object::kind` numbers the kinds after 15 as version 112 does.
        let kind = self.object(id).map(|(_, raw, _)| raw.kind).or_else(|| owned.as_ref().map(Object::kind));
        let Some(kind) = kind else {
            return PlayNode { id, kind: 0, label: format!("{} (not in any bank)", self.label(id, 0)), children: vec![], media: None };
        };
        let typed = owned.as_ref();
        let language = self.language_at(id);
        let mut node = PlayNode { id, kind, label: self.label(id, kind), children: vec![], media: None };
        if stack.contains(&id) || stack.len() >= MAX_DEPTH {
            node.label.push_str(" (repeats)");
            return node;
        }

        stack.push(id);
        let child = |id: u32, stack: &mut Vec<u32>| self.resolve_inner(id, files, edited, stack);
        match typed {
            Some(Object::Event(e)) => node.children = e.actions.iter().map(|a| child(*a, stack)).collect(),
            Some(Object::Action(a)) => {
                let target_kind = self.object(a.target_id).map_or(0, |(_, o, _)| o.kind);
                node.label = format!("{} {}", action_name(a.action_type), self.label(a.target_id, target_kind));
                if a.action_type >> 8 == 0x04 {
                    node.children.push(child(a.target_id, stack));
                }
            }
            Some(Object::Sound(s)) => node.media = Some(self.media_of(&s.source, language, files)),
            Some(Object::Switch(s)) => {
                for (value, nodes) in &s.assignments {
                    let mut group = PlayNode { id: *value, kind: 0, label: self.label(*value, 0), children: vec![], media: None };
                    group.children = nodes.iter().map(|n| child(*n, stack)).collect();
                    node.children.push(group);
                }
            }
            Some(Object::DialogueEvent(d)) => node.children = d.leaves().iter().map(|n| child(*n, stack)).collect(),
            Some(Object::MusicTrack(t)) => {
                node.children = t
                    .sources
                    .iter()
                    .map(|s| PlayNode {
                        id: s.source_id,
                        kind: 0,
                        label: format!("source #{}", s.source_id),
                        children: vec![],
                        media: Some(self.media_of(s, language, files)),
                    })
                    .collect();
            }
            Some(other) => node.children = other.children().iter().map(|c| child(*c, stack)).collect(),
            None => {}
        }

        stack.pop();
        node
    }
}

/// An action type's name (its high byte; the low byte is its scope). Wwise's action list; checked in the games' banks for Play
/// (0x04, 951 in Attila), Stop (0x01) and Set game parameter (0x13, whose targets are game parameters such as `Fire_Intensity`).
pub fn action_name(action_type: u16) -> &'static str {
    match action_type >> 8 {
        0x01 => "Stop",
        0x02 => "Pause",
        0x03 => "Resume",
        0x04 => "Play",
        0x05 => "Play and continue",
        0x06 => "Mute",
        0x07 => "Unmute",
        0x08 => "Set pitch",
        0x09 => "Reset pitch",
        0x0A => "Set volume",
        0x0B => "Reset volume",
        0x0C => "Set bus volume",
        0x0D => "Reset bus volume",
        0x0E => "Set low-pass",
        0x0F => "Reset low-pass",
        0x10 => "Use state",
        0x11 => "Unuse state",
        0x12 => "Set state",
        0x13 => "Set game parameter",
        0x14 => "Reset game parameter",
        0x19 => "Set switch",
        0x1A => "Bypass effect",
        0x1B => "Reset bypass effect",
        0x1C => "Break",
        0x1D => "Trigger",
        0x1E => "Seek",
        0x1F => "Release",
        _ => "Action",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use wce_audio_format::bank::{Chunk, Header};

    use super::*;

    /// A bank of Three Kingdoms' version with these objects (kind, ID, body).
    pub(crate) fn bank_v129(objects: &[(u8, u32, &[u8])]) -> Bank {
        let header = Header { version: 0x8000_0081, bank_id: 1, language_id: 0, rest: vec![] };
        let objects = objects.iter().map(|&(kind, id, body)| HircObject { kind, id, body: body.to_vec() }).collect();
        Bank { chunks: vec![Chunk::Header(header), Chunk::Hierarchy(objects)] }
    }

    #[test]
    fn a_bank_kept_per_language_is_labelled_with_it() {
        let mut lib = SoundLibrary::default();
        let paths = [
            "audio/wwise/init.bnk",
            "audio/wwise/english/movies.bnk",
            "audio/wwise/chinese/movies.bnk",
            "audio/cindy/init__cindy.bnk",
            "audio/battle.bnk",
        ];
        paths.iter().for_each(|p| lib.add_bank((*p).to_owned(), bank_v129(&[])));
        let labels: Vec<String> = lib.banks.iter().map(BankEntry::label).collect();
        assert_eq!(labels, ["init", "movies (english)", "movies (chinese)", "init__cindy", "battle"]);
        assert_eq!(["movies", "Movies (Chinese)", "battle", "none"].map(|n| lib.bank_named(n)), [Some(1), Some(2), Some(4), None]);
    }

    #[test]
    fn the_chosen_languages_banks_and_voices_come_first() {
        let bank = || bank_v129(&[(4, 7, &[0])]).write();
        let files = crate::references::tests::Memory(vec![
            ("audio/wwise/chinese/5.wem", vec![]),
            ("audio/wwise/chinese/a.bnk", bank()),
            ("audio/wwise/english/5.wem", vec![]),
            ("audio/wwise/english/6.wem", vec![]),
            ("audio/wwise/english/a.bnk", bank()),
            ("audio/wwise/init.bnk", bank()),
        ]);
        let voice = |lib: &SoundLibrary, source_id| {
            let source = Source {
                plugin_id: 0x40001,
                stream_type: 2,
                source_id,
                file_id: None,
                file_offset: None,
                in_memory_size: 0,
                source_bits: 1,
                plugin_params: None,
                layout: hirc::Layout::V129,
            };
            match lib.media_of(&source, &lib.language, &files) {
                MediaRef::Loose { path, .. } => path,
                other => panic!("{other:?}"),
            }
        };
        for (chosen, other) in [("english", "chinese"), ("chinese", "english")] {
            let lib = SoundLibrary::load_in(&files, chosen);
            assert_eq!(lib.banks.last().and_then(BankEntry::language), Some(other));
            assert_eq!(voice(&lib, 5), format!("audio/wwise/{chosen}/5.wem"));
            assert_eq!(voice(&lib, 6), "audio/wwise/english/6.wem");
        }
    }

    /// Three Kingdoms' files with a language pack: every file directly in `audio/wwise/` but `init.bnk` is the pack's.
    struct WithPack(crate::references::tests::Memory, &'static str);

    impl Files for WithPack {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            self.0.read(path)
        }

        fn exists(&self, path: &str) -> bool {
            self.0.exists(path)
        }

        fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
            self.0.list(prefix, extension)
        }

        fn game(&self) -> Option<&GameProfile> {
            Some(&GameProfile::THREE_KINGDOMS)
        }

        fn source(&self, path: &str) -> Option<(usize, String)> {
            let packs = bank_language(path).is_none() && !path.ends_with("init.bnk");
            Some((0, if packs { self.1 } else { "audio.pack" }.to_owned()))
        }
    }

    #[test]
    fn a_language_packs_voices_are_its_languages() {
        let bank = || bank_v129(&[(4, 7, &[0])]).write();
        let files = |pack, more: &[&'static str]| {
            let mut files = vec!["audio/wwise/chinese/a.bnk", "audio/wwise/english/a.bnk", "audio/wwise/init.bnk", "audio/wwise/a.bnk"];
            files.extend(more);
            WithPack(crate::references::tests::Memory(files.into_iter().map(|p| (p, bank())).collect()), pack)
        };
        let paths = |lib: &SoundLibrary| lib.banks.iter().map(|b| b.path.clone()).collect::<Vec<_>>();
        // An edit of the French bank must not be another language pack's too, whose own is at the same path.
        let french = files("local_fr.pack", &[]);
        let lib = SoundLibrary::load_in(&french, "");
        let own = ["audio/wwise/init.bnk", "audio/wwise/french/a.bnk", "audio/wwise/chinese/a.bnk", "audio/wwise/english/a.bnk"];
        assert_eq!((lib.language.as_str(), paths(&lib)), ("french", own.map(str::to_owned).to_vec()));
        // Written, it is there once.
        let lib = SoundLibrary::load_in(&files("local_fr.pack", &["audio/wwise/french/a.bnk"]), "");
        assert_eq!(lib.banks.iter().filter(|b| b.language() == Some("french")).count(), 1);
        // Another language can be chosen; the others' packs have no voices of their own.
        assert_eq!(SoundLibrary::load_in(&french, "chinese").banks.iter().find_map(BankEntry::language), Some("chinese"));
        for (pack, language) in [("local_zh.pack", "chinese"), ("local_en.pack", "english"), ("local_tr.pack", "english")] {
            assert_eq!(SoundLibrary::load_in(&files(pack, &[]), "").language, language);
        }
    }

    #[test]
    fn a_words_hash_can_be_another_events_by_chance() {
        let mut lib = SoundLibrary::default();
        let id = fnv::id("Play_X");
        lib.add_bank("audio/wwise/init.bnk".into(), bank_v129(&[(4, id, &[0])]));
        assert_eq!(lib.event_named("play_x"), Some(id));
        lib.names.add_id(id, "Play_Y", NameSource::EventData);
        assert_eq!(lib.event_named("play_x"), None);
    }

    #[test]
    fn a_resolved_object_has_its_banks_kind() {
        let mut lib = SoundLibrary::default();
        // Version 129's auxiliary bus is kind 18 (20 before), its body here only the parent's ID.
        lib.add_bank("audio/wwise/init.bnk".into(), bank_v129(&[(18, 7, &[0; 4])]));
        let node = lib.resolve(7, &wce_vfs::files::FolderFiles("no such folder".into()));
        assert_eq!((node.kind, node.label.as_str()), (18, "Auxiliary Bus #7"));
    }
}
