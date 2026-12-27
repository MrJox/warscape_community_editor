//! What in the game data triggers a sound event, beyond `event_data.dat`. An event is an event or a dialogue event of the banks
//! (`SoundLibrary::event_named`):
//! - **DB rows:** any string cell of any table that is an event's name, or whose `Play_` + value is (the loading-screen speech
//!   `LSS_*` keys and the like); in the `audio_*` tables an auxiliary bus's too (the environments' reverbs);
//! - **advice:** `advice_levels` rows play `Play_<advice_thread>_<advice_thread_level>`;
//! - **movies:** a `videos` row plays `Play_Movie_<name>` by the engine's rule ([`movie_audio_event`]), and the tables naming a
//!   movie by its key (factions' win / lose movies, the front end's leader videos, battles' intro movies);
//! - **Lua:** string literals of `script/**.lua` that are an event's name or an advice thread;
//! - **music scripts:** the strings of Three Kingdoms' compiled music state machines (`audio/scripts/campaign_music.dat`,
//!   `battle_music.dat`; docs/formats/sound_data.md) that name events (they post them);
//! - **engine hooks:** events the engine posts by itself, by their name ([`engine_note`]).

use std::collections::{BTreeSet, HashMap, HashSet};

use rpfm_lib::files::db::DB;
use rpfm_lib::schema::Schema;
use wce_audio_format::fnv;
use wce_vfs::files::Files;

use crate::library::SoundLibrary;
use crate::references::Reference;
use crate::sound_db::{Row, table_rows};

/// The engine's movie event name: `Play_Movie_` + the name with `.`, `\` and `/` made `_`.
pub fn movie_event_name(name: &str) -> String {
    format!("Play_Movie_{}", name.replace(['.', '\\', '/'], "_"))
}

/// The event the engine posts for a `videos` row: the movie's name is its key if `Play_Movie_<key>` exists, else its video name,
/// else that name's stem (else no sound); `audio_track_override`, when set, replaces the name in the event.
pub fn movie_audio_event(exists: &dyn Fn(&str) -> bool, key: &str, video: &str, audio_override: &str) -> Option<String> {
    let video_slash = video.replace('\\', "/");
    let file = video_slash.rsplit('/').next().unwrap_or(&video_slash);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let name = [key, video, stem].into_iter().find(|c| !c.is_empty() && exists(&movie_event_name(c)))?;
    Some(movie_event_name(if audio_override.is_empty() { name } else { audio_override }))
}

/// The events of the advice, by `advice_thread`.
type AdviceEvents = HashMap<String, Vec<u32>>;

/// The tables naming a movie by its `videos` key, and their columns.
const MOVIE_REFERENCES: [(&str, &[&str]); 5] = [
    ("factions_tables", &["win_movie", "lose_movie"]),
    ("frontend_faction_leaders_tables", &["video", "loading_screen_intro_video"]),
    ("campaign_map_playable_areas_tables", &["video"]),
    ("battles_tables", &["intro_movie"]),
    ("battle_set_pieces_tables", &["intro_movie", "outro_movie_win", "outro_movie_lose"]),
];

/// The game data's references (see the module), by event ID.
pub fn links(files: &dyn Files, lib: &SoundLibrary) -> Vec<(u32, Reference)> {
    let mut out = vec![];
    let is_event = |name: &str| lib.event_named(name).is_some();
    let schema = files.game().and_then(wce_foundation::settings::rpfm_schema_path).and_then(|p| Schema::load(&p, None).ok());

    let mut advice = AdviceEvents::new();
    if let Some(schema) = &schema {
        let movies = movie_links(files, schema, &is_event, &mut out);
        db_links(files, schema, lib, &movies, &mut out);
        advice = advice_links(files, schema, &is_event, &mut out);
    }

    lua_links(files, &advice, &is_event, &mut out);
    music_script_links(files, &is_event, &mut out);
    out
}

