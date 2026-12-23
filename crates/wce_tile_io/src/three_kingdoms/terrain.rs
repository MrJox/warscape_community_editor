//! Three Kingdoms' battle-tile terrain as BOB compiles it ("Process Terry tile (heightmap)"): `mesh.rigid_model_v2`,
//! `outfield_mesh.rigid_model_v2`, `shadow_mesh.rigid_model_v2` and `hf_height_map.compressed_map` from the tile's height field.
//!
//! Byte for byte BOB's files on a corpus of 8 battle-tile projects compiled by BOB (`tk_battle_terrain_parity`). The float operations keep
//! BOB's order, since the merger's decisions depend on them. What a tile's mask leaves out is measured on the game's own meshes
//! (`tk_masked_mesh_check`).

use crate::attila::bob_tile::{dds_dxt5, subtile_valid};
use crate::attila::terrain_mesh::{EDGE, FREE, FRINGE, FRINGE_KEPT, LOCKED, MeshKind, Vertex, add_fringe, merge_as, rmv2_as};
use crate::conventions::Bob;

/// The mesh being made ([`build`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `mesh.rigid_model_v2`: every sample.
    Mesh,
    /// `outfield_mesh.rigid_model_v2`: every 16th sample (density 128).
    Outfield,
}

impl Mode {
    /// The samples from one vertex of the grid to the next.
    pub fn step(self, field: &Field) -> usize {
        let step = match self {
            Self::Mesh => 1,
            Self::Outfield => 1 << (usize::from(field.density == 0x80) + 3),
        };
        step.min(field.w).min(field.h).min(if field.mask.is_empty() { usize::MAX } else { field.density })
    }

    /// The lattice of samples the merger keeps.
    pub fn spacing(self) -> usize {
        match self {
            Self::Mesh => INFIELD_FIXED,
            Self::Outfield => OUTFIELD_FIXED,
        }
    }
}

/// BOB's settings defaults (bob_tile: `infield_fixed_vertex_interval`, `outfield_fixed_vertex_interval`).
const INFIELD_FIXED: usize = 16;
const OUTFIELD_FIXED: usize = 0x800;
/// The skirt depth.
const SKIRT_DEPTH: f32 = 10.0;
/// `conversion_params.triangle_decimation_angle_factors0` of the game's battle tile database (`_settings.bin`).
pub const BATTLE_ANGLE_FACTOR: f32 = 20.0;

/// A tile's height field and its database numbers.
pub struct Field<'a> {
    /// Row-major samples, `w * h` (1025 x 1025 for an 8 x 8 tile at density 128), row 0 at z = 0.
    pub heights: &'a [f32],
    pub w: usize,
    pub h: usize,
    /// Samples per cell edge (`triangle_density`).
    pub density: usize,
    /// The tile's size in cells.
    pub cells: (usize, usize),
    /// The entry's mask (`bob_tile::entry_mask`), its first row the tile's far edge (the last rows of `heights`); empty for a tile
    /// without one.
    pub mask: &'a [bool],
    pub normal_strength: f32,
}

impl Field<'_> {
    /// Whether a cell is the tile's, `z` counted from the far edge as the mask's rows.
    fn cell_from_far(&self, x: i64, z: i64) -> bool {
        subtile_valid(self.mask, self.cells.0, self.cells.1, x as i32, z as i32)
    }

    /// Whether the square of samples from (`c`, `r`) to (`c2`, `r2`) has ground: one of its corners stands in a cell of the tile's. The
    /// corners' rows are counted from the far edge, so a masked tile's ground goes a square further than its cells where x begins and
    /// where z ends (x 255 to 768 and z 256 to 769 for the cells from 256 to 768).
    fn has_square(&self, (c, r): (usize, usize), (c2, r2): (usize, usize)) -> bool {
        let far = self.cells.1 * self.density;
        let corner = |c: usize, r: usize| self.cell_from_far((c / self.density) as i64, ((far - r) / self.density) as i64);
        self.mask.is_empty() || corner(c, r) || corner(c, r2) || corner(c2, r) || corner(c2, r2)
    }

    /// The samples the ground reaches: all of them on a tile without a mask.
    pub fn ground(&self) -> Vec<bool> {
        let mut out = vec![self.mask.is_empty(); self.w * self.h];
        if self.mask.is_empty() {
            return out;
        }

        for r in 0..self.h - 1 {
            for c in (0..self.w - 1).filter(|&c| self.has_square((c, r), (c + 1, r + 1))) {
                for i in [r * self.w + c, (r + 1) * self.w + c] {
                    out[i..i + 2].fill(true);
                }
            }
        }
        out
    }
}

