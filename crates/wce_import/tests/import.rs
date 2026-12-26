//! Imports into throw-away projects: what is written, what a second import does, and what is left when something is wrong.

use std::path::{Path, PathBuf};

use wce_formats::dds_decode::dds_decode_mip;
use wce_formats::texture_convert::TextureRole;
use wce_import::look::Side;
use wce_import::{
    Batch, Choices, Kind, Level, Outcome, Project, Purpose, Wanted, delete, delete_leftovers, find, import, leftovers, look, rebuild,
    reimport, state, textures, undo,
};

struct Bench {
    dir: tempfile::TempDir,
    project: Project,
}

/// A TGA of one colour.
fn tga(w: u16, h: u16, bgra: [u8; 4]) -> Vec<u8> {
    let mut out = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend([32, 8]);
    out.extend(bgra.repeat(usize::from(w) * usize::from(h)));
    out
}

const RED: [u8; 4] = [0, 0, 255, 255];
const BLUE: [u8; 4] = [255, 0, 0, 255];

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::new(dir.path().join("project"), &dir.path().join("config"));
        Self { dir, project }
    }

    fn write(&self, path: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn run(&self, batch: Batch) -> Vec<Outcome> {
        assert_eq!(batch.refused, vec![]);
        import(&self.project, batch, &|_| None, |_, _, _| true).0
    }

    fn import(&self, paths: &[&Path], choices: &Choices) -> Vec<Outcome> {
        self.run(look(&self.project, &paths.iter().map(|p| p.to_path_buf()).collect::<Vec<_>>(), choices))
    }

    /// Imports a file that has to work, and returns what was said.
    fn ok(&self, path: &Path) -> Outcome {
        let mut out = self.import(&[path], &Choices::default());
        assert!(out.len() == 1 && out[0].imported(), "{out:?}");
        out.remove(0)
    }

    fn again(&self, word: &str, choices: &Choices) -> Outcome {
        self.run(reimport(&self.project, &find(&self.project, word).unwrap(), choices)).remove(0)
    }

    fn state(&self, word: &str) -> String {
        state(&self.project, &find(&self.project, word).unwrap()).to_string()
    }

    fn loose(&self, path: &str) -> PathBuf {
        self.project.loose_dir().join(path)
    }

    fn raw(&self, path: &str) -> PathBuf {
        self.project.raw_dir().join(path)
    }

    /// The first pixel of a texture of the project.
    fn pixel(&self, path: &str) -> [u8; 4] {
        dds_decode_mip(&std::fs::read(self.loose(path)).unwrap(), 0).unwrap().px[..4].try_into().unwrap()
    }

    /// Every file of the project.
    fn files(&self) -> Vec<String> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
            }
        }

        let root = self.dir.path().join("project");
        let mut out = vec![];
        walk(&root, &mut out);
        let mut out: Vec<String> = out.iter().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect();
        out.sort();
        out
    }
}

fn has(out: &Outcome, level: Level, text: &str) -> bool {
    out.problems.iter().any(|p| p.level == level && p.to_string().contains(text))
}

const WALL: &str = "rigidmodels/buildings/textures/wall_diffuse.dds";
const WALLS: &str = "art/battle/land/models/architecture/imported/textures";

#[test]
fn a_texture_is_imported_again_and_deleted() {
    let b = Bench::new();
    let source = b.write("work/Wall_diffuse.tga", &tga(8, 8, RED));
    let out = b.ok(&source);
    assert_eq!((out.kind, out.written), (Some(Kind::Texture), vec![WALL.to_owned()]));
    assert_eq!(b.pixel(WALL), [255, 0, 0, 255]);
    assert_eq!(
        b.files(),
        [
            format!("assembly_kit/raw_data/{WALLS}/Wall_diffuse.tga"),
            format!("assembly_kit/raw_data/{WALLS}/Wall_diffuse.tga.wce_import"),
            format!("loose/{WALL}"),
        ]
    );
    assert!(
        !std::fs::read_to_string(b.raw(WALLS).join("Wall_diffuse.tga.wce_import")).unwrap().contains("work"),
        "no path of this machine"
    );
    assert_eq!(b.state("wall_diffuse.tga"), "up to date");

    // The artist saves the file again.
    std::fs::write(&source, tga(8, 8, BLUE)).unwrap();
    assert_eq!(b.state(WALL), "source changed: Wall_diffuse.tga");
    let out = b.again(WALL, &Choices::default());
    assert!(out.imported(), "{out:?}");
    assert_eq!((b.pixel(WALL), b.state(WALL).as_str()), ([0, 0, 255, 255], "up to date"));
    assert_eq!(std::fs::read(b.raw(WALLS).join("Wall_diffuse.tga")).unwrap(), tga(8, 8, BLUE));

    let out = delete(&b.project, &find(&b.project, WALL).unwrap(), false);
    assert_eq!((out.deleted, out.problems), (vec![WALL.to_owned()], vec![]));
    assert_eq!(b.files(), [""; 0]);
    assert!(source.is_file(), "the artist's file is theirs");
    assert!(find(&b.project, WALL).is_err());
    assert!(b.project.machine().originals.is_empty());
}

