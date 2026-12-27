//! What a height edit changes in the terrain files a Three Kingdoms tile came with: the ground under the changed samples and nothing else.
//!
//! The game's meshes can't be made again from its height maps. The maps are the merged meshes read back, and the merger kept parts of
//! them whole that no angle explains (flat ground at every sample: BOB's protection map, which no file of the tile holds). So the
//! triangles without a changed sample stay, and only the hole left by the others is filled again: with every sample in it, joined by the
//! smallest circles, then merged as BOB merges ([`super::terrain`]) with the mesh's own vertices kept.

use std::collections::HashMap;

use wce_formats::chmf::{ChmfFile, encode_region};
use wce_formats::compressed_map::CompressedMap;

use super::mesh_file::MeshFile;
use super::terrain::{BATTLE_ANGLE_FACTOR, Field, Mode, merged, normals};
use crate::attila::terrain_mesh::{FREE, LOCKED, Vertex};

/// A height that moved by less is the same (a sample's rounding).
pub const SAME: f32 = 1e-3;

/// How far (metres) the ground beside an edit may go from where it was, in the triangles the edit reaches.
const BESIDE: f32 = 0.05;

/// No triangle: the hole's outer edge.
const NONE: u32 = u32::MAX;

/// A mesh with the ground under the changed samples made again; `None` when no sample its ground has changed. `moved` is how far each
/// sample of the tile went.
///
/// # Errors
///
/// The mesh is none of BOB's: a vertex between the samples, two heights at one place, a triangle turned over.
pub fn mesh(file: &MeshFile, field: &Field, moved: &[f32], mode: Mode) -> Result<Option<MeshFile>, String> {
    let (w, step) = (field.w, mode.step(field));
    let metres = 128.0 / field.density as f32;
    let sample = |v: &Vertex| {
        let (c, r) = (v.x / metres, v.z / metres);
        let on = c >= 0.0 && r >= 0.0 && c.fract() == 0.0 && r.fract() == 0.0 && (c as usize) < w && (r as usize) < field.h;
        on.then_some(r as usize * w + c as usize).ok_or_else(|| format!("a vertex at {}, {} is on no sample", v.x, v.z))
    };

    // the ground's vertices, one a sample
    let mut ids: HashMap<usize, u32> = HashMap::new();
    let mut at: Vec<usize> = vec![];
    let mut out = MeshFile { size: file.size, row: file.row, ..Default::default() };
    let mut joined = vec![NONE; file.vertices.len()];
    let (mut ground, mut hole) = (vec![], vec![]);
    let (surface, skirts): (Vec<[u32; 3]>, Vec<[u32; 3]>) = file.triangles.iter().partition(|t| file.surface.contains(*t));
    for t in surface {
        let mut own = [0; 3];
        for (own, &v) in own.iter_mut().zip(&t) {
            if joined[v as usize] == NONE {
                let vertex = file.vertices[v as usize];
                let i = sample(&vertex)?;
                let id = *ids.entry(i).or_insert_with(|| {
                    at.push(i);
                    out.vertices.push(vertex);
                    at.len() as u32 - 1
                });
                if out.vertices[id as usize].h != vertex.h {
                    return Err(format!("two heights at {}, {}", vertex.x, vertex.z));
                }
                joined[v as usize] = id;
            }
            *own = joined[v as usize];
        }
        let corners = own.map(|v| (at[v as usize] % w, at[v as usize] / w));
        if area(corners) <= 0 {
            return Err(format!("a triangle at {:?} is turned over", corners[0]));
        }
        if samples(corners, step).iter().any(|&(c, r)| moved[r * w + c] != 0.0) { hole.push(own) } else { ground.push(own) }
    }
    if hole.is_empty() {
        return Ok(None);
    }

    // every sample in the hole a vertex, on the old ground (before the change)
    let kept = at.len();
    let mut fill = Fill::new(&hole, &at, w)?;
    for (k, t) in hole.iter().enumerate() {
        let corners = t.map(|v| (at[v as usize] % w, at[v as usize] / w));
        for (c, r) in samples(corners, step) {
            if ids.contains_key(&(r * w + c)) || !fill.insert(at.len() as u32, (c, r), k) {
                continue;
            }
            let height = on((c, r), corners, t.map(|v| out.vertices[v as usize].h));
            out.vertices.push(Vertex {
                x: c as f32 * metres,
                h: height,
                z: r as f32 * metres,
                normal: [0.0; 3],
                alpha: 0.0,
                fringe: false,
            });
            ids.insert(r * w + c, at.len() as u32);
            at.push(r * w + c);
        }
    }
    fill.improve();
    for (v, &i) in out.vertices.iter_mut().zip(&at) {
        raise(v, moved[i]);
    }

    // merged, the mesh's own vertices and BOB's lattice kept
    let used = compact(&mut fill.triangles);
    let slopes = normals(field.heights, w, field.h, field.normal_strength);
    let vertices: Vec<Vertex> = used.iter().map(|&v| Vertex { normal: slopes[at[v as usize]], ..out.vertices[v as usize] }).collect();
    let on_lattice = |i: usize| (i % w).is_multiple_of(mode.spacing()) && (i / w).is_multiple_of(mode.spacing());
    let mut flags: Vec<u8> = used.iter().map(|&v| if (v as usize) < kept || on_lattice(at[v as usize]) { LOCKED } else { FREE }).collect();
    let number: HashMap<usize, usize> = used.iter().enumerate().map(|(n, &v)| (at[v as usize], n)).collect();
    let made = loop {
        let made = merged(&vertices, &flags, &fill.triangles, BATTLE_ANGLE_FACTOR);
        // the merger leaves up to some metres; a sample that did not move keeps its height, by its vertex if it must
        let mut again = false;
        for t in &made {
            let corners = t.map(|v| (at[used[v as usize] as usize] % w, at[used[v as usize] as usize] / w));
            for p in samples(corners, step) {
                let i = p.1 * w + p.0;
                let Some(&v) = number.get(&i).filter(|&&v| moved[i] == 0.0 && flags[v] != LOCKED) else { continue };
                if (on(p, corners, t.map(|v| vertices[v as usize].h)) - vertices[v].h).abs() > BESIDE {
                    flags[v] = LOCKED;
                    again = true;
                }
            }
        }
        if !again {
            break made;
        }
    };
    ground.extend(made.iter().map(|t| t.map(|v| used[v as usize])));

    // the skirts go along with the ground at them
    out.triangles = ground;
    out.surface = out.triangles.iter().copied().collect();
    for t in skirts {
        let mut own = [0; 3];
        for (own, &v) in own.iter_mut().zip(&t) {
            if joined[v as usize] == NONE {
                let mut vertex = file.vertices[v as usize];
                let by = moved[sample(&vertex)?];
                raise(&mut vertex, by);
                joined[v as usize] = out.vertices.len() as u32;
                out.vertices.push(vertex);
            }
            *own = joined[v as usize];
        }
        out.triangles.push(own);
    }
    Ok(Some(out))
}