/// A built mesh: positions (before half-float quantisation), whether each is a skirt's, and the triangles, the skirts' last.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub fringe: Vec<bool>,
    pub triangles: Vec<[u32; 3]>,
}

/// Builds one of the tile's meshes (tooldatabuilder `FUN_1800d9c60`): the grid, its merger flags, skirts, the triangle merger at
/// `angle_factor` degrees, first-use renumbering and the skirt triangles last.
pub fn build(field: &Field, mode: Mode, angle_factor: f32) -> Mesh {
    let (w, h, density) = (field.w, field.h, field.density);
    let coarse = mode != Mode::Mesh;
    let (step, spacing) = (mode.step(field), mode.spacing());
    let edge_lattice = if coarse { 0x800 } else { 8 };
    let f = 128.0 / density as f32;
    let valid = |cx: i64, cz: i64| field.cell_from_far(cx, field.cells.1 as i64 - 1 - cz);

    let slopes = normals(field.heights, w, h, field.normal_strength);
    let mut vertices = Vec::with_capacity(w * h + 2 * (w + h));
    let mut flags = Vec::with_capacity(w * h + 2 * (w + h));
    for r in 0..h {
        for c in 0..w {
            let (x, z, i) = (c as f32 * f, r as f32 * f, r * w + c);
            vertices.push(Vertex { x, h: field.heights[i], z, normal: slopes[i], alpha: 0.0, fringe: false });
            flags.push(grid_flag(r, c, w, h, density, step, spacing, edge_lattice, &valid));
        }
    }

    // quads: the last of a row or column stretches to the edge
    let mut tris: Vec<[u32; 3]> = vec![];
    if h != step {
        let mut r = 0;
        while r < h - step {
            let vs = if r + step < h - step { step } else { h - r - 1 };
            let mut c = 0;
            while c < w - step {
                let hs = if c + step < w - step { step } else { w - c - 1 };
                let (a, b) = (r * w + c, (r + vs) * w + c);
                let (cc, d) = (a + hs, b + hs);
                if field.has_square((c, r), (c + hs, r + vs)) {
                    tris.push([a as u32, b as u32, cc as u32]);
                    tris.push([b as u32, d as u32, cc as u32]);
                }
                c += step;
            }
            r += step;
        }
    }

    if field.mask.is_empty() {
        edge_skirts(w, h, MeshKind { step, modulus: spacing }, &mut vertices, &mut flags, &mut tris)
    } else {
        cell_skirts(field, step, &mut vertices, &mut flags, &mut tris)
    }
    let merged = merged(&vertices, &flags, &tris, angle_factor);

    // VERTEX_LIST_CLEANER: first-use renumbering
    let mut remap = vec![u32::MAX; vertices.len()];
    let mut positions = vec![];
    let mut is_fringe = vec![];
    let mut triangles = Vec::with_capacity(merged.len());
    for tri in &merged {
        triangles.push(tri.map(|q| {
            let q = q as usize;
            if remap[q] == u32::MAX {
                remap[q] = positions.len() as u32;
                positions.push([vertices[q].x, vertices[q].h, vertices[q].z]);
                is_fringe.push(vertices[q].fringe);
            }

            remap[q]
        }));
    }
    // "Sort fringes": the triangles touching a skirt vertex last, in order
    triangles.sort_by_key(|t| t.iter().any(|&i| is_fringe[i as usize]));
    Mesh { positions, fringe: is_fringe, triangles }
}

