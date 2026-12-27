//! Who uses a sound object: before deleting one, or to see why it plays. The game's own references are found by ID (an event's ID is
//! the FNV-1 of its name): `event_data.dat` (events the game's code triggers by name), `sound_animation_triggers.csv` (what the
//! animations' `.snd.meta` frames fire), campaign `.amb` emitters, the UI layouts (a component names the event it fires), and with
//! [`crate::game_links`] the DB tables, the advice, the movies, the Lua scripts, Three Kingdoms' music scripts and its engine. Inside
//! the banks: parents, actions, switch assignments, dialogue and music trees, playlists.

use std::collections::HashMap;

use wce_audio_format::amb::Ambience;
use wce_audio_format::event_data::EventData;
use wce_audio_format::fnv;
use wce_audio_format::hirc::Object;
use wce_audio_format::triggers::Triggers;
use wce_vfs::files::Files;

use crate::edit::EditSet;
use crate::library::SoundLibrary;

/// One use of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reference {
    /// Another object of the banks uses it (`how`: "child of", "played by", "switch value of"...).
    Object { bank: usize, id: u32, kind: u8, how: &'static str },
    /// Listed in `event_data.dat`: the game's code may trigger it by name.
    EventData { name: String },
    /// Named by a row of `sound_animation_triggers.csv` (fired by the animations whose `.snd.meta` holds that row).
    Trigger { row: usize, trigger: String, column: String },
    /// Played by emitters of a campaign map's ambience.
    Ambience { path: String, emitters: usize },
    /// Named by a UI layout.
    UiLayout { path: String },
    /// Named by a cell of a DB table (any table; `table` as its folder under `db/`), itself or as `Play_` + it, or through a movie.
    Db { table: String, key: String, column: String },
    /// Fired by animations: `count` `.snd.meta` files hold a trigger row naming it.
    Animations { count: usize },
    /// An `advice_levels` row plays it (`Play_<thread>_<level>`).
    Advice { thread: String, level: String, key: String },
    /// A `videos` row's movie plays it (`Play_Movie_<name>`).
    Movie { key: String, video: String },
    /// A Lua script names it (or its advice thread).
    Script { path: String, line: usize, snippet: String },
    /// A compiled music state machine (Three Kingdoms' `audio/scripts/*_music.dat`) posts it.
    MusicScript { path: String },
    /// The engine posts it by itself (by its name: `game_links::engine_note`).
    Engine { note: String },
}

impl Reference {
    /// One line for the user.
    pub fn describe(&self, lib: &SoundLibrary) -> String {
        match self {
            Reference::Object { bank, id, kind, how } => format!("{how} {} ({})", lib.label(*id, *kind), lib.banks[*bank].label()),
            Reference::EventData { name } => format!("event_data.dat lists {name}: the game's code may trigger it"),
            Reference::Trigger { row, trigger, column } => {
                format!("sound_animation_triggers.csv row {row} ({trigger}, {column}): animations fire it")
            }
            Reference::Ambience { path, emitters } => format!("{path}: {emitters} campaign ambience emitters"),
            Reference::UiLayout { path } => format!("UI layout {path}"),
            Reference::Db { table, key, column } => format!("DB {table}: row {key}, {column}"),
            Reference::Animations { count } => format!("{count} animations (.snd.meta) fire it"),
            Reference::Advice { thread, level, key } => format!("advice thread {thread} (level {level}): advice_levels row {key}"),
            Reference::Movie { key, video } => format!("movie {key} ({video})"),
            Reference::Script { path, line, snippet } => format!("{path} line {line}: {snippet}"),
            Reference::MusicScript { path } => format!("posted by the music state machine {path}"),
            Reference::Engine { note } => format!("engine: {note}"),
        }
    }

    /// True for a use by the game itself (not by another object of the banks).
    pub fn from_game(&self) -> bool {
        !matches!(self, Reference::Object { .. })
    }
}

/// The game's references outside the banks, by ID; built once ([`ReferenceIndex::build`]).
#[derive(Default)]
pub struct ReferenceIndex {
    by_id: HashMap<u32, Vec<Reference>>,
}

/// Strings of letters, digits and `_` of at least 4 characters (UI layouts hold their sound events as such).
fn words(bytes: &[u8]) -> impl Iterator<Item = &str> {
    bytes.split(|b| !(b.is_ascii_alphanumeric() || *b == b'_')).filter(|w| w.len() >= 4).filter_map(|w| std::str::from_utf8(w).ok())
}

