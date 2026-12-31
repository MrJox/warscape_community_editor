//! Tests of the foundation. `math_dump` compares the math with the C++ code bit for bit over random inputs.

use wce_foundation::clock::Clock;
use wce_foundation::log::{self, LogLevel};
use wce_foundation::math::*;
use wce_foundation::profile;
use wce_foundation::settings::{Paths, Settings};
use wce_foundation::wce_prof;

#[test]
fn math() {
    let m = translation(Float3::new(1.0, 2.0, 3.0)) * rotation_y(0.5) * scaling(2.0);
    let p = m.transform_point(Float3::new(1.0, 0.0, 0.0));
    let back = inverse(&m).transform_point(p);
    assert!(length(back - Float3::new(1.0, 0.0, 0.0)) < 1e-6);
    assert_eq!(inverse(&Float4x4 { m: [[0.0; 4]; 4] }), Float4x4 { m: [[0.0; 4]; 4] });
    assert_eq!(normalize(Float3::default()), Float3::default());
    assert_eq!(cross(Float3::new(1.0, 0.0, 0.0), Float3::new(0.0, 1.0, 0.0)), Float3::new(0.0, 0.0, 1.0));

    let view = look_at_lh(Float3::new(0.0, 0.0, -10.0), Float3::default(), Float3::new(0.0, 1.0, 0.0));
    assert_eq!(view.transform_point(Float3::default()), Float3::new(0.0, 0.0, 10.0));
    let proj = perspective_lh(1.0, 1.0, 1.0, 100.0);
    assert!((proj.transform_point(Float3::new(0.0, 0.0, 100.0)).z - 1.0).abs() < 1e-6);
    assert_eq!(Float4x4::IDENTITY.data()[5], 1.0);
}

#[test]
fn fixed_clock() {
    let mut clock = Clock::fixed(0.25);
    clock.tick();
    assert_eq!((clock.time(), clock.dt(), clock.frames()), (0.0, 0.0, 1));
    clock.tick();
    clock.tick();
    assert_eq!((clock.time(), clock.dt(), clock.frames()), (0.5, 0.25, 3));
    clock.restart();
    assert_eq!(clock.frames(), 0);
    assert!(Clock::fixed(-1.0).fixed_step() && !Clock::live().fixed_step());
}

#[test]
fn log_ring() {
    let before = log::sequence();
    log::warn("first");
    log::error(String::from("second"));
    assert!(log::sequence() >= before + 2);
    let entries = log::entries();
    assert!(entries.iter().any(|entry| entry.level == LogLevel::Error && entry.text == "second"));
    assert!(log::count(LogLevel::Warning) >= 1);
}

#[test]
fn settings_file() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let mut settings = Settings::load(paths.clone());
    assert_eq!(settings.frame_cap, 60);
    assert_eq!(settings.game_dir(), None);

    settings.game_mut().dir = Some("/games/attila".into());
    settings.game_mut().mod_packs = vec!["a.pack".to_owned(), "b.pack".to_owned()];
    settings.frame_cap = 144;
    settings.set_tool("tile", &ToolSettings { kits: vec!["/kit".to_owned()], show_sea: false });
    settings.save().unwrap();
    assert!(!dir.path().join("settings.toml.tmp").exists());

    let loaded = Settings::load(paths.clone());
    assert_eq!(loaded, settings);
    assert_eq!(loaded.game_dir().as_deref(), Some(std::path::Path::new("/games/attila")));
    assert_eq!(loaded.mod_packs(), ["a.pack", "b.pack"]);
    assert_eq!(loaded.tool::<ToolSettings>("tile"), ToolSettings { kits: vec!["/kit".to_owned()], show_sea: false });
    assert_eq!(loaded.tool::<ToolSettings>("none"), ToolSettings::default());

    // A file that does not read is kept aside and gives the defaults.
    std::fs::write(paths.settings_file(), "frame_cap = \"many\"").unwrap();
    assert_eq!(Settings::load(paths.clone()).frame_cap, 60);
    assert!(dir.path().join("settings.toml.bad").exists());
}

