//! Converts a kit's unit parts, weapons and shields, and compares them with what BOB made of them.
//!
//!   cargo run --release -p wce_import --example part_check -- <raw_data> --bob <working_data> [--skeletons <folder>] [--show <words>]
//!
//! BOB's files come from `scripts/re/bob_oracle.py run --processor Cs2`. The skeletons are the game's, and those of the folder. Each
//! property is compared on its own, as in `building_check`; `MOST` has how many differed on 2026-12-26, and docs/re/bob_assets.md why.

mod compare;

use std::collections::BTreeMap;
use std::path::PathBuf;

use compare::{Tally, Totals, model, report, walk};
use wce_formats::cas2::Cas2File;
use wce_foundation::settings::Settings;
use wce_import::part::{self, PartSettings};
use wce_import::problem::Level;
use wce_import::rules::Rules;
use wce_import::skeleton::{self, Skeletons};
use wce_import::{Kind, names, scene};
use wce_vfs::{Config, GameProfile, Vfs};

const MOST: &[(&str, usize)] =
    &[("corner: bones and weights", 42), ("corner: normal's bytes", 556), ("made by both, or by neither", 2), ("model: vertices", 1)];

fn main() {
    let (mut raw, mut bob, mut own, mut t) = (vec![], PathBuf::new(), PathBuf::new(), Tally::default());
    let mut to = 0;
    for a in std::env::args().skip(1) {
        match (a.as_str(), to) {
            ("--bob", _) => to = 1,
            ("--skeletons", _) => to = 2,
            ("--show", _) => to = 3,
            (_, 0) => raw.push(PathBuf::from(a)),
            (_, 1) => bob = a.into(),
            (_, 2) => own = a.into(),
            _ => t.show.push(a),
        }
    }

    let game = Settings::load_default().game_dir().expect("the game's folder is in the editor's settings");
    let mut config = Config::new(game, GameProfile::from_env().clone());
    config.use_mods = false;
    let vfs = Vfs::mount(&config).expect("the game's packs");
    let skeletons = Skeletons::new(move || {
        let name = |p: &str| names::split(p.rsplit(['/', '\\']).next().unwrap_or_default()).0.to_ascii_lowercase();
        let mut files = vec![];
        walk(&own, &mut files);
        files.retain(|f| f.extension().is_some_and(|e| e == "anim"));
        let theirs = files.iter().filter_map(|f| Some((name(&f.to_string_lossy()), std::fs::read(f).ok()?)));
        let games = vfs.list(skeleton::FOLDER, ".anim").iter().filter_map(|p| Some((name(p), vfs.read(p).ok()?))).collect::<Vec<_>>();
        theirs.chain(games).collect()
    });

    let mut sources = vec![];
    raw.iter().for_each(|r| walk(r, &mut sources));
    sources.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cs2")));
    sources.sort();
    let mut theirs = vec![];
    walk(&bob, &mut theirs);
    let below = |p: &std::path::Path| names::below(p, "_variantmodels").map(|f| names::join(&names::folder(&f), &file_name(p)));
    let theirs: BTreeMap<String, PathBuf> = theirs.into_iter().filter_map(|p| Some((below(&p)?, p))).collect();

    let (mut seen, mut guessed) = (0, 0);
    let mut totals = Totals::default();
    let mut said: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in &sources {
        let bytes = std::fs::read(path).expect("read");
        let Ok(scene) = Cas2File::parse(&bytes) else { continue };
        let Some(kind @ (Kind::UnitPart | Kind::Prop)) = scene::kind(&scene, path) else { continue };
        let inner = names::below(path, "raw_data").unwrap_or_default();
        let rules = Rules::covering(path).section("RigidModelV2").expect("the kit's rules");
        let folder = rules.target(path).or_else(|| part::kit_target(&inner)).expect("a kit's unit part");
        let stem = names::game_name(names::split(&file_name(path)).0);
        let key =
            names::join(folder.strip_prefix(part::FOLDER).unwrap_or(&folder).trim_start_matches('/'), &format!("{stem}.rigid_model_v2"));
        let settings = PartSettings::of_rules(&rules);
        let mut problems = vec![];
        let skeleton = (kind == Kind::UnitPart).then(|| {
            let found = skeletons.fitting(&part::rig(&scene)).0;
            guessed += usize::from(found.first().is_some_and(|f| f.name == settings.skeleton));
            if found.first().is_none_or(|f| f.name != settings.skeleton) {
                println!("{key}: guessed {:?}, not {}", found.iter().map(|s| &s.name).collect::<Vec<_>>(), settings.skeleton);
            }

            skeletons.find(&settings.skeleton)
        });
        let textures = names::join(&folder, &settings.textures);
        let made = match skeleton {
            Some(None) if !settings.skeleton.is_empty() => {
                println!("{key}: no skeleton {}", settings.skeleton);
                continue;
            }

            s => part::make(&scene, &textures, &settings, s.flatten(), &mut problems),
        };
        for p in problems.iter().filter(|p| p.level != Level::Note || p.text.contains("bones")) {
            said.entry(p.to_string()).or_default().push(key.clone());
        }

        let wrong = problems.iter().any(|p| p.level == Level::Error);
        let theirs = theirs.get(&key).and_then(|p| std::fs::read(p).ok()).filter(|b| b.len() > 200);
        t.note("made by both, or by neither", (made.file.is_some() && !wrong) == theirs.is_some(), &key, || {
            format!("ours {}, BOB's {}", made.file.is_some() && !wrong, theirs.is_some())
        });
        if let (Some(a), Some(b)) = (made.file, theirs) {
            seen += 1;
            model(&mut t, &key, &a, &b, &mut totals);
        }
    }

    println!("{seen} models, {guessed} skeletons guessed");
    let failed = report(&t, &totals, MOST) || seen == 0;
    for (text, of) in &said {
        println!("{:3} x {text} ({})", of.len(), of[0]);
    }

    std::process::exit(i32::from(failed));
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}
