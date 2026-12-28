//! What follows a campaign map's land LF besides the LF's own files (docs/plans/terrain_finish.md, Phase 1): `lf_normal.dds`, the forests'
//! tree list and the camera's height map; and, for a map in its built form, the coarse `lf_height_map_lq.dds` and `lf_height_map.data`.
//!
//! None of them is a function of the LF alone (the normals carry the tiles' relief, the camera's map was painted by hand), so each is the
//! game's own file **moved by the LF's change** since the `lf_height_map.dds` it was shipped with: outside an edit every byte stays. The
//! baseline is that shipped pair, never the open map's first state, so saving and opening a project between edits gives the same files.
//!
//! The LF here is the built one, half the kit's `lf_heights.tif` (4 samples a cell). The measured rules (`main_attila_map`,
//! `rom_third_age_map`, `cha_attila_map`):
//!
//! - **Normals:** DXT5 with mips, one pixel a sample, x in alpha and z in green; the slope a raw unit a sample gives is the LF's metres x 5 /
//!   the sample's 32 units, x and z falling as the LF rises to the east and south, times the map's own strength: 0.95 on
//!   `main_attila_map` (r 0.7 smoothed), 2.3 on `rom_third_age_map` (r 0.96), 0.8 across and -0.8 down on `cha_attila_map` (its green
//!   is turned). So the strength is fitted, an axis at a time ([`strengths`]).
//! - **Trees:** y = the LF's metres x 5 / 128 x the world's units a cell (the residual's median 0.02, on all three maps).
//! - **Camera:** 8-bit grey, 406 x 288 for 8128 x 5764: the LF shrunk and blurred (sigma about 2 pixels, r 0.99) by hand in Photoshop, its
//!   gain a map's own, so fitted. DEVIATION: its painter's exact steps are not known; only the edit's change goes through this blur.

use rayon::prelude::*;
use std::collections::BTreeMap;

use wce_formats::chmf::{ChmfFile, encode_region};
use wce_formats::dds_decode::{dds_info, decode_bc1_block, decode_bc3_alpha_block, l16_rows};
use wce_formats::png_file::PngFile;
use wce_terrain::paged::PagedU16;

/// The campaign's game units an LF metre (its database's `unit_scale` 0.2) and a cell.
const UNITS_A_METRE: f64 = 5.0;
const UNITS_A_CELL: f64 = 128.0;

/// The least change of a slope that touches a block of normals: a quarter of a byte's step; the box average's rounding stays under it.
const LEAST_SLOPE: f32 = 0.002;

/// The camera map's blur in its pixels, and its gain (grey a raw unit) where a map's own does not fit (Attila's and TDD's mean).
const CAMERA_SIGMA: f64 = 2.0;
const CAMERA_GAIN: f64 = 0.0045;

/// The built land LF before (as shipped) and after, of the same size.
pub struct LfChange<'a> {
    pub w: u32,
    pub h: u32,
    pub old: &'a [u16],
    pub new: &'a [u16],
}

impl LfChange<'_> {
    fn delta(&self, x: i64, y: i64) -> f64 {
        let i = (y.clamp(0, i64::from(self.h) - 1) * i64::from(self.w) + x.clamp(0, i64::from(self.w) - 1)) as usize;
        f64::from(self.new[i]) - f64::from(self.old[i])
    }

    /// The change at a place of the map (0 .. 1 across and down), between the samples.
    fn at(&self, u: f64, v: f64) -> f64 {
        let (x, y) = (u * f64::from(self.w) - 0.5, v * f64::from(self.h) - 0.5);
        let (i, j) = (x.floor(), y.floor());
        let (fx, fy) = (x - i, y - j);
        let (i, j) = (i as i64, j as i64);
        (self.delta(i, j) * (1.0 - fx) + self.delta(i + 1, j) * fx) * (1.0 - fy)
            + (self.delta(i, j + 1) * (1.0 - fx) + self.delta(i + 1, j + 1) * fx) * fy
    }
}

