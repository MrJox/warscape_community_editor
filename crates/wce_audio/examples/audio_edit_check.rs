//! Gate of the bank edits on a game's banks (docs/plans/audio.md, step 4):
//! 1. every in-bank source points at its media (file offset and size) in the game as shipped;
//! 2. replacing a media file with its own bytes changes no byte;
//! 3. replacing it with a new sound keeps every source consistent, and the new media decodes; replacing it the way the game takes it
//!    (`replace_audio`) redirects every source to a new loose file and touches no data bank; on Three Kingdoms, a loose file replaced in
//!    its place: the sources of its language alone are changed, and only in what they say of the file;
//! 4. adding a variation to a random container (its media a new loose file), then removing it, gives the banks back byte for byte;
//! 5. a property set on the container reads back.
//!
//!   audio_edit_check <game folder> [mod pack...]

use std::collections::BTreeSet;
use std::path::PathBuf;

use wce_audio::decode::{Pcm, decode_wem};
use wce_audio::edit::EditSet;
use wce_audio::encode::{DEFAULT_QUALITY, encode_wem};
use wce_audio::library::SoundLibrary;
use wce_audio::references::{self, Reference, ReferenceIndex};
use wce_audio_format::amb::Ambience;
use wce_audio_format::bank::Bank;
use wce_audio_format::event_data::EventData;
use wce_audio_format::fnv;
use wce_audio_format::hirc::{self, Object, Source};
use wce_audio_format::triggers::Triggers;
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

/// In-bank sources whose offset or size does not match their media bank.
fn inconsistent(lib: &SoundLibrary, edits: &EditSet) -> Vec<String> {
    let mut bad = vec![];
    for b in 0..lib.banks.len() {
        for o in edits.bank(lib, b).objects() {
            let Some(Ok(object)) = hirc::parse(lib.banks[b].version, o.kind, &o.body) else { continue };
            let sources = match &object {
                Object::Sound(s) => vec![s.source.clone()],
                Object::MusicTrack(t) => t.sources.clone(),
                _ => continue,
            };
            for s in sources.iter().filter(|s| s.stream_type == 0) {
                // From bank version 125 on a source has no file ID or offset (the media is found by ID): only its size to check, on the
                // game whose edits keep it (Three Kingdoms).
                if s.file_id.is_none() {
                    let mut held = (0..lib.banks.len())
                        .flat_map(|m| edits.bank(lib, m).media_index().iter().filter(|e| e.id == s.source_id).map(|e| e.size))
                        .peekable();
                    if s.layout == hirc::Layout::V129 && held.peek().is_some() && !held.any(|size| size == s.in_memory_size) {
                        bad.push(format!("{}: object {} source {}", lib.banks[b].name, o.id, s.source_id));
                    }
                    continue;
                }
                // The source's media bank: the bank with its file ID that holds the media.
                let ok = (0..lib.banks.len()).any(|m| {
                    let bank = edits.bank(lib, m);
                    bank.header().is_some_and(|h| Some(h.bank_id) == s.file_id)
                        && bank.media_index().iter().any(|e| {
                            e.id == s.source_id
                                && s.in_memory_size == e.size
                                && s.file_offset == bank.data_position().map(|d| d as u32 + e.offset)
                        })
                });
                let held = (0..lib.banks.len()).any(|m| edits.bank(lib, m).media(s.source_id).is_some());
                if !ok && held {
                    bad.push(format!("{}: object {} source {}", lib.banks[b].name, o.id, s.source_id));
                }
            }
        }
    }
    bad
}

fn tone(seconds: f32) -> Pcm {
    let rate = 28_000;
    let samples =
        (0..(rate as f32 * seconds) as usize).map(|n| 0.3 * (std::f32::consts::TAU * 523.0 * n as f32 / rate as f32).sin()).collect();
    Pcm { channels: 1, sample_rate: rate, samples }
}

/// A sound's or a music track's sources.
fn sources(object: &mut Object) -> Vec<&mut Source> {
    match object {
        Object::Sound(s) => vec![&mut s.source],
        Object::MusicTrack(t) => t.sources.iter_mut().collect(),
        _ => vec![],
    }
}

