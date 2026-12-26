//! Gate of the game's references to sound events (`references::ReferenceIndex`, with `game_links`): builds the index over a game's
//! data and counts the references by kind, with a few of each. Fails when a kind the game has (movies, Lua, DB rows, and on Three
//! Kingdoms advice, the music scripts and engine hooks) finds nothing, when a DB cell is listed twice for an event, or when a DB cell,
//! a script or a layout counts as a use of an object the game cannot name (a bus, a sound).
//!
//!   audio_links_check <game folder>      (`WCE_GAME_KEY` names the game, Attila by default)

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use wce_audio::edit::EditSet;
use wce_audio::library::SoundLibrary;
use wce_audio::references::{Reference, ReferenceIndex, find};
use wce_audio_format::hirc::Object;
use wce_vfs::{Config, GameProfile, Vfs};

fn kind(r: &Reference) -> &'static str {
    match r {
        Reference::Object { .. } => "object",
        Reference::EventData { .. } => "event_data",
        Reference::Trigger { .. } => "trigger",
        Reference::Ambience { .. } => "ambience",
        Reference::UiLayout { .. } => "ui",
        Reference::Db { .. } => "db",
        Reference::Animations { .. } => "animations",
        Reference::Advice { .. } => "advice",
        Reference::Movie { .. } => "movie",
        Reference::Script { .. } => "lua",
        Reference::MusicScript { .. } => "music_script",
        Reference::Engine { .. } => "engine",
    }
}

fn main() {
    let Some(game) = std::env::args().nth(1) else {
        eprintln!("usage: audio_links_check <game folder>");
        std::process::exit(2);
    };
    let profile = GameProfile::from_env();
    let vfs = Vfs::mount(&Config::new(PathBuf::from(game), profile.clone())).expect("the game's packs");
    let lib = SoundLibrary::load(&vfs);
    let t = std::time::Instant::now();
    let index = ReferenceIndex::build(&vfs, &lib);
    println!("index built in {:.1} s", t.elapsed().as_secs_f64());

    let mut by_kind: BTreeMap<&str, (usize, Vec<String>)> = BTreeMap::new();
    for b in &lib.banks {
        for o in b.bank.objects().iter().filter(|o| o.kind == 4) {
            for r in index.game(o.id) {
                let e = by_kind.entry(kind(r)).or_default();
                e.0 += 1;
                if e.1.len() < 3 {
                    e.1.push(format!("{}: {}", lib.names.get(o.id).unwrap_or("?"), r.describe(&lib)));
                }
            }
        }
    }
    for (k, (n, samples)) in &by_kind {
        println!("{k}: {n}");
        for s in samples {
            println!("    {}", s.chars().take(200).collect::<String>());
        }
    }

    let mut failed = false;
    // By every bank: an event's ID can be a sound's in another bank by chance.
    let objects = lib.banks.iter().flat_map(|b| b.bank.objects());
    let events: BTreeSet<u32> = objects.filter(|o| matches!(o.kind, 4 | 15)).map(|o| o.id).collect();
    let (mut seen, mut twice, mut misnamed) = (BTreeSet::new(), vec![], BTreeMap::<(&str, &str), (usize, Vec<String>)>::new());
    for b in &lib.banks {
        for (o, typed) in b.bank.objects().iter().zip(&b.typed) {
            if !seen.insert(o.id) {
                continue;
            }
            let mut cells = BTreeSet::new();
            for r in index.game(o.id) {
                if let Reference::Db { table, key, column } = r
                    && !cells.insert((table.trim_end_matches("_tables"), key, column))
                {
                    twice.push(format!("{}: {}", lib.label(o.id, o.kind), r.describe(&lib)));
                }
                let aux = matches!(typed, Some(Object::Bus(bus)) if bus.aux);
                let named = events.contains(&o.id) || (aux && matches!(r, Reference::Db { .. }));
                if !named && matches!(r, Reference::Db { .. } | Reference::Script { .. } | Reference::UiLayout { .. }) {
                    let e = misnamed.entry((kind(r), lib.kind_label(o.kind))).or_default();
                    e.0 += 1;
                    if e.1.len() < 4 {
                        e.1.push(format!("{}: {}", lib.label(o.id, o.kind), r.describe(&lib)));
                    }
                }
            }
        }
    }
    if !twice.is_empty() {
        println!("FAIL {} DB cells listed twice, e.g. {:?}", twice.len(), &twice[..twice.len().min(3)]);
        failed = true;
    }
    for ((from, object), (n, samples)) in &misnamed {
        println!("FAIL {n} references ({from}) to a {object}, e.g. {samples:?}");
        failed = true;
    }

    // What the Audio Object panel asks for a selected object.
    if let Some(o) = lib.banks.iter().flat_map(|b| b.bank.objects()).find(|o| o.kind == 4) {
        let t = std::time::Instant::now();
        let n = find(&lib, &EditSet::default(), &index, o.id).len();
        println!("the {n} uses of {} found in {:.0} ms", lib.label(o.id, o.kind), t.elapsed().as_secs_f64() * 1000.0);
    }

    let three_kingdoms = profile.key == "three_kingdoms";
    let mut want = vec!["movie", "lua", "db"];
    if three_kingdoms {
        want.extend(["advice", "music_script", "engine"]);
    }
    let missing: Vec<&str> = want.into_iter().filter(|k| !by_kind.contains_key(k)).collect();
    if !missing.is_empty() {
        println!("FAIL no references of {missing:?}");
        failed = true;
    }
    if failed {
        std::process::exit(1);
    }
    println!("OK");
}
