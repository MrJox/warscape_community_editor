//! A project as a mod pack: what goes along, what is named, and what the pack has in it.

use std::collections::BTreeSet;

use wce_import::pack::{Check, Made, add_used, check, items, sources_used, used_by, write};
use wce_import::{Choices, Project, import, look};
use wce_vfs::{Config, GameProfile, Vfs, mod_pack};

struct Bench {
    dir: tempfile::TempDir,
    project: Project,
}

impl Bench {
    /// A project beside a game of two packs: the game's and a mod's.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("game/data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("manifest.txt"), "data.pack\t1\r\n").unwrap();
        let game = [("rigidmodels/rock/tex/rock.dds", "rock"), ("ui/skins/a.png", "a"), ("rigidmodels/rock/tex/broken.dds", "x")];
        let theirs = [
            ("rigidmodels/tree/tree.rigid_model_v2", "\0rigidmodels/tree/tex/bark.dds\0rigidmodels/tree/tex/gone.dds\0"),
            ("rigidmodels/tree/tex/bark.dds", "bark"),
        ];
        let files = |f: &[(&str, &str)]| f.iter().map(|(p, b)| ((*p).to_owned(), b.as_bytes().to_vec())).collect::<Vec<_>>();
        mod_pack::write_new(&GameProfile::ATTILA, &data.join("data.pack"), &files(&game)).unwrap();
        mod_pack::write_new(&GameProfile::ATTILA, &data.join("theirs.pack"), &files(&theirs)).unwrap();
        let project = Project::new(dir.path().join("project"), &dir.path().join("config"));
        Self { dir, project }
    }

    fn loose(&self, path: &str, bytes: &str) {
        let path = self.project.loose_dir().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Imports a texture; its game file.
    fn import_texture(&self) -> String {
        let source = self.dir.path().join("wall_diffuse.tga");
        let mut tga = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 8, 0, 32, 8];
        tga.extend([9; 8 * 8 * 4]);
        std::fs::write(&source, tga).unwrap();
        let mut out = import(&self.project, look(&self.project, &[source], &Choices::default()), &|_| None, |_, _, _| true).0;
        out.remove(0).written[0].clone()
    }

    fn vfs(&self) -> Vfs {
        let mut config = Config::new(self.dir.path().join("game"), GameProfile::ATTILA);
        config.mod_packs = Some(vec!["theirs.pack".to_owned()]);
        config.overlay_folders = vec![self.project.loose_dir()];
        Vfs::mount(&config).unwrap()
    }

    fn check(&self, ticked: &[&str], made: &Made) -> Check {
        let ticked: BTreeSet<String> = ticked.iter().map(|t| (*t).to_owned()).collect();
        check(&self.project, &self.vfs(), &items(&self.project), &ticked, made, None)
    }
}

const HOUSE: &str = "rigidmodels/house/house.rigid_model_v2";

#[test]
fn what_is_used_is_taken_along_named_or_missed() {
    let b = Bench::new();
    let names = "\0rigidmodels/house/tex/wall.dds\0rigidmodels/rock/tex/rock.dds\0rigidmodels/tree/tree.rigid_model_v2\0\
                 rigidmodels/house/tex/none.dds\0rigidmodels/house/tex/test_mask.dds\0a/b.c\0";
    b.loose(HOUSE, names);
    b.loose("rigidmodels/house/tex/wall.dds", "wall");
    b.loose("weather/other.environment", "not asked for");
    let c = b.check(&[HOUSE], &Made::default());
    assert_eq!(c.files.keys().collect::<Vec<_>>(), [HOUSE, "rigidmodels/house/tex/wall.dds"]);
    assert_eq!(c.taken.values().collect::<Vec<_>>(), [HOUSE]);

    // The mod's model and what it uses of its own; what the mod itself lacks is its makers' matter.
    let theirs: Vec<&String> = c.mods["theirs.pack"].keys().collect();
    assert_eq!(theirs, ["rigidmodels/tree/tex/bark.dds", "rigidmodels/tree/tree.rigid_model_v2"]);
    assert_eq!(c.missing.keys().collect::<Vec<_>>(), ["rigidmodels/house/tex/none.dds"], "no stand-in, no random bytes");
    assert!(c.replaces.is_empty() && c.not_read.is_empty());
}