/// Every table's cells ([`table_links`]).
fn db_links(files: &dyn Files, schema: &Schema, lib: &SoundLibrary, movies: &HashMap<String, u32>, out: &mut Vec<(u32, Reference)>) {
    let tables: BTreeSet<String> = files.list("db/", "").iter().filter_map(|p| p.split('/').nth(1).map(str::to_owned)).collect();
    for table in tables {
        for path in files.list(&format!("db/{table}/"), "") {
            let Ok(bytes) = files.read(&path) else { continue };
            if let Some(db) = wce_vfs::db::decode_table(schema, &table, &bytes) {
                table_links(&table, &db, lib, movies, out);
            }
        }
    }
}

/// The cells of a table naming an event (or `Play_` + it), in an `audio_*` table an auxiliary bus, in [`MOVIE_REFERENCES`]' columns a
/// movie (`movies`: its event by its key).
fn table_links(table: &str, db: &DB, lib: &SoundLibrary, movies: &HashMap<String, u32>, out: &mut Vec<(u32, Reference)>) {
    let fields = db.definition().fields_processed();
    let key_at = fields.iter().position(|f| f.is_key(None)).unwrap_or(0);
    let movie_columns = MOVIE_REFERENCES.iter().find(|(t, _)| *t == table).map_or(&[][..], |(_, columns)| columns);
    let names = |name: &str| {
        let bus = || Some(fnv::id(name)).filter(|id| table.starts_with("audio_") && lib.is_aux_bus(*id));
        lib.event_named(name).or_else(bus)
    };
    for row in db.data().iter() {
        let key = row.get(key_at).map(|c| c.data_to_string().into_owned()).unwrap_or_default();
        let mut push = |id: u32, column: String| out.push((id, Reference::Db { table: table.to_owned(), key: key.clone(), column }));
        for (cell, field) in row.iter().zip(fields.iter()) {
            let v = cell.data_to_string();
            let column = field.name();
            if movie_columns.contains(&column)
                && let Some(&id) = movies.get(v.as_ref())
            {
                push(id, format!("{column} -> movie {v}"));
            }
            if v.len() < 4 || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                continue;
            }
            if let Some(id) = names(&v) {
                push(id, column.to_owned());
            } else if let Some(id) = names(&format!("Play_{v}")) {
                push(id, format!("{column} (Play_ + value)"));
            }
        }
    }
}

fn get<'a>(row: &'a Row, column: &str) -> &'a str {
    row.get(column).map_or("", String::as_str)
}

/// `advice_levels`: `Play_<thread>_<level>`; the events by thread, for the scripts.
fn advice_links(files: &dyn Files, schema: &Schema, is_event: &dyn Fn(&str) -> bool, out: &mut Vec<(u32, Reference)>) -> AdviceEvents {
    let mut by_thread = AdviceEvents::new();
    for row in table_rows(schema, files, "advice_levels_tables") {
        let (thread, level) = (get(&row, "advice_thread"), get(&row, "advice_thread_level"));
        let name = format!("Play_{thread}_{level}");
        if !thread.is_empty() && is_event(&name) {
            let id = fnv::id(&name);
            by_thread.entry(thread.to_owned()).or_default().push(id);
            out.push((id, Reference::Advice { thread: thread.to_owned(), level: level.to_owned(), key: get(&row, "key").to_owned() }));
        }
    }
    by_thread
}

/// `videos` rows; the event of each one's movie, by its key, for the tables naming it.
fn movie_links(
    files: &dyn Files,
    schema: &Schema,
    is_event: &dyn Fn(&str) -> bool,
    out: &mut Vec<(u32, Reference)>,
) -> HashMap<String, u32> {
    let mut by_key: HashMap<String, u32> = HashMap::new();
    for row in table_rows(schema, files, "videos_tables") {
        let (key, video) = (get(&row, "key"), get(&row, "video_name"));
        let key = if key.is_empty() { video } else { key };
        let Some(event) = movie_audio_event(is_event, key, video, get(&row, "audio_track_override")) else { continue };
        let id = fnv::id(&event);
        by_key.insert(key.to_owned(), id);
        out.push((id, Reference::Movie { key: key.to_owned(), video: video.to_owned() }));
    }
    by_key
}