#[test]
fn a_kits_folders_and_rules_say_where_a_texture_goes() {
    let b = Bench::new();
    b.write("kit/raw_data/rules.bob", b"[Texture]\r\n<Files> = ..._diffuse.*\r\nCompressionFormat = dxt5\r\nCompressor = ati\r\n");
    b.write("kit/raw_data/VariantMeshes/rules.bob", b"[+Texture]\r\nTargetPath = VariantMeshes\\_Made\\\r\nMaxSize = 4\r\n");
    let helmet = b.write("kit/raw_data/VariantMeshes/Man/tex/helmet_diffuse.tga", &tga(16, 16, RED));
    let out = b.ok(&helmet);
    assert_eq!(out.written, ["variantmeshes/_made/man/tex/helmet_diffuse.dds"]);
    let dds = std::fs::read(b.loose(&out.written[0])).unwrap();
    assert_eq!((&dds[84..88], dds[16]), (&b"DXT5"[..], 4));
    assert!(b.raw("art/imported/VariantMeshes/Man/tex/helmet_diffuse.tga.wce_import").is_file(), "the kit's layout is kept");

    // The settings file has it all: the kit is not needed again.
    std::fs::remove_dir_all(b.dir.path().join("kit")).unwrap();
    std::fs::remove_dir_all(b.project.loose_dir()).unwrap();
    assert_eq!(b.state("helmet_diffuse.tga"), "game file missing: variantmeshes/_made/man/tex/helmet_diffuse.dds");
    assert!(b.again("helmet_diffuse.tga", &Choices::default()).imported());
    assert_eq!(std::fs::read(b.loose(&out.written[0])).unwrap(), dds);
}

#[test]
fn a_kits_folder_without_its_rules_still_tells_the_game_folder() {
    let b = Bench::new();
    for (folder, target) in [
        ("art/battle/land/models/architecture/huts/textures", "rigidmodels/buildings/textures"),
        ("art/campaign/prop", "rigidmodels/campaign/imported/textures"),
        ("RigidModels/Decals", "rigidmodels/decals"),
    ] {
        let name = folder.replace('/', "_").to_lowercase();
        let source = b.write(&format!("copy/raw_data/{folder}/{name}_diffuse.tga"), &tga(16, 16, RED));
        assert_eq!(b.ok(&source).written, [format!("{target}/{name}_diffuse.dds")]);
    }
}

#[test]
fn the_parts_of_a_texture_find_each_other() {
    let b = Bench::new();
    b.write("work/a_mask1.tga", &tga(4, 4, [255; 4]));
    let two = b.write("work/a_mask2.tga", &tga(4, 4, [255; 4]));
    let out = b.ok(&two);
    assert_eq!(out.written, ["rigidmodels/buildings/textures/a_mask.dds"]);
    assert!(has(&out, Level::Warning, "_mask3"), "{out:?}");
    assert_eq!(b.pixel(&out.written[0])[..3], [255, 255, 0]);

    // The third comes later, alone: the project has the others.
    let three = b.write("other/a_mask3.tga", &tga(4, 4, [255; 4]));
    assert_eq!(b.ok(&three).problems.iter().filter(|p| p.level > Level::Note).count(), 0);
    assert_eq!(b.pixel(&out.written[0])[..3], [255; 3]);

    let gloss = b.write("work/b_gloss.tga", &tga(4, 4, [255; 4]));
    let out = b.ok(&gloss);
    assert!(has(&out, Level::Note, "no level map"), "{out:?}");
    let level = b.write("work/c_level.tga", &tga(4, 4, [255; 4]));
    assert!(!b.import(&[&level], &Choices::default())[0].imported(), "a level map alone is nothing");
}