/// The skirts of a tile without a mask ([`add_fringe`]); which of their vertices are kept goes by metres, not by samples.
fn edge_skirts(w: usize, h: usize, kind: MeshKind, vertices: &mut Vec<Vertex>, flags: &mut Vec<u8>, tris: &mut Vec<[u32; 3]>) {
    add_fringe(vertices, flags, tris, w, h, kind);
    for (v, flag) in vertices.iter().zip(flags).skip(w * h) {
        let (x, z) = (v.x as usize, v.z as usize);
        let corner = (x == 0 || x == w - 1) && (z == 0 || z == h - 1);
        let on_lattice = x < w && z < h && x.is_multiple_of(kind.modulus) && z.is_multiple_of(kind.modulus);
        *flag = if corner || on_lattice { FRINGE_KEPT } else { FRINGE };
    }
}

/// The skirts of a tile with a mask (`FUN_1800dcf00`): per cell of the tile's, from the far edge, each side whose neighbour is not one
/// (left, right, further, nearer), its samples from the far edge or from the left each copied twice, as they are and lower. None of these
/// is merged: every triangle at them is upright.
fn cell_skirts(field: &Field, step: usize, vertices: &mut Vec<Vertex>, flags: &mut Vec<u8>, tris: &mut Vec<[u32; 3]>) {
    let (d, w) = (field.density, field.w);
    for cz in 0..field.cells.1 {
        for cx in (0..field.cells.0).filter(|&cx| field.cell_from_far(cx as i64, cz as i64)) {
            let at = |c: usize, from_far: usize| (field.h - 1 - from_far) * w + c;
            let (c0, r0) = (cx * d, cz * d);
            // the triangles of a side's two samples i, j: each a top t and a bottom b
            type Winding = fn(u32, u32, u32, u32) -> [[u32; 3]; 2];
            let sides: [(i64, i64, &dyn Fn(usize) -> usize, Winding); 4] = [
                (-1, 0, &|i| at(c0, r0 + i), |ti, bi, tj, bj| [[tj, bi, ti], [tj, bj, bi]]),
                (1, 0, &|i| at(c0 + d, r0 + i), |ti, bi, tj, bj| [[ti, bi, tj], [bi, bj, tj]]),
                (0, -1, &|i| at(c0 + i, r0), |ti, bi, tj, bj| [[tj, ti, bi], [tj, bi, bj]]),
                (0, 1, &|i| at(c0 + i, r0 + d), |ti, bi, tj, bj| [[tj, bi, ti], [bj, bi, tj]]),
            ];
            for (dx, dz, sample, winding) in sides {
                if field.cell_from_far(cx as i64 + dx, cz as i64 + dz) {
                    continue;
                }

                let mut last = None;
                for i in (0..=d).step_by(step) {
                    let (at, top) = (vertices.len() as u32, vertices[sample(i)]);
                    vertices.extend([top, Vertex { h: top.h - SKIRT_DEPTH, fringe: true, ..top }]);
                    if let Some((t, b)) = last {
                        tris.extend(winding(t, b, at, at + 1));
                    }
                    last = Some((at, at + 1));
                }
            }
        }
    }
    flags.resize(vertices.len(), LOCKED);
}

#[allow(clippy::too_many_arguments)]
fn grid_flag(
    row: usize,
    col: usize,
    w: usize,
    h: usize,
    density: usize,
    step: usize,
    spacing: usize,
    edge_lattice: usize,
    valid: &dyn Fn(i64, i64) -> bool,
) -> u8 {
    let floor = |v: f32| v.floor() as i64;
    let (d, rf, cf, sf) = (density as f32, row as f32, col as f32, step as f32);
    let (ri, ci, di) = (row as i64, col as i64, density as i64);
    let bad = !valid(floor((cf - sf) / d), ri / di)
        || !valid(floor((sf + cf) / d), ri / di)
        || !valid(ci / di, floor((sf + rf) / d))
        || !valid(ci / di, floor((rf - sf) / d));
    let lattice = if bad { 1 } else { spacing };
    let flag = if bad { LOCKED } else { FREE };
    let edge = col == 0 || row == 0 || col == w - 1 || row == h - 1;
    if (col == 0 || col == w - 1) && (row == 0 || row == h - 1) {
        return LOCKED;
    }
    if col.is_multiple_of(lattice) && row.is_multiple_of(lattice) {
        return LOCKED;
    }
    if edge && col.is_multiple_of(edge_lattice) && row.is_multiple_of(edge_lattice) {
        return LOCKED;
    }
    if edge { EDGE } else { flag }
}