/// Moves a vertex; one that stays keeps its bits (flat ground is -0 in many of the game's meshes).
fn raise(v: &mut Vertex, by: f32) {
    if by != 0.0 {
        v.h += by;
    }
}

/// Twice a triangle's area over the ground, over 0 for BOB's winding.
fn area([a, b, c]: [(usize, usize); 3]) -> i64 {
    let (x, z) = (|p: (usize, usize)| p.0 as i64, |p: (usize, usize)| p.1 as i64);
    (z(b) - z(a)) * (x(c) - x(a)) - (x(b) - x(a)) * (z(c) - z(a))
}

/// A triangle's height at a sample.
fn on(p: (usize, usize), corners: [(usize, usize); 3], heights: [f32; 3]) -> f32 {
    let share = |a: usize, b: usize| area([p, corners[a], corners[b]]) as f32 / area(corners) as f32;
    share(1, 2) * heights[0] + share(2, 0) * heights[1] + share(0, 1) * heights[2]
}

/// The mesh's samples (every `step`th) in a triangle, its edges included.
fn samples(corners: [(usize, usize); 3], step: usize) -> Vec<(usize, usize)> {
    let bounds = |f: fn(&(usize, usize)) -> usize| {
        let (lo, hi) = (corners.iter().map(f).min().unwrap_or(0), corners.iter().map(f).max().unwrap_or(0));
        (lo.next_multiple_of(step)..=hi).step_by(step)
    };
    let [a, b, c] = corners;
    bounds(|p| p.1)
        .flat_map(|r| bounds(|p| p.0).map(move |x| (x, r)))
        .filter(|&p| area([p, b, c]) >= 0 && area([a, p, c]) >= 0 && area([a, b, p]) >= 0)
        .collect()
}

/// Numbers the vertices the triangles use from 0, in their order; the old numbers.
fn compact(triangles: &mut [[u32; 3]]) -> Vec<u32> {
    let mut number = HashMap::new();
    let mut used = vec![];
    for v in triangles.iter_mut().flatten() {
        *v = *number.entry(*v).or_insert_with(|| {
            used.push(*v);
            used.len() as u32 - 1
        });
    }
    used
}

