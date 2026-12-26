//! Converts a kit's buildings and compares them with what BOB made of them.
//!
//!   cargo run --release -p wce_import --example building_check -- <folder of raw_data>... --bob <working_data>... [--show <words>]
//!
//! BOB's files come from `scripts/re/bob_oracle.py run --processor Building`. Each property of the files is compared on its own, as
//! BOB's files are not to be had byte for byte: it numbers vertices in the order of a hash, puts the places that can burn at random and
//! leaves unset memory in the models. The table tells how many are the same; `--show` prints the differences of the properties whose name
//! has one of the words. Fails when more differ than did on 2026-12-26 (`MOST`).

mod compare;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use compare::{Tally, Totals, model, near, points, walk};
use wce_formats::anim::RawAnim;
use wce_formats::building_lines::{read_docking_lines, read_ef_lines, write_docking_lines, write_ef_lines};
use wce_formats::building_logic::{Collision, Level as LogicLevel, Logic, Placed};
use wce_formats::cas2::Cas2File;
use wce_import::building::{self, BuildingSettings};
use wce_import::problem::Level;
use wce_import::rules::Rules;
use wce_import::{Problem, names};

fn placed(a: &[Placed], b: &[Placed]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.name == b.name && near(&a.matrix, &b.matrix, 2e-3))
}

/// A mesh as BOB numbers it or as we do: its triangles by their corners' places, and what is across each edge.
fn triangles(c: &Collision) -> Vec<[Option<[i64; 3]>; 6]> {
    let at = |v: i32| c.vertices.get(v as usize).map(|p| p.map(|v| (f64::from(v) * 1e4).round() as i64));
    let beside = |f: i32| {
        let face = c.faces.get(usize::try_from(f).ok()?)?;
        let mut corners = face.vertices.all().map(at);
        corners.sort_unstable();
        corners[0]
    };
    c.faces
        .iter()
        .map(|f| {
            let [a, b, d] = f.vertices.all().map(at);
            let [e, g, h] = f.edges.all().map(|e| beside(e.across));
            [a, b, d, e, g, h]
        })
        .collect()
}

fn collisions(t: &mut Tally, place: &str, ours: &Collision, bob: &Collision) {
    let head = |c: &Collision| (c.name.clone(), c.matrix_index, c.parent_index, c.vertices.len(), c.faces.len());
    t.equal("logic: collision head", place, &head(ours), &head(bob));
    let (a, b) = (triangles(ours), triangles(bob));
    let corners = |v: &[[Option<[i64; 3]>; 6]]| v.iter().map(|t| [t[0], t[1], t[2]]).collect::<Vec<_>>();
    t.note("logic: collision triangles", corners(&a) == corners(&b), place, || {
        let k = a.iter().zip(&b).position(|(a, b)| a[..3] != b[..3]);
        format!("first at {k:?}: {:?} for {:?}", k.map(|k| &a[k]), k.map(|k| &b[k]))
    });
    t.note("logic: collision neighbours", a == b, place, || {
        let n = a.iter().zip(&b).filter(|(a, b)| a != b).count();
        format!("{n} of {} triangles", b.len())
    });
    let edges = |c: &Collision| c.faces.iter().flat_map(|f| f.edges.all().map(|e| (e.face, e.number))).collect::<Vec<_>>();
    t.equal("logic: collision edges", place, &edges(ours), &edges(bob));
}