/// `FUN_180147380`: Sobel gradients of the field (÷ 8, clamped at the border), normal = normalise(gx, gy, 1 / normal_strength).
pub fn normals(hgt: &[f32], w: usize, h: usize, normal_strength: f32) -> Vec<[f32; 3]> {
    const K: [f32; 9] = [1.0, 0.0, -1.0, 2.0, 0.0, -2.0, 1.0, 0.0, -1.0];
    let up = 1.0 / normal_strength;
    let mut out = Vec::with_capacity(w * h);
    for j in 0..h {
        for i in 0..w {
            let (mut gx, mut gy) = (0f32, 0f32);
            for r in 0..3 {
                for c in 0..3 {
                    let rr = (j + r).saturating_sub(1).min(h - 1);
                    let cc = (i + c).saturating_sub(1).min(w - 1);
                    let v = hgt[rr * w + cc];
                    gx += v * K[r * 3 + c];
                    gy += v * K[c * 3 + r];
                }
            }
            gx /= 8.0;
            gy /= 8.0;
            let inv = 1.0 / (gx * gx + gy * gy + up * up).sqrt();
            out.push([gx * inv, gy * inv, up * inv]);
        }
    }
    out
}

/// The triangles merged as a tile's are (TRIANGLE_MERGER, tooldatabuilder `rigidmodel_optimise.cpp`), at `angle_factor` degrees.
pub(super) fn merged(vertices: &[Vertex], flags: &[u8], triangles: &[[u32; 3]], angle_factor: f32) -> Vec<[u32; 3]> {
    merge_as(Bob::ThreeKingdoms, vertices, flags, triangles, (angle_factor * 0.017_453_292_f32).cos())
}

/// BOB's float -> half conversion (its rounding, not IEEE's nearest-even everywhere).
pub fn half_bits(x: f32) -> u16 {
    let u = x.to_bits();
    let sign = (u >> 16) & 0x8000;
    let e = (u >> 23) & 0xff;
    let h = if e > 0x8e {
        sign | 0x7c00
    } else if e > 0x70 {
        let mut v = u & 0x7fff_ffff;
        v = v.wrapping_add((v.wrapping_sub(1) & v) & 0x1fff);
        (((v >> 13) & 0x3ff) | ((((v >> 23).wrapping_add(0x10)).wrapping_mul(0x400)) & 0xffff) | sign) & 0xffff
    } else if e > 0x66 {
        let mut m = u & 0x7f_ffff;
        let sh = (e + 0x99) & 0x1f;
        if ((m << sh) & 0x3f_ffff) > 0x200 {
            let r = (0x7f_ffffu32 >> sh) & m;
            m = m.wrapping_add(r.wrapping_sub(1) & r);
        }
        m = (m + 0x80_0000) >> ((0x7e - e) & 0x1f);
        (m & 0xffff) | sign
    } else {
        sign | u32::from((u & 0x7fff_ffff) > 0x3300_0400)
    };
    h as u16
}

/// An RMV2 v8 with no LOD (a height field's shadow mesh): 140 bytes.
pub fn empty_model() -> Vec<u8> {
    let mut b = vec![0u8; 140];
    b[..4].copy_from_slice(b"RMV2");
    b[4..8].copy_from_slice(&8u32.to_le_bytes());
    b
}

