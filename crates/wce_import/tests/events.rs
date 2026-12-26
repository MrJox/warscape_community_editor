//! A clip's sounds and events beside it: imported with it, edited in the project, and kept through all that comes after.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_formats::anim_events::new_event;
use wce_formats::anim_meta::Meta;
use wce_formats::cas2::{Cas2File, Cas2Node, Cas2Timeline, Track};
use wce_import::events::{EventFiles, empty, keep};
use wce_import::{Choices, Outcome, Project, delete, find, import, look, rebuild, reimport, rig, state, undo};

const CLIP: &str = "animations/mine/walk.anim";

struct Bench {
    dir: tempfile::TempDir,
    project: Project,
}

/// A `.anim`, of another height for another one.
fn anim(height: f32) -> Vec<u8> {
    let node = |name: &str, parent| {
        let position = Track { keys: vec![0.0], values: vec![[0.0, height, 0.0]], ..Track::default() };
        let rotation = Track { keys: vec![0.0], values: vec![[0.0, 0.0, 0.0, 1.0]], ..Track::default() };
        Cas2Node { name: name.to_owned(), parent, position: Some(position), rotation: Some(rotation), ..Cas2Node::default() }
    };
    let nodes = vec![node("Scene Root", -1), node("animroot", 0), node("bn_hips", 1)];
    let scene = Cas2File { nodes, timeline: Cas2Timeline { start: 0.0, end: 1.0, rest: vec![] }, ..Cas2File::default() };
    rig::make("man", &scene, None, &mut vec![]).unwrap().anim.to_vec()
}

fn events(kind: &str, time: f32) -> Vec<u8> {
    Meta { entries: vec![new_event(kind, time).unwrap()], ..empty() }.encode()
}

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::new(dir.path().join("project"), &dir.path().join("config"));
        Self { dir, project }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("work/animations/mine").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn import(&self, path: &Path) -> Outcome {
        let batch = look(&self.project, &[path.to_path_buf()], &Choices::default());
        assert_eq!((batch.refused.len(), batch.assets.len()), (0, 1), "{:?}", batch.refused);
        import(&self.project, batch, &|_| None, |_, _, _| true).0.remove(0)
    }

    fn settings(&self) -> PathBuf {
        find(&self.project, CLIP).unwrap()
    }

    fn again(&self) -> Outcome {
        let batch = reimport(&self.project, &self.settings(), &Choices::default());
        import(&self.project, batch, &|_| None, |_, _, _| true).0.remove(0)
    }

    fn state(&self) -> String {
        state(&self.project, &self.settings()).to_string()
    }

    fn game(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.project.loose_dir().join("animations/mine").join(name)).ok()
    }

    fn keep(&self, files: [Option<Vec<u8>>; 2]) -> Outcome {
        let files: EventFiles = files.map(|f| f.map(Arc::from));
        keep(&self.project, CLIP, &files).unwrap().expect("an import's clip")
    }
}

#[test]
fn a_clip_brings_its_events() {
    let b = Bench::new();
    let clip = b.write("Walk.anim", &anim(1.0));
    let (all, sounds) = (events("RHAND_POSE", 0.5), events("SOUND_TRIGGER", 0.25));
    let given = b.write("Walk.meta", &all);
    b.write("Walk.SND.meta", &sounds);

    // Whichever of them is given, it is the one clip.
    let found = look(&b.project, &[given.clone(), clip.clone()], &Choices::default());
    assert_eq!((found.assets.len(), found.assets[0].sources.len(), found.refused.len()), (1, 3, 0));
    let out = b.import(&given);
    assert!(out.imported(), "{:?}", out.problems);
    assert_eq!((b.game("walk.meta"), b.game("walk.snd.meta")), (Some(all), Some(sounds)));
    assert_eq!(b.state(), "up to date");

    // Without a clip they are nothing, and a damaged one says so.
    let lone = b.write("lone.meta", b"x");
    assert!(look(&b.project, &[lone], &Choices::default()).refused[0].why.contains("lone.cs2"));
    let bad = b.write("bad.anim", &anim(1.0));
    b.write("bad.snd.meta", b"none");
    assert!(!b.import(&bad).imported());
}

#[test]
fn edited_events_stay_through_a_new_import_of_the_clip() {
    let b = Bench::new();
    let clip = b.write("walk.anim", &anim(1.0));
    let first = events("RHAND_POSE", 0.5);
    b.write("walk.meta", &first);
    b.import(&clip);

    // Edited: here and in the game's file, and the import is still up to date.
    let (all, sounds) = (events("LHAND_POSE", 0.1), events("SOUND_TRIGGER", 0.75));
    let kept = b.keep([Some(all.clone()), Some(sounds.clone())]);
    assert_eq!((b.game("walk.meta"), b.game("walk.snd.meta")), (Some(all.clone()), Some(sounds.clone())));
    assert_eq!(b.state(), "up to date");

    // The artist exports the clip again: the clip is the new one, the events stay, and nobody is asked.
    let before = b.game("walk.anim");
    b.write("walk.anim", &anim(2.0));
    let out = b.again();
    assert!(out.imported(), "{:?}", out.problems);
    assert_ne!(b.game("walk.anim"), before);
    assert_eq!((b.game("walk.meta"), b.game("walk.snd.meta")), (Some(all), Some(sounds.clone())));
    assert_eq!(b.state(), "up to date");

    // New events beside the clip where it came from are taken by an import of it.
    let new = events("RHAND_POSE", 0.9);
    b.write("walk.meta", &new);
    b.import(&clip);
    assert_eq!((b.game("walk.meta"), b.game("walk.snd.meta")), (Some(new), Some(sounds)));

    // What came after can't be taken back past it.
    assert!(undo(&b.project, &[kept]).is_err());
}

#[test]
fn events_are_taken_back_removed_and_made_anew() {
    let b = Bench::new();
    b.import(&b.write("walk.anim", &anim(1.0)));
    let sounds = events("SOUND_TRIGGER", 0.75);
    let kept = b.keep([None, Some(sounds.clone())]);
    undo(&b.project, &[kept]).unwrap();
    assert_eq!((b.game("walk.snd.meta"), b.state()), (None, "up to date".to_owned()));

    // A teammate has the sources and settings, and makes the game's files of them.
    b.keep([None, Some(sounds.clone())]);
    std::fs::remove_dir_all(b.project.loose_dir()).unwrap();
    let out = import(&b.project, rebuild(&b.project, &b.settings()), &|_| None, |_, _, _| true).0.remove(0);
    assert!(out.imported(), "{:?}", out.problems);
    assert_eq!((b.game("walk.snd.meta"), b.state()), (Some(sounds), "up to date".to_owned()));

    // None left: no file.
    b.keep([None, None]);
    assert_eq!((b.game("walk.snd.meta"), b.state()), (None, "up to date".to_owned()));

    b.keep([None, Some(events("SOUND_TRIGGER", 0.5))]);
    assert!(delete(&b.project, &b.settings(), false).problems.is_empty());
    assert!(!b.project.raw_dir().join("art").exists(), "the sources go too");
    assert!(b.game("walk.anim").is_none() && b.game("walk.snd.meta").is_none());
    assert!(keep(&b.project, CLIP, &[None, None]).unwrap().is_none(), "no import's any more");
}
