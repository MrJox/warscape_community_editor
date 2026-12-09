//! The joints of a project's procedural walls with what they touch, once lowered (`export::lower_walls`): every end of a generated
//! piece must meet another piece's end exactly, in place, height and direction, as the game's own walls do. In game, joints off by a
//! fraction of a unit or a degree (a wall leaving a gate at an angle, a bastion on a curve) let ladders and towers dock while units could
//! not cross onto the wall (docs/re/buildings.md, "Wall pieces").
//!
//!   cargo run --release -p wce_walls --example wall_joint_check -- <game folder> <mod packs a.pack;b.pack> <rpfm schema_att.ron>
//!       <project folder>
//!
//! The ends: a game piece's frame ends (its logic file's box at z = 0, `scene::anchors`), with its axis; a generated piece's bridging
//! columns (its destroyed level attaches one at each end, facing in). An end with no other end within [`OPEN`] is open (a free end, a
//! cap's outer end); one nearer must be within [`EXACT`] and [`ANGLE`]. Two generated pieces of one wall meeting at an angle are a mitre:
//! both ends on the corner's face (within [`EXACT`] across it and in height, [`MITRE_ALONG`] along it).

use std::io::Cursor;

use rpfm_lib::files::bmd::common::Matrix;
use rpfm_lib::files::{Decodeable, cs2_parsed::Cs2Parsed};
use wce_foundation::math::Double3;
use wce_tile::tile_project::TileProject;
use wce_tile::world_transform::world_transform;
use wce_vfs::{Config, GameProfile, Vfs};

/// Ends further apart than this are not a joint (scene units).
const OPEN: f64 = 2.0;

/// A joint's ends must be this close (scene units, horizontally and in height) and this parallel (degrees).
const EXACT: f64 = 1e-3;
const ANGLE: f64 = 0.01;

/// How far apart along a mitre's face its two ends may be (scene units): each arm's centre line crosses the face at its own point.
const MITRE_ALONG: f64 = 0.1;

/// The prefix the lowered pieces get here.
const PREFIX: &str = "wce_check";