/// A mesh as BOB writes it ([`rmv2_as`]).
fn mesh_file(mesh: &Mesh, field: &Field) -> Vec<u8> {
    let vertex = |(p, &fringe): (&[f32; 3], &bool)| Vertex { x: p[0], h: p[1], z: p[2], normal: [0.0; 3], alpha: 0.0, fringe };
    let vertices: Vec<Vertex> = mesh.positions.iter().zip(&mesh.fringe).map(vertex).collect();
    let surface = |t: &[u32; 3]| !t.iter().any(|&i| mesh.fringe[i as usize]);
    // in samples: the game's tiles of a coarser density (12 x 12 cells of 32: 384)
    let extent = ((field.w - 1) as u32, (field.h - 1) as u32);
    rmv2_as(Bob::ThreeKingdoms, &vertices, &mesh.triangles, surface, extent, field.w as u32, &Default::default())
}

/// tooldatabuilder `FUN_1800dc250`: a mesh rasterised into a height field; each covered cell (trunc(s · z), trunc(s · x)) is
/// overwritten by the last triangle over it. Float32 in BOB's order.
pub fn rasterise(field: &mut [f32], width: usize, height: usize, v: &[[f32; 3]], triangles: &[[u32; 3]], scale: f32) {
    const LO: f32 = -1e-4;
    const HI: f32 = 1.0001;
    for tri in triangles {
        let (a, b, c) = (v[tri[0] as usize], v[tri[1] as usize], v[tri[2] as usize]);
        let (ax, az, bx, bz, cx, cz) = (a[0] as i32, a[2] as i32, b[0] as i32, b[2] as i32, c[0] as i32, c[2] as i32);
        let (x0, x1) = (ax.min(bx).min(cx), ax.max(bx).max(cx));
        let (z0, z1) = (az.min(bz).min(cz), az.max(bz).max(cz));
        for z in z0 - 1..z1 + 1 {
            for x in x0 - 1..x1 + 1 {
                let (d22, d25, d23, d26) = (b[2] - a[2], b[0] - a[0], c[2] - a[2], c[0] - a[0]);
                let (p27, p24) = (z as f32 - a[2], x as f32 - a[0]);
                let dot00 = d22 * d22 + d25 * d25;
                let dot01 = d23 * d22 + d26 * d25;
                let dot11 = d23 * d23 + d26 * d26;
                let dot02 = p27 * d22 + p24 * d25;
                let dot12 = p27 * d23 + p24 * d26;
                let den = dot11 * dot00 - dot01 * dot01;
                if den == 0.0 {
                    continue;
                }
                let inv = 1.0 / den;
                let u = (dot02 * dot11 - dot12 * dot01) * inv;
                let w = (dot12 * dot00 - dot02 * dot01) * inv;
                let t = (1.0 - u) - w;
                if !((LO..=HI).contains(&t) && (LO..=HI).contains(&u) && (LO..=HI).contains(&w)) {
                    continue;
                }
                let px = scale * x as f32;
                if !(0.0 <= px && px < width as f32) {
                    continue;
                }
                let pz = scale * z as f32;
                if !(0.0 <= pz && pz < height as f32) {
                    continue;
                }
                field[pz as i64 as usize * width + px as i64 as usize] = w * c[1] + u * b[1] + t * a[1];
            }
        }
    }
}

/// `hf_height_map.compressed_map` (mode 0): the decimated mesh rasterised back onto the vertex grid (0 where a mask leaves the ground
/// out), normalised to its own range: v = trunc((h − lo) · (1 / (hi − lo)) · 65535); a flat field is all 0 with lo = hi = 0.
pub fn hf_height_map(field: &Field, mesh: &Mesh) -> Vec<u8> {
    let (w, h) = (field.w, field.h);
    let mut raster = vec![0f32; w * h];
    rasterise(&mut raster, w, h, &mesh.positions, &mesh.triangles, 1.0 / (128.0 / field.density as f32));
    let (mut lo, mut hi) = raster.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let mut px = vec![0u16; w * h];
    if hi > lo {
        let inv = 1.0 / (hi - lo);
        for (p, &v) in px.iter_mut().zip(&raster) {
            *p = ((v - lo) * inv * 65535.0) as u16;
        }
    } else {
        (lo, hi) = (0.0, 0.0);
    }
    wce_formats::compressed_map::CompressedMap::from_pixels(w as u32, h as u32, (16, 16), [0.0, lo, 0.0, 0.0, hi, 0.0], &px).write()
}

