//! Makes the LODs of the game's own models again and checks them: `lod_check <game folder> [every nth model] [only paths with this]`.
//!
//! Checked: the written file reads back the same, LOD 0 keeps its bytes, every vertex is one of LOD 0's, no LOD has more triangles than
//! the one before, and a second run gives the same bytes. Printed per kind and LOD: triangles against the game's LOD, outline change and
//! holes, how wrong it looks, and how many are within the limits.

use std::collections::BTreeMap;
use std::time::Instant;

use rayon::prelude::*;
use rpfm_lib::files::rigidmodel::RigidModel;
use wce_lod::{Kind, Settings, generate, levels, refusal, request, wanted};
use wce_vfs::{Config, GameProfile, Vfs};

fn encode(m: &RigidModel) -> Vec<u8> {
    wce_lod::encode(m).expect("the model is written")
}

#[derive(Default)]
struct Sum {
    models: usize,
    share_of_game: Vec<f32>,
    outline: f32,
    holes: f32,
    look: f32,
    within: usize,
}

struct Row {
    kind: Kind,
    level: usize,
    triangles: usize,
    game: Option<usize>,
    outline: f32,
    holes: f32,
    look: f32,
    within: bool,
}

fn check(path: &str, bytes: &[u8]) -> Result<(Vec<Row>, f32), String> {
    let m = wce_formats::rigid_model::decode(bytes)?;
    if refusal(&m).is_some() {
        return Ok((vec![], 0.0));
    }

    let kind = Kind::of(path);
    let have = levels(&m);
    let count = wanted(&m, kind).len();
    let requests: Vec<_> = (1..count).map(|l| request(&m, kind, l, 1.0)).collect();
    let settings = Settings { kind, ..Default::default() };
    let start = Instant::now();
    let (new, made) = generate(&m, &requests, &settings)?;
    let seconds = start.elapsed().as_secs_f32();
    if encode(&m) != bytes {
        return Err("the file as it was isn't written back byte for byte".into());
    }

    let written = encode(&new);
    if wce_formats::rigid_model::decode(&written)? != new {
        return Err("reads back different".into());
    }

    if encode(&generate(&m, &requests, &settings)?.0) != written {
        return Err("a second run differs".into());
    }

    if new.lods()[0].mesh_blocks() != m.lods()[0].mesh_blocks() {
        return Err("LOD 0 changed".into());
    }

    let mut finer = have[0].triangles;
    for (l, lod) in new.lods().iter().enumerate().skip(1) {
        for b in lod.mesh_blocks() {
            if !m.lods()[0].mesh_blocks().iter().any(|o| o.material() == b.material() && o.mesh().name() == b.mesh().name()) {
                return Err(format!("LOD {l}: a mesh LOD 0 lacks"));
            }

            // Markers have indices and no vertices.
            let n = b.mesh().vertices().len();
            if n > 0 && b.mesh().indices().iter().any(|i| usize::from(*i) >= n) {
                return Err(format!("LOD {l}: an index past the vertices"));
            }
        }

        let all: std::collections::HashSet<String> =
            m.lods()[0].mesh_blocks().iter().flat_map(|b| b.mesh().vertices()).map(|v| format!("{v:?}")).collect();
        if lod.mesh_blocks().iter().flat_map(|b| b.mesh().vertices()).any(|v| !all.contains(&format!("{v:?}"))) {
            return Err(format!("LOD {l}: a vertex LOD 0 lacks"));
        }

        let triangles = levels(&new)[l].triangles;
        if triangles > finer {
            return Err(format!("LOD {l}: {triangles} triangles, the LOD before {finer}"));
        }

        finer = triangles;
    }

    let rows = made
        .iter()
        .map(|r| Row {
            kind,
            level: r.level,
            triangles: r.triangles,
            game: have.get(r.level).filter(|l| !l.copy).map(|l| l.triangles),
            outline: r.difference.outline,
            holes: r.difference.holes,
            look: r.look,
            within: r.within,
        })
        .collect();
    Ok((rows, seconds))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let game = a.first().expect("the game's folder");
    let step = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(40usize);
    let only = a.get(2).cloned().unwrap_or_default();
    let mut config = Config::new(game, GameProfile::from_env().clone());
    config.use_mods = false;
    let vfs = Vfs::mount(&config).expect("the game mounts");
    let paths: Vec<String> = vfs
        .list("", "rigid_model_v2")
        .into_iter()
        .filter(|p| !p.starts_with("terrain/") && !p.starts_with("ui/") && p.contains(&only))
        .step_by(step)
        .map(str::to_owned)
        .collect();
    let results: Vec<_> = paths.par_iter().map(|p| (p, vfs.read(p).map_err(|e| e.to_string()).and_then(|b| check(p, &b)))).collect();
    let (mut sums, mut failed, mut slowest) = (BTreeMap::<(String, usize), Sum>::new(), 0, (0.0, ""));
    for (path, r) in &results {
        match r {
            Err(e) => {
                failed += 1;
                println!("FAILED {path}: {e}");
            }

            Ok((rows, seconds)) => {
                // Of a few models: each.
                if results.len() <= 12 || rows.iter().any(|r| r.look > 30.0) {
                    let all: Vec<_> =
                        rows.iter().map(|r| format!("{} ({:.1} {:.1} {:.1})", r.triangles, r.outline, r.holes, r.look)).collect();
                    println!("{path}: {} in {seconds:.1} s", all.join(", "));
                }

                if *seconds > slowest.0 {
                    slowest = (*seconds, path);
                }

                for r in rows {
                    let s = sums.entry((r.kind.name().to_owned(), r.level)).or_default();
                    s.models += 1;
                    s.outline += r.outline;
                    s.holes += r.holes;
                    s.look += r.look;
                    s.within += usize::from(r.within);
                    s.share_of_game.extend(r.game.filter(|g| *g > 0).map(|g| r.triangles as f32 / g as f32));
                }
            }
        }
    }

    println!("kind, LOD: models, triangles / the game's (median), outline %, holes %, look %, within the limits");
    for ((kind, level), mut s) in sums {
        s.share_of_game.sort_by(f32::total_cmp);
        let ratio = s.share_of_game.get(s.share_of_game.len() / 2).map_or("-".to_owned(), |r| format!("{r:.2}"));
        let n = s.models as f32;
        println!(
            "{kind:14} {level}: {:4} {ratio:>5} {:5.1} {:5.1} {:5.1} {:4.0}%",
            s.models,
            s.outline / n,
            s.holes / n,
            s.look / n,
            100.0 * s.within as f32 / n
        );
    }

    println!("{} models, {failed} failed, slowest {:.1} s ({})", results.len(), slowest.0, slowest.1);
    if failed != 0 {
        std::process::exit(1);
    }
}