/// String literals of the Lua scripts: event names, and advice threads (their `advice` events).
fn lua_links(files: &dyn Files, advice: &AdviceEvents, is_event: &dyn Fn(&str) -> bool, out: &mut Vec<(u32, Reference)>) {
    for path in files.list("script/", ".lua") {
        let Ok(bytes) = files.read(&path) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        for (line_no, line) in text.lines().enumerate() {
            for lit in string_literals(line) {
                let snippet: String = line.trim().chars().take(160).collect();
                if is_event(lit) {
                    out.push((fnv::id(lit), Reference::Script { path: path.clone(), line: line_no + 1, snippet }));
                } else if let Some(ids) = advice.get(lit) {
                    for &id in ids {
                        out.push((id, Reference::Script { path: path.clone(), line: line_no + 1, snippet: snippet.clone() }));
                    }
                }
            }
        }
    }
}

/// The `"..."` and `'...'` literals of a line, 3 to 200 characters.
fn string_literals(line: &str) -> Vec<&str> {
    let mut out = vec![];
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' || b[i] == b'\'' {
            let q = b[i];
            if let Some(len) = b[i + 1..].iter().position(|&c| c == q) {
                if (3..=200).contains(&len) {
                    out.push(&line[i + 1..i + 1 + len]);
                }
                i += len + 2;
                continue;
            }
            break;
        }
        i += 1;
    }
    out
}

/// The strings of a compiled music script: its variables' names and values and its string pool, all before its states
/// (docs/formats/sound_data.md).
pub fn music_script_strings(bytes: &[u8]) -> Option<Vec<String>> {
    let mut at = 0usize;
    let i32_at = |at: &mut usize| -> Option<i32> {
        let v = i32::from_le_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?);
        *at += 4;
        Some(v)
    };
    let string_at = |at: &mut usize| -> Option<String> {
        let n = usize::try_from(i32_at(at)?).ok()?;
        let s = bytes.get(*at..*at + n)?.iter().map(|&c| c as char).collect();
        *at += n;
        Some(s)
    };
    let version = i32_at(&mut at)?;
    if !(1..=2).contains(&version) {
        return None;
    }
    let mut out = vec![];
    for _ in 0..i32_at(&mut at)? {
        out.push(string_at(&mut at)?);
        i32_at(&mut at)?;
    }
    for _ in 0..i32_at(&mut at)? {
        out.push(string_at(&mut at)?);
        i32_at(&mut at)?;
    }
    for _ in 0..i32_at(&mut at)? {
        out.push(string_at(&mut at)?);
        out.push(string_at(&mut at)?);
    }
    for _ in 0..i32_at(&mut at)? {
        out.push(string_at(&mut at)?);
    }
    Some(out)
}

fn music_script_links(files: &dyn Files, is_event: &dyn Fn(&str) -> bool, out: &mut Vec<(u32, Reference)>) {
    for name in ["campaign_music.dat", "battle_music.dat"] {
        let path = format!("audio/scripts/{name}");
        let Some(strings) = files.read(&path).ok().and_then(|b| music_script_strings(&b)) else { continue };
        let mut seen = HashSet::new();
        for s in strings.into_iter().filter(|s| is_event(s)) {
            if seen.insert(s.to_ascii_lowercase()) {
                out.push((fnv::id(&s), Reference::MusicScript { path: path.clone() }));
            }
        }
    }
}