#[test]
fn a_name_the_game_has_no_like_of_is_changed_and_said() {
    let b = Bench::new();
    let out = b.ok(&b.write("work/Old Wall_diffuse .tga", &tga(4, 4, RED)));
    assert_eq!(out.written, ["rigidmodels/buildings/textures/old_wall_diffuse.dds"]);
    assert!(has(&out, Level::Note, "'old_wall_diffuse'"), "{out:?}");
    assert!(b.again("Old Wall_diffuse .tga", &Choices::default()).imported());
}

#[test]
fn what_nobody_can_tell_is_asked() {
    let b = Bench::new();
    let plain = b.write("work/wall.tga", &tga(4, 4, RED));
    let out = b.import(&[&plain], &Choices::default()).remove(0);
    assert!(!out.imported() && has(&out, Level::Question, "role="), "{out:?}");
    assert_eq!(b.files(), [""; 0]);

    let choices = Choices { role: Some(TextureRole::Colour), purpose: Some(Purpose::Unit), ..Choices::default() };
    let out = b.import(&[&plain], &choices).remove(0);
    assert_eq!(out.written, ["variantmeshes/_variantmodels/imported/tex/wall.dds"]);

    // The next texture goes with it, and the answers are not asked for again.
    let next = b.write("work/b_diffuse.tga", &tga(4, 4, RED));
    assert_eq!(b.ok(&next).written, ["variantmeshes/_variantmodels/imported/tex/b_diffuse.dds"]);
    assert!(b.ok(&plain).imported());

    let dds = b.write("work/x.dds", &std::fs::read(b.loose(&out.written[0])).unwrap());
    let out = b.import(&[&dds], &Choices::default()).remove(0);
    assert!(has(&out, Level::Question, "which folder"), "{out:?}");
    let to = Choices { target: Some("RigidModels\\Decals".to_owned()), ..Choices::default() };
    assert_eq!(b.import(&[&dds], &to)[0].written, ["rigidmodels/decals/x.dds"]);
}

#[test]
fn a_failed_import_leaves_the_last_one() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let before: Vec<(String, Vec<u8>)> =
        b.files().into_iter().map(|f| (f.clone(), std::fs::read(b.dir.path().join("project").join(f)).unwrap())).collect();
    for (bytes, says) in [(tga(8, 8, BLUE)[..100].to_vec(), "shorter"), (tga(6, 8, BLUE), "multiples of 4"), (vec![], "")] {
        std::fs::write(&source, bytes).unwrap();
        let out = b.again(WALL, &Choices::default());
        assert!(!out.imported() && has(&out, Level::Error, says), "{out:?}");
        for (file, bytes) in &before {
            assert_eq!(&std::fs::read(b.dir.path().join("project").join(file)).unwrap(), bytes, "{file}");
        }

        assert_eq!(b.files().len(), before.len());
    }
}

#[test]
fn an_edited_file_is_not_lost() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    std::fs::write(b.loose(WALL), b"by hand").unwrap();
    std::fs::write(&source, tga(8, 8, BLUE)).unwrap();
    let out = b.again(WALL, &Choices::default());
    assert!(!out.imported() && has(&out, Level::Question, "was edited"), "{out:?}");
    assert_eq!(std::fs::read(b.loose(WALL)).unwrap(), b"by hand");

    let out = delete(&b.project, &find(&b.project, WALL).unwrap(), false);
    assert!(out.deleted.is_empty() && has(&out, Level::Warning, "was edited"), "{out:?}");
    assert_eq!(b.files(), [format!("loose/{WALL}")]);

    // Now it is nobody's, and still not written over unasked.
    let out = b.import(&[&source], &Choices::default()).remove(0);
    assert!(!out.imported() && has(&out, Level::Question, "wasn't imported"), "{out:?}");
    assert!(b.import(&[&source], &Choices { overwrite: true, ..Choices::default() })[0].imported());
    assert_eq!(b.pixel(WALL), [0, 0, 255, 255]);
}

