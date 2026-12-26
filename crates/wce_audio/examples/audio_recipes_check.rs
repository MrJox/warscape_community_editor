//! Gate of the recipes (docs/plans/audio.md, step 8) on a game's data:
//! 1. the music playlists, each named by the events that play it;
//! 2. an animation frame firing an existing event reuses its trigger row;
//! 3. an animation frame with a new sound makes the whole chain: frame -> trigger row -> new event -> new sound (under an actor-mixer, or alone on the chain's bus) -> loose media;
//! 4. a dialogue event's lines for one voice-over culture (`Roman` of `vo_battle_subculture`, whose values are the DB's
//!    `voiceover_culture`).
//!
//!   audio_recipes_check <game folder> [mod pack...]

use std::path::PathBuf;

use rpfm_lib::schema::Schema;
use wce_audio::anim_sounds;
use wce_audio::decode::{Pcm, decode_wem};
use wce_audio::edit::EditSet;
use wce_audio::encode::{DEFAULT_QUALITY, encode_wem};
use wce_audio::library::SoundLibrary;
use wce_audio::recipes::{self, AnimationSound};
use wce_audio::{sound_db, unit_voices};
use wce_audio_format::fnv;
use wce_audio_format::hirc::Object;
use wce_audio_format::triggers::Triggers;
use wce_formats::anim_meta::Meta;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(game) = args.next() else {
        eprintln!("audio_recipes_check <game folder> [mod pack...]");
        std::process::exit(2);
    };
    let mut config = Config::new(PathBuf::from(game), GameProfile::from_env().clone());
    config.mod_packs = Some(args.collect());
    let vfs = Vfs::mount(&config).expect("the game's packs");
    let lib = SoundLibrary::load(&vfs);
    let mut failures = vec![];

    // 1. Music.
    let playlists = recipes::music_playlists(&lib, &vfs);
    let named = playlists.iter().filter(|(_, events)| !events.is_empty()).count();
    println!("1. {} music playlists, {named} named by events; e.g.:", playlists.len());
    for (id, events) in playlists.iter().take(4) {
        println!("   #{id}: {}", events.iter().take(4).cloned().collect::<Vec<_>>().join(", "));
    }
    if playlists.is_empty() || named != playlists.len() {
        failures.push("music playlists");
    }

    // Three Kingdoms' animations fire events through DB tags instead of the trigger table, and its voices belong to actors: neither
    // recipe is there yet.
    if lib.three_kingdoms() {
        println!("2-4, 6. not on this game: sound_animation_triggers.csv, voices by culture");
        let unit = unit_row(&vfs, "vo_battle_unit_wce_test");
        println!("5. a unit's row rewritten: {unit:?}");
        if unit.is_none() {
            failures.push("unit row");
        }
        finish(&lib, failures);
        return;
    }

    // 2. A frame firing an existing event.
    let anim = vfs.list("animations/", ".snd.meta").into_iter().find(|p| p.contains("boar_charge.snd")).expect("boar_charge").to_owned();
    let frames_before = anim_sounds::frames(&Meta::decode(&vfs.read(&anim).unwrap()).unwrap()).len();
    let mut edits = EditSet::default();
    let row = recipes::animation_sound(&mut edits, &lib, &vfs, &anim, 0.25, AnimationSound::Event("battle_footstep_walk_01".into()))
        .expect("existing");
    let frames = anim_sounds::frames(&Meta::decode(&edits.loose[&anim]).unwrap());
    let ok = frames.len() == frames_before + 1
        && frames.iter().any(|f| f.trigger == row && f.time == 0.25)
        && !edits.loose.contains_key("audio/sound_animation_triggers.csv");
    println!("2. {anim}: a frame at 0.25 s on existing row {row}: {} frames (was {frames_before}), no new row: {ok}", frames.len());
    if !ok {
        failures.push("animation frame, existing event");
    }

    // 3. A frame with a new sound.
    let rate = 44_100u32;
    let samples = (0..rate / 3).map(|n| 0.3 * (std::f32::consts::TAU * 200.0 * n as f32 / rate as f32).sin()).collect();
    let wem = encode_wem(&Pcm { channels: 1, sample_rate: rate, samples }, DEFAULT_QUALITY).expect("encode");
    let mut edits = EditSet::default();
    let sound = AnimationSound::NewSound { wem, like_event: "battle_footstep_walk_01".into(), name: "wce_test_footstep".into() };
    let row = recipes::animation_sound(&mut edits, &lib, &vfs, &anim, 0.3, sound).expect("new sound");
    let csv = Triggers::read(&edits.loose["audio/sound_animation_triggers.csv"]).expect("csv");
    let event = fnv::id("wce_test_footstep");
    let chain = (|| {
        let meta = Meta::decode(&edits.loose[&anim])?;
        anim_sounds::frames(&meta).iter().find(|f| f.trigger == row)?;
        (csv.get(row, "sound_event_name_battle") == Some("wce_test_footstep")).then_some(())?;
        let Some(Object::Event(e)) = edits.object(&lib, event) else { return None };
        let Some(Object::Action(a)) = edits.object(&lib, e.actions[0]) else { return None };
        let Some(Object::Sound(s)) = edits.object(&lib, a.target_id) else { return None };
        let placed = match edits.object(&lib, s.node.parent_id) {
            Some(Object::ActorMixer(m)) => m.children.contains(&a.target_id),
            None => s.node.parent_id == 0 && s.node.override_bus_id != 0,
            _ => false,
        };
        placed.then_some(())?;
        decode_wem(edits.loose.get(&lib.wem_path(s.source.source_id))?).ok()
    })();
    println!("3. a new sound on row {row}: frame -> row -> wce_test_footstep -> sound placed -> media decodes: {}", chain.is_some());
    if chain.is_none() {
        failures.push("animation frame, new sound");
    }

    // 4. A culture's lines: Attila's Roman (vo_battle_subculture), Thrones' viking_english (vo_subculture).
    let culture = recipes::voice_culture_group(&lib);
    let attila_voices = culture == fnv::id("vo_battle_subculture");
    let (like_name, new_name) =
        if attila_voices { ("Roman", "eastern_persian") } else { ("vo_subculture_viking_english", "vo_subculture_wce_test") };
    let roman = fnv::id(like_name);
    let mut found = None;
    'search: for b in &lib.banks {
        for (o, t) in b.bank.objects().iter().zip(&b.typed) {
            if let Some(Object::DialogueEvent(d)) = t
                && d.arguments.iter().any(|(g, _)| *g == culture)
            {
                let lines = recipes::culture_lines(&EditSet::default(), &lib, o.id, culture, roman);
                let values = recipes::group_values(&EditSet::default(), &lib, o.id, culture);
                if !lines.is_empty() {
                    found = Some((lib.label(o.id, 15), lines.len(), values.iter().map(|v| lib.label(*v, 0)).collect::<Vec<_>>()));
                    break 'search;
                }
            }
        }
    }
    println!("4. {like_name} lines: {found:?}");
    if found.is_none() {
        failures.push("culture lines");
    }

    // 5. Unit voices: the orders tree, a unit's culture and actors, a new selection line under each of them, the unit's row (Attila);
    // a new selection value in the dialogue events (Thrones).
    let cultures = unit_voices::cultures(&EditSet::default(), &lib);
    let line_name = if attila_voices { "selected_wce_test" } else { "vo_battle_unit_wce_test" };
    let barbarian = unit_voices::culture_of(&lib, &cultures, "barbarian_christian");
    let actors = barbarian.and_then(|b| cultures.iter().find(|c| c.culture == b)).map(|c| unit_voices::family_actors(&lib, c, false));
    let actors = actors.unwrap_or_default();
    let mut edits = EditSet::default();
    let wem = encode_wem(&Pcm { channels: 1, sample_rate: 44_100, samples: vec![0.1; 22_050] }, DEFAULT_QUALITY).expect("encode");
    let switches: Vec<u32> = actors.iter().map(|(_, s)| *s).collect();
    let added = edits.add_order_line(&lib, &switches, "selected_wce_test", fnv::id("selected_archers"), &wem);
    let attila_lines_ok = added.as_ref().is_ok_and(|value| {
        switches.iter().all(|s| {
            let lines = unit_voices::lines(&edits, &lib, *s);
            lines.iter().any(|(v, line)| {
                *v == *value
                    && matches!(edits.object(&lib, *line), Some(Object::RandomSequence(r)) if r.children.len() == 1
                        && matches!(edits.object(&lib, r.children[0]), Some(Object::Sound(s)) if edits.loose.contains_key(&lib.wem_path(s.source.source_id))))
            })
        })
    });
    // Thrones: every new line plays one take of the new file.
    let mut dialogue_edits = EditSet::default();
    let selection = dialogue_edits.add_selection_line(&lib, line_name, fnv::id("vo_battle_unit_generic"), &wem);
    let selection_ok = selection.as_ref().is_ok_and(|(value, lines)| {
        let group = fnv::id(unit_voices::SELECTION_GROUP);
        let made: Vec<u32> = recipes::dialogue_events_on(&lib, group)
            .into_iter()
            .flat_map(|e| recipes::culture_lines(&dialogue_edits, &lib, e, group, *value))
            .map(|(_, line)| line)
            .collect();
        made.len() == *lines
            && made.iter().all(|line| {
                let take = match dialogue_edits.object(&lib, *line) {
                    Some(Object::RandomSequence(r)) if r.children.len() == 1 => r.children[0],
                    Some(Object::Sound(_)) => *line,
                    _ => return false,
                };
                matches!(dialogue_edits.object(&lib, take), Some(Object::Sound(s))
                    if dialogue_edits.loose.get(&lib.wem_path(s.source.source_id)).is_some_and(|w| decode_wem(w).is_ok()))
            })
    });
    let lines_ok = if attila_voices { attila_lines_ok } else { selection_ok };
    let unit = unit_row(&vfs, line_name);
    if attila_voices {
        println!(
            "5. unit voices: {} cultures; barbarian_christian -> {:?}, {} foot actors; a new line under each: {lines_ok}; a unit's \
             row rewritten: {unit:?}",
            cultures.len(),
            barbarian.map(|b| lib.label(b, 0)),
            actors.len()
        );
    } else {
        println!(
            "5. unit voices (dialogue events): {line_name} like vo_battle_unit_generic: {selection:?}, each line one take of the \
             new file: {lines_ok}; a unit's row rewritten: {unit:?}"
        );
    }
    let attila_shape = cultures.len() >= 4 && actors.len() == 12;
    if (attila_voices && !attila_shape) || !lines_ok || unit.is_none() {
        failures.push("unit voices");
    }

    // 6. A new voice culture like Roman: every battle voice event gains its branch, lines copied (new containers, same files).
    let mut edits = EditSet::default();
    let new_culture = recipes::new_voice_culture(&mut edits, &lib, new_name, roman);
    let check = new_culture.as_ref().ok().and_then(|_| {
        let (event, _, _) = found.as_ref()?;
        let id = fnv::id(event);
        let new_lines = recipes::culture_lines(&edits, &lib, id, culture, fnv::id(new_name));
        let old_lines = recipes::culture_lines(&edits, &lib, id, culture, roman);
        let sources = |line: u32| -> Vec<u32> {
            match edits.object(&lib, line) {
                Some(Object::RandomSequence(r)) => r
                    .children
                    .iter()
                    .filter_map(|c| match edits.object(&lib, *c) {
                        Some(Object::Sound(s)) => Some(s.source.source_id),
                        _ => None,
                    })
                    .collect(),
                Some(Object::Sound(s)) => vec![s.source.source_id],
                _ => vec![],
            }
        };
        let same_files = new_lines.iter().zip(&old_lines).all(|((_, a), (_, b))| {
            a != b && {
                let (mut x, mut y) = (sources(*a), sources(*b));
                x.sort_unstable();
                y.sort_unstable();
                x == y && !x.is_empty()
            }
        });
        (new_lines.len() == old_lines.len() && same_files).then_some(new_lines.len())
    });
    println!(
        "6. {new_name} given {like_name}'s lines: {new_culture:?}; {event:?}'s lines copied with the same files: {check:?}",
        event = found.as_ref().map(|f| &f.0)
    );
    if check.is_none() {
        failures.push("new voice culture");
    }

    finish(&lib, failures);
}