#[test]
fn each_tool_keeps_its_own_camera() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    // A file of before: one camera for every tool, read no more.
    std::fs::write(paths.settings_file(), "[camera]\nground_clearance = 9.0\n").unwrap();
    let mut settings = Settings::load(paths.clone());
    assert!(settings.cameras.is_empty());

    let campaign = wce_foundation::settings::CameraSettings { ground_clearance: 40.0, mode: "total_war".to_owned(), ..Default::default() };
    settings.cameras.insert("terrain".to_owned(), campaign.clone());
    settings.save().unwrap();
    let text = std::fs::read_to_string(paths.settings_file()).unwrap();
    assert!(text.contains("[cameras.terrain]") && !text.contains("[camera]"), "{text}");

    let loaded = Settings::load(paths.clone());
    assert_eq!(loaded.cameras.get("terrain"), Some(&campaign));
    assert_eq!(loaded.cameras.get("unit"), None);
}

#[test]
fn assembly_kits() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str| {
        let kit = dir.path().join(name);
        std::fs::create_dir_all(kit.join("raw_data")).unwrap();
        kit
    };
    let (a, b, battle) = (make("a"), make("b"), make("assembly_kit_battle_tilemap"));
    let campaign = make("assembly_kit_campaign_tilemap");

    // The list, in its order, read and saved again.
    let paths = Paths::in_dir(&dir.path().join("config"));
    std::fs::create_dir_all(paths.config_dir()).unwrap();
    std::fs::write(
        paths.settings_file(),
        format!("[games.attila]\nassembly_kits = [{:?}, {:?}]\n", a.display().to_string(), b.display().to_string()),
    )
    .unwrap();
    let mut settings = Settings::load(paths.clone());
    assert_eq!(settings.assembly_kit_dirs(), [a.clone(), b.clone()]);
    settings.save().unwrap();
    assert_eq!(Settings::load(paths.clone()).assembly_kit_dirs(), [a.clone(), b.clone()]);

    // A kit with no raw_data is skipped; the battle tile map kit brings the campaign one; no kit is listed twice.
    let none = dir.path().join("none");
    settings.game_mut().assembly_kits = vec![none, battle.clone(), b.clone(), b.clone()];
    assert_eq!(settings.assembly_kit_raw_dirs(), [battle.join("raw_data"), campaign.join("raw_data"), b.join("raw_data")]);

    // Nothing listed: the kit in the game folder.
    let game = dir.path().join("game");
    std::fs::create_dir_all(game.join("assembly_kit/raw_data")).unwrap();
    settings.game_mut().assembly_kits.clear();
    assert!(settings.assembly_kit_dirs().is_empty());
    settings.game_mut().dir = Some(game.clone());
    assert_eq!(settings.assembly_kit_dirs(), [game.join("assembly_kit")]);

    // Steam's folder for a kit whose game's is taken; another game's of a longer name is not it.
    let (game, kit) = (dir.path().join("Thrones"), dir.path().join("Thrones 817480"));
    for folder in [game.clone(), kit.join("assembly_kit/raw_data"), dir.path().join("Thrones 2 Gold/assembly_kit/raw_data")] {
        std::fs::create_dir_all(folder).unwrap();
    }
    settings.game_mut().dir = Some(game);
    assert_eq!(settings.assembly_kit_dirs(), [kit.join("assembly_kit")]);
    settings.game_mut().assembly_kits = vec![a.clone()];
    assert_eq!(settings.assembly_kit_dirs(), [a]);
}