/// The hole's triangles while samples are put into them.
struct Fill {
    at: HashMap<u32, (usize, usize)>,
    triangles: Vec<[u32; 3]>,

    /// Per triangle and corner the triangle across the edge the corner is not on.
    across: Vec<[u32; 3]>,

    /// Which of the hole's first triangles each lies in, and those that lie in each.
    owner: Vec<usize>,
    inside: Vec<Vec<u32>>,
}

impl Fill {
    fn new(hole: &[[u32; 3]], at: &[usize], w: usize) -> Result<Self, String> {
        let mut edges = HashMap::new();
        for (i, t) in hole.iter().enumerate() {
            for k in 0..3 {
                if edges.insert((t[(k + 1) % 3], t[(k + 2) % 3]), i as u32).is_some() {
                    return Err("two triangles on one side of an edge".into());
                }
            }
        }
        let across = |t: &[u32; 3]| [0, 1, 2].map(|k| edges.get(&(t[(k + 2) % 3], t[(k + 1) % 3])).copied().unwrap_or(NONE));
        Ok(Self {
            at: hole.iter().flatten().map(|&v| (v, (at[v as usize] % w, at[v as usize] / w))).collect(),
            triangles: hole.to_vec(),
            across: hole.iter().map(across).collect(),
            owner: (0..hole.len()).collect(),
            inside: (0..hole.len() as u32).map(|i| vec![i]).collect(),
        })
    }

    fn area(&self, t: [u32; 3]) -> i64 {
        area(t.map(|v| self.at[&v]))
    }

    /// Puts a vertex into one of the hole's first triangles; not on the hole's outer edge, which the ground beside it shares.
    fn insert(&mut self, v: u32, p: (usize, usize), first: usize) -> bool {
        self.at.insert(v, p);
        for k in 0..self.inside[first].len() {
            let i = self.inside[first][k];
            let [a, b, c] = self.triangles[i as usize];
            let shares = [self.area([v, b, c]), self.area([a, v, c]), self.area([a, b, v])];
            if shares.iter().any(|&s| s < 0) {
                continue;
            }
            let edge = shares.iter().position(|&s| s == 0);
            if edge.is_some_and(|k| self.across[i as usize][k] == NONE) {
                break;
            }
            match edge {
                None => self.split(i, v),
                Some(k) => self.split_edge(i, k, v),
            }
            return true;
        }
        self.at.remove(&v);
        false
    }

    fn add(&mut self, t: [u32; 3], across: [u32; 3], owner: usize) -> u32 {
        let i = self.triangles.len() as u32;
        self.triangles.push(t);
        self.across.push(across);
        self.owner.push(owner);
        self.inside[owner].push(i);
        i
    }

    fn set(&mut self, i: u32, t: [u32; 3], across: [u32; 3]) {
        (self.triangles[i as usize], self.across[i as usize]) = (t, across);
    }

    /// Triangle `i` has `new` across the edge it had `old` across.
    fn relink(&mut self, i: u32, old: u32, new: u32) {
        if i != NONE {
            self.across[i as usize].iter_mut().filter(|a| **a == old).for_each(|a| *a = new);
        }
    }

    /// A triangle as its corners from the `k`th on, and what is across from each.
    fn from(&self, i: u32, k: usize) -> ([u32; 3], [u32; 3]) {
        let turned = |a: [u32; 3]| [a[k], a[(k + 1) % 3], a[(k + 2) % 3]];
        (turned(self.triangles[i as usize]), turned(self.across[i as usize]))
    }

    /// A triangle into three round a vertex in it.
    fn split(&mut self, i: u32, v: u32) {
        let ([a, b, c], [across_a, across_b, across_c]) = self.from(i, 0);
        let owner = self.owner[i as usize];
        let next = self.triangles.len() as u32;
        self.add([a, v, c], [i, across_b, next + 1], owner);
        self.add([a, b, v], [i, next, across_c], owner);
        self.set(i, [v, b, c], [across_a, next, next + 1]);
        self.relink(across_b, i, next);
        self.relink(across_c, i, next + 1);
    }

    /// The two triangles at an edge into four round a vertex on it.
    fn split_edge(&mut self, i: u32, k: usize, v: u32) {
        let ([a, b, c], [j, across_b, across_c]) = self.from(i, k);
        let k = self.across[j as usize].iter().position(|&n| n == i).unwrap_or(0);
        let ([d, ..], [_, beyond_c, beyond_b]) = self.from(j, k);
        let (i2, j2) = (self.triangles.len() as u32, self.triangles.len() as u32 + 1);
        self.add([a, v, c], [j, across_b, i], self.owner[i as usize]);
        self.add([d, v, b], [i, beyond_c, j], self.owner[j as usize]);
        self.set(i, [a, b, v], [j2, i2, across_c]);
        self.set(j, [d, c, v], [i2, j2, beyond_b]);
        self.relink(across_b, i, i2);
        self.relink(beyond_c, j, j2);
    }