/// A unit's selection line set in its `land_units` row, alone in the table written; the unit, when it reads back.
fn unit_row(vfs: &Vfs, line_name: &str) -> Option<String> {
    let schema = wce_foundation::settings::rpfm_schema_path(vfs.profile()).and_then(|p| Schema::load(&p, None).ok())?;
    let units = sound_db::table_rows(&schema, vfs, "land_units_tables");
    let key = units.first()?.get("key")?.clone();
    let bytes = sound_db::set_cell(&schema, vfs, None, "land_units_tables", "key", &key, "selection_vo", line_name).ok()?;
    let rows = sound_db::rows_of(&schema, "land_units_tables", &bytes);
    (rows.len() == 1 && rows[0].get("selection_vo").map(String::as_str) == Some(line_name)).then_some(key)
}

/// The last step, on every game, and the result.
fn finish(lib: &SoundLibrary, mut failures: Vec<&'static str>) {
    // 7. A music switch path set to another playlist.
    let mut edits = EditSet::default();
    let music = lib.banks.iter().flat_map(|b| b.typed.iter().flatten()).find_map(|t| match t {
        Object::MusicSwitch(m) => {
            let paths = wce_audio_format::hirc::tree_paths(m.arguments.len(), &m.nodes);
            (paths.len() > 1).then(|| (m.base.node.parent_id, m.clone(), paths))
        }
        _ => None,
    });
    let switch_id = music.as_ref().and_then(|(_, m, _)| {
        lib.banks
            .iter()
            .flat_map(|b| b.bank.objects().iter().zip(&b.typed))
            .find_map(|(o, t)| (t.as_ref() == Some(&Object::MusicSwitch(m.clone()))).then_some(o.id))
    });
    let music_ok = match (music, switch_id) {
        (Some((_, m, paths)), Some(id)) => {
            let (keys, _) = &paths[0];
            let other = paths.iter().map(|(_, v)| *v).find(|v| *v != paths[0].1).unwrap_or(paths[0].1);
            edits.set_music_path(lib, id, keys, other).is_ok()
                && matches!(edits.object(lib, id), Some(Object::MusicSwitch(n))
                    if wce_audio_format::hirc::tree_leaf(m.arguments.len(), &n.nodes, keys).map(|i| n.nodes[i].value) == Some(other))
        }
        _ => false,
    };
    println!("7. a music switch's first path set to another of its targets: {music_ok}");
    if !music_ok {
        failures.push("music switch path");
    }

    for f in &failures {
        println!("FAILED: {f}");
    }
    std::process::exit(if failures.is_empty() { 0 } else { 1 });
}
