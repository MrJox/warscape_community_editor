//! Tests of the file system that don't need the game: a fake game folder with empty packs, and overlay folders.

use std::fs;
use std::path::Path;

use wce_vfs::{Config, GameProfile, ModPack, ModSource, Vfs, normalize};

/// A game folder with the given files under it, each with some content.
fn game_folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    dir
}

#[test]
fn pack_order_follows_mods_then_extra_vanilla_then_manifest() {
    let game = game_folder(&[
        ("used_mods.txt", "mod \"my_mod.pack\";\r\nmod \"missing.pack\";\r\n  mod \"second_mod.pack\" ;\r\nmodx \"not_a_mod.pack\";\r\n"),
        ("data/manifest.txt", "data.pack\t123\r\nBLOOD.pack\t1\r\nmovies/intro.pack\t2\r\nlocal_en.pack\t3\r\nnotes.txt\t4\r\n"),
        ("data/my_mod.pack", ""),
        ("data/second_mod.pack", ""),
        ("data/not_a_mod.pack", ""),
        ("data/data.pack", ""),
        ("data/blood.pack", ""),
        ("data/local_en.pack", ""),
        ("data/charlemagne.pack", ""),
    ]);

    let order = GameProfile::ATTILA.pack_order(game.path(), true);
    let names = order.packs.iter().map(|pack| (pack.name.as_str(), pack.is_mod)).collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            ("my_mod.pack", true),
            ("second_mod.pack", true),
            ("charlemagne.pack", false),
            ("blood.pack", false),
            ("data.pack", false),
            ("local_en.pack", false),
        ]
    );
    assert_eq!(order.missing_mods, ["missing.pack"]);

    let without_mods = GameProfile::ATTILA.pack_order(game.path(), false);
    assert!(without_mods.packs.iter().all(|pack| !pack.is_mod));
    assert!(without_mods.missing_mods.is_empty());
}

#[test]
fn overlay_folders_go_first_and_paths_are_normalized() {
    let game = game_folder(&[("data/manifest.txt", "")]);
    let high = game_folder(&[("Terrain/Tiles/Tile.TED", "high"), ("only_high.xml", "a")]);
    let low = game_folder(&[("terrain/tiles/tile.ted", "low"), ("only_low.xml", "b")]);

    let mut config = Config::new(game.path(), GameProfile::ATTILA);
    config.overlay_folders = vec![high.path().to_path_buf(), low.path().to_path_buf()];
    let vfs = Vfs::mount(&config).unwrap();

    assert_eq!(vfs.packs().len(), 2);
    assert!(vfs.packs().iter().all(|pack| pack.loose));
    assert_eq!(vfs.owners("TERRAIN/TILES/TILE.TED"), [0, 1]);
    assert_eq!(vfs.read("terrain/tiles/tile.ted").unwrap(), b"high");
    assert_eq!(vfs.read_from(1, "terrain\\tiles\\tile.ted").unwrap(), b"low");
    assert_eq!(vfs.list("only_", ".xml"), ["only_high.xml", "only_low.xml"]);
    assert!(vfs.read("missing.xml").is_err());
    assert!(vfs.read_from(1, "only_high.xml").is_err());
}

#[test]
fn mounting_needs_the_game_folder() {
    assert!(Vfs::mount(&Config::new(Path::new("/does/not/exist"), GameProfile::ATTILA)).is_err());
    assert_eq!(normalize("Data\\Fxc/A.FXC"), "data/fxc/a.fxc");
}

#[test]
fn a_run_of_separators_is_one() {
    // As Three Kingdoms' files name their models.
    assert_eq!(normalize(r"RigidModels\buildings\/3k_Jar/a.rigid_model_v2"), "rigidmodels/buildings/3k_jar/a.rigid_model_v2");
    assert_eq!(normalize(r"a//b\\c"), "a/b/c");
}

/// The first bytes of a pack of a type (`PFHFileType`: 1 release, 2 patch).
fn pack_header(kind: u8) -> String {
    String::from_utf8(vec![b'P', b'F', b'H', b'4', kind, 0, 0, 0]).unwrap()
}