#[test]
fn a_source_edited_in_two_places_is_asked_about() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let ours = b.raw(WALLS).join("wall_diffuse.tga");
    std::fs::write(&ours, tga(8, 8, [0, 255, 0, 255])).unwrap();
    assert_eq!(b.state(WALL), "source changed in the project: wall_diffuse.tga");
    std::fs::write(&source, tga(8, 8, BLUE)).unwrap();
    let out = b.again(WALL, &Choices::default());
    assert!(!out.imported() && has(&out, Level::Question, "from="), "{out:?}");

    assert!(b.again(WALL, &Choices { side: Some(Side::Project), ..Choices::default() }).imported());
    assert_eq!((b.pixel(WALL), b.state(WALL).as_str()), ([0, 255, 0, 255], "up to date"), "the other one was turned down");
    assert!(b.again(WALL, &Choices::default()).imported());
    assert_eq!(b.pixel(WALL), [0, 255, 0, 255], "and stays so");

    assert!(b.again(WALL, &Choices { side: Some(Side::Original), ..Choices::default() }).imported());
    assert_eq!(b.pixel(WALL), [0, 0, 255, 255]);
}

#[test]
fn another_machine_has_the_project_only() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);

    // Another machine's import of the project, with its own memory; this one gets the files back.
    let theirs = Project::new(b.dir.path().join("project"), &b.dir.path().join("config2"));
    let other = b.write("home/wall_diffuse.tga", &tga(8, 8, BLUE));
    let batch = look(&theirs, &[other], &Choices::default());
    assert!(import(&theirs, batch, &|_| None, |_, _, _| true).0[0].imported());

    // Here nothing changed: importing again must not bring the old file back.
    assert_eq!(b.state(WALL), "up to date");
    assert!(b.again(WALL, &Choices::default()).imported());
    assert_eq!(b.pixel(WALL), [0, 0, 255, 255]);

    // A change on this machine now stands against theirs.
    std::fs::write(&source, tga(8, 8, [0, 255, 0, 255])).unwrap();
    assert!(has(&b.again(WALL, &Choices::default()), Level::Question, "from="));
}

#[test]
fn a_moved_import_leaves_nothing_behind() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let out = b.import(&[&source], &Choices { purpose: Some(Purpose::Decal), ..Choices::default() }).remove(0);
    assert_eq!((out.written, out.deleted), (vec!["rigidmodels/decals/wall_diffuse.dds".to_owned()], vec![WALL.to_owned()]));
    assert!(!b.loose("rigidmodels/buildings").exists());
    assert_eq!(b.files().len(), 3);
}

#[test]
fn sources_already_in_the_project_stay_there() {
    let b = Bench::new();
    let path = format!("project/assembly_kit/raw_data/{WALLS}/wall_diffuse.tga");
    let source = b.write(&path, &tga(8, 8, RED));
    b.ok(&source);
    delete(&b.project, &find(&b.project, "wall_diffuse.tga").unwrap(), true);
    assert_eq!(b.files(), [path.strip_prefix("project/").unwrap()]);
}

#[test]
fn one_game_file_has_one_import() {
    let b = Bench::new();
    b.ok(&b.write("work/wall_diffuse.tga", &tga(8, 8, RED)));
    let other = b.write("kit/raw_data/elsewhere/wall_diffuse.tga", &tga(8, 8, BLUE));
    let to = Choices { purpose: Some(Purpose::Building), ..Choices::default() };
    let out = b.import(&[&other], &to).remove(0);
    assert!(has(&out, Level::Error, "another import"), "{out:?}");

    // Two files of one name in one go: the first is imported, the second says why not.
    let (x, y) = (b.write("x/roof_diffuse.tga", &tga(8, 8, RED)), b.write("y/roof_diffuse.tga", &tga(8, 8, RED)));
    let out = b.import(&[&x, &y, &x], &Choices::default());
    assert_eq!(out.iter().map(Outcome::imported).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn replacing_a_file_of_the_game_is_said_once() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    let packs = |p: &str| (p == WALL).then(|| "models.pack".to_owned());
    let go =
        || import(&b.project, look(&b.project, std::slice::from_ref(&source), &Choices::default()), &packs, |_, _, _| true).0.remove(0);
    let first = go();
    assert!(first.imported() && has(&first, Level::Warning, "models.pack"), "{first:?}");
    assert!(!has(&go(), Level::Warning, "models.pack"));
}

#[test]
fn a_folder_is_looked_through_and_the_rest_is_refused() {
    let b = Bench::new();
    b.write("work/sub/wall_diffuse.tga", &tga(8, 8, RED));
    b.write("work/sub/wall_diffuse.psd", b"");
    b.write("work/castle.blend", b"");
    b.write("work/readme.txt", b"");
    b.write("work/broken.cs2", b"nothing");
    let text = b.write("alone/readme.txt", b"");
    let batch = look(&b.project, &[b.dir.path().join("work"), text, b.dir.path().join("none")], &Choices::default());
    let names: Vec<&str> = batch.assets.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["broken.cs2", "wall_diffuse.tga"]);
    assert!(batch.assets[0].blocked());
    let why: Vec<&str> = batch.refused.iter().map(|r| r.why.as_str()).collect();
    assert_eq!(why, ["Export it as CS2 first.", ".txt files can't be imported.", "There is no such file."]);
}