fn levels(t: &mut Tally, place: &str, ours: &LogicLevel, bob: &LogicLevel) {
    collisions(t, place, &ours.collision, &bob.collision);
    let counts = |l: &LogicLevel| (l.index, l.windows, l.doors, l.cannon_emitters, l.docking_points, l.hit_points_threshold, l.gates.len());
    t.equal("logic: level", place, &counts(ours), &counts(bob));
    for (a, b) in ours.gates.iter().zip(&bob.gates) {
        collisions(t, place, &a.closed, &b.closed);
        collisions(t, place, &a.ajar, &b.ajar);
    }

    let heads = |l: &LogicLevel| l.outlines.iter().map(|o| (o.name.clone(), o.kind, o.points.len())).collect::<Vec<_>>();
    t.equal("logic: outlines", place, &heads(ours), &heads(bob));
    let same = ours.outlines.iter().zip(&bob.outlines).all(|(a, b)| points(&a.points, &b.points));
    t.note("logic: outline points", same, place, || format!("{:?}\n    for {:?}", ours.outlines, bob.outlines));
    let feet = |l: &LogicLevel| l.footprints.iter().map(|f| f.iter().map(|c| c.kind).collect()).collect::<Vec<Vec<_>>>();
    t.equal("logic: footprints", place, &feet(ours), &feet(bob));
    let same = |a: &LogicLevel, b: &LogicLevel| {
        a.footprints.iter().flatten().zip(b.footprints.iter().flatten()).all(|(a, b)| near(&a.point, &b.point, 2e-3))
    };
    t.note("logic: footprint points", same(ours, bob), place, String::new);
    let heads = |l: &LogicLevel| l.pipes.iter().map(|p| (p.name.clone(), p.kind)).collect::<Vec<_>>();
    t.equal("logic: pipes", place, &heads(ours), &heads(bob));
    let same = ours.pipes.iter().zip(&bob.pipes).all(|(a, b)| points(&a.points, &b.points));
    t.note("logic: pipe points", same, place, String::new);

    // Polygons by their corners, whichever comes first.
    let shapes = |l: &LogicLevel| {
        let shape = |p: &wce_formats::building_logic::Platform| {
            let mut points: Vec<_> = p.points.iter().map(|p| p.map(|v| (v * 100.0).round() as i64)).collect();
            points.sort_unstable();
            (points, p.no_teleport, p.is_ground, p.disabled, p.normal.map(|v| (v * 100.0).round() as i64))
        };
        l.platforms.iter().map(shape).collect::<Vec<_>>()
    };
    let (a, b) = (shapes(ours), shapes(bob));
    t.note("logic: platform order", a == b, place, || format!("{} for {}", a.len(), b.len()));
    let sorted = |mut v: Vec<_>| {
        v.sort();
        v
    };
    t.note("logic: platforms", sorted(a.clone()) == sorted(b.clone()), place, || {
        let only: Vec<_> = a.iter().filter(|p| !b.contains(p)).take(2).collect();
        let theirs: Vec<_> = b.iter().filter(|p| !a.contains(p)).take(2).collect();
        format!("{} for {}\n    {only:?}\n    {theirs:?}", a.len(), b.len())
    });
    t.note("logic: extents", near(&ours.extents, &bob.extents, 2e-3), place, || format!("{:?} for {:?}", ours.extents, bob.extents));
    t.note("logic: arrow emitters", placed(&ours.arrow_emitters, &bob.arrow_emitters), place, || {
        format!("{:?}\n    for {:?}", ours.arrow_emitters, bob.arrow_emitters)
    });
    t.note("logic: effects", placed(&ours.vfx_emitters, &bob.vfx_emitters), place, String::new);
    let soft = |a: &LogicLevel, b: &LogicLevel| {
        a.soft_collisions.len() == b.soft_collisions.len()
            && a.soft_collisions.iter().zip(&b.soft_collisions).all(|(a, b)| {
                a.name == b.name
                    && a.node == b.node
                    && near(&a.matrix, &b.matrix, 2e-3)
                    && near(&[a.radius, a.height], &[b.radius, b.height], 2e-3)
            })
    };
    t.note("logic: soft collisions", soft(ours, bob), place, || format!("{:?}\n    for {:?}", ours.soft_collisions, bob.soft_collisions));
    let files = ours.files.len() == bob.files.len()
        && ours
            .files
            .iter()
            .zip(&bob.files)
            .all(|(a, b)| (&a.name, &a.key, a.node) == (&b.name, &b.key, b.node) && near(&a.matrix, &b.matrix, 2e-3));
    t.note("logic: files", files, place, || format!("{:?}\n    for {:?}", ours.files, bob.files));
    let heads = |l: &LogicLevel| l.ef_lines.iter().map(|e| (e.name.clone(), e.action)).collect::<Vec<_>>();
    t.equal("logic: firing lines", place, &heads(ours), &heads(bob));
    let same = ours.ef_lines.iter().zip(&bob.ef_lines).all(|(a, b)| points(&[a.start, a.end, a.direction], &[b.start, b.end, b.direction]));
    t.note("logic: firing line places", same, place, String::new);
    for (a, b) in ours.ef_lines.iter().zip(&bob.ef_lines) {
        // Platforms in another order have other numbers.
        let shape = |l: &LogicLevel, i: i32| usize::try_from(i).ok().and_then(|i| shapes(l).get(i).cloned());
        t.note("logic: firing line's platform", shape(ours, a.platform) == shape(bob, b.platform), place, || {
            format!("{} at {:?}: {} for {}", a.name, a.start, a.platform, b.platform)
        });
    }

    t.equal("logic: docking lines", place, &ours.docking_lines.len(), &bob.docking_lines.len());
    let fires = |l: &LogicLevel| (l.incendiary_points.is_empty(), l.gate_ajar_incendiary_points.is_empty());
    t.equal("logic: burns", place, &fires(ours), &fires(bob));
    let covered = |l: &LogicLevel| (l.influence.concat().len(), l.gate_ajar_influence.concat().len());
    t.equal("logic: burning triangles", place, &covered(ours), &covered(bob));
}