    /// Turns the edges until no triangle's circle holds the corner across (Lawson's way to Delaunay's triangles).
    fn improve(&mut self) {
        let mut todo: Vec<(u32, usize)> = (0..self.triangles.len() as u32).flat_map(|i| [(i, 0), (i, 1), (i, 2)]).collect();
        while let Some((i, k)) = todo.pop() {
            let ([a, b, c], [j, across_b, across_c]) = self.from(i, k);
            if j == NONE {
                continue;
            }
            let k = self.across[j as usize].iter().position(|&n| n == i).unwrap_or(0);
            let ([d, ..], [_, beyond_c, beyond_b]) = self.from(j, k);
            if !self.in_circle([a, b, c], d) {
                continue;
            }
            self.set(i, [a, b, d], [beyond_c, j, across_c]);
            self.set(j, [a, d, c], [beyond_b, across_b, i]);
            self.relink(beyond_c, j, i);
            self.relink(across_b, i, j);
            todo.extend([(i, 0), (i, 2), (j, 0), (j, 1)]);
        }
    }

    fn in_circle(&self, t: [u32; 3], d: u32) -> bool {
        let (dx, dz) = self.at[&d];
        let [a, b, c] = t.map(|v| {
            let (u, v) = (self.at[&v].1 as i64 - dz as i64, self.at[&v].0 as i64 - dx as i64);
            (u, v, u * u + v * v)
        });
        let minor = |p: (i64, i64, i64), q: (i64, i64, i64)| p.0 * q.1 - p.1 * q.0;
        a.2 * minor(b, c) - b.2 * minor(a, c) + c.2 * minor(a, b) > 0
    }
}

/// The heights the game keeps (metres), moved by as much as the mesh was at each sample, from its first form to its second; without a
/// mesh as the project's. The difference, since a map of 2 or 4 m a sample is not its mesh to the metre: BOB takes any of the metres in
/// the sample.
pub fn heights(field: &Field, moved: &[f32], carried: &[f32], meshes: Option<(&MeshFile, &MeshFile)>) -> Vec<f32> {
    let Some((old, new)) = meshes else {
        return carried.iter().zip(moved).map(|(c, m)| c + m).collect();
    };
    let (old, new) = (ground_heights(old, field), ground_heights(new, field));
    (0..carried.len()).map(|i| if (new[i] - old[i]).abs() < SAME { carried[i] } else { carried[i] + new[i] - old[i] }).collect()
}

/// The height of a mesh's ground at each sample, 0 where it has none.
fn ground_heights(m: &MeshFile, field: &Field) -> Vec<f32> {
    let per_metre = field.density as f32 / 128.0;
    let mut out = vec![0f32; field.w * field.h];
    for t in m.triangles.iter().filter(|t| m.surface.contains(*t)) {
        let v = t.map(|i| m.vertices[i as usize]);
        let corners = v.map(|v| ((v.x * per_metre) as usize, (v.z * per_metre) as usize));
        for p in samples(corners, 1) {
            out[p.1 * field.w + p.0] = on(p, corners, v.map(|v| v.h));
        }
    }
    out
}

/// The heights a tile came with, in the file it has them in.
pub struct HeightMap {
    /// The file's name.
    pub name: &'static str,

    /// Samples a row, and rows.
    pub size: (usize, usize),
    pub px: Vec<u16>,

    /// The heights of the samples 0 and 65 535, metres.
    pub range: (f32, f32),
    file: HeightFile,
}

enum HeightFile {
    Tiled(CompressedMap),

    /// 206 of the game's tiles.
    Chmf(ChmfFile),
}