/// A map's own strength of its normals over the rule's, across and down: its normals' slopes against the LF's, both at an eighth of the
/// size (the normals' third mip), through nothing. 1 for an axis whose normals don't follow the LF.
pub fn strengths(shipped: &[u8], c: &LfChange, slope: f64) -> [f64; 2] {
    const LEVEL: u32 = 3;
    const STEP: usize = 1 << LEVEL;
    let Ok(n) = wce_formats::dds_decode::dds_decode_mip(shipped, LEVEL) else { return [1.0; 2] };
    let (w, h) = (n.w as usize, n.h as usize);
    if (w, h) != (c.w as usize / STEP, c.h as usize / STEP) || w < 3 || h < 3 {
        return [1.0; 2];
    }

    let lf: Vec<f64> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let first = (i / w * c.w as usize + i % w) * STEP;
            let sum: u32 = (0..STEP).flat_map(|y| &c.old[first + y * c.w as usize..][..STEP]).map(|&v| u32::from(v)).sum();
            f64::from(sum) / (STEP * STEP) as f64
        })
        .collect();
    let rule = -slope / (2.0 * STEP as f64);
    let (mut xx, mut yy, mut xy) = ([0f64; 2], [0f64; 2], [0f64; 2]);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let p = n.at(x as u32, y as u32);
            // 127 and 128 both stand for level.
            let unit = |v: u8| if matches!(v, 127 | 128) { 0.0 } else { f64::from(v) / 127.5 - 1.0 };
            let (nx, nz) = (unit(p[3]), unit(p[1]));
            let up = (1.0 - nx * nx - nz * nz).max(0.0025).sqrt();
            for (k, (n, d)) in [(nx, lf[i + 1] - lf[i - 1]), (nz, lf[i + w] - lf[i - w])].into_iter().enumerate() {
                let (n, d) = (n / up, d * rule);
                (xx[k], yy[k], xy[k]) = (xx[k] + d * d, yy[k] + n * n, xy[k] + n * d);
            }
        }
    }

    std::array::from_fn(|k| if xy[k].abs() > 0.4 * (xx[k] * yy[k]).sqrt() { xy[k] / xx[k] } else { 1.0 })
}

/// The changes of the slopes (x, z) of a 4 x 4 block of a normal map's level, row by row.
type SlopeBlock = [[f32; 2]; 16];

/// The blocks of the full level whose slopes change, by (row, column).
fn slope_changes(c: &LfChange, slope: [f64; 2]) -> BTreeMap<(u32, u32), SlopeBlock> {
    let row = |by: u32| -> Vec<((u32, u32), SlopeBlock)> {
        (0..c.w.div_ceil(4))
            .filter_map(|bx| {
                let mut b = [[0f32; 2]; 16];
                let mut most = 0f32;
                for (i, px) in b.iter_mut().enumerate() {
                    let (x, y) = (i64::from(bx * 4) + (i % 4) as i64, i64::from(by * 4) + (i / 4) as i64);
                    if x < i64::from(c.w) && y < i64::from(c.h) {
                        let d = |k: usize, a: f64, b: f64| ((a - b) * 0.5 * -slope[k]) as f32;
                        *px = [d(0, c.delta(x + 1, y), c.delta(x - 1, y)), d(1, c.delta(x, y + 1), c.delta(x, y - 1))];
                        most = most.max(px[0].abs()).max(px[1].abs());
                    }
                }

                (most >= LEAST_SLOPE).then_some(((by, bx), b))
            })
            .collect()
    };

    (0..c.h.div_ceil(4)).into_par_iter().flat_map_iter(row).collect()
}

/// The changes of the next level, each pixel the mean of the four above it.
fn halved(blocks: &BTreeMap<(u32, u32), SlopeBlock>) -> BTreeMap<(u32, u32), SlopeBlock> {
    let mut out: BTreeMap<(u32, u32), SlopeBlock> = BTreeMap::new();
    for (&(by, bx), b) in blocks {
        let into = out.entry((by / 2, bx / 2)).or_insert([[0.0; 2]; 16]);
        for (i, d) in b.iter().enumerate() {
            let (x, y) = ((bx % 2) as usize * 2 + i % 4 / 2, (by % 2) as usize * 2 + i / 8);
            for (o, d) in into[y * 4 + x].iter_mut().zip(d) {
                *o += d * 0.25;
            }
        }
    }

    out
}