fn logic(t: &mut Tally, place: &str, ours: &[u8], bob: &[u8]) -> (usize, usize) {
    let (ours, bob_) = (Logic::parse(ours).expect("ours"), Logic::parse(bob).expect("BOB's"));
    t.note("logic: BOB's file round trip", bob_.bytes() == bob, place, String::new);
    let bob = bob_;
    t.note("logic: building extents", near(&ours.extents, &bob.extents, 2e-3), place, || {
        format!("{:?} for {:?}", ours.extents, bob.extents)
    });
    t.note("logic: flag", placed(&[ours.flag.clone()], &[bob.flag.clone()]), place, || format!("{:?} for {:?}", ours.flag, bob.flag));
    let pieces = |l: &Logic| {
        let piece = |p: &wce_formats::building_logic::Piece| {
            let levels = p.levels.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
            (p.name.clone(), p.node_name.clone(), p.parent, p.matrix.map(|v| v as i32), p.unknown as i32, levels)
        };
        (l.unknown, l.pieces.iter().map(piece).collect::<Vec<_>>())
    };
    t.equal("logic: pieces", place, &pieces(&ours), &pieces(&bob));
    let mut fires = (0, 0);
    for (a, b) in ours.pieces.iter().zip(&bob.pieces) {
        for (a, b) in a.levels.iter().zip(&b.levels) {
            levels(t, &format!("{place} {}", b.name), a, b);
            let n = |l: &LogicLevel| l.incendiary_points.len() + l.gate_ajar_incendiary_points.len();
            fires = (fires.0 + n(a), fires.1 + n(b));
        }
    }

    fires
}