impl ReferenceIndex {
    /// Reads what the module lists: `event_data.dat`, the triggers CSV and the animations' `.snd.meta`, every `.amb`, UI layout, DB
    /// table and Lua script of the files, the music scripts (some seconds: on a worker).
    pub fn build(files: &dyn Files, lib: &SoundLibrary) -> Self {
        let mut index = Self::default();
        let mut add = |id: u32, r: Reference| {
            let list = index.by_id.entry(id).or_default();
            if !list.contains(&r) {
                list.push(r);
            }
        };

        if let Ok(bytes) = files.read(&format!("{}event_data.dat", lib.folder.unwrap_or("audio/")))
            && let Ok(data) = EventData::read(&bytes)
        {
            for name in data.events.iter().map(|(n, _)| n).chain(data.dialogue_events.iter().map(|(n, _)| n)) {
                add(fnv::id(name), Reference::EventData { name: name.clone() });
            }
            // Events the engine posts by itself, by name (Three Kingdoms' engine: read in its executable). The names are this file's: in
            // `lib.names` a label of the user's hides an event's own.
            for (name, _) in data.events.iter().filter(|_| lib.three_kingdoms()) {
                if let Some(note) = crate::game_links::engine_note(name) {
                    add(fnv::id(name), Reference::Engine { note });
                }
            }
        }

        if let Ok(bytes) = files.read("audio/sound_animation_triggers.csv")
            && let Ok(t) = Triggers::read(&bytes)
        {
            for (row, cells) in t.rows.iter().enumerate() {
                for (c, cell) in cells.iter().enumerate().skip(1) {
                    if !cell.is_empty() {
                        let column = t.header.get(c).cloned().unwrap_or_default();
                        add(fnv::id(cell), Reference::Trigger { row, trigger: cells[0].clone(), column });
                    }
                }
            }
        }

        for path in files.list("", ".amb") {
            let Ok(amb) = files.read(&path).map_err(|_| ()).and_then(|b| Ambience::read(&b).map_err(|_| ())) else { continue };
            let mut counts: HashMap<u32, usize> = HashMap::new();
            amb.emitters.iter().for_each(|e| *counts.entry(e.event_id).or_default() += 1);
            for (id, emitters) in counts {
                add(id, Reference::Ambience { path: path.clone(), emitters });
            }
        }

        // UI layouts: only the words that are names of events the banks have.
        for path in files.list("ui/", "") {
            // The layouts only: an image's bytes can spell an event's name by chance (a 3K character portrait did).
            let lower = path.to_ascii_lowercase();
            if [".png", ".dds", ".jpg", ".jpeg", ".tga", ".ttf", ".otf"].iter().any(|e| lower.ends_with(e)) {
                continue;
            }
            let Ok(bytes) = files.read(&path) else { continue };
            for w in words(&bytes) {
                if let Some(id) = lib.event_named(w) {
                    add(id, Reference::UiLayout { path: path.clone() });
                }
            }
        }

        // The sound tables' events, also those no bank has (yet).
        for (table, key, column, event) in crate::sound_db::SoundDb::read(files).events() {
            add(fnv::id(&event), Reference::Db { table, key, column });
        }

        // Every DB table, the advice, the movies, Lua, the music scripts.
        for (id, r) in crate::game_links::links(files, lib) {
            add(id, r);
        }

        // Animations: each .snd.meta frame's trigger row names events.
        if let Ok(bytes) = files.read("audio/sound_animation_triggers.csv")
            && let Ok(triggers) = Triggers::read(&bytes)
        {
            let mut counts: HashMap<u32, usize> = HashMap::new();
            for path in files.list("animations/", ".snd.meta") {
                let Some(meta) = files.read(&path).ok().and_then(|b| wce_formats::anim_meta::Meta::decode(&b)) else { continue };
                let mut ids: Vec<u32> = vec![];
                for f in crate::anim_sounds::frames(&meta) {
                    let (_, battle, campaign) = crate::anim_sounds::trigger_events(&triggers, f.trigger);
                    ids.extend([battle, campaign].iter().filter(|e| !e.is_empty()).map(|e| fnv::id(e)));
                }
                ids.sort_unstable();
                ids.dedup();
                ids.into_iter().for_each(|id| *counts.entry(id).or_default() += 1);
            }
            for (id, count) in counts {
                add(id, Reference::Animations { count });
            }
        }

        index
    }

    /// The game's references to an ID.
    pub fn game(&self, id: u32) -> &[Reference] {
        self.by_id.get(&id).map_or(&[], Vec::as_slice)
    }
}