#[test]
fn damaged_files_are_errors() {
    let b = Bench::new();
    let good = tga(8, 8, RED);
    let dds = {
        let out = b.ok(&b.write("work/wall_diffuse.tga", &good));
        std::fs::read(b.loose(&out.written[0])).unwrap()
    };
    let to = Choices { target: Some("x".to_owned()), overwrite: true, ..Choices::default() };
    for ending in ["dds", "rigid_model_v2", "anim", "cs2.parsed", "cs2", "tga"] {
        let whole = if ending == "tga" { &good } else { &dds };
        for cut in (0..whole.len()).step_by(7) {
            let file = b.write(&format!("cut/a_diffuse.{ending}"), &whole[..cut]);
            let out = b.import(&[&file], &to).remove(0);
            assert!(!out.imported(), "{ending} cut at {cut}: {out:?}");
        }
    }
}

#[test]
fn settings_that_cant_be_read_are_left_alone() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let settings = b.raw(WALLS).join("wall_diffuse.tga.wce_import");
    std::fs::write(&settings, "version = 99\n").unwrap();
    let out = b.import(&[&source], &Choices { overwrite: true, ..Choices::default() }).remove(0);
    assert!(!out.imported() && has(&out, Level::Error, "newer"), "{out:?}");
    assert!(!delete(&b.project, &settings, true).imported());
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), "version = 99\n");
}

#[test]
fn an_import_is_taken_back() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(4, 4, RED));
    let first = b.ok(&source);
    let settings = find(&b.project, WALL).unwrap();
    let before = std::fs::read(&settings).unwrap();

    // A second import, taken back: the first one's files and what is remembered of it.
    b.write("work/wall_diffuse.tga", &tga(4, 4, BLUE));
    let second = b.again(WALL, &Choices::default());
    assert!(b.pixel(WALL)[2] > 200);
    assert_eq!(undo(&b.project, std::slice::from_ref(&second)).unwrap(), [WALL]);
    assert!(b.pixel(WALL)[0] > 200);
    assert_eq!(std::fs::read(&settings).unwrap(), before);
    assert!(b.state(WALL).contains("source changed"), "the change is still there to import");

    // The first one, taken back: nothing is left of it.
    undo(&b.project, &[first]).unwrap();
    assert!(!settings.exists() && !b.loose(WALL).exists() && !b.raw(WALLS).exists());
    assert!(b.project.machine().originals.is_empty());
}

#[test]
fn a_deletion_is_taken_back() {
    let b = Bench::new();
    b.ok(&b.write("work/wall_diffuse.tga", &tga(4, 4, RED)));
    let settings = find(&b.project, WALL).unwrap();
    let (before, originals) = (std::fs::read(&settings).unwrap(), b.project.machine().originals.len());
    let gone = delete(&b.project, &settings, false);
    assert!(!settings.exists() && !b.loose(WALL).exists());
    assert_eq!(undo(&b.project, &[gone]).unwrap(), [WALL]);
    assert_eq!(std::fs::read(&settings).unwrap(), before);
    assert_eq!(b.project.machine().originals.len(), originals);
    assert!(b.pixel(WALL)[0] > 200);
}

#[test]
fn what_was_edited_after_an_import_is_not_taken_back() {
    let b = Bench::new();
    let out = b.ok(&b.write("work/wall_diffuse.tga", &tga(4, 4, RED)));
    std::fs::write(b.loose(WALL), b"mine").unwrap();
    assert!(undo(&b.project, &[out]).unwrap_err().contains("changed after"));
    assert!(find(&b.project, WALL).is_ok(), "nothing else went");
}

/// Another member of the team, with the `raw_data` of `b` and none of its game files.
fn teammate(b: &Bench) -> Bench {
    let mate = Bench::new();
    pull(b, &mate);
    mate
}