#[test]
fn settings_per_game() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());

    // A file from before: the tile tool's recent list shared by both games.
    std::fs::write(
        paths.settings_file(),
        r#"
game = "rome_2"
[games.attila]
dir = "/games/attila"
[games.rome_2]
dir = "/games/rome2"
[tools.tile]
kits = ["/recent"]
show_sea = true
"#,
    )
    .unwrap();
    let mut s = Settings::load(paths.clone());
    s.set_game_fields("tile", &["kits"]);

    assert_eq!(s.tool::<ToolSettings>("tile").kits, ["/recent"]);

    // Writing in Rome 2 keeps the old value for Attila, and the editor's own field stays shared.
    s.set_tool("tile", &ToolSettings { kits: vec!["/rome".to_owned()], show_sea: false });
    assert_eq!(s.tool::<ToolSettings>("tile"), ToolSettings { kits: vec!["/rome".to_owned()], show_sea: false });
    s.game = "attila".to_owned();
    assert_eq!(s.tool::<ToolSettings>("tile"), ToolSettings { kits: vec!["/recent".to_owned()], show_sea: false });
    s.set_tool("tile", &ToolSettings { kits: vec!["/attila".to_owned()], show_sea: true });

    // Saved and read again: each game its own list.
    s.save().unwrap();
    let mut loaded = Settings::load(paths);
    loaded.set_game_fields("tile", &["kits"]);
    assert_eq!(loaded.tool::<ToolSettings>("tile").kits, ["/attila"]);
    loaded.game = "rome_2".to_owned();
    assert_eq!(loaded.tool::<ToolSettings>("tile"), ToolSettings { kits: vec!["/rome".to_owned()], show_sea: true });
    assert!(!loaded.tools["tile"].contains_key("kits"));
}

#[test]
fn game_folders_tell_games_apart() {
    use wce_foundation::game::GameProfile;
    let dir = tempfile::tempdir().unwrap();
    assert!(GameProfile::ROME_2.folder_problem(dir.path()).is_some_and(|p| p.contains("no data folder")));
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::write(dir.path().join("Attila.exe"), b"").unwrap();

    // Attila's folder is not Rome 2's, though its data folder looks the same.
    assert_eq!(GameProfile::ATTILA.folder_problem(dir.path()), None);
    assert!(GameProfile::ROME_2.folder_problem(dir.path()).is_some_and(|p| p.contains("Rome2.exe")));
    assert!(GameProfile::THRONES_OF_BRITANNIA.folder_problem(dir.path()).is_some_and(|p| p.contains("thrones.exe")));
    assert_eq!(GameProfile::by_key("thrones_of_britannia"), Some(&GameProfile::THRONES_OF_BRITANNIA));
    assert!(GameProfile::THREE_KINGDOMS.folder_problem(dir.path()).is_some_and(|p| p.contains("Three_Kingdoms.exe")));
    assert_eq!(GameProfile::by_key("three_kingdoms"), Some(&GameProfile::THREE_KINGDOMS));
    assert!(GameProfile::WARHAMMER_3.folder_problem(dir.path()).is_some_and(|p| p.contains("Warhammer3.exe")));
    assert_eq!(GameProfile::by_key("warhammer_3"), Some(&GameProfile::WARHAMMER_3));
}

#[test]
fn a_game_has_its_own_audio_language() {
    use wce_foundation::game::GameProfile;
    let mut s = Settings::default();
    let three_kingdoms = &GameProfile::THREE_KINGDOMS;
    // None, the one the game speaks, when nothing or a language it has no folder of is set; another game's setting says nothing about it.
    assert_eq!(s.audio_language(three_kingdoms), None);
    s.game_mut().audio_language = "chinese".to_owned();
    assert_eq!((s.audio_language(three_kingdoms), s.audio_language(&GameProfile::ATTILA)), (None, None));
    s.game = "three_kingdoms".to_owned();
    s.game_mut().audio_language = " Chinese".to_owned();
    assert_eq!(s.audio_language(three_kingdoms), Some("chinese"));
    s.game_mut().audio_language = "latin".to_owned();
    assert_eq!(s.audio_language(three_kingdoms), None);
}

#[test]
fn db_schemas_folder() {
    use wce_foundation::game::GameProfile;
    use wce_foundation::settings::rpfm_schema_path_in;
    let dir = tempfile::tempdir().unwrap();
    let schemas = dir.path().join("schemas");
    std::fs::create_dir_all(&schemas).unwrap();
    std::fs::write(schemas.join("schema_tob.ron"), b"").unwrap();

    // The game's file in the folder; a game without its file there falls back to rpfm's own (whatever this machine has).
    if std::env::var_os("WCE_RPFM_SCHEMA").is_none() {
        assert_eq!(rpfm_schema_path_in(&GameProfile::THRONES_OF_BRITANNIA, Some(&schemas)), Some(schemas.join("schema_tob.ron")));
        assert_ne!(rpfm_schema_path_in(&GameProfile::ATTILA, Some(&schemas)), Some(schemas.join("schema_att.ron")));
    }
}