impl HeightMap {
    /// The tile's, of the files it has (`read`).
    ///
    /// # Errors
    ///
    /// It has none, or one that is not read.
    pub fn of(read: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Self, String> {
        let name = "hf_height_map.compressed_map";
        if let Some(bytes) = read(name) {
            let map = CompressedMap::parse(&bytes).map_err(|e| e.0)?;
            let (size, range) = ((map.width as usize, map.height as usize), (map.header[1], map.header[4]));
            return Ok(Self { name, size, px: map.pixels().map_err(|e| e.0)?, range, file: HeightFile::Tiled(map) });
        }

        let name = "hf_height_map.data";
        let file = ChmfFile::parse(&read(name).ok_or("the tile has no hf_height_map")?).map_err(|e| e.0)?;
        let (w, h, px) = file.region_samples(0).map_err(|e| e.0)?;
        let px = cropped(&px, (w, h), (file.width, file.height)).ok_or_else(|| format!("{name}: a region of {w} x {h} samples"))?;
        Ok(Self { name, size: (file.width as usize, file.height as usize), px, range: (file.min, file.max), file: HeightFile::Chmf(file) })
    }

    /// The heights, metres.
    pub fn metres(&self) -> Vec<f32> {
        let (lo, hi) = self.range;
        self.px.iter().map(|&v| lo + f32::from(v) / 65535.0 * (hi - lo)).collect()
    }

    /// The file with other samples and another range.
    pub fn with(&self, px: &[u16], range: (f32, f32)) -> Vec<u8> {
        match &self.file {
            HeightFile::Tiled(map) => with_pixels(map, &self.px, px, range).write(),
            HeightFile::Chmf(file) => {
                let mut file = file.clone();
                (file.min, file.max) = range;
                for region in &mut file.regions[..1] {
                    let (w, h) = (region.rect[2] * file.cells_x, region.rect[3] * file.cells_y);
                    let inside = |x: u32, y: u32| px[(y.min(file.height - 1) * file.width + x.min(file.width - 1)) as usize];
                    let whole: Vec<u16> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| inside(x, y)).collect();
                    (region.tag, region.offsets, region.data) = encode_region(w, h, &whole);
                }
                file.write()
            }
        }
    }
}

/// The heights a tile came with, for the editor's view (`TileDocument::set_carried_heights`): samples a row, rows, metres.
pub fn carried_heights(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(usize, usize, Vec<f32>)> {
    let map = HeightMap::of(read).ok()?;
    Some((map.size.0, map.size.1, map.metres()))
}

/// A CHMF region's samples without those past the map's size: BOB fills up to whole blocks of 16 in half of the game's.
pub fn cropped(px: &[u16], (w, h): (u32, u32), (width, height): (u32, u32)) -> Option<Vec<u16>> {
    let fits = width > 0 && height > 0 && width <= w && height <= h;
    fits.then(|| px.chunks_exact(w as usize).take(height as usize).flat_map(|row| &row[..width as usize]).copied().collect())
}

/// The samples that stand for these heights (`carried`: what `px` stands for, from the range's first to its second), and their range: as
/// they were where the height is, while the range holds.
pub fn samples_of(px: &[u16], range: (f32, f32), carried: &[f32], heights: &[f32]) -> (Vec<u16>, (f32, f32)) {
    let (lo, hi) = heights.iter().fold(range, |(lo, hi), &h| (lo.min(h), hi.max(h)));
    let (lo, hi) = (if lo > range.0 - SAME { range.0 } else { lo }, if hi < range.1 + SAME { range.1 } else { hi });
    let sample = |((&p, &h), &c)| if (lo, hi) == range && h == c { p } else { ((h - lo) / (hi - lo) * 65535.0) as u16 };
    (px.iter().zip(heights).zip(carried).map(sample).collect(), (lo, hi))
}

/// A compressed map with other pixels and another range: its tiles without a changed pixel as they are.
pub fn with_pixels(map: &CompressedMap, old: &[u16], new: &[u16], (lo, hi): (f32, f32)) -> CompressedMap {
    let mut header = map.header;
    (header[1], header[4]) = (lo, hi);
    let made = |px: &[u16]| CompressedMap::from_pixels(map.width, map.height, (map.tile_width, map.tile_height), header, px);
    let (before, mut after) = (made(old), made(new));
    for ((tile, before), kept) in after.tiles.iter_mut().zip(&before.tiles).zip(&map.tiles) {
        if tile == before {
            tile.clone_from(kept);
        }
    }
    after.version = map.version;
    after
}

/// A DXT5 texture with the blocks that an edit changed: of `after` where it is not `before` (the two made by us), else of `carried`.
pub fn blocks(carried: &[u8], before: &[u8], after: Vec<u8>) -> Vec<u8> {
    if carried.len() != after.len() || before.len() != after.len() || carried.get(..128) != after.get(..128) {
        return after;
    }
    let mut out = carried.to_vec();
    for i in (128..after.len()).step_by(16) {
        let block = i..(i + 16).min(after.len());
        if before[block.clone()] != after[block.clone()] {
            out[block.clone()].copy_from_slice(&after[block]);
        }
    }
    out
}
