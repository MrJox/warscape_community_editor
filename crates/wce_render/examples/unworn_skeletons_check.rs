//! The definitions no unit wears (characters, animals, horses) on the skeletons they are made for (`UnitModel::stand_as`): what each
//! stands on, counted by skeleton and animation table, and those whose models' skeleton isn't the one they end on. Exits non-zero on one.
//!
//!   cargo run --release -p wce_render --example unworn_skeletons_check -- [text in the paths to list]      (the game folder: the settings or WCE_GAME)

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use rpfm_lib::schema::Schema;
use wce_foundation::settings::{Settings, rpfm_schema_path};
use wce_render::unit_animation::{UnitModel, skeleton_of};
use wce_render::unit_assembly::assemble;
use wce_render::unit_catalog::{UnitCatalog, variant_path};
use wce_vfs::{Config, GameProfile, Vfs, normalize};

fn main() {
    let listed = std::env::args().nth(1);
    let game = Settings::load_default().game_dir().expect("the game folder (in the settings or WCE_GAME)");
    let vfs = Vfs::mount(&Config::new(game, GameProfile::from_env().clone())).expect("the packs");
    let schema = Schema::load(&rpfm_schema_path(vfs.profile()).expect("an rpfm schema"), None).expect("the schema");
    let catalog = UnitCatalog::load(&vfs, &schema).expect("the unit tables");
    let worn: HashSet<String> = (catalog.entries.iter().map(|u| &u.variant))
        .chain(catalog.mounts.values().map(|m| &m.variant))
        .map(|v| normalize(&variant_path(v)))
        .collect();
    let files: Vec<&str> = vfs.list("variantmeshes/", ".variantmeshdefinition").into_iter().filter(|f| !worn.contains(*f)).collect();
    let read = |p: &str| vfs.read(p).ok();

    // A man on foot, as the editor's default soldier is.
    let man = catalog.entries.iter().find(|u| {
        catalog.land_units.get(&u.unit).is_some_and(|l| l.mount.is_empty())
            && UnitModel::load(&read, &catalog, &u.unit, &u.faction, 1).is_ok_and(|m| m.man.set.skeleton == "rome_man_game")
    });
    let man = man.expect("a unit on foot");
    let soldier = UnitModel::load(&read, &catalog, &man.unit, &man.faction, 1).expect("the soldier");

    let (next, counts, wrong) = (AtomicUsize::new(0), Mutex::new(BTreeMap::<String, (usize, String)>::new()), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let Some(&file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Some(parts) = assemble(&read, file, 1) else { continue };
                    let made_for = skeleton_of(&read, &parts);
                    let mut model = soldier.clone();
                    let changed = model.stand_as(&read, &catalog, file);
                    let on = model.man.rig.skeleton.skeleton.to_lowercase();
                    let bound = changed && model.man.set.slots.is_empty();
                    let off = made_for.as_ref().is_some_and(|m| !model.man.rig.carries(&read, m));
                    wrong.fetch_add(usize::from(off), Ordering::Relaxed);
                    let how = if off {
                        " WRONG"
                    } else if bound {
                        " as bound"
                    } else if changed {
                        " with a table"
                    } else {
                        " as the soldier"
                    };
                    let line = format!("{} on {on}{how}", made_for.as_deref().unwrap_or("no skeleton"));
                    if listed.as_ref().is_some_and(|t| file.contains(t.as_str())) {
                        println!("{file}: {line}, plays {:?}", model.man.segments.first().map(|s| &s.clip.files[0]));
                    }

                    let mut counts = counts.lock().expect("the counts");
                    let c = counts.entry(line).or_insert_with(|| (0, file.to_owned()));
                    c.0 += 1;
                }
            });
        }
    });

    for (line, (n, file)) in counts.lock().expect("the counts").iter() {
        println!("{n:5} {line} ({file})");
    }

    let wrong = wrong.load(Ordering::Relaxed);
    println!("{} definitions, {wrong} on another skeleton than their models'", files.len());
    std::process::exit(i32::from(wrong > 0));
}