#[test]
fn settings_that_cannot_be_opened_are_not_replaced() {
    // A settings.toml that is there but does not open (a folder here; a file another program holds is the same to the reader): the defaults
    // may not replace it.
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    std::fs::create_dir(paths.settings_file()).unwrap();
    let s = Settings::load(paths.clone());
    assert_eq!(s.frame_cap, 60, "the defaults");
    assert!(s.save().is_err(), "not written over");
    assert!(paths.settings_file().is_dir());

    // Not UTF-8: not settings, kept aside as a file that does not parse is.
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    std::fs::write(paths.settings_file(), b"frame_cap = 30\n\xff\xfe").unwrap();
    let s = Settings::load(paths.clone());
    assert_eq!(s.frame_cap, 60);
    assert!(dir.path().join("settings.toml.bad").exists());
    s.save().unwrap();
}

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ToolSettings {
    kits: Vec<String>,
    show_sea: bool,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self { kits: vec![], show_sea: true }
    }
}

#[test]
fn profile_slots() {
    for _ in 0..3 {
        wce_prof!("test.scope");
        std::hint::black_box(0);
    }

    let slot = profile::slot("test.scope");
    assert_eq!(slot.calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    assert!(profile::report(false, 0.0).contains("test.scope"));
}

#[test]
fn job_pool_order() {
    use std::sync::{Arc, Mutex, mpsc};
    use wce_foundation::jobs::JobPool;

    let pool = JobPool::new(1);
    let order = Arc::new(Mutex::new(vec![]));
    let (release, gate) = mpsc::channel::<()>();

    // The first job holds the only thread while the others queue up.
    pool.post(
        move || {
            let _ = gate.recv();
        },
        0.0,
    );
    while pool.running() == 0 {
        std::thread::yield_now();
    }

    let job = |name: &'static str| {
        let order = order.clone();
        move || order.lock().unwrap().push((name, JobPool::current_priority()))
    };

    let late = pool.post(job("late"), 5.0);
    pool.post(job("first"), 1.0);
    let cancelled = pool.post(job("cancelled"), 0.5);
    pool.post(job("second"), 1.0);
    pool.post(|| panic!("a failing job"), 2.0);
    pool.set_priority(late, 0.1);
    assert!(pool.cancel(cancelled) && !pool.cancel(cancelled));
    assert_eq!(pool.queued(), 4);

    release.send(()).unwrap();
    pool.wait_idle();
    assert_eq!(*order.lock().unwrap(), [("late", 0.1), ("first", 1.0), ("second", 1.0)]);
    assert_eq!(JobPool::current_priority(), 0.0);
}

/// A shut-down pool drops its queued jobs (and what they hold) unrun, waits for the running one up to its timeout, and drops what is
/// posted after.
#[test]
fn job_pool_shutdown() {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;
    use wce_foundation::jobs::JobPool;

    let pool = JobPool::new(1);
    let (release, gate) = mpsc::channel::<()>();
    let (done_tx, done) = mpsc::channel::<&'static str>();
    let tx = done_tx.clone();
    pool.post(
        move || {
            let _ = gate.recv();
            let _ = tx.send("running");
        },
        0.0,
    );
    while pool.running() == 0 {
        std::thread::yield_now();
    }

    // What a queued job holds (a device, in the app).
    let held = Arc::new(());
    let (h, tx) = (held.clone(), done_tx.clone());
    pool.post(
        move || {
            let _keep = h;
            let _ = tx.send("queued");
        },
        1.0,
    );

    assert!(!pool.shutdown(Duration::from_millis(50)), "the running job holds the thread past the timeout");
    assert_eq!(Arc::strong_count(&held), 1, "the queued job was dropped unrun");

    let (h, tx) = (held.clone(), done_tx);
    pool.post(
        move || {
            let _keep = h;
            let _ = tx.send("late");
        },
        0.0,
    );
    assert_eq!(Arc::strong_count(&held), 1, "a job posted after the shutdown is dropped");

    release.send(()).unwrap();
    assert!(pool.shutdown(Duration::from_secs(5)), "the running job finishes");
    assert_eq!(done.recv_timeout(Duration::from_secs(1)), Ok("running"));
    assert!(done.recv_timeout(Duration::from_millis(100)).is_err(), "nothing else ran");
}

