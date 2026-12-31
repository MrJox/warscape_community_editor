//! The Three Kingdoms BMD gate: every FASTBIN BMD of the mounted game (`*.bmd`, `*bmd_*.bin`) by version and place (tiles, prefabs,
//! buildings): whether rpfm_lib reads it and writes it back byte for byte; then every building folder resolved to its models
//! (`wce_tile_io::bmd3k::building_parts`): how many resolve, how many models are not in the packs.
//!
//!   WCE_GAME_KEY=three_kingdoms cargo run --release -p wce_tile_io --example bmd3k_check -- <3K game folder> [--list N] [--all]
//!
//! Exit code 1 when a version 35 file fails (the other versions are counted, not failed: not read; `--all` lists theirs too).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::{Decodeable, Encodeable};
use wce_tile_io::bmd3k::{IDENTITY, Parts, Source, building_parts};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(game) = args.first() else {
        eprintln!("usage: bmd3k_check <3K game folder> [--list N] [--all]");
        std::process::exit(2);
    };

    let show = args.iter().position(|a| a == "--list").and_then(|i| args.get(i + 1)).and_then(|n| n.parse().ok()).unwrap_or(5usize);
    let vfs = wce_vfs::Vfs::mount(&wce_vfs::Config::new(game.clone(), wce_vfs::GameProfile::from_env().clone())).expect("mount");
    let mut paths: Vec<&String> = vfs
        .files()
        .keys()
        .filter(|p| p.ends_with(".bmd") || (p.ends_with(".bin") && p.rsplit('/').next().is_some_and(|n| n.contains("bmd_"))))
        .collect();
    paths.sort();

    // (place, version) -> (files, identical, failures)
    let mut table: BTreeMap<(&str, u16), (usize, usize, Vec<String>)> = BTreeMap::new();
    for p in &paths {
        let Ok(bytes) = vfs.read(p) else { continue };
        if !bytes.starts_with(b"FASTBIN0") || bytes.len() < 10 {
            continue;
        }

        let version = u16::from_le_bytes([bytes[8], bytes[9]]);
        let place = if p.starts_with("prefabs/") {
            "prefabs"
        } else if p.starts_with("rigidmodels/buildings/") {
            "buildings"
        } else {
            "tiles"
        };
        let row = table.entry((place, version)).or_default();
        row.0 += 1;
        let result = Bmd::decode(&mut Cursor::new(&bytes), &None).map_err(|e| e.to_string()).and_then(|mut b| {
            let mut out = vec![];
            b.encode(&mut out, &None).map_err(|e| e.to_string())?;
            if out == bytes { Ok(()) } else { Err("written back differently".to_owned()) }
        });
        match result {
            Ok(()) => row.1 += 1,
            Err(e) => row.2.push(format!("{p}: {e}")),
        }
    }

    println!("{:<10} {:>7} {:>7} {:>10}", "place", "version", "files", "identical");
    let mut v35_failed = 0;
    for ((place, version), (n, ok, fails)) in &table {
        println!("{place:<10} {version:>7} {n:>7} {ok:>10}");
        if *version == 35 {
            v35_failed += fails.len();
        }

        if *version == 35 || args.iter().any(|a| a == "--all") {
            for f in fails.iter().take(show) {
                println!("  FAIL {f}");
            }
        }
    }

    // Building folders resolved to models.
    let read = |p: &str| vfs.read(p).ok();
    let list = |prefix: &str| vfs.list(prefix, "").into_iter().map(str::to_owned).collect::<Vec<_>>();
    let src = Source { read: &read, list: &list, variant: &[], own: &[] };
    let folders: BTreeSet<String> = vfs
        .files()
        .keys()
        .filter_map(|p| p.strip_prefix("rigidmodels/buildings/").and_then(|r| r.split_once('/')).map(|(k, _)| k.to_owned()))
        .collect();
    let (mut resolved, mut models, mut absent) = (0usize, 0usize, BTreeSet::new());
    let mut unresolved = vec![];
    for key in &folders {
        let mut parts = Parts::default();
        building_parts(&src, key, &IDENTITY, 0, &mut parts);
        if parts.parts.is_empty() {
            unresolved.push(format!("{key}: {}", parts.missing.first().cloned().unwrap_or_default()));
            continue;
        }

        resolved += 1;
        models += parts.parts.len();
        for part in &parts.parts {
            if !vfs.files().contains_key(&part.model) {
                absent.insert(part.model.clone());
            }
        }
    }

    println!(
        "buildings: {} folders, {resolved} resolved to {models} placed models, {} distinct models not in the packs",
        folders.len(),
        absent.len()
    );
    for u in unresolved.iter().take(show) {
        println!("  unresolved {u}");
    }

    for a in absent.iter().take(show) {
        println!("  absent {a}");
    }

    if v35_failed > 0 {
        println!("{v35_failed} version 35 files failed");
        std::process::exit(1);
    }
}