/// A normal's two stored bytes (x, z) after its slopes change.
fn tilted(x: u8, z: u8, d: [f32; 2]) -> (u8, u8) {
    if d == [0.0; 2] {
        return (x, z);
    }

    let unit = |v: u8| f32::from(v) / 127.5 - 1.0;
    let (nx, nz) = (unit(x), unit(z));
    let up = (1.0 - nx * nx - nz * nz).max(0.0025).sqrt();
    let (sx, sz) = (nx / up + d[0], nz / up + d[1]);
    let l = (sx * sx + sz * sz + 1.0).sqrt();
    let byte = |v: f32| ((v / l + 1.0) * 127.5).round().clamp(0.0, 255.0) as u8;
    (byte(sx), byte(sz))
}

/// `lf_normal.dds` after an edit of the LF (`metres`: the LF's full range, 712): the shipped file, the blocks the edit tilts compressed
/// again on every level. None when nothing changes or the file is not a DXT5 of the LF's size.
pub fn normals(shipped: &[u8], c: &LfChange, metres: f64, cells_wide: u32) -> Option<Vec<u8>> {
    let info = dds_info(shipped);
    if info.format != "DXT5" || (info.width, info.height) != (c.w, c.h) {
        return None;
    }

    let step = UNITS_A_CELL * f64::from(cells_wide.max(1)) / f64::from(c.w);
    let slope = metres / 65535.0 * UNITS_A_METRE / step;
    let own = strengths(shipped, c, slope);
    let mut blocks = slope_changes(c, [slope * own[0], slope * own[1]]);
    if blocks.is_empty() {
        return None;
    }

    let mut out = shipped.to_vec();
    let mut start = 128usize;
    for level in 0..info.mips.max(1) {
        let (w, h) = ((c.w >> level).max(1), (c.h >> level).max(1));
        let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
        let made: Vec<(usize, Option<[u8; 16]>)> = blocks
            .par_iter()
            .filter(|((by, bx), _)| *by < bh && *bx < bw)
            .map(|(&(by, bx), d)| {
                let at = start + ((by * bw + bx) * 16) as usize;
                (at, shipped.get(at..at + 16).and_then(|b| tilted_block(b, d)))
            })
            .collect();
        for (at, block) in made {
            if let Some(b) = block {
                out[at..at + 16].copy_from_slice(&b);
            }
        }

        start += (bw * bh * 16) as usize;
        blocks = halved(&blocks);
    }

    (out != shipped).then_some(out)
}

/// A DXT5 block with its normals tilted; none when no pixel changes.
fn tilted_block(block: &[u8], d: &SlopeBlock) -> Option<[u8; 16]> {
    let (alpha, colour) = (decode_bc3_alpha_block(&block[..8]), decode_bc1_block(&block[8..], false));
    let mut bgra = [0u8; 64];
    let mut changed = false;
    for i in 0..16 {
        let (x, z) = tilted(alpha[i], colour[i][1], d[i]);
        changed |= (x, z) != (alpha[i], colour[i][1]);
        bgra[i * 4..i * 4 + 4].copy_from_slice(&[colour[i][2], z, colour[i][0], x]);
    }

    if !changed {
        return None;
    }

    wce_tile_io::attila::ati_dxt::compress_dxt5(&bgra, 4, 4).try_into().ok()
}

/// The land's height at the built LF's size, kept to tell how far it was moved since.
pub struct LandLevel {
    w: u32,
    h: u32,
    v: Vec<u16>,
}

impl LandLevel {
    /// The land of a kit map, or of one in its built form.
    pub fn of(land: &PagedU16, built: bool) -> Self {
        let (v, w, h) = if built { (land.to_vec(), land.width(), land.height()) } else { super::heights::campaign_level(land, 1) };
        Self { w, h, v }
    }

    /// The land of a `lf_height_map.dds`.
    pub fn shipped(dds: &[u8]) -> Option<Self> {
        let (w, h, rows) = l16_rows(dds)?;
        Some(Self { w, h, v: rows.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect() })
    }
}

/// How far the trees of a map rise with its land since the land they were put on ([`trees`]' rule).
pub struct TreeLift {
    old: std::sync::Arc<LandLevel>,
    new: Vec<u16>,
    gain: f64,
}