#[test]
fn graphics_presets() {
    use wce_foundation::graphics::{ATTILA, THRONES_OF_BRITANNIA, parse_preferences};
    let values = parse_preferences("gfx_shadow_quality 2; # gfx_shadow_quality <int>, Set shadow quality #\ngfx_ssao true;\nnot_gfx 1;\n");
    assert_eq!(values.get("gfx_shadow_quality").map(String::as_str), Some("2"));
    assert_eq!(values.get("gfx_ssao").map(String::as_str), Some("true"));
    assert_eq!(values.len(), 2);

    // The presets' texture quality follows the card's video memory (MB bounds 800, 1600, 2600).
    assert_eq!(ATTILA.texture_quality_for(512 << 20), 0);
    assert_eq!(ATTILA.texture_quality_for(2048 << 20), 2);
    assert_eq!(ATTILA.texture_quality_for(24 << 30), 3);

    // A preset's values are recognised as that preset; ToB's set its own three effects too.
    let high = &THRONES_OF_BRITANNIA.presets[2];
    let values = THRONES_OF_BRITANNIA.preset_values(high, 8 << 30);
    assert_eq!(values.get("gfx_god_rays").map(String::as_str), Some("true"));
    assert_eq!(values.get("gfx_texture_quality").map(String::as_str), Some("3"));
    assert_eq!(THRONES_OF_BRITANNIA.matching_preset(&values, 8 << 30).map(|p| p.name), Some("High"));
    for p in ATTILA.presets.iter().chain(THRONES_OF_BRITANNIA.presets) {
        assert!(p.values.iter().all(|(k, _)| ATTILA.option(k).is_some() || THRONES_OF_BRITANNIA.option(k).is_some()), "{}", p.name);
    }
}

#[test]
fn rome_2_graphics_presets() {
    use wce_foundation::graphics::ROME_2;
    assert_eq!(ROME_2.presets.iter().map(|p| p.name).collect::<Vec<_>>(), ["Low", "Medium", "High", "Very High", "Ultra", "Extreme"]);

    // Its own video memory bounds (600, 800, 1200 MB); Very High sets texture quality 2 whatever the card.
    assert_eq!(ROME_2.texture_quality_for(700 << 20), 1);
    let very_high = ROME_2.preset_values(&ROME_2.presets[3], 8 << 30);
    assert_eq!(very_high.get("gfx_texture_quality").map(String::as_str), Some("2"));
    assert_eq!(very_high.get("gfx_shadow_quality").map(String::as_str), Some("3"));
    assert_eq!(ROME_2.matching_preset(&very_high, 8 << 30).map(|p| p.name), Some("Very High"));
}

#[test]
fn two_editors_saving_keep_each_others_changes() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    Settings::load(paths.clone()).save().unwrap();

    // Both started from the same file; each changes something else and saves, the second after the first.
    let mut a = Settings::load(paths.clone());
    let mut b = Settings::load(paths.clone());
    a.frame_cap = 144;
    a.save().unwrap();
    b.game_mut().dir = Some("/games/attila".into());
    b.save().unwrap();

    let both = Settings::load(paths.clone());
    assert_eq!(both.frame_cap, 144, "the first editor's change is still there");
    assert_eq!(both.game_dir().as_deref(), Some(std::path::Path::new("/games/attila")));

    // Then the first saves again without touching the frame cap: the second's change stays, and its own is still its own.
    a.set_tool("tile", &ToolSettings { kits: vec!["/kit".to_owned()], show_sea: true });
    a.save().unwrap();
    let again = Settings::load(paths);
    assert_eq!(again.game_dir().as_deref(), Some(std::path::Path::new("/games/attila")));
    assert_eq!((again.frame_cap, again.tool::<ToolSettings>("tile").kits), (144, vec!["/kit".to_owned()]));
}