fn main() {
    if let Err(e) = run() {
        eprintln!("wall_joint_check: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    let [game, mods, schema, project] = a.as_slice() else {
        return Err("usage: wall_joint_check <game folder> <mod packs a.pack;b.pack> <rpfm schema_att.ron> <project folder>".to_owned());
    };

    let mods = mods.split(';').filter(|s| !s.is_empty()).map(str::to_owned).collect::<Vec<_>>();
    // The wall bases as the editor has them with these mods (TDD's in walls_tdd.toml): without them a mod's base is unknown and its
    // walls are built of the default base.
    wce_walls::profile::load(&wce_tile::user_files::tables_dir(), GameProfile::ATTILA.key, &mods);
    let mut c = Config::new(std::path::PathBuf::from(game), GameProfile::ATTILA);
    c.mod_packs = Some(mods);
    let vfs = Vfs::mount(&c).map_err(|e| e.to_string())?;
    let schema = rpfm_lib::schema::Schema::load(std::path::Path::new(schema), None).map_err(|e| e.to_string())?;
    let project = TileProject::open(std::path::Path::new(project)).map_err(|e| e.to_string())?;
    let unit = project.unit_scale;
    let ground = |x: f64, z: f64| project.height_at(x / unit, z / unit);
    let mut scene = project.scene.clone();
    let lowered = wce_walls::export::lower_walls(&mut scene, &ground, &vfs, &schema, PREFIX, None, &[])?;
    let generated = lowered.files.into_iter().filter(|(n, _)| n.ends_with("_tech.cs2.parsed")).collect::<std::collections::HashMap<_, _>>();

    // The generated pieces' columns.
    let mut ends: Vec<(usize, String, Double3, [f64; 2])> = vec![];
    for e in scene.find_all("BUILDING_INSTANCE") {
        let key = scene.doc().get(e, "key").unwrap_or_default();
        if !key.starts_with(PREFIX) {
            continue;
        }

        let path = format!("rigidmodels/buildings/{key}/{key}_tech.cs2.parsed");
        let bytes = generated.get(&path).ok_or_else(|| format!("{key}: no logic file"))?;
        let j = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).map_err(|e| e.to_string())?;
        let w = world_transform(&scene, e);
        for d in j.pieces().iter().flat_map(|p| p.destructs()) {
            for f in d.file_refs().iter().filter(|f| f.name().contains("bridgingcolumn")) {
                let t = f.transform();
                let g = |m: f32| f64::from(m);
                let (p, x) = (
                    w.position + w.rotation * Double3::new(g(t.m30()), g(t.m31()), g(t.m32())),
                    w.rotation * Double3::new(g(t.m00()), g(t.m01()), g(t.m02())),
                );
                ends.push((e, key.clone(), p, [x.x, x.z]));
            }
        }
    }

    let generated_ends = ends.len();

    // The game's pieces' frame ends.
    let extent = |k: &str| {
        let b = vfs.read(&format!("rigidmodels/buildings/{k}/{k}_tech.cs2.parsed")).ok()?;
        wce_walls::logic::joint_extent_x(&b).ok().map(|(a, b)| (f64::from(a), f64::from(b)))
    };
    ends.extend(
        wce_walls::scene::anchors(
            &scene,
            &extent,
            &|k| {
                vfs.read(&format!("rigidmodels/buildings/{k}/{k}_tech.cs2.parsed")).map(|b| wce_walls::kit::joints(&b)).unwrap_or_default()
            },
            &|e| wce_walls::scene::own_scale(&scene, e),
        )
        .into_iter()
        .map(|a| (a.elem, a.key.clone(), Double3::new(a.at[0], a.at[1], a.at[2]), a.axis)),
    );

    // Each generated end's nearest end of another piece.
    let (mut joints, mut mitres, mut open, mut bad) = (0, 0, 0, 0);
    let wall_of = |k: &str| k.rsplit_once('_').map(|(w, _)| w.to_owned());
    for (i, (e, k, p, ax)) in ends.iter().enumerate().take(generated_ends) {
        let near = ends.iter().enumerate().filter(|(j, o)| *j != i && o.0 != *e).min_by(|a, b| {
            let d = |q: &Double3| (q.x - p.x).hypot(q.z - p.z);
            d(&a.1.2).total_cmp(&d(&b.1.2))
        });
        let Some((j, (_, k2, q, bx))) = near else { continue };
        let d = (q.x - p.x).hypot(q.z - p.z);
        if d > OPEN {
            open += 1;
            continue;
        }

        let dot = (ax[0] * bx[0] + ax[1] * bx[1]) / (ax[0].hypot(ax[1]) * bx[0].hypot(bx[1]));
        let angle = dot.abs().clamp(0.0, 1.0).acos().to_degrees();

        // A mitre: two generated pieces of one wall meeting at an angle, each end on the corner's face (its normal the sum of the two arms'
        // directions; each column's axis points into its own piece). Each arm's centre line crosses the face at its own point (the face
        // goes through the point the arms' lines meet halfway), so the ends may lie apart along the face, never across it.
        if j < generated_ends && angle > ANGLE && wall_of(k) == wall_of(k2) {
            let unit = |v: [f64; 2]| {
                let l = v[0].hypot(v[1]).max(1e-12);
                [v[0] / l, v[1] / l]
            };
            let (a, b) = (unit(*ax), unit(*bx));
            let m = unit([b[0] - a[0], b[1] - a[1]]);
            let across = ((q.x - p.x) * m[0] + (q.z - p.z) * m[1]).abs();
            let along = ((q.x - p.x) * -m[1] + (q.z - p.z) * m[0]).abs();
            let ok = across <= EXACT && (q.y - p.y).abs() <= EXACT && along <= MITRE_ALONG;
            mitres += 1;
            bad += usize::from(!ok);
            if !ok {
                println!(
                    "{k} -> {k2} at ({:.2}, {:.2}, {:.2}): a mitre of {angle:.2} degrees, {across:.4} across its face, {along:.3} along it,                      {:+.3} in height  <- PROBLEM",
                    p.x,
                    p.y,
                    p.z,
                    q.y - p.y
                );
            }

            continue;
        }

        let ok = d <= EXACT && (q.y - p.y).abs() <= EXACT && angle <= ANGLE;
        joints += 1;
        bad += usize::from(!ok);
        if !ok {
            println!(
                "{k} -> {k2} at ({:.2}, {:.2}, {:.2}): {d:.3} apart, {:+.3} in height, {angle:.2} degrees  <- PROBLEM",
                p.x,
                p.y,
                p.z,
                q.y - p.y
            );
        }
    }

    println!("{generated_ends} ends of generated pieces: {joints} joints, {mitres} mitre ends, {open} open, {bad} off");
    if bad > 0 {
        return Err(format!("{bad} joint(s) off"));
    }

    println!("all passed");
    Ok(())
}