impl TreeLift {
    /// From `old` to `new`, whose full range is `metres`, on a map with `cell` world units a cell. None: no tree rises, the land being the
    /// same, or not of the same size.
    pub fn new(old: std::sync::Arc<LandLevel>, new: LandLevel, metres: f64, cell: f64) -> Option<Self> {
        if (old.w, old.h) != (new.w, new.h) {
            return None;
        }
        let mut v = new.v;
        for (n, &o) in v.iter_mut().zip(&old.v) {
            // The packs' LF is rounded where BOB's truncates (`derived`).
            if n.abs_diff(o) <= 1 {
                *n = o;
            }
        }
        (v != old.v).then_some(Self { old, new: v, gain: metres / 65535.0 * UNITS_A_METRE * cell / UNITS_A_CELL })
    }

    /// At a place of the map, 0 .. 1 across and down: world units.
    pub fn at(&self, u: f64, v: f64) -> f32 {
        let c = LfChange { w: self.old.w, h: self.old.h, old: &self.old.v, new: &self.new };
        (c.at(u, v) * self.gain) as f32
    }
}

/// `trees.campaign_tree_list` after an edit of the LF: every tree over it raised with the ground, the rest of the file as it was. None
/// when no tree moves or the file does not read (docs/re/terry.md, "Forests").
pub fn trees(shipped: &[u8], c: &LfChange, metres: f64, cells_wide: u32) -> Option<Vec<u8>> {
    let u32_at = |o: usize| shipped.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let f32_at = |o: usize| u32_at(o).map(f32::from_bits);
    let (x1, z1) = (f64::from(f32_at(12)?), f64::from(f32_at(16)?));
    if u32_at(0)? != 3 || x1 <= 0.0 || z1 <= 0.0 {
        return None;
    }

    let gain = metres / 65535.0 * UNITS_A_METRE * (x1 / f64::from(cells_wide.max(1))) / UNITS_A_CELL;
    let (mut out, mut at) = (shipped.to_vec(), 24);
    for _ in 0..u32_at(20)? {
        at += 2 + usize::from(u16::from_le_bytes([*shipped.get(at)?, *shipped.get(at + 1)?]));
        let count = u32_at(at)? as usize;
        at += 4;
        for _ in 0..count {
            let (x, y, z) = (f32_at(at)?, f32_at(at + 4)?, f32_at(at + 8)?);
            let d = c.at(f64::from(x) / x1, 1.0 - f64::from(z) / z1);
            if d != 0.0 {
                out[at + 4..at + 8].copy_from_slice(&((f64::from(y) + d * gain) as f32).to_le_bytes());
            }

            at += 15;
        }
    }

    (out != shipped).then_some(out)
}

/// The means of a field's samples under each pixel of a `w` x `h` image over the same map.
fn shrunk(v: &(dyn Fn(usize) -> f64 + Sync), from: (u32, u32), w: usize, h: usize) -> Vec<f64> {
    let (fw, fh) = (from.0 as usize, from.1 as usize);
    let span = |i: usize, n: usize, f: usize| (i * f / n, ((i + 1) * f / n).max(i * f / n + 1).min(f));
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let ((x0, x1), (y0, y1)) = (span(i % w, w, fw), span(i / w, h, fh));
            let sum: f64 = (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * fw + x)).map(v).sum();
            sum / ((x1 - x0) * (y1 - y0)).max(1) as f64
        })
        .collect()
}

fn blurred(v: &[f64], w: usize, h: usize, sigma: f64) -> Vec<f64> {
    let r = (3.0 * sigma).ceil() as i64;
    let k: Vec<f64> = (-r..=r).map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp()).collect();
    let sum: f64 = k.iter().sum();
    let pass = |v: &[f64], across: bool| -> Vec<f64> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as i64, (i / w) as i64);
                let at = |d: i64| {
                    let (x, y) = if across { ((x + d).clamp(0, w as i64 - 1), y) } else { (x, (y + d).clamp(0, h as i64 - 1)) };
                    v[y as usize * w + x as usize]
                };
                (-r..=r).zip(&k).map(|(d, k)| at(d) * k).sum::<f64>() / sum
            })
            .collect()
    };
    pass(&pass(v, true), false)
}