/// What the engine does with an event it posts by itself, by its name; none for the others.
pub fn engine_note(name: &str) -> Option<String> {
    let rest =
        |prefix: &str| name.strip_prefix(prefix).filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    let ci = |p: &str| name.get(..p.len()).is_some_and(|start| start.eq_ignore_ascii_case(p));
    if name.eq_ignore_ascii_case("Global_Music_Play") {
        return Some(
            "Started by the engine when the game boots: it plays the whole music hierarchy, which follows the Game_Mode state.".into(),
        );
    }
    if let Some(mode) = rest("Game_Mode_") {
        return Some(format!("Posted by the engine when the game switches to the '{mode}' mode: sets the Game_Mode state (the music)."));
    }
    if name.eq_ignore_ascii_case("Play_Movie_mainmenu_1") {
        return Some("The main menu's background video: loops while the main menu is open.".into());
    }
    if name.eq_ignore_ascii_case("Movie_Stop") {
        return Some("Posted when a movie is skipped or ends: stops everything on the Movies bus.".into());
    }
    if let Some(image) = rest("Play_Movie_Event_Pics_") {
        return Some(format!("The event feed's picture movie for image '{image}'."));
    }
    if let Some(movie) = name.strip_prefix("Play_Movie_").filter(|r| !r.is_empty()) {
        return Some(format!("Plays with the movie whose videos row resolves to '{movie}' (audio_track_override, else video_name)."));
    }
    if ci("Music_C_") {
        return Some("Posted by the campaign music state machine (audio/scripts/campaign_music.dat).".into());
    }
    if ci("music_b_") {
        return Some("Posted by the battle music state machine (audio/scripts/battle_music.dat) as the battle's tension changes.".into());
    }
    if name.eq_ignore_ascii_case("frontend_vo_character_campaign_intro_advisor_only") {
        return Some("Faction select: the advisor describes the leader when a campaign (start date) is clicked.".into());
    }
    if name.eq_ignore_ascii_case("frontend_vo_character_campaign_intro") {
        return Some("Faction select: the selected leader's intro line, by the leader's VO_Actor.".into());
    }
    if name.eq_ignore_ascii_case("Faction_Intro_Stop") {
        return Some("Stops the faction-select voice lines when the selection changes.".into());
    }
    if ci("battle_vo_order") {
        return Some("Battle: a unit acknowledges a selection or an order, by its voice actor.".into());
    }
    if ci("Battle_IND_Vox_") {
        return Some("Battle: a soldier's or hero's vocalisations, chosen by the dialogue tree's game syncs.".into());
    }
    if ci("Play_hbc_") {
        return Some("Battle: hero battle conversations.".into());
    }
    if ci("Play_adc_") {
        return Some("Battle: an aide-de-camp announcement.".into());
    }
    if ci("Play_lss_") {
        return Some("Battle loading screen: the general's speech, by the commander's voice actor.".into());
    }
    if ci("Play_dls_") {
        return Some("Campaign loading screen narration.".into());
    }
    if name.to_ascii_lowercase().contains("_dip_") {
        return Some("Diplomacy: the other faction leader's spoken reply.".into());
    }
    for scope in ["Campaign_VO_", "Battle_VO_", "Frontend_VO_"] {
        if ci(scope) && ["Stop", "Mute", "Pause", "Resume"].iter().any(|v| name[scope.len()..].starts_with(v)) {
            return Some("An engine control event for the voice-over category: no audio of its own.".into());
        }
    }
    if ci("Play_")
        && let Some(i) = name.to_ascii_lowercase().find("_faction_intro_")
        && let Some((_, level)) = name[i..].rsplit_once('_')
        && !level.is_empty()
        && level.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(format!("A campaign intro flyby line, through cm:show_advice in the faction's start script (advice level {level})."));
    }
    None
}

#[cfg(test)]
mod tests {
    use rpfm_lib::files::table::DecodedData;
    use rpfm_lib::schema::{Definition, Field, FieldType};

    use super::*;
    use crate::library::tests::bank_v129;

    /// A table with one row, its columns text: (column, is it the key, value).
    fn table(name: &str, columns: &[(&str, bool, &str)]) -> DB {
        let field = |&(name, is_key, _): &(&str, bool, &str)| Field {
            name: name.to_owned(),
            field_type: FieldType::StringU8,
            is_key,
            ..Field::default()
        };
        let definition = Definition::new_with_fields(1, &columns.iter().map(field).collect::<Vec<_>>(), &[], None);
        let mut db = DB::new(&definition, None, name);
        db.set_data(&[columns.iter().map(|(_, _, v)| DecodedData::StringU8((*v).to_owned())).collect()]).unwrap();
        db
    }