/// The tile's terrain files as BOB's heightmap pass writes them: the shadow mesh, the outfield mesh (infield tiles), the mesh and
/// `hf_height_map.compressed_map`.
pub fn terrain_files(field: &Field, infield_tile: bool) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![("shadow_mesh.rigid_model_v2".to_owned(), empty_model())];
    if infield_tile {
        let outfield = build(field, Mode::Outfield, BATTLE_ANGLE_FACTOR);
        out.push(("outfield_mesh.rigid_model_v2".to_owned(), mesh_file(&outfield, field)));
    }
    let mesh = build(field, Mode::Mesh, BATTLE_ANGLE_FACTOR);
    out.push(("mesh.rigid_model_v2".to_owned(), mesh_file(&mesh, field)));
    out.push(("hf_height_map.compressed_map".to_owned(), hf_height_map(field, &mesh)));
    out
}

/// Which of the 8 blend channels hold any weight (channel 0, the base, always counts).
pub fn used_blend_channels(blend8: &[u8]) -> [bool; 8] {
    let mut used = [false; 8];
    used[0] = true;
    for (i, &v) in blend8.iter().enumerate() {
        if v != 0 {
            used[i & 7] = true;
        }
    }
    used
}

/// `blend0.dds` and `blend1.dds` (TOOLDATABUILDER `convert_blend_map`) from the 8-channel blend map (`w * h * 8` bytes): the used
/// channels in order, four a texture (R, G, B, A), the weights as `QTU::TerrainMap::data_composited` gives them (channel 0 takes up the
/// float sum's error), DXT5 as BOB compresses it. None when nothing is painted.
pub fn blend_textures(blend8: &[u8], w: usize, h: usize) -> Option<[Vec<u8>; 2]> {
    if blend8.iter().all(|&v| v == 0) {
        return None;
    }
    let used = used_blend_channels(blend8);
    let order: Vec<usize> = (0..8).filter(|&c| used[c]).collect();
    let mut bytes = vec![0u8; w * h * 8];
    for i in 0..w * h {
        let mut f = [0f32; 8];
        let mut sum = 0f32;
        for c in 0..8 {
            f[c] = f32::from(blend8[i * 8 + c]) * (1.0 / 255.0);
            sum += f[c];
        }
        f[0] -= sum - 1.0;
        for c in 0..8 {
            bytes[i * 8 + c] = (f[c] * 255.0) as i32 as u8;
        }
    }
    let texture = |tex: usize| {
        let ch = |i: usize, k: usize| order.get(tex * 4 + k).map_or(0, |&c| bytes[i * 8 + c]);
        let bgra: Vec<u8> = (0..w * h).flat_map(|i| [ch(i, 2), ch(i, 1), ch(i, 0), ch(i, 3)]).collect();
        dds_dxt5(&bgra, w, h)
    };
    Some([texture(0), texture(1)])
}

/// A project's whole height map (`w` x `h`, the tile's samples inside a border subtile) as the kit's height TIF has it, which `normal.dds`
/// is made from: one sample more before the tile's than the project's border has (the parity gate cuts the tile out of the TIF at
/// density + 1), the project's first repeated.
pub fn kit_heights(project: &[f32], w: usize, h: usize) -> Vec<f32> {
    let at = |x: usize, y: usize| project[y.saturating_sub(1) * w + x.saturating_sub(1)];
    (0..h).flat_map(|y| (0..w).map(move |x| at(x, y))).collect()
}