/// The gain (y a unit of x) of a line through the points, and how well they follow it (r).
fn line(x: &[f64], y: &[f64]) -> (f64, f64) {
    let n = x.len().max(1) as f64;
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for (a, b) in x.iter().zip(y) {
        (xx, yy, xy) = (xx + (a - mx).powi(2), yy + (b - my).powi(2), xy + (a - mx) * (b - my));
    }

    if xx <= 0.0 || yy <= 0.0 { (0.0, 0.0) } else { (xy / xx, xy / (xx * yy).sqrt()) }
}

/// The entries of a PNG's palette when each is the grey of its index.
fn grey_palette(png: &[u8]) -> Option<usize> {
    let mut at = 8;
    while let Some(head) = png.get(at..at + 8) {
        let n = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if &head[4..8] == b"PLTE" {
            let p = png.get(at + 8..at + 8 + n)?;
            let grey = p.as_chunks::<3>().0.iter().enumerate().all(|(i, c)| c.iter().all(|&v| usize::from(v) == i));
            return grey.then_some(n / 3);
        }

        at += 12 + n;
    }

    None
}

/// `camera_heightmap.png` after an edit of the LF: the shipped picture, the pixels over the edit moved by its blurred change; every chunk
/// but the pixels kept.
///
/// # Errors
///
/// A picture that is not 8-bit grey (or of a grey palette).
pub fn camera(shipped: &[u8], c: &LfChange) -> Result<Option<Vec<u8>>, String> {
    let mut png = PngFile::parse_indexed(shipped).map_err(|e| e.to_string())?;
    let top = match (png.bit_depth, png.color_type) {
        (8, 0) => 255,
        (8, 3) => grey_palette(shipped).ok_or("its palette is not grey")?.clamp(1, 256) - 1,
        (d, t) => return Err(format!("{d} bits of colour type {t}, not 8-bit grey")),
    };
    let (w, h) = (png.width as usize, png.height as usize);
    let change = shrunk(&|i| f64::from(c.new[i]) - f64::from(c.old[i]), (c.w, c.h), w, h);
    if change.iter().all(|&d| d == 0.0) {
        return Ok(None);
    }

    let before = blurred(&shrunk(&|i| f64::from(c.old[i]), (c.w, c.h), w, h), w, h, CAMERA_SIGMA);
    let grey: Vec<f64> = png.pixels.iter().map(|&v| f64::from(v)).collect();
    let (gain, r) = line(&before, &grey);
    let gain = if r > 0.9 { gain } else { CAMERA_GAIN };
    let moved = blurred(&change, w, h, CAMERA_SIGMA);
    for (p, d) in png.pixels.iter_mut().zip(&moved) {
        *p = (f64::from(*p) + d * gain).round().clamp(0.0, top as f64) as u8;
    }

    if png.pixels.iter().zip(&grey).all(|(&a, &b)| f64::from(a) == b) {
        return Ok(None);
    }

    png.pixels_edited = true;
    png.encode_keeping_chunks().map(Some).map_err(|e| e.to_string())
}

/// `lf_height_map_lq.dds` after an edit of a built LF: each sample moved by the change of the mean of the four it stands for.
pub fn coarse(shipped: &[u8], c: &LfChange) -> Option<Vec<u8>> {
    let (w, h, _) = l16_rows(shipped)?;
    if (w, h) != (c.w / 2, c.h / 2) {
        return None;
    }

    let mut out = shipped.to_vec();
    for y in 0..h {
        for x in 0..w {
            let d: f64 = (0..4).map(|i| c.delta(i64::from(2 * x + i % 2), i64::from(2 * y + i / 2))).sum();
            if d != 0.0 {
                let at = 128 + ((y * w + x) * 2) as usize;
                let v = f64::from(u16::from_le_bytes([out[at], out[at + 1]])) + d / 4.0;
                out[at..at + 2].copy_from_slice(&(v.round().clamp(0.0, 65535.0) as u16).to_le_bytes());
            }
        }
    }

    (out != shipped).then_some(out)
}