/// Gives `to` the sources and settings of `from`, as an update of the team's repository does.
fn pull(from: &Bench, to: &Bench) {
    let _ = std::fs::remove_dir_all(to.project.raw_dir());
    for file in from.files().iter().filter(|f| f.contains("raw_data")) {
        to.write(&format!("project/{file}"), &std::fs::read(from.dir.path().join("project").join(file)).unwrap());
    }
}

impl Bench {
    fn rebuild(&self, word: &str) -> Outcome {
        self.run(rebuild(&self.project, &find(&self.project, word).unwrap())).remove(0)
    }

    fn to_rebuild(&self, word: &str) -> bool {
        state(&self.project, &find(&self.project, word).unwrap()).to_rebuild()
    }
}

#[test]
fn a_teammates_import_is_rebuilt_without_changing_what_is_shared() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let mate = teammate(&b);
    let shared = |x: &Bench| std::fs::read(x.raw(WALLS).join("wall_diffuse.tga.wce_import")).unwrap();
    assert!(mate.to_rebuild(WALL), "{}", mate.state(WALL));
    let out = mate.rebuild(WALL);
    assert!(out.imported() && out.written == [WALL], "{out:?}");
    assert_eq!((mate.pixel(WALL), mate.state(WALL).as_str()), ([255, 0, 0, 255], "up to date"));
    assert_eq!(shared(&mate), shared(&b));

    // The artist changes it: the teammate's file is an older build, not one edited by hand.
    std::fs::write(&source, tga(8, 8, BLUE)).unwrap();
    assert!(b.again(WALL, &Choices::default()).imported());
    pull(&b, &mate);
    assert_eq!(mate.state(WALL), format!("game file older than the import: {WALL}"));
    assert!(mate.to_rebuild(WALL) && mate.rebuild(WALL).imported());
    assert_eq!((mate.pixel(WALL), mate.state(WALL).as_str()), ([0, 0, 255, 255], "up to date"));
    assert!(!mate.to_rebuild(WALL));
}

#[test]
fn a_rebuild_leaves_what_was_edited() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let mate = teammate(&b);
    mate.rebuild(WALL);
    std::fs::write(mate.loose(WALL), b"mine").unwrap();
    assert!(!mate.to_rebuild(WALL), "nothing is to be made");
    let out = mate.rebuild(WALL);
    assert!(out.imported() && has(&out, Level::Warning, "edited here"), "{out:?}");
    assert_eq!(std::fs::read(mate.loose(WALL)).unwrap(), b"mine");
    assert_eq!(mate.state(WALL), format!("game file edited: {WALL}"));

    // A newer one of the team's: said once, and the edited file stays.
    std::fs::write(&source, tga(8, 8, BLUE)).unwrap();
    assert!(b.again(WALL, &Choices::default()).imported());
    pull(&b, &mate);
    assert!(mate.to_rebuild(WALL));
    assert!(has(&mate.rebuild(WALL), Level::Warning, "edited here"));
    assert_eq!(std::fs::read(mate.loose(WALL)).unwrap(), b"mine");
    assert!(!mate.to_rebuild(WALL));
}

#[test]
fn files_made_differently_elsewhere_are_not_edits() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);

    // Another version of the editor made other bytes of the same source and settings.
    let settings = b.raw(WALLS).join("wall_diffuse.tga.wce_import");
    let text = std::fs::read_to_string(&settings).unwrap();
    let at = text.rfind("hash = \"").unwrap() + 8;
    std::fs::write(&settings, format!("{}1-2\"\n", &text[..at])).unwrap();
    assert_eq!(b.state(WALL), "up to date");
    let mate = teammate(&b);
    assert!(mate.rebuild(WALL).imported());
    assert_eq!(mate.state(WALL), "up to date");
}

#[test]
fn what_a_deleted_import_made_elsewhere_is_told_of() {
    let b = Bench::new();
    let source = b.write("work/wall_diffuse.tga", &tga(8, 8, RED));
    b.ok(&source);
    let mate = teammate(&b);
    mate.rebuild(WALL);
    assert!(leftovers(&mate.project).is_empty());
    delete(&b.project, &find(&b.project, WALL).unwrap(), false);
    b.write("project/assembly_kit/raw_data/art/other.txt", b"");
    pull(&b, &mate);
    let left = leftovers(&mate.project);
    assert_eq!(left.values().flatten().collect::<Vec<_>>(), [WALL]);
    let names: Vec<String> = left.into_keys().collect();
    assert_eq!(delete_leftovers(&mate.project, &names).deleted, [WALL]);
    assert!(!mate.loose(WALL).exists() && leftovers(&mate.project).is_empty());
}

