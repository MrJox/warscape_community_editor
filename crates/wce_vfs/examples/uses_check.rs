//! How far the asset paths found in the game's files can be trusted (`wce_vfs::uses`): of the paths the release's own files name, how many
//! no pack has, by the kinds of the two files. What this prints often can't be told to a user as missing.
//!
//!   cargo run --release -p wce_vfs --example uses_check -- <game folder> [<beginning of the paths>...]

use std::collections::BTreeMap;

use wce_vfs::uses::{asset_paths, followed};
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(game) = args.next() else {
        eprintln!("uses_check <game folder> [<beginning of the paths>...]");
        std::process::exit(2);
    };
    let mut prefixes: Vec<String> = args.collect();
    if prefixes.is_empty() {
        prefixes =
            ["rigidmodels/", "variantmeshes/", "weather/", "db/models_building_tables/", "terrain/tiles/", "ui/"].map(String::from).into();
    }

    let mut config = Config::new(std::path::PathBuf::from(game), GameProfile::from_env().clone());
    config.mod_packs = Some(vec![]);
    let vfs = Vfs::mount(&config).expect("the game's packs");
    let ending = |p: &str| p.rsplit('/').next().and_then(|n| n.split_once('.')).map_or(String::new(), |(_, e)| e.to_owned());
    for prefix in &prefixes {
        let mut found: BTreeMap<(String, String), (usize, usize, String)> = BTreeMap::new();
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        let mut files = 0;
        for path in vfs.list(prefix, "") {
            if path.ends_with(".dds") || path.ends_with(".anim") || path.ends_with(".tga") || path.ends_with(".png") {
                continue;
            }

            if !followed(path) && !matches!(prefix.as_str(), "db/models_building_tables/" | "terrain/tiles/" | "ui/") {
                continue;
            }

            let Ok(bytes) = vfs.read(path) else { continue };
            files += 1;
            for p in asset_paths(path, &bytes) {
                let e = found.entry((ending(path), ending(&p))).or_default();
                e.0 += 1;
                if vfs.owner(&p).is_none() {
                    if [".dds", ".rigid_model_v2", ".variantmeshdefinition"].iter().any(|x| p.ends_with(x)) {
                        *names.entry(p.rsplit('/').next().unwrap_or_default().to_owned()).or_default() += 1;
                    }

                    e.1 += 1;
                    e.2 = format!("{path}: {p}");
                }
            }
        }

        println!("{prefix}: {files} files");
        for (name, n) in &names {
            if *n >= 25 {
                println!("  missing {n} times: {name}");
            }
        }

        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by_key(|(_, (n, ..))| std::cmp::Reverse(*n));
        for ((from, to), (all, missing, one)) in found.into_iter().take(14) {
            println!("  {from} -> {to}: {all}, missing {missing}   {one}");
        }
    }
}