/// Three Kingdoms' loose files replaced in their place: a shared sound loaded whole, one prefetched, a music track, a voice whose ID
/// two languages use, and a voice in every language.
fn replaced_in_place(lib: &SoundLibrary, vfs: &Vfs, wem: &[u8]) -> bool {
    // What uses a media ID: the kinds of the objects, the stream types, the languages (none: a shared sound).
    #[derive(Default)]
    struct Uses {
        kinds: BTreeSet<u8>,
        types: BTreeSet<u8>,
        languages: BTreeSet<String>,
        a_sound: u32,
    }
    let mut uses: std::collections::BTreeMap<u32, Uses> = std::collections::BTreeMap::new();
    let mut sound_languages: std::collections::BTreeMap<u32, BTreeSet<String>> = std::collections::BTreeMap::new();
    for (b, entry) in lib.banks.iter().enumerate() {
        for (o, object) in entry.bank.objects().iter().zip(&entry.typed) {
            let Some(mut object) = object.clone().filter(|_| matches!(o.kind, 2 | 11)) else { continue };
            for s in sources(&mut object).into_iter().filter(|s| s.plugin_id == 0x40001) {
                let language = if s.source_bits & 1 != 0 { lib.language_of(b).to_owned() } else { String::new() };
                if o.kind == 2 && !language.is_empty() && lib.language_of(b) != lib.language {
                    sound_languages.entry(o.id).or_default().insert(language.clone());
                }
                let u = uses.entry(s.source_id).or_default();
                u.kinds.insert(o.kind);
                u.types.insert(s.stream_type);
                u.languages.insert(language);
                if o.kind == 2 && lib.language_of(b) == lib.language {
                    u.a_sound = o.id;
                }
            }
        }
    }
    let loose = |id: u32| !lib.has_media(id) && vfs.exists(&lib.wem_path(id));
    let shared = |u: &Uses| u.languages.iter().all(String::is_empty);
    let pick = |want: &dyn Fn(u32, &Uses) -> bool| uses.iter().find(|(id, u)| u.a_sound != 0 && want(**id, u)).map(|(id, _)| *id);
    let several = |u: &Uses| u.languages.len() > 1 && u.languages.contains(&lib.language) && u.types == BTreeSet::from([2]);
    let cases = [
        ("a sound loaded whole", pick(&|id, u| u.types == BTreeSet::from([0]) && shared(u) && loose(id)), false),
        ("a prefetched sound", pick(&|id, u| u.types == BTreeSet::from([2]) && shared(u) && loose(id)), false),
        (
            "a music track",
            uses.iter().find(|(id, u)| u.kinds.contains(&11) && u.types.contains(&2) && loose(**id)).map(|(id, _)| *id),
            false,
        ),
        ("a voice's ID in two languages", pick(&|_, u| several(u)), false),
        ("a voice in every language", pick(&|_, u| u.types == BTreeSet::from([2]) && sound_languages.contains_key(&u.a_sound)), true),
    ];
    let mut ok = true;
    for (what, media, every_language) in cases {
        let Some(media) = media else {
            println!("3c. {what}: none found");
            ok = false;
            continue;
        };
        let mut edits = EditSet::default();
        let replaced: BTreeSet<(String, u32)> = if every_language {
            let replaced = edits.replace_sound(lib, vfs, uses[&media].a_sound, wem, true).expect("replace_sound");
            replaced.into_iter().map(|r| (r.language.unwrap_or_default(), r.now)).collect()
        } else {
            assert_eq!(edits.replace_audio(lib, vfs, media, wem).expect("replace_audio"), media);
            BTreeSet::from([(if shared(&uses[&media]) { String::new() } else { lib.language.clone() }, media)])
        };
        // The files: one per language, at the path the game looks at first.
        let paths: BTreeSet<String> = replaced
            .iter()
            .map(|(language, id)| if language.is_empty() { lib.wem_path(*id) } else { format!("audio/wwise/{language}/{id}.wem") })
            .collect();
        let files_right = edits.loose.keys().cloned().collect::<BTreeSet<_>>() == paths
            && edits.loose.values().all(|w| decode_wem(w).is_ok_and(|p| p.frames() == decode_wem(wem).map_or(0, |p| p.frames())));
        // Every object of every bank, read back from the bytes written: those that play a replaced file say what the banks load of
        // it, and nothing else of them changed; every other object is as it was.
        let (mut users, mut wrong) = (0, 0);
        for (b, entry) in lib.banks.iter().enumerate() {
            let Some(edited) = edits.banks.get(&b) else {
                wrong += entry
                    .typed
                    .iter()
                    .flatten()
                    .cloned()
                    .filter_map(|mut o| {
                        let plays = sources(&mut o).iter().any(|s| {
                            let language = if s.source_bits & 1 != 0 { lib.language_of(b) } else { "" };
                            s.stream_type != 1 && replaced.contains(&(language.to_owned(), s.source_id))
                        });
                        plays.then_some(())
                    })
                    .count();
                continue;
            };
            let edited = Bank::read(&edited.write()).expect("the edited bank reads");
            wrong += usize::from(edited.objects().len() != entry.bank.objects().len());
            for (now, before) in edited.objects().iter().zip(entry.bank.objects()) {
                let parse =
                    |body: &[u8]| matches!(before.kind, 2 | 11).then(|| hirc::parse(entry.version, before.kind, body)?.ok()).flatten();
                let mut expected = before.clone();
                if let Some(mut object) = parse(&before.body) {
                    let mut plays = false;
                    for s in sources(&mut object) {
                        let language = if s.source_bits & 1 != 0 { lib.language_of(b) } else { "" };
                        if replaced.contains(&(language.to_owned(), s.source_id)) {
                            (s.stream_type, s.in_memory_size) = if s.stream_type == 0 { (0, wem.len() as u32) } else { (1, 0) };
                            plays = true;
                        }
                    }
                    if plays {
                        users += 1;
                        expected.body = object.write();
                    }
                }
                wrong += usize::from(*now != expected);
            }
        }
        let banks: Vec<String> = edits.banks.keys().map(|b| lib.banks[*b].label()).collect();
        println!(
            "3c. {what}, #{media}: {} ({users} sources in {}); files right: {files_right}, objects wrong: {wrong}",
            paths.into_iter().collect::<Vec<_>>().join(", "),
            banks.join(", ")
        );
        ok &= files_right && wrong == 0 && users > 0 && (!every_language || replaced.len() > 1);
    }
    ok
}