/// `lf_height_map.data` after an edit of a built LF: the regions whose samples (one a cell, at its corner) change, encoded again with
/// their tag's maximum kept (65535 in BOB's).
///
/// # Errors
///
/// The shipped file does not read.
pub fn data(shipped: &[u8], c: &LfChange, cells_wide: u32) -> Result<Option<Vec<u8>>, String> {
    let mut f = ChmfFile::parse(shipped).map_err(|e| e.to_string())?;
    let n = i64::from((c.w / cells_wide.max(1)).max(1));
    // The header's counts are the LF's samples a cell, the regions' samples one a cell (`heights::campaign_lf_data`).
    let counts = (f.cells_x, f.cells_y);
    (f.cells_x, f.cells_y) = (1, 1);
    let mut changed = false;
    for i in 0..f.regions.len() {
        let rect = f.regions[i].rect;
        // Past the map a region holds the edge's samples: the change there is the edge's too (`LfChange::delta` clamps).
        let last = |v: u32, size: u32| i64::from(v).min(i64::from(size) / n - 1) * n;
        let deltas: Vec<f64> = (rect[1]..rect[3])
            .flat_map(|y| (rect[0]..rect[2]).map(move |x| (x, y)))
            .map(|(x, y)| c.delta(last(x, c.w), last(y, c.h)))
            .collect();
        if deltas.iter().all(|&d| d == 0.0) {
            continue;
        }

        let (w, h, mut samples) = f.region_samples(i).map_err(|e| e.to_string())?;
        if samples.len() != deltas.len() {
            return Err(format!("{w} x {h} samples a region, not one a cell"));
        }

        for (s, d) in samples.iter_mut().zip(&deltas) {
            *s = (f64::from(*s) + d).clamp(0.0, 65535.0) as u16;
        }

        let (tag, offsets, bytes) = encode_region(w, h, &samples);
        let r = &mut f.regions[i];
        (r.tag, r.offsets, r.data) = ([tag[0], r.tag[1].max(tag[1])], offsets, bytes);
        f.min = f.min.min(f32::from(tag[0]));
        changed = true;
    }

    (f.cells_x, f.cells_y) = counts;
    Ok(changed.then(|| f.write()))
}

/// Where the game reads a campaign map's trees.
pub fn tree_list(map: &str) -> String {
    format!("campaign_maps/{map}/display/trees/trees.campaign_tree_list")
}

/// The files of an edited campaign map that lie on its heights, as paths of the game's data (`lf_normal.dds`, the tree list, the camera's
/// map), and what could not be made. `land`: the map's LF, a kit map's or a built one's (`built`); `metres`: its full range; `read`: a
/// file of the game's packs. Nothing for heights as the packs have them.
pub fn derived(
    map: &str,
    land: &PagedU16,
    built: bool,
    metres: f64,
    cells_wide: u32,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let (terrain, display) = (format!("terrain/campaigns/{map}"), format!("campaign_maps/{map}"));
    let (mut new, w, h) = if built { (land.to_vec(), land.width(), land.height()) } else { super::heights::campaign_level(land, 1) };
    let lf = format!("{terrain}/lf_height_map.dds");
    let Some(old) = read(&lf).and_then(|b| {
        let (ow, oh, rows) = l16_rows(&b)?;
        ((ow, oh) == (w, h)).then(|| rows.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<u16>>())
    }) else {
        let what = "of this map's size in the packs: its normals, trees and camera heights are not made";
        return (vec![], vec![format!("no {lf} {what}")]);
    };
    // The packs' LF is rounded where BOB's truncates: a sample one apart is the same.
    for (n, &o) in new.iter_mut().zip(&old) {
        if n.abs_diff(o) <= 1 {
            *n = o;
        }
    }

    if old == new {
        return (vec![], vec![]);
    }

    let c = LfChange { w, h, old: &old, new: &new };
    let (mut files, mut messages) = (vec![], vec![]);
    let mut file = |path: String, make: &dyn Fn(&[u8]) -> Result<Option<Vec<u8>>, String>| match read(&path) {
        Some(b) => match make(&b) {
            Ok(Some(b)) => files.push((path, b)),
            Ok(None) => {}
            Err(e) => messages.push(format!("{path}: {e}: left as it is")),
        },
        None => messages.push(format!("{path}: in no pack: not made")),
    };
    file(format!("{terrain}/lf_normal.dds"), &|b| Ok(normals(b, &c, metres, cells_wide)));
    file(tree_list(map), &|b| Ok(trees(b, &c, metres, cells_wide)));
    file(format!("{display}/camera_heightmap.png"), &|b| camera(b, &c));
    (files, messages)
}

#[cfg(test)]
#[path = "campaign_heights_test.rs"]
mod tests;
