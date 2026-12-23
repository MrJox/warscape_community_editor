//! Three Kingdoms' terrain meshes read back (`mesh.rigid_model_v2`, `outfield_mesh.rigid_model_v2`), as `terrain_mesh::rmv2_as` writes
//! them. docs/formats/three_kingdoms_terrain.md.

use std::collections::HashSet;

use crate::attila::river::f16;
use crate::attila::terrain_mesh::{Vertex, rmv2_as};
use crate::conventions::Bob;

/// A terrain mesh as its file has it.
#[derive(Clone, Debug, Default)]
pub struct MeshFile {
    /// The blocks' vertices one after another (their positions as the file's halfs): a vertex two blocks use is there twice.
    pub vertices: Vec<Vertex>,

    /// The triangles in the builder's order (a, b, c), the one a full block repeats at the start of the next counted once.
    pub triangles: Vec<[u32; 3]>,

    /// Which of them are the ground's, not the skirts': each block's first indices.
    pub surface: HashSet<[u32; 3]>,

    /// The tile's size and its samples a row, as every block repeats them.
    pub size: (u32, u32),
    pub row: u32,
}

impl MeshFile {
    /// The mesh as its file.
    pub fn write(&self) -> Vec<u8> {
        let surface = |t: &[u32; 3]| self.surface.contains(t);
        rmv2_as(Bob::ThreeKingdoms, &self.vertices, &self.triangles, surface, self.size, self.row, &Default::default())
    }
}

/// Reads a terrain mesh.
///
/// # Errors
///
/// Another version, more than one LOD, a block of another type, or a file that ends early.
pub fn read(d: &[u8]) -> Result<MeshFile, String> {
    let u32_at = |p: usize| {
        d.get(p..).and_then(|d| d.first_chunk::<4>()).map(|b| u32::from_le_bytes(*b)).ok_or_else(|| format!("truncated at {p:#x}"))
    };
    let u16s = |p: usize, n: usize| {
        let bytes = d.get(p..).and_then(|d| d.get(..n.checked_mul(2)?)).ok_or_else(|| format!("truncated at {p:#x}"))?;
        Ok::<_, String>(bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<u16>>())
    };
    if d.get(..4) != Some(b"RMV2") || u32_at(4)? != 8 || u32_at(8)? != 1 {
        return Err("not a version 8 RMV2 of one LOD".into());
    }

    let mut out = MeshFile::default();
    let mut p = u32_at(0x98)? as usize;
    let mut last_values: Vec<[u16; 4]> = vec![];
    for _ in 0..u32_at(0x8c)? {
        if u32_at(p)? != 0x60 {
            return Err(format!("a block of type {:#x}", u32_at(p)?));
        }

        let [len, head, vertices, index_at, indices] = [4, 8, 12, 16, 20].map(|o| u32_at(p + o).map(|v| v as usize));
        let trailer = p + 112 + 32;
        out.size = (u32_at(trailer)?, u32_at(trailer + 4)?);
        out.row = u32_at(trailer + 8)?;
        let surface = u32_at(trailer + 20)? as usize;
        let halfs = u16s(p + head?, vertices? * 4)?;
        let values = halfs.as_chunks::<4>().0.to_vec();
        let mut local: Vec<u32> = (0..values.len()).map(|i| (out.vertices.len() + i) as u32).collect();
        out.vertices.extend(values.iter().map(|h| {
            let [x, y, z, alpha] = h.map(f16);
            Vertex { x, h: y, z, normal: [0.0; 3], alpha, fringe: false }
        }));

        let raw = u16s(p + index_at?, indices?)?;
        if raw.iter().any(|&i| i as usize >= values.len()) {
            return Err(format!("a block at {p:#x} with an index past its vertices"));
        }

        // a full block's last triangle starts the next block again: the same vertices (by value), counted once
        if let (Some(last), true) = (out.triangles.last(), raw.len() >= 3) {
            // the stored order (b, a, c) of the previous block's last triangle
            let stored = [last[1], last[0], last[2]];
            if (0..3).all(|c| last_values.get(c) == Some(&values[raw[c] as usize])) {
                for c in 0..3 {
                    local[raw[c] as usize] = stored[c];
                }
            }
        }

        for (k, c) in raw.as_chunks::<3>().0.iter().enumerate() {
            // stored as (b, a, c): the builder's triangle is (a, b, c)
            let tri = [c[1], c[0], c[2]].map(|i| local[i as usize]);
            if k * 3 < surface {
                out.surface.insert(tri);
            }

            if k != 0 || out.triangles.last() != Some(&tri) {
                out.triangles.push(tri);
            }
        }

        last_values = raw.last_chunk::<3>().map(|t| t.iter().map(|&i| values[i as usize]).collect()).unwrap_or_default();
        p += len?;
    }

    Ok(out)
}