fn same_as_game(lib: &SoundLibrary, edits: &EditSet) -> bool {
    edits.banks.iter().all(|(b, bank)| bank.write() == lib.banks[*b].bank.write())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(game) = args.next() else {
        eprintln!("audio_edit_check <game folder> [mod pack...]");
        std::process::exit(2);
    };
    let mut config = Config::new(PathBuf::from(game), GameProfile::from_env().clone());
    config.mod_packs = Some(args.collect());
    let vfs = Vfs::mount(&config).expect("the game's packs");
    let lib = SoundLibrary::load(&vfs);
    let mut failures = vec![];

    // 1. The game as shipped.
    let shipped = inconsistent(&lib, &EditSet::default());
    println!("1. in-bank sources not pointing at their media, as shipped: {}", shipped.len());
    shipped.iter().take(5).for_each(|s| println!("   {s}"));
    if !shipped.is_empty() {
        failures.push("sources inconsistent as shipped");
    }

    // A sound held in a media bank, and a random container of in-bank sounds.
    let mut target = None;
    let mut container = None;
    for entry in &lib.banks {
        for (i, o) in entry.bank.objects().iter().enumerate() {
            match &entry.typed[i] {
                Some(Object::Sound(s)) if s.source.stream_type == 0 && target.is_none() && lib.has_media(s.source.source_id) => {
                    target = Some(s.source.source_id);
                }
                Some(Object::RandomSequence(r)) if container.is_none() && r.children.len() >= 2 && !r.playlist.is_empty() => {
                    let in_bank = r
                        .children
                        .iter()
                        .all(|c| matches!(lib.object(*c), Some((_, _, Some(Object::Sound(s)))) if s.source.stream_type == 0));
                    if in_bank {
                        container = Some(o.id);
                    }
                }
                _ => {}
            }
        }
    }
    let (Some(media), Some(container)) = (target, container) else {
        println!("no in-bank sound or random container found");
        std::process::exit(1);
    };

    // 2. Replace with the same bytes.
    let holder = (0..lib.banks.len()).find(|&b| lib.banks[b].bank.media(media).is_some()).expect("held");
    let own = lib.banks[holder].bank.media(media).expect("held").to_vec();
    let mut edits = EditSet::default();
    edits.replace_media(&lib, &vfs, media, &own).expect("replace");
    let unchanged = same_as_game(&lib, &edits);
    println!("2. media #{media} in {} replaced by itself: banks unchanged: {unchanged}", lib.banks[holder].name);
    if !unchanged {
        failures.push("a replace by the same bytes changed bytes");
    }

    // 3. Replace with a new sound.
    let wem = encode_wem(&tone(1.3), DEFAULT_QUALITY).expect("encode");
    let mut edits = EditSet::default();
    edits.replace_media(&lib, &vfs, media, &wem).expect("replace");
    let bad = inconsistent(&lib, &edits);
    let decoded = decode_wem(edits.bank(&lib, holder).media(media).expect("held")).map(|p| p.frames());
    let rereads = edits.banks.values().all(|b| Bank::read(&b.write()).is_ok_and(|r| r == *b));
    println!(
        "3. replaced by a new sound: {} banks edited, inconsistent sources {}, decodes to {decoded:?} frames, re-reads: {rereads}",
        edits.banks.len(),
        bad.len()
    );
    if !bad.is_empty() || decoded.is_err() || !rereads {
        failures.push("a replace broke the banks");
    }

    // 3b. Replace the way the game takes it: the sources redirected to a new loose file, no data bank touched.
    let mut edits = EditSet::default();
    let new_id = edits.replace_audio(&lib, &vfs, media, &wem).expect("replace_audio");
    let data_banks_touched = edits.banks.keys().filter(|b| !lib.banks[**b].bank.media_index().is_empty()).count();
    let users_left = (0..lib.banks.len())
        .flat_map(|b| edits.bank(&lib, b).objects().iter().map(move |o| (b, o)))
        .filter(|(b, o)| matches!(hirc::parse(lib.banks[*b].version, o.kind, &o.body), Some(Ok(Object::Sound(s))) if s.source.source_id == media))
        .count();
    let loose_ok = edits.loose.get(&lib.wem_path(new_id)).is_some_and(|w| decode_wem(w).is_ok());
    println!(
        "3b. redirected to #{new_id}: {} banks edited, {data_banks_touched} data banks touched, {users_left} sounds still on #{media}, loose file decodes: {loose_ok}",
        edits.banks.len()
    );
    // Attila takes no edited data bank from a mod pack; a Three Kingdoms bank holds its objects and their media together, so there the
    // redirect may touch one.
    let data_banks_touched = if lib.three_kingdoms() { 0 } else { data_banks_touched };
    if data_banks_touched != 0 || users_left != 0 || !loose_ok || !inconsistent(&lib, &edits).is_empty() {
        failures.push("replace_audio");
    }

    if lib.three_kingdoms() && !replaced_in_place(&lib, &vfs, &wem) {
        failures.push("a loose file replaced in its place");
    }

    // 4. Add a variation, then remove it.
    let mut edits = EditSet::default();
    let added = edits.add_variation(&lib, container, &wem).expect("add");
    let children = match edits.object(&lib, container) {
        Some(Object::RandomSequence(r)) => r.children.len(),
        _ => 0,
    };
    let bad = inconsistent(&lib, &edits);
    let new_media = match edits.object(&lib, added) {
        Some(Object::Sound(s)) => s.source.source_id,
        _ => 0,
    };
    let plays = edits.loose.get(&lib.wem_path(new_media)).is_some_and(|w| decode_wem(w).is_ok());
    println!(
        "4. variation {added} added to container {container}: {children} children, inconsistent sources {}, its media decodes: {plays}",
        bad.len()
    );
    edits.remove_variation(&lib, container, added).expect("remove");
    let back = same_as_game(&lib, &edits);
    println!("   removed again: banks as the game's: {back}");
    if !bad.is_empty() || !plays || !back {
        failures.push("add/remove a variation");
    }

    // 5. A property.
    let mut edits = EditSet::default();
    edits.set_property(&lib, container, 0, Some(-3.0)).expect("set");
    let volume = edits.object(&lib, container).and_then(|o| o.node().and_then(|n| n.props.iter().find(|(p, _)| *p == 0).map(|(_, v)| *v)));
    println!("5. container volume set to -3 dB, reads back {volume:?}");
    if volume != Some(-3.0) {
        failures.push("set property");
    }
    // An action's delay.
    let play = lib.banks.iter().flat_map(|b| b.bank.objects().iter().zip(&b.typed)).find_map(|(o, t)| match t {
        Some(Object::Action(a)) if a.action_type >> 8 == 0x04 => Some(o.id),
        _ => None,
    });
    // The delay's property and unit by the bank's layout (seconds, or integer milliseconds from bank version 125 on).
    let delayed = play.is_some_and(|id| {
        let (delay, _, ms) = lib.layout_of(id).expect("a typed bank").action_time_props();
        let value = if ms { f32::from_bits(250) } else { 0.25 };
        edits.set_action_property(&lib, id, delay, Some(value)).is_ok()
            && matches!(edits.object(&lib, id), Some(Object::Action(a))
                if a.parts().is_some_and(|p| p.props.iter().any(|(k, v)| *k == delay && v.to_bits() == value.to_bits())))
    });
    println!("   a Play action's delay set to 0.25 s: reads back {delayed}");
    if !delayed {
        failures.push("action delay");
    }
    // Mode, shuffle, repeat avoidance and a child's weight.
    let first = match edits.object(&lib, container) {
        Some(Object::RandomSequence(r)) => r.children[0],
        _ => 0,
    };
    edits.set_container(&lib, container, 1, 1, 1, Some((first, 25_000))).expect("set container");
    let set = match edits.object(&lib, container) {
        Some(Object::RandomSequence(r)) => {
            r.mode == 1 && r.random_mode == 1 && r.avoid_repeat_count == 1 && r.playlist.iter().any(|(c, w)| *c == first && *w == 25_000)
        }
        _ => false,
    };
    println!("   container set to random, shuffle, avoid 1, first child's weight 25 %: reads back {set}");
    if !set {
        failures.push("set container");
    }

    // 6. References.
    let t = std::time::Instant::now();
    let index = ReferenceIndex::build(&vfs, &lib);
    println!("6. references (index built in {:.1} s):", t.elapsed().as_secs_f64());
    // The event_data.dat case: the game's first listed event (Attila's Battle_Order_VO_Mute is not in the later games').
    let listed = vfs
        .read(&format!("{}event_data.dat", lib.folder.unwrap_or("audio/")))
        .ok()
        .and_then(|b| EventData::read(&b).ok())
        .and_then(|d| d.events.first().map(|(n, _)| n.clone()))
        .unwrap_or_default();
    let mut expect = vec![
        ("grp_gw_generic_button_small", "UI layout"),
        ("battle_bird_wing_flaps", "sound_animation_triggers.csv"),
        ("campaign_spot_ambience_coastal_waves_cliff", "campaign ambience"),
        (listed.as_str(), "event_data.dat"),
        ("projectile_fire_arrow", "DB audio_projectiles"),
        ("battle_footstep_walk_01", "animations (.snd.meta)"),
    ];
    // Three Kingdoms has none of Attila's other names (audio_links_check has its own).
    if lib.three_kingdoms() {
        expect.retain(|(_, want)| *want == "event_data.dat");
    }
    for (name, want) in expect {
        let refs = references::find(&lib, &EditSet::default(), &index, fnv::id(name));
        let found = refs.iter().any(|r| r.describe(&lib).contains(want));
        println!("   {name}: {} references, {want}: {found}", refs.len());
        if !found {
            failures.push("references");
        }
    }
    let refs = references::find(&lib, &EditSet::default(), &index, container);
    println!("   container {container}: {:?}", refs.iter().map(|r| r.describe(&lib)).collect::<Vec<_>>());
    if !refs.iter().any(|r| matches!(r, Reference::Object { how: "child of", .. })) {
        failures.push("references of a container");
    }

    // 7. Delete the container with its sounds.
    let mut edits = EditSet::default();
    let deleted = edits.delete_object(&lib, container).expect("delete");
    let dangling = (0..lib.banks.len())
        .flat_map(|b| edits.bank(&lib, b).objects().iter().map(move |o| (b, o)))
        .filter(|(b, o)| {
            deleted.contains(&o.id)
                || hirc::parse(lib.banks[*b].version, o.kind, &o.body)
                    .and_then(|r| r.ok())
                    .is_some_and(|object| object.children().iter().any(|c| deleted.contains(c)))
        })
        .count();
    let rereads = edits.banks.values().all(|b| Bank::read(&b.write()).is_ok_and(|r| r == *b));
    println!("7. container deleted: {} objects gone, {dangling} still named or present, re-reads: {rereads}", deleted.len());
    if dangling != 0 || !rereads || deleted.len() < 2 {
        failures.push("delete");
    }

    // 8. A new event playing the container, wired to a new trigger row and an ambience emitter.
    let mut edits = EditSet::default();
    let bank = lib.banks_of(container)[0];
    let event = edits.new_event(&lib, bank, "wce_test_event", container).expect("new event");
    let plays = match edits.object(&lib, event) {
        Some(Object::Event(e)) => matches!(edits.object(&lib, e.actions[0]), Some(Object::Action(a)) if a.target_id == container),
        _ => false,
    };
    // Three Kingdoms has neither the trigger table nor campaign ambience files: the event alone.
    if vfs.read("audio/sound_animation_triggers.csv").is_err() {
        println!("8. new event {event} plays the container: {plays} (no sound_animation_triggers.csv / .amb in this game)");
        if !plays {
            failures.push("new event");
        }
        finish(&failures);
        return;
    }
    let rows_before = vfs.read("audio/sound_animation_triggers.csv").ok().and_then(|b| Triggers::read(&b).ok()).map_or(0, |t| t.rows.len());
    let row = edits.add_trigger(&vfs, "wce_test_trigger", "wce_test_event", "", 84).expect("trigger");
    let csv = Triggers::read(&edits.loose["audio/sound_animation_triggers.csv"]).expect("csv");
    let amb_path = vfs.list("audio/", ".amb").into_iter().next().expect("an amb");
    edits.add_emitter(&vfs, amb_path, event, vec![[10.0, 0.0, 10.0], [20.0, 0.0, 10.0]]).expect("emitter");
    let amb = Ambience::read(&edits.loose[amb_path]).expect("amb");
    let ok = plays
        && row == rows_before
        && csv.rows.len() == rows_before + 1
        && csv.get(row, "sound_event_name_battle") == Some("wce_test_event")
        && amb.emitters.last().is_some_and(|e| e.event_id == event);
    println!(
        "8. new event {event} plays the container: {plays}; trigger row {row} of {}; {} emitter added: {ok}",
        csv.rows.len(),
        amb_path
    );
    if !ok {
        failures.push("new event and wiring");
    }

    finish(&failures);
}

fn finish(failures: &[&str]) {
    for f in failures {
        println!("FAILED: {f}");
    }
    std::process::exit(if failures.is_empty() { 0 } else { 1 });
}
