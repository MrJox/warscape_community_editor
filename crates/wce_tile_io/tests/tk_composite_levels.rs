//! A Three Kingdoms composite building (`rigidmodels/buildings/s_building11_nf/`, its piece BMD tagged per building level: set01 at levels
//! 1 and 2, set02 at 3 and 4, set03 at 5) resolved in a variant (`bmd3k::Source::variant`): one level's set only, as the game shows it;
//! with no variant, every set.
//!
//! Needs `WCE_TK_GAME=<Total War THREE KINGDOMS>` (the folder with `data/`); without it the test says so and passes.

use std::path::PathBuf;
use std::sync::Mutex;

use rpfm_lib::files::pack::Pack;
use rpfm_lib::games::supported_games::SupportedGames;
use wce_tile_io::bmd3k::{IDENTITY, Parts, Source, building_parts};

const KEY: &str = "s_building11_nf";

fn sets(parts: &Parts) -> Vec<&'static str> {
    ["3k_set01_", "3k_set02_", "3k_set03_"].into_iter().filter(|s| parts.parts.iter().any(|p| p.model.contains(s))).collect()
}

#[test]
fn a_composite_shows_its_level_set_only() {
    let Some(game) = std::env::var_os("WCE_TK_GAME").map(PathBuf::from) else {
        eprintln!("WCE_TK_GAME is not set: the 3K composite levels test skipped");
        return;
    };

    let games = SupportedGames::default();
    let tk = games.game("three_kingdoms").expect("three_kingdoms");
    let data = game.join("data");
    let pack = Pack::read_and_merge(&[data.join("data.pack"), data.join("models2.pack")], tk, true, false, false).expect("packs");
    let names: Vec<String> = pack.files().keys().cloned().collect();
    let pack = Mutex::new(pack);
    let read = |p: &str| {
        let p = p.to_lowercase();
        let mut pack = pack.lock().ok()?;
        pack.files_mut().get_mut(&p)?.encode(&None, false, false, true).ok()?
    };
    let list = |folder: &str| names.iter().filter(|n| n.starts_with(folder)).cloned().collect::<Vec<_>>();

    let resolve = |variant: &[String]| {
        let src = Source { read: &read, list: &list, variant, own: &[] };
        let mut parts = Parts::default();
        building_parts(&src, KEY, &IDENTITY, 0, &mut parts);
        parts
    };

    let all = resolve(&[]);
    assert_eq!(sets(&all), ["3k_set01_", "3k_set02_", "3k_set03_"], "{KEY}: every set with no variant ({:?})", all.missing);
    for (level, set) in [("building_level_1", "3k_set01_"), ("building_level_3", "3k_set02_"), ("building_level_5", "3k_set03_")] {
        let one = resolve(&[level.to_owned()]);
        assert_eq!(sets(&one), [set], "{KEY} at {level}");
        assert!(one.parts.len() < all.parts.len());
        eprintln!("{level}: {} of {} parts", one.parts.len(), all.parts.len());
    }
}
