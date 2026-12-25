//! Reads every CS2 under some folders to its last byte and checks what refers to what: the materials of the face groups, the bones of the
//! skins. Prints what was read; exits with 1 when a file fails.
//!
//!   cargo run --release -p wce_formats --example cas2_check -- <folder or file> [...] [--sums]
//!
//! `--sums` also prints a line a file with its counts and the sums of its numbers, to compare with another reader's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use wce_formats::cas2::{Attributes, Cas2File, Cas2Mesh, Cas2Surface, Track};

fn find(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            find(&e.path(), out);
        }
    } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cs2")) {
        out.push(p.to_owned());
    }
}

fn sum<const N: usize>(v: &[[f32; N]]) -> f64 {
    v.iter().flatten().map(|&x| f64::from(x)).sum()
}

fn track<const N: usize>(t: &Option<Track<[f32; N]>>) -> f64 {
    t.as_ref().map_or(0.0, |t| sum(&t.values) + t.keys.iter().map(|&k| f64::from(k)).sum::<f64>())
}

fn attributes(a: &Attributes) -> f64 {
    let ints = a.ints.iter().filter_map(|a| a.1.as_ref()).flat_map(|t| &t.values).map(|&i| f64::from(i as u32)).sum::<f64>();
    let floats = a.floats.iter().filter_map(|a| a.1.as_ref()).flat_map(|t| &t.values).map(|&f| f64::from(f)).sum::<f64>();
    let letters = a.strings.iter().map(|(k, v)| k.chars().count() + v.iter().map(|s| s.chars().count()).sum::<usize>()).sum::<usize>();
    ints + floats + letters as f64
}

/// A mesh's material that is not there.
fn broken(m: &Cas2Mesh, materials: usize) -> Option<String> {
    let g = m.groups.iter().find(|g| g.1 < -1 || g.1 >= materials as i32)?;
    Some(format!("{}: material {} of {materials}", m.object.name, g.1))
}

fn main() {
    let (mut files, mut sums) = (vec![], false);
    for a in std::env::args().skip(1) {
        if a == "--sums" { sums = true } else { find(Path::new(&a), &mut files) }
    }

    files.sort();
    let next = AtomicUsize::new(0);
    let done = Mutex::new((BTreeMap::<String, usize>::new(), BTreeMap::<usize, String>::new(), 0usize));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    let read = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| Cas2File::parse(&b).map_err(|e| e.to_string()));
                    let mut lines = vec![];
                    let mut count = BTreeMap::<String, usize>::new();
                    let mut failed = false;
                    let mut add = |k: String, n: usize| *count.entry(k).or_default() += n;
                    match read {
                        Err(e) => {
                            failed = true;
                            lines.push(format!("FAILED {}: {e}", path.display()));
                        }
                        Ok(f) => {
                            add(format!("version {}", f.version), 1);
                            for (what, n) in [
                                ("cameras", f.cameras.len()),
                                ("rigid meshes", f.meshes.len()),
                                ("skinned meshes", f.skinned.len()),
                                ("line objects", f.lines.len()),
                                ("nodes", f.nodes.len()),
                                ("materials", f.materials.len()),
                            ] {
                                add(what.into(), n);
                            }

                            if let Some(t) = &f.frame_track {
                                add("frame tracks".into(), 1);
                                add("values in them that are not -1".into(), t.values.iter().filter(|&&v| v != -1).count());
                            }

                            f.other.iter().for_each(|c| add(format!("chunks of the unread type {}", c.kind), 1));
                            for m in &f.materials {
                                match &m.surface {
                                    Cas2Surface::Standard(s) => {
                                        add("standard material maps".into(), s.maps.len());
                                        add("standard materials with unread maps".into(), usize::from(!s.unread.is_empty()));
                                    }
                                    Cas2Surface::Shader(_) => {}
                                    Cas2Surface::Unknown(kind, _) => add(format!("materials of the unread type {kind}"), 1),
                                }
                            }

                            let meshes = || f.meshes.iter().chain(f.skinned.iter().map(|s| &s.mesh));
                            for e in meshes().filter_map(|m| broken(m, f.materials.len())) {
                                failed = true;
                                lines.push(format!("BROKEN {}: {e}", path.display()));
                            }

                            let bones = || f.skinned.iter().flat_map(|s| &s.skin).flat_map(|s| &s.bones);
                            if let Some(b) = bones().find(|b| b.0 as usize >= f.nodes.len()) {
                                failed = true;
                                lines.push(format!("BROKEN {}: bone {} of {} nodes", path.display(), b.0, f.nodes.len()));
                            }

                            if sums {
                                let text = f.materials.iter().map(|m| match &m.surface {
                                    Cas2Surface::Shader(s) => s.textures.iter().map(|t| t.0.len() + t.1.chars().count()).sum::<usize>(),
                                    _ => 0,
                                });
                                let per_mesh = |g: &dyn Fn(&Cas2Mesh) -> f64| meshes().map(g).sum::<f64>();
                                let numbers = [
                                    f64::from(f.timeline.end - f.timeline.start),
                                    per_mesh(&|m| m.positions.len() as f64),
                                    per_mesh(&|m| sum(&m.positions)),
                                    per_mesh(&|m| sum(&m.normals)),
                                    per_mesh(&|m| sum(&m.colours)),
                                    per_mesh(&|m| m.uvs.iter().map(|u| sum(u)).sum()),
                                    per_mesh(&|m| m.faces.iter().flatten().map(|&i| f64::from(i)).sum()),
                                    per_mesh(&|m| m.groups.iter().map(|g| f64::from(g.1)).sum()),
                                    bones().map(|b| f64::from(b.0) + f64::from(b.1)).sum(),
                                    f.skinned.iter().flat_map(|s| &s.skin).map(|s| sum(&[s.position, s.normal])).sum(),
                                    f.lines.iter().flat_map(|l| &l.lines).map(|l| sum(&l.points) + l.segments.len() as f64).sum(),
                                    // The root is left out: the other reader has no tracks for it.
                                    f.nodes.iter().skip(1).map(|n| track(&n.position) + track(&n.rotation)).sum(),
                                    f.nodes.iter().skip(1).map(|n| attributes(&n.attributes) + f64::from(n.parent)).sum(),
                                    meshes().map(|m| attributes(&m.object.attributes)).sum(),
                                    text.sum::<usize>() as f64,
                                ];
                                let numbers = numbers.map(|n| format!("{n:.3}")).join("\t");
                                lines.push(format!("SUMS\t{}\t{numbers}", path.display()));
                            }
                        }
                    }

                    let mut d = done.lock().expect("no panic while held");
                    count.into_iter().for_each(|(k, n)| *d.0.entry(k).or_default() += n);
                    d.1.insert(i, lines.join("\n"));
                    d.2 += usize::from(failed);
                }
            });
        }
    });
    let (count, lines, failed) = done.into_inner().expect("no panic while held");
    lines.values().filter(|l| !l.is_empty()).for_each(|l| println!("{l}"));
    count.iter().filter(|c| *c.1 > 0).for_each(|(k, n)| println!("{n:9} {k}"));
    println!("{} files, {failed} failed", files.len());
    std::process::exit(i32::from(failed > 0 || files.is_empty()));
}