#[test]
fn a_source_git_lfs_did_not_bring_says_so() {
    let b = Bench::new();
    b.ok(&b.write("work/wall_diffuse.tga", &tga(8, 8, RED)));
    let mate = teammate(&b);
    std::fs::write(mate.raw(WALLS).join("wall_diffuse.tga"), b"version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 9\n")
        .unwrap();
    let out = mate.rebuild(WALL);
    assert!(has(&out, Level::Error, "Git LFS"), "{out:?}");
}

#[test]
fn every_source_is_kept_where_the_team_shares_it() {
    let b = Bench::new();
    let texture = b.write("work/helmet_diffuse.tga", &tga(8, 8, RED));
    for purpose in Purpose::ALL {
        let b = Bench::new();
        let out = b.import(&[&texture], &Choices { purpose: Some(purpose), ..Choices::default() }).remove(0);
        assert!(out.imported() && out.asset.starts_with("raw_data/art/"), "{purpose:?}: {}", out.asset);
    }

    let kit = b.write("kit/raw_data/VariantMeshes/x/axe_diffuse.tga", &tga(8, 8, RED));
    let out = b.ok(&kit);
    assert_eq!(out.asset, "raw_data/art/imported/VariantMeshes/x/axe_diffuse.tga");
    assert_eq!(out.written, ["variantmeshes/x/axe_diffuse.dds"], "it goes where the kit's folder says");
    let ready = b.write("work/variantmeshes/y/axe.dds", &std::fs::read(b.loose("variantmeshes/x/axe_diffuse.dds")).unwrap());
    assert_eq!(b.ok(&ready).asset, "raw_data/art/ready/variantmeshes/y/axe.dds");
}

#[test]
fn a_texture_a_building_needs_goes_where_it_looks() {
    let b = Bench::new();
    let gloss = b.write("work/New Wall_gloss.tga", &tga(8, 8, RED));
    let level = b.write("work/New Wall_level.tga", &tga(8, 8, RED));
    let plain = b.write("work/plaster.tga", &tga(8, 8, RED));
    let want = |game: &str, role, files: &[&PathBuf]| Wanted {
        game: format!("rigidmodels/buildings/textures/global/{game}.dds"),
        role,
        files: files.iter().map(|&f| f.clone()).collect(),
    };
    let all = [want("new_wall_gloss_map", None, &[&gloss, &level]), want("plaster", Some(TextureRole::Colour), &[&plain])];
    let twice = [&all[..], &all[..]].concat();
    let made: Vec<Outcome> = textures(&b.project, &twice).into_iter().flat_map(|(_, batch)| b.run(batch)).collect();
    assert_eq!(made.len(), 2, "each once");
    for (outcome, wanted) in made.iter().zip(&all) {
        assert_eq!(outcome.written, [wanted.game.clone()], "{:?}", outcome.problems);
    }

    assert!(textures(&b.project, &all).is_empty(), "the project has them now");
    undo(&b.project, &made).unwrap();
    assert!(!b.loose("rigidmodels").exists());

    // One imported for something else stays where it is.
    b.import(&[&plain], &Choices { purpose: Some(Purpose::Unit), role: Some(TextureRole::Colour), ..Choices::default() });
    let (_, batch) = textures(&b.project, &all[1..]).remove(0);
    assert!(batch.assets[0].problems.iter().any(|p| p.blocks() && p.text.contains("imported already")), "{:?}", batch.assets[0].problems);
}

#[test]
fn a_bone_table_stands_for_its_skeleton() {
    let b = Bench::new();
    let table = b.write("work/beast.bone_table", b"version = 1\n");
    let alone = look(&b.project, std::slice::from_ref(&table), &Choices::default());
    assert!(alone.assets.is_empty() && alone.refused[0].why.contains("beast.cs2"), "{:?}", alone.refused);

    // Beside it: the skeleton is what is looked at (here a damaged one), once.
    let scene = b.write("work/beast.CS2", b"none");
    for given in [vec![table.clone()], vec![table, scene]] {
        let found = look(&b.project, &given, &Choices::default());
        let named: Vec<_> = found.assets.iter().map(|a| a.name.to_lowercase()).collect();
        assert_eq!((named, found.refused), (vec!["beast.cs2".to_owned()], vec![]));
    }
}
