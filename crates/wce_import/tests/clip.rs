//! Skeletons and animations made from scenes built here. The kit's are compared with BOB's by the example `clip_check`.

use wce_formats::anim::{Animation, RawAnim, Tracks};
use wce_formats::cas2::{Cas2File, Cas2Node, Cas2Timeline, Track};
use wce_import::bone_table::BoneTable;
use wce_import::clip::{self, Carry, ClipSettings};
use wce_import::skeleton::Skeletons;
use wce_import::{Answer, Level, Problem, rig};

const TABLE: &str = "version = 1\r\n// name, type, order\r\nanimroot, BT_ROOT, 0\r\nbn_hips, BT_CORE, 1\r\nbn_head, BT_CORE, 1\r\n\
                     bn_lefthandindex1, BT_LEFT_HAND, 1\r\n";

/// A quarter turn about y.
const QUARTER: [f32; 4] = [0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2];

fn node(name: &str, parent: i32, height: f32) -> Cas2Node {
    let position = Track { keys: vec![0.0], values: vec![[0.0, height, 0.0]], ..Track::default() };
    let rotation = Track { keys: vec![0.0], values: vec![[0.0, 0.0, 0.0, 1.0]], ..Track::default() };
    Cas2Node { name: name.to_owned(), parent, position: Some(position), rotation: Some(rotation), ..Cas2Node::default() }
}

/// The scene's root, the skeleton's, the hips 1 m up, a helper, the head above it, a finger.
fn scene() -> Cas2File {
    let nodes = vec![
        node("Scene Root", -1, 0.0),
        node("animroot", 0, 0.0),
        node("bn_hips", 1, 1.0),
        node("helper", 2, 0.25),
        node("bn_head", 3, 0.25),
        node("bn_lefthandindex1", 2, 0.5),
    ];
    Cas2File { nodes, timeline: Cas2Timeline { start: 0.0, end: 1.0, rest: vec![] }, ..Cas2File::default() }
}

/// One second in which the hips turn by a quarter and rise by 1 m, and the finger turns.
fn moving() -> Cas2File {
    let mut s = scene();
    let turn = |to| Some(Track { keys: vec![0.0, 1.0], values: vec![[0.0, 0.0, 0.0, 1.0], to], ..Track::default() });
    s.nodes[1].position = Some(Track { keys: vec![0.0, 1.0], values: vec![[0.0; 3], [0.0, 0.0, 2.0]], ..Track::default() });
    s.nodes[2].rotation = turn(QUARTER);
    s.nodes[5].rotation = turn(QUARTER);
    s
}

/// The skeleton of [`scene`], the helper no bone of it.
fn rig(problems: &mut Vec<Problem>) -> rig::Made {
    rig::make("man", &scene(), Some(BoneTable::parse(TABLE).expect("reads")), problems).expect("a skeleton")
}

fn man() -> Skeletons {
    let made = rig(&mut vec![]);
    Skeletons::default().and("man", &made.anim, Some(&made.table))
}

fn has(problems: &[Problem], level: Level, text: &str) -> bool {
    problems.iter().any(|p| p.level == level && p.text.contains(text))
}

fn settings() -> ClipSettings {
    ClipSettings { skeleton: "man".to_owned(), ..ClipSettings::default() }
}