#[test]
fn what_a_tile_places_is_followed() {
    let b = Bench::new();
    b.loose("rigidmodels/buildings/hut/hut.rigid_model_v2", "\0");
    b.loose("db/models_building_tables/mine", "..hut..");
    b.loose("db/models_building_tables/other", "..barn..");
    let places = ["rigidmodels/buildings/hut/hut.rigid_model_v2", "rigidmodels/rock/tex/rock.dds", "vfx/smoke.xml"];
    let made = Made {
        files: vec![("terrain/tiles/battle/a/b/mesh.bin".to_owned(), vec![1])],
        uses: places.iter().map(|p| ((*p).to_owned(), "a tile".to_owned())).collect(),
    };
    let c = b.check(&[], &made);
    assert_eq!(c.files.keys().collect::<Vec<_>>(), ["db/models_building_tables/mine", "rigidmodels/buildings/hut/hut.rigid_model_v2"]);
    assert_eq!(c.missing.keys().collect::<Vec<_>>(), ["vfx/smoke.xml"], "what is placed is told of whatever it is");
}

#[test]
fn the_pack_has_what_the_check_says() {
    let b = Bench::new();
    b.loose("UI/Skins/A.png", "mine");
    b.loose("vfx/smoke.xml", "<smoke/>");
    b.loose("weather/nothing.environment", "");
    b.loose("weather/.hidden/x.environment", "no");
    b.loose("ui/skins/a.png.bak", "no");
    let all = items(&b.project);
    assert_eq!(all.len(), 3, "{all:?}");
    let ids: Vec<&str> = all.iter().map(|i| i.id.as_str()).collect();
    let c = b.check(&ids, &Made::default());
    assert_eq!(c.replaces, ["ui/skins/a.png"]);
    assert_eq!(c.not_read, ["vfx/smoke.xml"]);
    assert_eq!(c.empty, ["weather/nothing.environment"]);

    let made = Made { files: vec![("terrain/Tile.xml".to_owned(), vec![7])], uses: vec![] };
    let pack = b.dir.path().join("out/mine.pack");
    assert_eq!(write(&GameProfile::ATTILA, &pack, &b.project, &c, &made).unwrap(), 3);
    let back = mod_pack::read_files(&GameProfile::ATTILA, &pack, &|_| true).unwrap();
    let back: Vec<(&str, &[u8])> = back.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    assert_eq!(back, [("terrain/Tile.xml", &[7][..]), ("ui/skins/a.png", b"mine"), ("vfx/smoke.xml", b"<smoke/>")]);

    // One place, two files.
    let made = Made { files: vec![("ui/skins/a.png".to_owned(), vec![7])], uses: vec![] };
    assert!(write(&GameProfile::ATTILA, &pack, &b.project, &c, &made).unwrap_err().contains("take one of them out"));
    assert!(write(&GameProfile::ATTILA, &pack, &b.project, &Check::default(), &Made::default()).is_err(), "nothing to write");
}

#[test]
fn an_import_goes_whole_and_says_if_it_is_old() {
    let b = Bench::new();
    let file = b.import_texture();
    let all = items(&b.project);
    assert_eq!((all.len(), &all[0].files), (1, &vec![file.clone()]), "its game file is no item of its own");
    let c = b.check(&[&all[0].id], &Made::default());
    assert!(c.stale.is_empty() && c.files.contains_key(&file));
    std::fs::remove_file(b.project.loose_dir().join(&file)).unwrap();
    let c = b.check(&[&all[0].id], &Made::default());
    assert!(c.files.is_empty() && c.stale.len() == 1 && c.stale[0].2.to_rebuild());
}

