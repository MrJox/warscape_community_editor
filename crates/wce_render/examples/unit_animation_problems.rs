//! What `unit_animation_check` finds in every animation table the game's units use. A report, not a gate: it exits 0.
//!
//!   cargo run --release -p wce_render --example unit_animation_problems      (the game folder: the settings or WCE_GAME)
//!
//! `WCE_MODS` (packs, comma separated) mounts mods. Also counts the clips that give a hand no pose, by whether they move its fingers
//! themselves: the relaxed hand goes over those.

use std::collections::{BTreeMap, BTreeSet};

use rpfm_lib::schema::Schema;
use wce_formats::anim::Animation;
use wce_formats::anim_meta::Meta;
use wce_formats::anim_tables::parse_fragment;
use wce_foundation::settings::{Settings, rpfm_schema_path};
use wce_render::unit_animation_check::table_problems;
use wce_render::unit_catalog::UnitCatalog;
use wce_vfs::{Config, GameProfile, Vfs, normalize};

fn run() -> Result<(), String> {
    let game = Settings::load_default().game_dir().ok_or("the game folder is not set (in the settings or WCE_GAME)")?;
    let mut config = Config::new(game, GameProfile::from_env().clone());
    config.use_mods = std::env::var("WCE_MODS").is_ok();
    config.mod_packs = std::env::var("WCE_MODS").ok().map(|m| m.split(',').map(str::to_owned).collect());
    let vfs = Vfs::mount(&config).map_err(|e| e.to_string())?;
    let schema = Schema::load(&rpfm_schema_path(vfs.profile()).ok_or("no rpfm schema")?, None).map_err(|e| e.to_string())?;
    let catalog = UnitCatalog::load(&vfs, &schema)?;
    let read = |p: &str| vfs.read(p).ok();

    let men = catalog.land_units.values().map(|l| l.man_animation.as_str());
    let used: BTreeSet<&str> = men.chain(catalog.mounts.values().map(|m| m.animation.as_str())).collect();
    println!("{} tables used by units, {} in the files", used.len(), catalog.tables.len());
    let start = std::time::Instant::now();
    let mut slowest = (0.0f32, "");
    for name in &used {
        let Some(table) = catalog.tables.get(*name) else {
            println!("{name}: no such table");
            continue;
        };
        let one = std::time::Instant::now();
        let problems = table_problems(&read, table);
        slowest = if one.elapsed().as_secs_f32() > slowest.0 { (one.elapsed().as_secs_f32(), name) } else { slowest };
        if !problems.is_empty() {
            let of = catalog.land_units.iter().find(|(_, l)| l.man_animation == *name).map_or("a mount", |(unit, _)| unit);
            println!("{name} ({of}): {}", problems.len());
            for p in &problems {
                println!("    {p}");
            }
        }
    }

    println!("checked in {:.1} s, the slowest {} in {:.2} s", start.elapsed().as_secs_f32(), slowest.1, slowest.0);

    // Hands without a pose, by whether the clip has tracks for that hand's fingers.
    let mut counts: BTreeMap<(&str, bool), BTreeSet<String>> = BTreeMap::new();
    for fragment in used.iter().filter_map(|t| catalog.tables.get(*t)).flat_map(|t| &t.fragments).collect::<BTreeSet<_>>() {
        let Some(f) = read(&format!("animations/animation_fragments/{fragment}.txt")) else { continue };
        let Some(f) = parse_fragment(&String::from_utf8_lossy(&f)) else { continue };
        for e in f.entries.iter().filter(|e| !e.filename.is_empty()) {
            let Some(anim) = read(&normalize(&e.filename)).and_then(|b| Animation::decode(&b, 1)) else { continue };
            let meta = read(&normalize(&e.metadata)).and_then(|b| Meta::decode(&b)).unwrap_or_default();
            for (kind, finger) in [("LHAND_POSE", "bn_lefthandindex"), ("RHAND_POSE", "bn_righthandindex")] {
                let mut fingers = anim.bones.iter().zip(&anim.tracked).filter(|(b, _)| b.starts_with(finger)).peekable();
                if fingers.peek().is_some() && !meta.entries.iter().any(|m| m.kind == kind) {
                    counts.entry((kind, fingers.any(|(_, t)| t.1))).or_default().insert(e.filename.clone());
                }
            }
        }
    }

    for ((kind, tracked), clips) in counts {
        let some: Vec<&String> = clips.iter().take(4).collect();
        println!("no {kind}, fingers {}: {} clips, as {some:?}", if tracked { "in the clip" } else { "not in it" }, clips.len());
    }

    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