    #[test]
    fn cells_name_events_reverbs_and_movies() {
        let ids = ["Play_LSS_x", "Campaign", "Reverb_FL", "Play_Movie_intro"].map(fnv::id);
        let [event, bus, aux, movie] = ids;
        let mut lib = SoundLibrary::default();
        let objects: [(u8, u32, &[u8]); 4] = [(4, event, &[0]), (8, bus, &[0; 4]), (18, aux, &[0; 4]), (4, movie, &[0])];
        lib.add_bank("audio/wwise/init.bnk".into(), bank_v129(&objects));
        let movies = HashMap::from([("intro.a".to_owned(), movie)]);
        let links = |name: &str, columns: &[(&str, bool, &str)]| {
            let mut out = vec![];
            table_links(name, &table(name, columns), &lib, &movies, &mut out);
            out.into_iter()
                .map(|(id, r)| match r {
                    Reference::Db { table, key, column } => (id, format!("{table} {key} {column}")),
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };

        // An event by its name and by `Play_` + the value; the words `campaign` (a bus) and `reverb_fl` name none.
        let found =
            links("units_tables", &[("mode", false, "campaign"), ("id", true, "u1"), ("a", false, "play_lss_x"), ("b", false, "LSS_x")]);
        assert_eq!(found, [(event, "units_tables u1 a".to_owned()), (event, "units_tables u1 b (Play_ + value)".to_owned())]);
        assert!(links("units_tables", &[("id", true, "u1"), ("aux", false, "reverb_fl")]).is_empty());
        let found = links("audio_reverbs_tables", &[("name", true, "forest"), ("aux", false, "reverb_fl"), ("bus", false, "campaign")]);
        assert_eq!(found, [(aux, "audio_reverbs_tables forest aux".to_owned())]);

        // A movie's row by the table's key column, wherever it is.
        let columns = [("map", false, "a"), ("mapname", true, "3k_main_map"), ("video", false, "intro.a")];
        let found = links("campaign_map_playable_areas_tables", &columns);
        assert_eq!(found, [(movie, "campaign_map_playable_areas_tables 3k_main_map video -> movie intro.a".to_owned())]);
    }

    #[test]
    fn movie_events_follow_the_engine() {
        let exists = |n: &str| n == "Play_Movie_intro_cao_cao" || n == "Play_Movie_movies_x";
        assert_eq!(movie_audio_event(&exists, "intro_cao_cao", "", "").as_deref(), Some("Play_Movie_intro_cao_cao"));
        assert_eq!(movie_audio_event(&exists, "k", "movies/x", "").as_deref(), Some("Play_Movie_movies_x"));
        assert_eq!(movie_audio_event(&exists, "intro_cao_cao", "", "other").as_deref(), Some("Play_Movie_other"));
        assert_eq!(movie_audio_event(&exists, "none", "", ""), None);
    }

    #[test]
    fn engine_notes_and_literals() {
        assert!(engine_note("Game_Mode_Battle").is_some_and(|n| n.contains("'Battle'")));
        assert!(engine_note("Play_3k_main_faction_intro_cao_cao_3").is_some_and(|n| n.contains("level 3")));
        assert!(engine_note("Battle_VO_Stop_All").is_some());
        assert!(engine_note("Play_Some_Sound").is_none());
        // Prefixes that end inside a letter.
        assert!(engine_note("Удар, Удар, Удар").is_none());
        assert_eq!(string_literals(r#"cm:show_advice("thread_a"); x = 'ab' .. "Play_X""#), vec!["thread_a", "Play_X"]);
    }

    #[test]
    fn music_script_strings_read() {
        let mut b = vec![];
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as i32).to_le_bytes());
            b.extend(t.as_bytes());
        };
        b.extend(1i32.to_le_bytes());
        b.extend(1i32.to_le_bytes());
        s(&mut b, "Feedback_Trigger");
        b.extend(0i32.to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend(1i32.to_le_bytes());
        s(&mut b, "Music_B_Set_01");
        assert_eq!(music_script_strings(&b), Some(vec!["Feedback_Trigger".to_owned(), "Music_B_Set_01".to_owned()]));
    }
}