#[test]
fn a_tools_own_pack_gets_what_it_uses() {
    let b = Bench::new();
    let texture = b.import_texture();
    b.loose(HOUSE, &format!("\0{texture}\0rigidmodels/house/tex/none.dds\0"));
    b.loose("weather/other.environment", "not used");
    let pack = b.dir.path().join("game/data/theirs.pack");
    let before = mod_pack::read_files(&GameProfile::ATTILA, &pack, &|_| true).unwrap();
    let uses = [HOUSE, "rigidmodels/tree/tex/bark.dds"].map(|p| (p.to_owned(), "a tile".to_owned())).to_vec();
    let c = add_used(&GameProfile::ATTILA, &pack, &b.project, &b.vfs(), &Made { files: vec![], uses: uses.clone() }).unwrap();
    assert!(c.mods.is_empty(), "what the pack itself has is no other mod's");
    assert_eq!(c.missing.keys().collect::<Vec<_>>(), ["rigidmodels/house/tex/none.dds"]);
    let after: BTreeSet<String> = mod_pack::read_files(&GameProfile::ATTILA, &pack, &|_| true).unwrap().into_iter().map(|f| f.0).collect();
    assert!(before.iter().all(|(p, _)| after.contains(p)), "what was in it stays");
    assert_eq!(after.len(), before.len() + 2);
    assert!(after.contains(HOUSE) && after.contains(&texture));

    // For another project: the import as it is here, not its game file, and nothing of what was not imported.
    let sources = sources_used(&b.project, &b.vfs(), uses);
    let names: Vec<String> = sources.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["wall_diffuse.tga", "wall_diffuse.tga.wce_import"]);
    assert!(sources.iter().all(|p| p.starts_with(b.project.raw_dir())));
}

#[test]
fn what_uses_an_import() {
    let b = Bench::new();
    let texture = b.import_texture();
    let name = items(&b.project)[0].id.clone();
    assert!(used_by(&b.project, &[]).is_empty());
    b.loose(HOUSE, &format!("\0{texture}\0"));
    let found = used_by(&b.project, &[(texture, "a tile".to_owned()), ("rigidmodels/rock/tex/rock.dds".to_owned(), "a tile".to_owned())]);
    assert_eq!(found.keys().collect::<Vec<_>>(), [&name]);
    assert_eq!(found[&name].iter().collect::<Vec<_>>(), ["a tile", "house/house.rigid_model_v2"]);
}

#[test]
fn a_units_own_animations_go_together() {
    let b = Bench::new();
    let row = |name: &str| format!("\0\0unit{}\0{name}\0", char::from(name.len() as u8));
    b.loose("db/land_units_tables/!own", &row("wce_unit"));
    b.loose("db/factions_tables/!own", &row("wce_unit_of_others"));
    b.loose(
        "animations/animation_tables/wce_unit.txt",
        "animation_table wce_unit\r\n{\r\n\tfragment\t\twce_unit_a\r\n\tfragment\t\tb\r\n}\r\n",
    );
    b.loose("animations/animation_fragments/wce_unit_a.txt", "STAND\t\tfilename = \"animations/imported/mine.anim\"\t\tx = on, \r\n");
    b.loose("animations/imported/mine.anim", "clip");
    b.loose("animations/imported/other.anim", "clip");
    let all = [
        "animations/animation_fragments/wce_unit_a.txt",
        "animations/animation_tables/wce_unit.txt",
        "animations/imported/mine.anim",
        "db/land_units_tables/!own",
    ];
    for ticked in [all[1], all[3]] {
        let found = b.check(&[ticked], &Made::default());
        assert_eq!(found.files.keys().collect::<Vec<_>>(), all.iter().collect::<Vec<_>>(), "from {ticked}");
    }

    let rows = Made { files: vec![("db/land_units_tables/x".to_owned(), row("wce_unit").into_bytes())], uses: vec![] };
    let found = b.check(&[], &rows);
    assert!(all[..3].iter().all(|f| found.files.contains_key(*f)), "{found:?}");
}