#[test]
fn an_editor_saving_again_after_a_merge_keeps_the_others_changes() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    Settings::load(paths.clone()).save().unwrap();

    let mut a = Settings::load(paths.clone());
    let mut b = Settings::load(paths.clone());
    b.frame_cap = 77;
    b.save().unwrap();

    // The first save merges b's change; the next ones find the file as that merge left it.
    for tool in ["tile", "unit", "weather"] {
        a.last_tool = tool.to_owned();
        a.save().unwrap();
        let both = Settings::load(paths.clone());
        assert_eq!((both.last_tool.as_str(), both.frame_cap), (tool, 77));
    }

    // Nor does b, saving again, undo what a wrote; the last to change a setting has it.
    b.game_mut().dir = Some("/games/attila".into());
    b.save().unwrap();
    a.frame_cap = 144;
    a.save().unwrap();
    b.save().unwrap();
    let both = Settings::load(paths);
    assert_eq!((both.last_tool.as_str(), both.frame_cap), ("weather", 144));
    assert_eq!(both.game_dir().as_deref(), Some(std::path::Path::new("/games/attila")));
}

#[test]
fn export_observes_its_map_and_pack_while_other_projects_and_autosaves_change() {
    use wce_foundation::disk_changes::Changes;
    let root = tempfile::tempdir().unwrap();
    let map = root.path().join("terrain/battles/map");
    std::fs::create_dir_all(&map).unwrap();
    std::fs::write(map.join("native.bin"), b"native").unwrap();
    let pack = root.path().join("terrain_map.pack");
    std::fs::write(&pack, b"pack").unwrap();
    let changes = Changes::default();
    let attempt = changes.begin_export_scoped(root.path(), &["terrain/battles/map", "terrain_map.pack"]).unwrap();
    std::fs::create_dir_all(root.path().join("autosave/session")).unwrap();
    std::fs::write(root.path().join("autosave/session/draft"), b"new draft").unwrap();
    std::fs::create_dir_all(root.path().join("terrain/battles/other")).unwrap();
    std::fs::write(root.path().join("terrain/battles/other/native.bin"), b"another map").unwrap();
    attempt.recheck().unwrap();
    std::fs::write(&pack, b"changed pack").unwrap();
    assert!(attempt.recheck().is_err());
    let attempt = changes.begin_export_scoped(root.path(), &["terrain/battles/map", "terrain_map.pack"]).unwrap();
    std::fs::write(map.join("new native.bin"), b"outside map change").unwrap();
    assert!(attempt.recheck().is_err());
}

#[cfg(unix)]
#[test]
fn folder_observations_skip_dangling_and_directory_links_but_watch_file_links() {
    use wce_foundation::disk_changes::Folder;
    let root = tempfile::tempdir().unwrap();
    let resources = root.path().join("map");
    std::fs::create_dir(&resources).unwrap();
    let file = root.path().join("outside.bin");
    std::fs::write(&file, b"original").unwrap();
    std::os::unix::fs::symlink(&file, resources.join("file.bin")).unwrap();
    std::os::unix::fs::symlink(root.path().join("missing"), resources.join("broken")).unwrap();
    std::os::unix::fs::symlink(&resources, resources.join("cycle")).unwrap();
    let before = Folder::capture(&resources).unwrap();
    assert_eq!(before.files.len(), 1);
    std::fs::write(&file, b"longer outside edit").unwrap();
    assert_ne!(Folder::capture(&resources).unwrap().files, before.files);
}

#[cfg(windows)]
#[test]
fn folder_observations_do_not_descend_into_directory_junctions() {
    use wce_foundation::disk_changes::Folder;
    let root = tempfile::tempdir().unwrap();
    let resources = root.path().join("map");
    let outside = root.path().join("outside");
    std::fs::create_dir(&resources).unwrap();
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("not-a-map-resource.bin"), b"outside").unwrap();
    let link = resources.join("linked-folder");
    let result = std::process::Command::new("cmd.exe").args(["/C", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(Folder::capture(&resources).unwrap().files.is_empty());
    std::fs::remove_dir(&link).unwrap();
    assert_eq!(std::fs::read(outside.join("not-a-map-resource.bin")).unwrap(), b"outside");
}