fn clip(t: &mut Tally, place: &str, ours: &[u8], bob: &[u8]) {
    let (a, b) = (RawAnim::decode(ours).expect("ours"), RawAnim::decode(bob).expect("BOB's"));
    let head = |a: &RawAnim| {
        (
            (a.table_version, a.fps, a.skeleton.clone(), (a.end * 1e4).round()),
            (a.bones.clone(), a.parents.clone(), a.translation_track.clone(), a.rotation_track.clone()),
            (a.translations.len(), a.tail.len()),
        )
    };
    t.equal("clip: head and bones", place, &head(&a), &head(&b));
    // All but the last frame, which BOB takes at the end of the timeline (`building::clip` says why we don't).
    let frames = a.translations.len().min(b.translations.len());
    for (frame, (x, y)) in a.translations.iter().zip(&b.translations).enumerate().take(frames - 1) {
        for (bone, (x, y)) in x.iter().zip(y).enumerate() {
            t.note("clip: places within 1 mm", near(x, y, 0.001), place, || format!("frame {frame} bone {bone}: {x:?} for {y:?}"));
        }
    }

    for (frame, (x, y)) in a.rotations.iter().zip(&b.rotations).enumerate().take(frames - 1) {
        for (bone, (x, y)) in x.iter().zip(y).enumerate() {
            let unit = |q: &[i16; 4]| {
                let q = q.map(f64::from);
                let length = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
                q.map(|v| v / length)
            };
            let dot: f64 = unit(x).iter().zip(&unit(y)).map(|(x, y)| x * y).sum();
            let far = 2.0 * dot.abs().min(1.0).acos().to_degrees();
            t.note("clip: turns within 0.2 degrees", far <= 0.2, place, || format!("frame {frame} bone {bone}: {far} degrees"));
        }
    }
}

/// If two rows are the same but for the last digits of the lines' numbers, which BOB reads from the text less exactly.
fn same_row(ours: &[u8], bob: &[u8]) -> bool {
    // The lines come after the logic file's path and a number, the docking lines right after the others.
    const PATH: &[u8] = b"_tech.cs2.parsed";
    type Lines = (Vec<(String, u32)>, Vec<f32>);
    let split = |b: &[u8]| -> Option<(Vec<u8>, Lines, Vec<u8>)> {
        let from = b.windows(PATH.len()).position(|w| w == PATH)? + PATH.len() + 4;
        let lines = read_ef_lines(b.get(from..)?).ok()?;
        let then = from + write_ef_lines(&lines).len();
        let docking = read_docking_lines(b.get(then..)?).ok()?;
        let rest = b.get(then + write_docking_lines(&docking).len()..)?;
        let names = lines.iter().map(|l| (l.name.clone(), l.action)).chain(docking.iter().map(|l| (l.name.clone(), 0))).collect();
        let numbers = lines.iter().flat_map(|l| [l.start, l.end, l.direction].concat());
        let numbers = numbers.chain(docking.iter().flat_map(|l| [l.start, l.end, l.direction].concat())).collect();
        Some((b[..from].to_vec(), (names, numbers), rest.to_vec()))
    };
    match (split(ours), split(bob)) {
        (Some((a, (names, numbers), rest)), Some((b, (bob_names, bob_numbers), bob_rest))) => {
            a == b && names == bob_names && near(&numbers, &bob_numbers, 1e-5) && rest == bob_rest
        }

        _ => ours == bob,
    }
}

/// How many may differ, for the properties of which not all are the same. Why, one by one, is in docs/re/bob_assets.md ("What is not as
/// BOB has it").
const MOST: &[(&str, usize)] = &[
    ("clip: turns within 0.2 degrees", 47),
    ("corner: colour", 13),
    ("corner: normal's bytes", 332),
    ("files", 6),
    ("logic: collision neighbours", 2),
    ("logic: footprint points", 3),
    ("logic: outline points", 3),
    ("logic: outlines", 1),
    ("logic: platform order", 45),
    ("logic: platforms", 43),
    ("model: 95 % of the triangles the same", 22),
    ("model: triangles", 7),
    ("model: vertices", 196),
];