/// The tile's `normal.dds`: the Sobel of the whole bordered height map (edges clamped), normalise(gx / 8, gy / 8, 1 / normal_strength),
/// B, G, R, A = 0, (ny + 1) · 127.5, 255, (nx + 1) · 127.5 truncated, DXT5 as BOB compresses it.
pub fn normal_texture(heights: &[f32], w: usize, h: usize, normal_strength: f32) -> Vec<u8> {
    let z = 1.0 / normal_strength;
    let at = |x: isize, y: isize| heights[y.clamp(0, h as isize - 1) as usize * w + x.clamp(0, w as isize - 1) as usize];
    let mut bgra = vec![0u8; w * h * 4];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let gx =
                (at(x - 1, y - 1) - at(x + 1, y - 1) + 2.0 * (at(x - 1, y) - at(x + 1, y)) + (at(x - 1, y + 1) - at(x + 1, y + 1))) / 8.0;
            let gy =
                (at(x - 1, y - 1) - at(x - 1, y + 1) + 2.0 * (at(x, y - 1) - at(x, y + 1)) + (at(x + 1, y - 1) - at(x + 1, y + 1))) / 8.0;
            let inv = 1.0 / (gx * gx + gy * gy + z * z).sqrt();
            let o = (y as usize * w + x as usize) * 4;
            bgra[o + 1] = ((gy * inv + 1.0) * 127.5) as i32 as u8;
            bgra[o + 2] = 255;
            bgra[o + 3] = ((gx * inv + 1.0) * 127.5) as i32 as u8;
        }
    }
    dds_dxt5(&bgra, w, h)
}

/// EMPIREUTILITY::GROUND_TYPE's names, by value.
pub const GROUND_TYPES: [&str; 18] = [
    "forest",
    "grass",
    "mud",
    "sand",
    "scrub",
    "rock",
    "deep_water",
    "shallow_water",
    "road",
    "wooden_floor",
    "snow",
    "sharp_stones",
    "burnt",
    "wet_mud",
    "long_grass",
    "light_forest",
    "caltrops",
    "oil",
];

/// A ground type's value by name (db `ground_type_to_texture_groups.ground_type`).
pub fn ground_type_value(name: &str) -> Option<u8> {
    GROUND_TYPES.iter().position(|g| *g == name).map(|i| i as u8)
}

