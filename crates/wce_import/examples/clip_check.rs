//! Converts a kit's animations and skeletons, and compares them with what BOB made of them, byte for byte.
//!
//!   cargo run --release -p wce_import --example clip_check -- <raw_data> --bob <working_data> [--show]
//!
//! BOB's files come from `scripts/re/bob_oracle.py run --processor Cs2`. The skeletons are the ones converted here, then BOB's.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wce_formats::anim::RawAnim;
use wce_formats::cas2::Cas2File;
use wce_import::bone_table::BoneTable;
use wce_import::clip::{self, ClipSettings};
use wce_import::problem::Level;
use wce_import::rules::Rules;
use wce_import::skeleton::Skeletons;
use wce_import::{Kind, names, rig, scene};

fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
    }
}

/// If two files of inverse places are the same but for rounding: BOB inverts a whole matrix, the last bits of which aren't known.
fn inverse(a: &[u8], b: &[u8]) -> bool {
    let float = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    a.len() == b.len() && a[..8] == b[..8] && a[8..].chunks(4).zip(b[8..].chunks(4)).all(|(a, b)| (float(a) - float(b)).abs() < 1e-5)
}

/// Values in single precision whose last bit differed on 2026-12-26 (docs/re/bob_assets.md, "Clips").
const MOST: usize = 6;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--bob").collect();
    let show = args.iter().any(|a| a == "--show");
    let (raw, bob) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]));
    let (mut sources, mut theirs) = (vec![], vec![]);
    walk(&raw, &mut sources);
    walk(&bob, &mut theirs);
    let key = |p: &std::path::Path, root: &std::path::Path| {
        p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/").to_ascii_lowercase()
    };
    let theirs: BTreeMap<String, PathBuf> = theirs.into_iter().map(|p| (key(&p, &bob), p)).collect();
    let read = |name: &str| theirs.get(name).map(|p| std::fs::read(p).expect("read"));
    let mut scenes = vec![];
    for p in sources.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cs2"))) {
        let scene = Cas2File::parse(&std::fs::read(p).expect("read")).expect("a scene");
        if let Some(kind @ (Kind::Clip | Kind::Skeleton)) = scene::kind(&scene, p) {
            scenes.push((kind, p.clone(), scene));
        }
    }

    let (mut same, mut rounded, mut near, mut failed, mut without) = (0, 0, vec![], vec![], 0);
    let mut compare = |name: String, ours: &[u8]| match read(&name) {
        None => without += 1,
        Some(b) if b == ours => same += 1,
        Some(b) if inverse(&b, ours) => rounded += 1,
        Some(b) => match (RawAnim::decode(&b), RawAnim::decode(ours)) {
            (Some(b), Some(o)) => {
                let head = |a: &RawAnim| RawAnim { translations: vec![], rotations: vec![], ..a.clone() };
                if head(&b) != head(&o) || b.rotations != o.rotations || b.translations.len() != o.translations.len() {
                    if show {
                        println!("{name}\n  BOB  {:?}\n  ours {:?}", head(&b), head(&o));
                    }

                    return failed.push(name);
                }

                let all = |a: &RawAnim| a.translations.iter().flatten().flatten().copied().collect::<Vec<f32>>();
                let pairs: Vec<_> = all(&b).into_iter().zip(all(&o)).filter(|(b, o)| b.to_bits() != o.to_bits()).collect();
                if pairs.iter().any(|(b, o)| (b - o).abs() > 1e-7) {
                    failed.push(name);
                } else {
                    near.push((name, pairs.len()));
                }
            }

            _ => failed.push(name),
        },
    };

    let mut skeletons = Skeletons::default();
    for (_, path, scene) in scenes.iter().filter(|s| s.0 == Kind::Skeleton) {
        let stem = names::split(&key(path, &raw)).0.to_owned();
        let name = stem.rsplit('/').next().unwrap_or_default();
        let table = std::fs::read(path.with_extension("bone_table")).ok();
        let Some(table) = table else {
            println!("{stem}: no bone table (BOB makes an empty skeleton)");
            continue;
        };
        let table = BoneTable::parse(&String::from_utf8_lossy(&table)).expect("a bone table");
        let mut problems = vec![];
        let made = rig::make(name, scene, Some(table), &mut problems).expect("a skeleton");
        assert!(problems.is_empty(), "{stem}: {problems:?}");
        compare(format!("{stem}.anim"), &made.anim);
        compare(format!("{stem}.bone_inv_trans_mats"), &made.inverse);
        skeletons = skeletons.and(name, &made.anim, Some(&made.table));
    }

    let mut guessed = 0;
    for (_, path, scene) in scenes.iter().filter(|s| s.0 == Kind::Clip) {
        let rules = Rules::covering(path).section("Animation").expect("the kit's rules");
        let settings = ClipSettings::of_rules(&rules);
        let Some(skeleton) = skeletons.for_clips(&settings.skeleton) else {
            println!("{}: no skeleton {}", path.display(), settings.skeleton);
            continue;
        };
        guessed += usize::from(skeletons.of_clip(scene).0.first().is_some_and(|s| s.name == settings.skeleton));
        let mut problems = vec![];
        let made = clip::make(scene, &skeleton, &settings, &mut problems);
        problems.iter().filter(|p| p.level > Level::Note).for_each(|p| println!("{}: {}", key(path, &raw), p.text));
        compare(format!("{}.anim", names::split(&key(path, &raw)).0), &made.expect("a clip").encode());
    }

    let clips = scenes.iter().filter(|s| s.0 == Kind::Clip).count();
    println!("the skeleton was found without being told for {guessed} of {clips} clips");
    println!("{same} files are BOB's byte for byte, {} but for the last bit of some values, {without} BOB didn't make", near.len());
    println!("{rounded} files of inverse places are BOB's within 0.01 mm");
    near.iter().for_each(|(n, k)| println!("  {n}: {k}"));
    failed.iter().for_each(|n| println!("DIFFERS {n}"));
    let off: usize = near.iter().map(|n| n.1).sum();
    if !failed.is_empty() || off > MOST || same == 0 {
        std::process::exit(1);
    }
}