#[test]
fn a_skeleton_has_its_bones_and_where_they_are() {
    let mut problems = vec![];
    let made = rig(&mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    let anim = Animation::decode(&made.anim, usize::MAX).expect("reads");
    assert_eq!(anim.skeleton, "man");
    let at = |name: &str| anim.bones.iter().position(|b| b == name).unwrap_or_else(|| panic!("no {name} in {:?}", anim.bones));
    assert_eq!(anim.parents[at("bn_head")], at("bn_hips") as i32, "past the helper");
    assert_eq!(anim.frames[0][at("bn_head")].0, [0.0, 0.5, 0.0], "with the helper's place");
    assert_eq!(anim.frames[0][at("bn_hips")].0, [0.0, 1.0, 0.0]);

    // The inverse places: version, count, 12 numbers a bone; the head is 1.5 m up.
    assert_eq!(made.inverse.len(), 8 + anim.bones.len() * 48);
    let from = 8 + at("bn_head") * 48 + 40;
    assert_eq!(f32::from_le_bytes(made.inverse[from..from + 4].try_into().unwrap()), -1.5);

    // Without a bone table every node is a bone, and that is said.
    let made = rig::make("man", &scene(), None, &mut problems).expect("a skeleton");
    assert_eq!(made.table.bones.len(), 5);
    assert!(has(&problems, Level::Warning, "bone_table"), "{problems:?}");
}

#[test]
fn a_clip_has_what_moves() {
    let known = man();
    let (fits, sure) = known.of_clip(&moving());
    assert_eq!((fits.len(), fits[0].name.as_str(), sure), (1, "man", true));
    let mut problems = vec![];
    let made = clip::make(&moving(), &known.for_clips("MAN").expect("there"), &settings(), &mut problems).expect("a clip");
    let bytes = made.encode();
    assert_eq!(RawAnim::decode(&bytes).map(|a| a.encode()), Some(bytes.clone()), "written as read");
    let anim = Animation::decode(&bytes, usize::MAX).expect("reads");
    assert_eq!((anim.frames.len(), anim.fps, anim.duration()), (21, 20.0, 1.0));
    let at = |name: &str| anim.bones.iter().position(|b| b == name).unwrap();
    assert_eq!(anim.frames[10][at("animroot")].0, [0.0, 0.0, 1.0], "half way");
    assert!((anim.frames[20][at("bn_hips")].1[1] - QUARTER[1]).abs() < 1e-4);

    let (skeleton, tracks) = Tracks::read(&bytes).expect("its head");
    assert_eq!((skeleton.as_str(), tracks.bones.len()), ("man", anim.bones.len()));
    assert_eq!((tracks.bones[at("animroot")], tracks.bones[at("bn_head")]), ((true, true), (false, true)));
}

#[test]
fn fingers_are_left_to_the_game_unless_told() {
    let hand = man().for_clips("man").expect("there");
    let finger = hand.names.iter().position(|n| n == "bn_lefthandindex1").unwrap();
    let mut problems = vec![];
    let made = clip::make(&moving(), &hand, &settings(), &mut problems).expect("a clip");
    assert_eq!(made.rotation_track[finger], -1);
    assert!(has(&problems, Level::Note, "bn_lefthandindex1"), "{problems:?}");
    let made = clip::make(&moving(), &hand, &ClipSettings { hands: Carry::Turn, ..settings() }, &mut vec![]).expect("a clip");
    assert!(made.rotation_track[finger] >= 0 && made.translation_track[finger] == -1);
}

#[test]
fn what_is_wrong_with_a_clip_is_said() {
    let man = man().for_clips("man").expect("there");
    let make = |s: &Cas2File, set: &ClipSettings| {
        let mut problems = vec![];
        (clip::make(s, &man, set, &mut problems).is_some(), problems)
    };
    let (made, said) = make(&scene(), &settings());
    assert!(made && has(&said, Level::Warning, "nothing in it moves"), "{said:?}");

    // Another creature's.
    let mut other = moving();
    other.nodes.iter_mut().for_each(|n| n.name = format!("wing_{}", n.name));
    let (made, said) = make(&other, &settings());
    assert!(!made && said.iter().any(|p| p.answer == Some(Answer::Skeleton)), "{said:?}");

    // One bone of another name, and one that is elsewhere.
    let mut near = moving();
    near.nodes[4].name = "head".to_owned();
    near.nodes[2].position = Some(Track { keys: vec![0.0], values: vec![[0.0, 1.5, 0.0]], ..Track::default() });
    let (made, said) = make(&near, &settings());
    assert!(made && has(&said, Level::Warning, "it has no `bn_head`") && has(&said, Level::Warning, "50 cm"), "{said:?}");

    let mut long = moving();
    long.timeline.end = 100_000.0;
    let (made, said) = make(&long, &settings());
    assert!(!made && has(&said, Level::Error, "time range"), "{said:?}");
    let (made, said) = make(&moving(), &ClipSettings { fps: 0.0, ..settings() });
    assert!(!made && has(&said, Level::Error, "frames a second"), "{said:?}");
}

#[test]
fn the_games_clips_tell_what_a_clip_has() {
    // Two of its clips turn the hips only; a third one all.
    let known = man();
    let skeleton = known.find("man").expect("there").clone();
    let hips = skeleton.names.iter().position(|n| n == "bn_hips").unwrap();
    let mut usual = clip::make(&moving(), &skeleton, &settings(), &mut vec![]).expect("a clip");
    let all = usual.encode();
    for (i, track) in usual.rotation_track.iter_mut().enumerate() {
        *track = if i == hips { 0 } else { -1 };
    }

    for turns in &mut usual.rotations {
        *turns = vec![turns[hips]];
    }

    let usual = usual.encode();
    let bytes = rig(&mut vec![]).anim;
    let known = Skeletons::new(move || vec![("man".to_owned(), bytes.to_vec())])
        .with_clips(move |show| [&usual, &all, &usual].into_iter().for_each(|b| show(b)));
    let made = clip::make(&moving(), &known.for_clips("man").expect("there"), &settings(), &mut vec![]).expect("a clip");
    let turning: Vec<usize> = (0..made.bones.len()).filter(|&i| made.rotation_track[i] >= 0 && made.translation_track[i] < 0).collect();
    assert_eq!(turning, [hips]);
}