/// `ground_types.dds`: per pixel of the tile (the blend map without its `density` border) the ground type of the first channel weighing
/// over 0.55 (141 of 255), else channel 0's; `channel_types` are the 8 channels' types (db `ground_type_to_texture_groups` of the
/// project's `texture_channel_N`, grass when unknown). Uncompressed L8 with BOB's bare header.
pub fn ground_types_dds(blend8: Option<(&[u8], usize)>, density: usize, cells: (usize, usize), channel_types: [u8; 8]) -> Vec<u8> {
    let (w, h) = (cells.0 * density, cells.1 * density);
    let mut px = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let best = blend8.map_or(0, |(b, bw)| {
                let o = ((y + density) * bw + x + density) * 8;
                (0..8).find(|&c| b[o + c] >= 141).unwrap_or(0)
            });
            px[y * w + x] = channel_types[best];
        }
    }
    let mut header = [0u32; 31];
    header[0] = 124;
    header[2] = h as u32;
    header[3] = w as u32;
    header[18] = 32;
    header[19] = 0x20000;
    header[21] = 8;
    header[22] = 0xFF;
    let mut out = b"DDS ".to_vec();
    for v in header {
        out.extend(v.to_le_bytes());
    }
    out.extend(px);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_bits_matches_ieee_on_exact_values() {
        for v in [0.0f32, 1.0, -2.5, 128.0, 1024.0, 0.5] {
            assert_eq!(half_bits(v), crate::attila::terrain_mesh::f16_bits(v), "{v}");
        }
    }

    #[test]
    fn flat_tile_merges_to_few_triangles() {
        let (w, h) = (129, 129);
        let heights = vec![5.0f32; w * h];
        let field = Field { heights: &heights, w, h, density: 128, cells: (1, 1), mask: &[], normal_strength: 2.0 };
        let mesh = build(&field, Mode::Mesh, BATTLE_ANGLE_FACTOR);
        assert!(mesh.triangles.len() < 2 * 128 * 128 / 4, "{} triangles", mesh.triangles.len());
        let file = terrain_files(&field, true);
        assert_eq!(file[0].1.len(), 140);
    }

    #[test]
    fn a_mesh_of_more_vertices_than_a_block_holds_is_split() {
        let n = 80_000u32;
        let positions: Vec<[f32; 3]> = (0..n).map(|i| [(i % 1000) as f32, 1.0, (i / 1000) as f32]).collect();
        let triangles: Vec<[u32; 3]> = (0..n - 2).map(|i| [i, i + 1, i + 2]).collect();
        let mesh = Mesh { fringe: vec![false; positions.len()], positions, triangles };
        let field = Field { heights: &[], w: 1025, h: 1025, density: 128, cells: (8, 8), mask: &[], normal_strength: 2.0 };
        let file = mesh_file(&mesh, &field);
        let u = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!(u(0x8c), 2, "blocks");
        let second = 0xa8 + u(0xac) as usize;
        assert!(u(0xa8 + 12) < 65_536 && u(second + 12) < 65_536);
        // the triangle that filled the first block is the second's first
        assert_eq!(u(0xa8 + 20) + u(second + 20), 3 * (n - 2 + 1));
    }

    #[test]
    fn a_masked_tile_has_ground_in_its_own_cells_only() {
        // 3 x 3 cells of 16 samples, the far row first: the middle cell and the one to its right
        let (d, n) = (16usize, 49usize);
        let mask = "000 011 000".chars().filter(|c| *c != ' ').map(|c| c == '1').collect::<Vec<_>>();
        let heights = vec![5.0f32; n * n];
        let field = Field { heights: &heights, w: n, h: n, density: d, cells: (3, 3), mask: &mask, normal_strength: 2.0 };
        let ground = field.ground();
        for (z, x) in (0..n).flat_map(|z| (0..n).map(move |x| (z, x))) {
            // the cells' samples 16 to 48 and 16 to 32, and the square BOB adds where x begins and where z ends
            assert_eq!(ground[z * n + x], x >= 15 && (16..=33).contains(&z), "x {x} z {z}");
        }

        let mesh = build(&field, Mode::Mesh, BATTLE_ANGLE_FACTOR);
        let skirts = |t: &&[u32; 3]| t.iter().any(|&i| mesh.fringe[i as usize]);
        // the two cells' six outer sides, whole
        assert_eq!(mesh.triangles.iter().filter(skirts).count(), 6 * d * 2);
        let edge = |p: &[f32; 3]| (p[0] / 8.0 == 16.0 || p[0] / 8.0 == 48.0) || (p[2] / 8.0 == 16.0 || p[2] / 8.0 == 32.0);
        assert!(mesh.triangles.iter().filter(skirts).flatten().all(|&i| edge(&mesh.positions[i as usize])));

        let map = wce_formats::compressed_map::CompressedMap::parse(&hf_height_map(&field, &mesh)).expect("a map");
        let px = map.pixels().expect("pixels");
        // the ground's one height, as the raster's shares add it up; 0 everywhere else
        assert!((map.header[4] - 5.0).abs() < 1e-5, "{}", map.header[4]);
        let wrong = px.iter().zip(&ground).position(|(&v, &g)| if g { v < 65530 } else { v != 0 });
        assert_eq!(wrong.map(|i| (i % n, i / n, px[i])), None);
    }

    #[test]
    fn the_kit_heights_have_the_tile_a_sample_after_the_border() {
        // a tile of one cell of 4 samples; its sample (x 1, z 2) stands out
        let (t, w, h) = (4usize, 12usize, 12usize);
        let mut project = vec![0f32; w * h];
        project[(t + 2) * w + t + 1] = 9.0;
        let kit = kit_heights(&project, w, h);
        assert_eq!(kit.iter().position(|&v| v == 9.0), Some((t + 1 + 2) * w + t + 1 + 1));
        assert_eq!(kit.iter().filter(|&&v| v == 9.0).count(), 1);
    }
}
