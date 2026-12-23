//! Three Kingdoms' terrain meshes through WCE's writer (`terrain_mesh::rmv2_as(Bob::ThreeKingdoms, ..)`): each `mesh.rigid_model_v2`
//! below the folders is read into its vertices (f16 x, height, z, alpha), its triangles (the blocks' indices to the whole mesh's
//! vertices, the triangle a full block repeats at the start of the next one counted once) and which of them are the surface's (each
//! block's first `surface` indices), written again, and compared byte for byte. Meshes with a river block or other than one LOD are
//! reported apart.
//!
//!   cargo run --release -p wce_tile_io --example tk_mesh_check -- <folder>...

use std::path::{Path, PathBuf};

use wce_tile_io::three_kingdoms::mesh_file;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.file_name().is_some_and(|n| n == "mesh.rigid_model_v2") {
            out.push(p);
        }
    }
}

fn u32_at(d: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]])
}

fn main() {
    let mut files = vec![];
    for a in std::env::args().skip(1) {
        walk(Path::new(&a), &mut files);
    }

    let (mut same, mut other) = (0, vec![]);
    let mut skipped = vec![];
    for f in &files {
        let Ok(d) = std::fs::read(f) else { continue };
        match mesh_file::read(&d) {
            Ok(m) => {
                let mut out = m.write();
                // 0xa5 .. 0xa7, the LOD record's last bytes, vary from file to file (00 61 00, ff ff ff, 00 20 00: what was in the
                // buffer); they are not compared.
                if out.len() >= 0xa8 && d.len() >= 0xa8 {
                    out[0xa5..0xa8].copy_from_slice(&d[0xa5..0xa8]);
                }

                // Each block's bounds are of the f32 positions before their rounding to f16 (the desert's are its height map's range
                // to the last digit); this check has only the f16 ones: the bounds are taken from the file, the rest compared.
                if out.len() == d.len() {
                    let mut p = u32_at(&d, 0x98) as usize;
                    for _ in 0..u32_at(&d, 0x8c) {
                        out[p + 24..p + 48].copy_from_slice(&d[p + 24..p + 48]);
                        // the shader name's 32 bytes past its terminator: uninitialised in BOB's files
                        let end = d[p + 48..p + 80].iter().position(|&c| c == 0).map_or(32, |e| e + 1);
                        if out[p + 48..p + 48 + end] == d[p + 48..p + 48 + end] {
                            out[p + 48 + end..p + 80].copy_from_slice(&d[p + 48 + end..p + 80]);
                        }
                        p += u32_at(&d, p + 4) as usize;
                    }
                }
                if out == d {
                    same += 1;
                } else {
                    let at = out.iter().zip(&d).position(|(a, b)| a != b);
                    other.push(format!("{}: differs at {at:?} (sizes {} / {})", f.display(), out.len(), d.len()));
                }
            }

            Err(e) => skipped.push(format!("{}: {e}", f.display())),
        }
    }

    println!("{} meshes: {same} written back byte for byte, {} differ, {} skipped", files.len(), other.len(), skipped.len());
    for o in other.iter().take(10) {
        println!("DIFF {o}");
    }

    for s in skipped.iter().take(5) {
        println!("SKIP {s}");
    }
}