#[test]
fn patch_packs_come_before_the_release_packs() {
    let (release, patch) = (pack_header(1), pack_header(2));
    let game = game_folder(&[
        ("data/data.pack", &release),
        ("data/data_rome2.pack", &patch),
        ("data/tiles.pack", &release),
        ("data/tiles_rome2.pack", &patch),
        ("data/my_mod.pack", &pack_header(3)),
    ]);

    let order = GameProfile::ROME_2.pack_order_with(game.path(), &["my_mod.pack".to_owned()]);
    let names = order.packs.iter().map(|pack| pack.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names, ["my_mod.pack", "data_rome2.pack", "tiles_rome2.pack", "data.pack", "tiles.pack"]);
    assert_eq!(GameProfile::ROME_2.data_mod_packs(game.path()), ["my_mod.pack"]);
}

/// The file names of mod packs.
fn names(packs: &[ModPack]) -> Vec<&str> {
    packs.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn mods_are_found_in_the_workshop_and_the_launchers_folders() {
    // Every game's, by its app id; the other game's items are not its mods.
    for profile in GameProfile::ALL {
        let item = |id: u32| format!("steamapps/workshop/content/{}/{id}", profile.steam_app_id);
        let (one, two, both) = (format!("{}/one.pack", item(111)), format!("{}/Two.pack", item(9)), format!("{}/both.pack", item(9)));
        let library = game_folder(&[
            ("steamapps/common/Game/data/manifest.txt", ""),
            ("steamapps/common/Game/data/both.pack", "data"),
            ("steamapps/common/Game/data/mine.pack", ""),
            ("steamapps/common/Game/tools/out/tool.pack", ""),
            ("steamapps/workshop/content/1/5/other_game.pack", ""),
            (one.as_str(), ""),
            (two.as_str(), ""),
            (both.as_str(), "workshop"),
        ]);
        let game = library.path().join("steamapps/common/Game");
        let workshop = |id: u64| ModSource::Workshop(id, library.path().join(item(id as u32)));
        let available = profile.available_mod_packs(&game);
        assert_eq!(names(&available), ["both.pack", "mine.pack", "one.pack", "Two.pack"]);
        assert_eq!(profile.data_mod_packs(&game), ["both.pack", "mine.pack"]);
        assert_eq!(available[0].source, ModSource::Data(game.join("data")), "the data folder's pack wins");
        assert_eq!((available[2].source.dir(), &available[3].source), (workshop(111).dir(), &workshop(9)));

        // The launcher's list: its folders (absolute or below the game's, with or without a slash at the end) once each, its order.
        let used = format!(
            "add_working_directory \"{}\";\r\nadd_working_directory \"tools/out/\";\r\nadd_working_directory \"{}/\";\r\n\
             add_working_directory \"nowhere\";\r\nmod \"Two.pack\";\r\nmod \"tool.pack\";\r\nmod \"gone.pack\";\r\nmod \"both.pack\";\r\n",
            library.path().join(item(9)).display().to_string().replace('\\', "/"),
            library.path().join(item(9)).display()
        );
        fs::write(game.join(profile.used_mods_file), used).unwrap();
        let sources = profile.mod_sources(&game);
        assert_eq!(sources, [ModSource::Data(game.join("data")), workshop(9), ModSource::Folder(game.join("tools/out/")), workshop(111)]);
        assert_eq!(profile.launcher_mods(&game), ["Two.pack", "tool.pack", "gone.pack", "both.pack"]);

        let order = profile.pack_order(&game, true);
        assert_eq!(order.packs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Two.pack", "tool.pack", "both.pack"]);
        assert_eq!(order.missing_mods, ["gone.pack"]);
        assert_eq!(fs::read(&order.packs[2].path).unwrap(), b"data");
    }
}

#[test]
fn the_games_own_packs_are_no_mods_whatever_the_manifest_says() {
    let kinds =
        [("boot", 0), ("local_fr", 1), ("patch", 2), ("mod", 3), ("movie", 4)].map(|(n, k)| (format!("data/{n}.pack"), pack_header(k)));
    let mut files = kinds.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect::<Vec<_>>();
    files.push(("data/manifest.txt", "data.pack\t1\r\n"));
    let game = game_folder(&files);
    for profile in GameProfile::ALL {
        assert_eq!(profile.data_mod_packs(game.path()), ["mod.pack", "movie.pack"], "{}", profile.key);
        assert_eq!(profile.available_mod_packs(game.path()).iter().map(|p| p.always_loaded).collect::<Vec<_>>(), [false, true]);
    }

    // Nor is a Workshop pack of such a pack's name: the game takes the one in its data folder.
    let library = game_folder(&[
        ("steamapps/common/Game/data/local_fr.pack", pack_header(1).as_str()),
        ("steamapps/workshop/content/779340/5/local_fr.pack", pack_header(3).as_str()),
    ]);
    assert_eq!(GameProfile::THREE_KINGDOMS.available_mod_packs(&library.path().join("steamapps/common/Game")), []);

    // Chosen by name, such a pack is still read.
    let chosen = GameProfile::THREE_KINGDOMS.pack_order_with(game.path(), &["local_fr.pack".to_owned()]);
    assert_eq!(chosen.packs.iter().map(|p| (p.name.as_str(), p.is_mod)).collect::<Vec<_>>(), [("local_fr.pack", true)]);
}

#[test]
fn the_chosen_languages_pack_comes_before_the_english_one() {
    let release = pack_header(1);
    let game = game_folder(&[
        ("data/manifest.txt", "data.pack\t1\r\nlocal_en.pack\t2\r\nmaps.pack\t3\r\n"),
        ("data/data.pack", &release),
        ("data/local_en.pack", &release),
        ("data/local_fr.pack", &release),
        ("data/maps.pack", &release),
    ]);
    let order = |language: &str| {
        let order = GameProfile::THREE_KINGDOMS.pack_order_in(game.path(), &[], language);
        order.packs.into_iter().map(|p| p.name).collect::<Vec<_>>()
    };
    assert_eq!(order("fr"), ["data.pack", "local_fr.pack", "local_en.pack", "maps.pack"]);
    assert_eq!(order("en"), ["data.pack", "local_en.pack", "maps.pack"]);
    assert_eq!(order("pl"), order("en"), "a language that is not installed");

    // A manifest that lists the language keeps its order.
    fs::write(game.path().join("data/manifest.txt"), "local_en.pack\t2\r\ndata.pack\t1\r\nlocal_fr.pack\t3\r\n").unwrap();
    assert_eq!(order("fr"), ["local_en.pack", "data.pack", "local_fr.pack"]);
}

#[test]
fn a_workshop_pack_is_not_written() {
    use wce_vfs::mod_pack;
    let library = game_folder(&[("steamapps/workshop/content/779340/77/theirs.pack", "as downloaded")]);
    let pack = library.path().join("steamapps/workshop/content/779340/77/theirs.pack");
    let files = [("script/a.lua".to_owned(), b"--".to_vec())];
    for profile in GameProfile::ALL {
        let into = mod_pack::write_files(profile, &pack, &[], &files).unwrap_err();
        assert!(into.contains("Workshop item 77") && into.contains("copy it to the data folder first"), "{into}");
        assert!(mod_pack::write_new(profile, &pack, &files).is_err());
        assert!(mod_pack::write_pack(&pack, profile.key, files.to_vec(), vec![]).is_err());
    }

    assert_eq!(fs::read(&pack).unwrap(), b"as downloaded");
}

#[test]
fn an_empty_file_removes_the_file_of_the_packs_below() {
    use rpfm_lib::files::pack::Pack;
    use rpfm_lib::files::{Container, FileType, RFile};
    use rpfm_lib::games::pfh_file_type::PFHFileType;
    use rpfm_lib::games::supported_games::SupportedGames;

    let game = game_folder(&[]);
    let games = SupportedGames::default();
    let info = games.game(GameProfile::ROME_2.key).unwrap();
    let write = |name: &str, kind: PFHFileType, files: &[(&str, &[u8])]| {
        let mut pack = Pack::new_with_name_and_version(name, info.pfh_version_by_file_type(kind));
        pack.set_pfh_file_type(kind);
        for (path, data) in files {
            pack.insert(RFile::new_from_vec(data, FileType::Unknown, 0, path)).unwrap();
        }

        fs::create_dir_all(game.path().join("data")).unwrap();
        pack.save(Some(&game.path().join("data").join(name)), info, &None).unwrap();
    };

    write("data.pack", PFHFileType::Release, &[("fxc/a.fxc", b"old"), ("fxc/b.fxc", b"kept"), ("fxc/c.fxc", b"old")]);
    write("data_rome2.pack", PFHFileType::Patch, &[("fxc/a.fxc", b""), ("fxc/c.fxc", b"new")]);

    let vfs = Vfs::mount(&Config::new(game.path(), GameProfile::ROME_2)).unwrap();
    assert_eq!(vfs.profile().key, "rome_2");
    assert_eq!(vfs.packs().iter().map(|pack| pack.name.as_str()).collect::<Vec<_>>(), ["data_rome2.pack", "data.pack"]);
    assert!(vfs.read("fxc/a.fxc").is_err());
    assert_eq!(vfs.list("fxc/", ".fxc"), ["fxc/b.fxc", "fxc/c.fxc"]);
    assert_eq!(vfs.read("fxc/c.fxc").unwrap(), b"new");
    assert_eq!(vfs.read_from(1, "fxc/a.fxc").unwrap(), b"old");
}

#[test]
fn files_go_into_a_mod_pack_replacing_their_folder() {
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("data/my_tile.pack");
    let game = &GameProfile::ROME_2;
    let file = |p: &str, d: &[u8]| (p.to_owned(), d.to_vec());
    wce_vfs::mod_pack::write_files(
        game,
        &pack,
        &[],
        &[file("terrain/tiles/battle/a/aa/old.markers", b"1"), file("terrain/tiles/battle/b/aa/x", b"2")],
    )
    .unwrap();
    wce_vfs::mod_pack::write_files(game, &pack, &["terrain/tiles/battle/a/aa"], &[file("terrain/tiles/battle/a/aa/new.markers", b"3")])
        .unwrap();

    let mut config = Config::new(dir.path(), game.clone());
    config.mod_packs = Some(vec!["my_tile.pack".to_owned()]);
    let vfs = Vfs::mount(&config).unwrap();
    assert_eq!(vfs.list("terrain/tiles/", ""), ["terrain/tiles/battle/a/aa/new.markers", "terrain/tiles/battle/b/aa/x"]);
    assert!(vfs.packs()[0].is_mod);
}

#[test]
fn a_loose_file_saved_or_deleted_after_the_mount_is_indexed_again() {
    let game = game_folder(&[("data/manifest.txt", "")]);
    let high = game_folder(&[("keep.xml", "k")]);
    let low = game_folder(&[("weather/a.environment", "low")]);

    let mut config = Config::new(game.path(), GameProfile::ATTILA);
    config.overlay_folders = vec![high.path().to_path_buf(), low.path().to_path_buf()];
    let mut vfs = Vfs::mount(&config).unwrap();
    assert_eq!(vfs.owner("weather/a.environment"), Some(1));

    // saved into the higher folder: it wins from now on, the lower one still has it
    fs::create_dir_all(high.path().join("weather")).unwrap();
    fs::write(high.path().join("weather/a.environment"), "high").unwrap();
    fs::write(high.path().join("new.xml"), "n").unwrap();
    assert!(vfs.read("new.xml").is_err());
    let before = vfs.clone();
    vfs.refresh_loose(r"Weather\A.environment");
    vfs.refresh_loose("new.xml");
    assert_eq!(vfs.owners("weather/a.environment"), [0, 1]);
    assert_eq!(vfs.read("weather/a.environment").unwrap(), b"high");
    assert_eq!(vfs.read("new.xml").unwrap(), b"n");
    assert_eq!(vfs.list("", ".xml"), ["keep.xml", "new.xml"]);
    assert_eq!(before.read("weather/a.environment").unwrap(), b"low", "a clone keeps its own index");

    // deleted again: the lower folder's shows, a path nobody has goes
    fs::remove_file(high.path().join("weather/a.environment")).unwrap();
    fs::remove_file(high.path().join("new.xml")).unwrap();
    vfs.refresh_loose("weather/a.environment");
    vfs.refresh_loose("new.xml");
    assert_eq!(vfs.owners("weather/a.environment"), [1]);
    assert_eq!(vfs.read("weather/a.environment").unwrap(), b"low");
    assert!(vfs.owner("new.xml").is_none());
    assert!(vfs.owners("new.xml").is_empty());
}
