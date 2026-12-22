//! Checks the mod packs the editor offers for an installed game: where they are, that none is one of the game's own packs, that the
//! Workshop's are all offered and the smallest from outside the data folder mounts, and that every mod of the launcher's list is found or
//! named as missing. Prints the language of the texts. Exits 1 on a fault.
//!
//!   [WCE_GAME_KEY=<key>] cargo run -p wce_vfs --example mod_list_check -- <game folder, else $WCE_GAME> [--language <xx>]
//!
//! `--language` also mounts the game in that language and in English and compares the units' names.

use std::collections::HashSet;
use std::path::PathBuf;

use wce_foundation::game::pack_type;
use wce_vfs::{Config, GameProfile, ModSource, Vfs, db::loc_texts};

fn mount(game: &GameProfile, dir: &PathBuf, mods: &[String], language: Option<&str>) -> Vfs {
    let mut config = Config::new(dir, game.clone());
    config.mod_packs = Some(mods.to_vec());
    config.language = language.map(str::to_owned);
    Vfs::mount(&config).expect("mount")
}

fn main() {
    let mut language = None;
    let mut dir = std::env::var_os("WCE_GAME").map(PathBuf::from);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--language" {
            language = args.next();
        } else {
            dir = Some(PathBuf::from(arg));
        }
    }

    let game = GameProfile::from_env();
    let dir = dir.expect("no game folder: an argument, or WCE_GAME");
    let mut failed = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok     " } else { "FAILED " });
        failed += usize::from(!ok);
    };

    // ---- the folders, and what is offered from each
    let sources = game.mod_sources(&dir);
    let packs = game.available_mod_packs(&dir);
    let items = sources.iter().filter(|s| matches!(s, ModSource::Workshop(..))).count();
    let from = |workshop: bool| packs.iter().filter(|p| matches!(p.source, ModSource::Workshop(..)) == workshop).count();
    println!("{}: {} folders, {items} of them the Workshop's", game.display_name, sources.len());
    println!("{} mod packs: {} from the Workshop, {} from elsewhere", packs.len(), from(true), from(false));

    // Boot, release and patch packs.
    let own = packs.iter().filter(|p| pack_type(&p.path).is_some_and(|t| t < 3)).map(|p| p.name.as_str()).collect::<Vec<_>>();
    check(own.is_empty(), format!("no pack of the game's own types is offered {own:?}"));
    let release = game.release_pack_names(&dir);
    let both = packs.iter().filter(|p| release.iter().any(|r| r.eq_ignore_ascii_case(&p.name))).count();
    check(both == 0, format!("none of the {} release packs is offered", release.len()));

    // Every pack file of a Workshop folder is offered, or a pack of that name wins over it (one of the game's own is not offered itself).
    let offered = packs.iter().map(|p| p.name.to_ascii_lowercase()).collect::<HashSet<_>>();
    let in_items =
        sources.iter().filter(|s| matches!(s, ModSource::Workshop(..))).flat_map(|s| std::fs::read_dir(s.dir()).unwrap().flatten());
    let names = in_items.map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.to_ascii_lowercase().ends_with(".pack"));
    let names = names.collect::<Vec<_>>();
    let found = |n: &String| offered.contains(&n.to_ascii_lowercase()) || sources[0].dir().join(n).is_file();
    let lost = names.iter().filter(|n| !found(n)).collect::<Vec<_>>();
    let hidden = names.len() - lost.len() - from(true);
    check(
        lost.is_empty(),
        format!("all {} Workshop packs are offered, {hidden} hidden by a pack of the same name elsewhere {lost:?}", names.len()),
    );

    // ---- reading them
    if let Some(pack) =
        packs.iter().filter(|p| p.source.working_dir().is_some()).min_by_key(|p| p.path.metadata().map_or(u64::MAX, |m| m.len()))
    {
        let vfs = mount(game, &dir, std::slice::from_ref(&pack.name), None);
        let first = &vfs.packs()[0];
        check(first.is_mod && first.path == pack.path, format!("{} is mounted from its own folder, before the game's packs", pack.name));
    }

    let listed = game.launcher_mods(&dir);
    let order = game.pack_order(&dir, true);
    let mounted = order.packs.iter().filter(|p| p.is_mod).count();
    println!("the launcher's list: {} mods, {mounted} found, not found: {:?}", listed.len(), order.missing_mods);
    check(mounted + order.missing_mods.len() == listed.len(), "every mod of the launcher's list is found or named as missing".to_owned());

    // ---- the language
    println!("the game's texts are in `{}`", game.text_language(&dir));
    if let Some(language) = language {
        const NAMES: &str = "land_units_onscreen_name_";
        let texts = |l: &str| loc_texts(&mount(game, &dir, &[], Some(l)), &[NAMES]).remove(NAMES).unwrap_or_default();
        let (english, own) = (texts("en"), texts(&language));
        let other = english.iter().filter(|(k, v)| own.get(*k).is_some_and(|o| o != *v)).count();
        check(
            other * 2 > english.len(),
            format!("in `{language}` {other} of the {} units' names differ from the English ones", english.len()),
        );
    }

    if failed > 0 {
        println!("{failed} FAILED");
        std::process::exit(1);
    }
}