fn main() {
    let (mut raw, mut bob, mut t) = (vec![], vec![], Tally::default());
    let mut to = 0;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--bob" => to = 1,
            "--show" => to = 2,
            _ if to == 0 => raw.push(PathBuf::from(a)),
            _ if to == 1 => bob.push(PathBuf::from(a)),
            _ => t.show.push(a),
        }
    }

    let mut sources = vec![];
    raw.iter().for_each(|r| walk(r, &mut sources));
    sources.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cs2")));
    sources.sort();
    let mut totals = Totals::default();
    let (mut fires, mut said) = ((0, 0), BTreeMap::<String, Vec<String>>::new());
    let mut seen = 0;
    for path in &sources {
        let key = names::game_name(names::split(&path.file_name().unwrap_or_default().to_string_lossy()).0);
        let Some(work) = bob.iter().find(|b| b.join("RigidModels/Buildings").join(&key).is_dir()) else { continue };
        seen += 1;
        let scene = Cas2File::parse(&std::fs::read(path).expect("read")).expect("a scene");
        let mut problems = vec![];
        let rules = Rules::covering(path).section("Building");
        let settings = rules.map(|r| BuildingSettings::of_rules(&r, &mut problems)).unwrap_or_default();
        let row = |table: &str| work.join(format!("db/{table}_tables/bob_building_{key}_{table}"));
        let in_game = !row("battlefield_buildings").is_file();
        let folder = names::below(path, "architecture").map(|f| names::folder(&f)).filter(|f| !f.is_empty());
        let made = building::make(&key, folder.as_deref(), &scene, &settings, in_game, &mut problems);
        let shown = |p: &Problem| p.level != Level::Note;
        for p in problems.iter().filter(|p| shown(p)) {
            said.entry(p.to_string()).or_default().push(key.clone());
        }

        let mut theirs = vec![];
        walk(&work.join("RigidModels/Buildings").join(&key), &mut theirs);
        theirs.retain(|p| !["agf", "model_statistics"].contains(&names::split(&p.to_string_lossy()).1.as_str()));
        let name = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
        let bobs: BTreeSet<String> = theirs.iter().map(|p| name(&p.to_string_lossy())).collect();
        let ours: BTreeSet<String> = made.files.iter().filter(|f| !f.0.starts_with("db/")).map(|f| name(&f.0)).collect();
        t.note("files", ours == bobs, &key, || {
            format!(
                "only ours {:?}, only BOB's {:?}",
                ours.difference(&bobs).collect::<Vec<_>>(),
                bobs.difference(&ours).collect::<Vec<_>>()
            )
        });
        for (file, bytes) in &made.files {
            let place = name(file);
            if let Some(table) = file.strip_prefix("db/").and_then(|f| f.split("_tables/").next()) {
                let theirs = std::fs::read(row(table)).unwrap_or_default();
                let what = if table == "models_building" { "row: models_building" } else { "row: battlefield_buildings" };
                t.note(what, same_row(bytes, &theirs), &place, || {
                    let at: Vec<_> = (0..bytes.len().min(theirs.len())).filter(|&i| bytes[i] != theirs[i]).take(8).collect();
                    let value = |b: &[u8]| at.iter().map(|&i| b[i]).collect::<Vec<_>>();
                    format!("{} bytes for {}, at {at:?} {:?} for {:?}", bytes.len(), theirs.len(), value(bytes), value(&theirs))
                });
                continue;
            }

            let Some(theirs) = theirs.iter().find(|p| name(&p.to_string_lossy()) == place) else { continue };
            let theirs = std::fs::read(theirs).expect("read");
            match names::split(&place).1.as_str() {
                "cs2.parsed" => {
                    let n = logic(&mut t, &key, bytes, &theirs);
                    fires = (fires.0 + n.0, fires.1 + n.1);
                }
                "anim" => clip(&mut t, &place, bytes, &theirs),
                "xml" => t.note("zones", theirs[..] == bytes[..], &place, || {
                    let (a, b) = (String::from_utf8_lossy(bytes), String::from_utf8_lossy(&theirs));
                    a.lines().zip(b.lines()).filter(|(a, b)| a != b).take(6).map(|(a, b)| format!("\n    {a} for {b}")).collect()
                }),
                _ => model(&mut t, &place, bytes, &theirs, &mut totals),
            }
        }
    }

    let mut failed = seen == 0;
    println!("{seen} buildings");
    failed |= compare::report(&t, &totals, MOST);
    println!("places that can burn: {} for {}", fires.0, fires.1);
    for (text, of) in &said {
        println!("{:3} x {text} ({})", of.len(), of[0]);
    }

    std::process::exit(i32::from(failed));
}