/// Every use of an object: the game's (from the index) and the banks' (as edited).
pub fn find(lib: &SoundLibrary, edits: &EditSet, index: &ReferenceIndex, id: u32) -> Vec<Reference> {
    let mut out = index.game(id).to_vec();
    for b in 0..lib.banks.len() {
        for o in edits.bank(lib, b).objects() {
            if o.id == id {
                continue;
            }
            let Some(Ok(object)) = wce_audio_format::hirc::parse(lib.banks[b].version, o.kind, &o.body) else { continue };
            let how = match &object {
                Object::Event(e) if e.actions.contains(&id) => Some("action of"),
                Object::Action(a) if a.target_id == id => Some("target of"),
                Object::Switch(s) if s.assignments.iter().any(|(v, nodes)| *v == id || nodes.contains(&id)) => Some("switch value of"),
                Object::DialogueEvent(d) if d.nodes.iter().any(|n| n.value == id || n.key == id) => Some("in the tree of"),
                Object::MusicSwitch(m) if m.nodes.iter().any(|n| n.value == id) => Some("in the tree of"),
                Object::MusicPlaylist(p) if p.items.iter().any(|i| i.segment_id == id) => Some("in the playlist of"),
                other if other.children().contains(&id) => Some("child of"),
                _ => None,
            };
            if let Some(how) = how {
                out.push(Reference::Object { bank: b, id: o.id, kind: o.kind, how });
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::library::tests::bank_v129;
    use crate::names::NameSource;

    /// Files held in memory, by path.
    pub(crate) struct Memory(pub(crate) Vec<(&'static str, Vec<u8>)>);

    impl Files for Memory {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            self.0.iter().find(|(p, _)| *p == path).map(|(_, b)| b.clone()).ok_or_else(|| format!("missing {path}"))
        }

        fn exists(&self, path: &str) -> bool {
            self.0.iter().any(|(p, _)| *p == path)
        }

        fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
            self.0.iter().map(|(p, _)| *p).filter(|p| p.starts_with(prefix) && p.ends_with(extension)).map(str::to_owned).collect()
        }
    }

    fn event_data(events: &[&str]) -> Vec<u8> {
        EventData {
            events: events.iter().map(|e| ((*e).to_owned(), 0.0)).collect(),
            state_groups: vec![],
            state_groups_2: vec![],
            dialogue_events: vec![],
            game_parameters: vec![],
            dialogue_trees: vec![],
            three_kingdoms: None,
        }
        .write()
    }

    #[test]
    fn a_label_does_not_hide_what_the_engine_does() {
        let id = fnv::id("Global_Music_Play");
        let mut lib = SoundLibrary::default();
        lib.add_bank("audio/wwise/init.bnk".into(), bank_v129(&[(4, id, &[0])]));
        // A label of letters longer than a byte, too.
        lib.names.add_id(id, "Удар", NameSource::Label);
        let files = Memory(vec![("audio/event_data.dat", event_data(&["Global_Music_Play"]))]);
        let index = ReferenceIndex::build(&files, &lib);
        assert!(index.game(id).iter().any(|r| matches!(r, Reference::Engine { .. })));
    }

    #[test]
    fn a_script_names_events_not_buses() {
        let (event, dialogue, bus) = (fnv::id("Play_X"), fnv::id("battle_vo_x"), fnv::id("Campaign"));
        let mut lib = SoundLibrary::default();
        lib.add_bank("audio/wwise/init.bnk".into(), bank_v129(&[(4, event, &[0]), (15, dialogue, &[0]), (8, bus, &[0; 4])]));
        let script = br#"post("Play_X"); post("battle_vo_x"); mode = "campaign""#.to_vec();
        let files = Memory(vec![("script/a.lua", script)]);
        let index = ReferenceIndex::build(&files, &lib);
        assert_eq!([event, dialogue, bus].map(|id| index.game(id).len()), [1, 1, 0]);
    }

    #[test]
    fn a_reference_tells_the_languages_banks_apart() {
        let mut lib = SoundLibrary::default();
        for path in ["audio/wwise/english/global_movies__core.bnk", "audio/wwise/chinese/global_movies__core.bnk"] {
            lib.add_bank(path.into(), bank_v129(&[(4, 7, &[0])]));
        }
        let describe = |bank| Reference::Object { bank, id: 7, kind: 4, how: "Plays" }.describe(&lib);
        assert_ne!(describe(0), describe(1));
        assert!(describe(1).contains("global_movies__core (chinese)"), "{}", describe(1));
    }
}
