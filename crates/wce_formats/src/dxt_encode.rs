//! Compression of pixels to DXT1, DXT3 and DXT5 blocks, for the textures the importer writes ([`crate::texture_convert`]).
//!
//! A colour block starts from the best split of its pixels along their main axis (every split in 2 to 4 groups is tried, each with its
//! least squares end points) and is then improved by moving the end points a step at a time while the error falls. The error is the sum
//! of the squares over the channels, all equal: the game's textures hold masks and heights as often as colours.
//!
//! The values between the end points are rounded down, as [`crate::dds_decode`] and Microsoft's own device have them. Graphics cards each
//! round in their own way, mostly within 1 of that; none has the exact fractions (measured: `docs/re/bob_assets.md`).

use rayon::prelude::*;
use std::sync::LazyLock;

/// How the pixels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DxtFormat {
    /// 8 bytes a block. A pixel with alpha under 128 is clear, and black.
    Dxt1,

    /// 16 bytes a block, alpha in 16 steps.
    Dxt3,

    /// 16 bytes a block, alpha interpolated between two values a block.
    Dxt5,
}

impl DxtFormat {
    pub fn fourcc(self) -> [u8; 4] {
        match self {
            Self::Dxt1 => *b"DXT1",
            Self::Dxt3 => *b"DXT3",
            Self::Dxt5 => *b"DXT5",
        }
    }

    pub fn block_bytes(self) -> usize {
        if self == Self::Dxt1 { 8 } else { 16 }
    }
}

type Rgb = [f32; 3];

/// End points as the 5, 6 and 5 bits of their channels.
type Ends = [[i32; 3]; 2];

const TOP: [i32; 3] = [31, 63, 31];

/// Where the palette's colours lie between the end points (1: at the first), in the order of the indices.
const FOUR: [f32; 4] = [1.0, 0.0, 2.0 / 3.0, 1.0 / 3.0];
const THREE: [f32; 3] = [1.0, 0.0, 0.5];

fn expand(ends: &[i32; 3]) -> Rgb {
    let five = |v: i32| ((v << 3) | (v >> 2)) as f32;
    [five(ends[0]), ((ends[1] << 2) | (ends[1] >> 4)) as f32, five(ends[2])]
}

fn quantize(c: &Rgb) -> [i32; 3] {
    std::array::from_fn(|k| ((c[k] * TOP[k] as f32 / 255.0).round() as i32).clamp(0, TOP[k]))
}

fn dot(a: &Rgb, b: &Rgb) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The different colours of a block, each with its number of pixels.
struct Points {
    at: [(Rgb, f32); 16],
    n: usize,
}

impl Points {
    fn of(px: &[[f32; 4]; 16], used: u16) -> Self {
        let mut p = Self { at: [([0.0; 3], 0.0); 16], n: 0 };
        for (_, c) in px.iter().enumerate().filter(|(i, _)| used >> i & 1 == 1) {
            let c = [c[0], c[1], c[2]];
            match p.at[..p.n].iter_mut().find(|q| q.0 == c) {
                Some(q) => q.1 += 1.0,
                None => {
                    p.at[p.n] = (c, 1.0);
                    p.n += 1;
                }
            }
        }

        p
    }

    fn all(&self) -> &[(Rgb, f32)] {
        &self.at[..self.n]
    }

    /// The direction in which the colours differ most.
    fn axis(&self) -> Rgb {
        let total: f32 = self.all().iter().map(|p| p.1).sum();
        let mean: Rgb = std::array::from_fn(|k| self.all().iter().map(|p| p.0[k] * p.1).sum::<f32>() / total);
        let mut m = [[0.0f32; 3]; 3];
        for (c, w) in self.all() {
            let d: Rgb = std::array::from_fn(|k| c[k] - mean[k]);
            for (row, a) in m.iter_mut().zip(d) {
                for (v, b) in row.iter_mut().zip(d) {
                    *v += w * a * b;
                }
            }
        }

        // From the channel that varies most, so that the start is never at a right angle to the answer.
        let first = (0..3).max_by(|&a, &b| m[a][a].total_cmp(&m[b][b])).unwrap_or(0);
        let mut v = m[first];
        for _ in 0..8 {
            let next: Rgb = std::array::from_fn(|k| dot(&m[k], &v));
            let size = next.iter().fold(0.0f32, |s, x| s.max(x.abs()));
            if size <= 0.0 {
                break;
            }

            v = next.map(|x| x / size);
        }

        v
    }
}

/// Rounds down a value from 0 to 255; what the fraction's own rounding takes from a whole number is put back.
fn down(v: f32) -> f32 {
    (v + 0.001) as i32 as f32
}

fn palette<const N: usize>(ends: &Ends, steps: &[f32; N]) -> [Rgb; N] {
    let (a, b) = (expand(&ends[0]), expand(&ends[1]));
    std::array::from_fn(|i| std::array::from_fn(|k| down(a[k] * steps[i] + b[k] * (1.0 - steps[i]))))
}

fn distance(a: &Rgb, b: &Rgb) -> f32 {
    let d: Rgb = std::array::from_fn(|k| a[k] - b[k]);
    dot(&d, &d)
}

fn error<const N: usize>(p: &Points, ends: &Ends, steps: &[f32; N]) -> f32 {
    let pal = palette(ends, steps);
    p.all().iter().map(|(c, w)| w * pal.iter().fold(f32::MAX, |m, q| m.min(distance(c, q)))).sum()
}

/// The end points of the best split of the colours, in their order along an axis, in groups that each take one palette colour.
/// `order_of` gives a group's palette colour, from one end to the other.
fn best_split<const N: usize>(p: &Points, axis: &Rgb, steps: &[f32; N], order_of: &[usize; N]) -> Ends {
    let mut sorted = p.at;
    sorted[..p.n].sort_by(|a, b| dot(&a.0, axis).total_cmp(&dot(&b.0, axis)));

    // Sums of the first i colours and of their pixels.
    let mut sums = [([0.0f32; 3], 0.0f32); 17];
    for (i, (c, w)) in sorted[..p.n].iter().enumerate() {
        sums[i + 1] = (std::array::from_fn(|k| sums[i].0[k] + c[k] * w), sums[i].1 + w);
    }

    let all = sums[p.n];
    let mut best = (f32::MAX, [[0; 3]; 2]);
    let mut try_split = |cuts: [usize; 5]| {
        // Least squares of a * s + b * (1 - s) over the groups.
        let (mut aa, mut ab, mut bb, mut a_sum) = (0.0f32, 0.0f32, 0.0f32, [0.0f32; 3]);
        for g in 0..N {
            let (lo, hi) = (&sums[cuts[g]], &sums[cuts[g + 1]]);
            let (w, s) = (hi.1 - lo.1, steps[order_of[g]]);
            aa += w * s * s;
            ab += w * s * (1.0 - s);
            bb += w * (1.0 - s) * (1.0 - s);
            for k in 0..3 {
                a_sum[k] += s * (hi.0[k] - lo.0[k]);
            }
        }

        let det = aa * bb - ab * ab;
        if det.abs() < 1e-4 {
            return;
        }

        let b_sum: Rgb = std::array::from_fn(|k| all.0[k] - a_sum[k]);
        let ends: Ends = [
            quantize(&std::array::from_fn(|k| (a_sum[k] * bb - b_sum[k] * ab) / det)),
            quantize(&std::array::from_fn(|k| (b_sum[k] * aa - a_sum[k] * ab) / det)),
        ];
        let (a, b) = (expand(&ends[0]), expand(&ends[1]));

        // The error of this split without the pixels' own squares, which every split has.
        let e = dot(&a, &a) * aa + dot(&b, &b) * bb + 2.0 * (dot(&a, &b) * ab - dot(&a, &a_sum) - dot(&b, &b_sum));
        if e < best.0 {
            best = (e, ends);
        }
    };

    for i in 0..=p.n {
        for j in i..=p.n {
            if N == 3 {
                try_split([0, i, j, p.n, p.n]);
            } else {
                (j..=p.n).for_each(|k| try_split([0, i, j, k, p.n]));
            }
        }
    }

    best.1
}

/// Moves the end points a step at a time while the error falls.
fn improve<const N: usize>(p: &Points, start: Ends, steps: &[f32; N]) -> (f32, Ends) {
    let mut best = (error(p, &start, steps), start);
    for _ in 0..32 {
        let from = best;
        for k in 0..3 {
            for (d0, d1) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                let mut ends = best.1;
                ends[0][k] += d0;
                ends[1][k] += d1;
                if ends.iter().any(|e| e[k] < 0 || e[k] > TOP[k]) {
                    continue;
                }

                let e = error(p, &ends, steps);
                if e < best.0 {
                    best = (e, ends);
                }
            }
        }

        if best.0 >= from.0 {
            break;
        }
    }

    best
}

/// The end points whose colour between them (`step` from the second to the first) is nearest to one colour. Of equals the closest together:
/// graphics cards agree best on those.
fn single(colour: &Rgb, step: f32) -> Ends {
    /// For 5 and for 6 bits, by the value wanted.
    type Table = [[[u8; 2]; 256]; 2];
    fn table(step: f32) -> Table {
        [31, 63].map(|top| {
            let whole = |v: i32| if top == 31 { (v << 3) | (v >> 2) } else { (v << 2) | (v >> 4) } as f32;
            std::array::from_fn(|want| {
                let mut best = (i32::MAX, [0; 2]);
                for a in 0..=top {
                    for b in 0..=top {
                        let off = (down(whole(a) * step + whole(b) * (1.0 - step)) as i32 - want as i32).abs();
                        let score = off * 256 + (a - b).abs();
                        if score < best.0 {
                            best = (score, [a as u8, b as u8]);
                        }
                    }
                }

                best.1
            })
        })
    }

    static THIRD: LazyLock<Table> = LazyLock::new(|| table(FOUR[2]));
    static HALF: LazyLock<Table> = LazyLock::new(|| table(THREE[2]));
    let table: &Table = if step == THREE[2] { &HALF } else { &THIRD };
    let of = |k: usize| table[usize::from(k == 1)][colour[k].round().clamp(0.0, 255.0) as usize].map(i32::from);
    let [r, g, b] = [of(0), of(1), of(2)];
    [[r[0], g[0], b[0]], [r[1], g[1], b[1]]]
}

fn fit<const N: usize>(p: &Points, steps: &[f32; N], order_of: &[usize; N]) -> (f32, Ends) {
    if p.n == 1 {
        let ends = single(&p.at[0].0, steps[2]);
        return (error(p, &ends, steps), ends);
    }

    let mut best = improve(p, best_split(p, &p.axis(), steps, order_of), steps);

    // The end points found give a better axis to sort by.
    for _ in 0..3 {
        let (a, b) = (expand(&best.1[0]), expand(&best.1[1]));
        let axis: Rgb = std::array::from_fn(|k| a[k] - b[k]);
        if best.0 <= 0.0 || dot(&axis, &axis) <= 0.0 {
            break;
        }

        let next = improve(p, best_split(p, &axis, steps, order_of), steps);
        if next.0 >= best.0 {
            break;
        }

        best = next;
    }

    best
}

fn write_colours<const N: usize>(px: &[[f32; 4]; 16], used: u16, ends: &Ends, steps: &[f32; N]) -> [u8; 8] {
    let pal = palette(ends, steps);
    let mut bits = 0u32;
    for (i, c) in px.iter().enumerate() {
        let index = if used >> i & 1 == 0 {
            3
        } else {
            let c = [c[0], c[1], c[2]];
            (0..N).min_by(|&a, &b| distance(&c, &pal[a]).total_cmp(&distance(&c, &pal[b]))).unwrap_or(0)
        };
        bits |= (index as u32) << (2 * i);
    }

    let packed = ends.map(|e| ((e[0] << 11) | (e[1] << 5) | e[2]) as u16);
    let (c0, c1, b) = (packed[0].to_le_bytes(), packed[1].to_le_bytes(), bits.to_le_bytes());
    [c0[0], c0[1], c1[0], c1[1], b[0], b[1], b[2], b[3]]
}

fn packed(e: &[i32; 3]) -> i32 {
    (e[0] << 11) | (e[1] << 5) | e[2]
}

/// The colours of a block. `used`: the pixels that aren't clear, a bit each. With `dxt1` the block may use the palette of three colours,
/// and has to where a pixel is clear; the other formats have only the one of four.
fn encode_colours(px: &[[f32; 4]; 16], used: u16, dxt1: bool) -> [u8; 8] {
    if used == 0 {
        return [0, 0, 0, 0, 255, 255, 255, 255];
    }

    let p = Points::of(px, used);
    let three = if dxt1 { fit(&p, &THREE, &[0, 2, 1]) } else { (f32::MAX, [[0; 3]; 2]) };
    if used == u16::MAX {
        let (e, mut ends) = fit(&p, &FOUR, &[0, 2, 3, 1]);
        if e <= three.0 {
            // The order of the end points says which palette it is: four colours when the first is larger.
            if packed(&ends[0]) < packed(&ends[1]) {
                ends.swap(0, 1);
            }

            if packed(&ends[0]) > packed(&ends[1]) {
                return write_colours(px, used, &ends, &FOUR);
            }

            // One colour: the first index is it with either palette.
            return write_colours(px, used, &ends, &[1.0]);
        }
    }

    let mut ends = three.1;
    if packed(&ends[0]) > packed(&ends[1]) {
        ends.swap(0, 1);
    }

    write_colours(px, used, &ends, &THREE)
}

/// The eight values of an alpha block with these two ends.
fn alphas(a0: i32, a1: i32) -> [f32; 8] {
    let (x, y) = (a0 as f32, a1 as f32);
    if a0 > a1 {
        std::array::from_fn(|i| match i {
            0 => x,
            1 => y,
            _ => down((x * (8 - i) as f32 + y * (i - 1) as f32) / 7.0),
        })
    } else {
        std::array::from_fn(|i| match i {
            0 => x,
            1 => y,
            6 => 0.0,
            7 => 255.0,
            _ => down((x * (6 - i) as f32 + y * (i - 1) as f32) / 5.0),
        })
    }
}

fn alpha_error(v: &[f32; 16], a0: i32, a1: i32) -> f32 {
    let pal = alphas(a0, a1);
    v.iter().map(|v| pal.iter().fold(f32::MAX, |m, q| m.min((v - q) * (v - q)))).sum()
}

fn encode_alphas(v: &[f32; 16]) -> [u8; 8] {
    let range = |keep: fn(f32) -> bool| {
        let (lo, hi) = v.iter().filter(|v| keep(**v)).fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        if lo > hi { (0, 0) } else { ((lo.round() as i32).clamp(0, 255), (hi.round() as i32).clamp(0, 255)) }
    };

    // Eight values between the ends, or six and also 0 and 255: each improved from the range it has to cover.
    let (lo, hi) = range(|_| true);
    let (inner_lo, inner_hi) = range(|v| v > 0.5 && v < 254.5);
    let mut best = (f32::MAX, 0, 0);
    for (start, eight) in [((hi, lo), true), ((inner_lo, inner_hi), false)] {
        if eight && hi == lo {
            continue;
        }

        let mut at = (alpha_error(v, start.0, start.1), start.0, start.1);
        for step in [8, 4, 2, 1] {
            while at.0 > 0.0 {
                let from = at.0;
                for (d0, d1) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                    let (a0, a1) = (at.1 + d0 * step, at.2 + d1 * step);
                    if !(0..=255).contains(&a0) || !(0..=255).contains(&a1) || (a0 > a1) != eight {
                        continue;
                    }

                    let e = alpha_error(v, a0, a1);
                    if e < at.0 {
                        at = (e, a0, a1);
                    }
                }

                if at.0 >= from {
                    break;
                }
            }
        }

        if at.0 < best.0 {
            best = at;
        }
    }

    let pal = alphas(best.1, best.2);
    let mut bits = 0u64;
    for (i, v) in v.iter().enumerate() {
        let index = (0..8).min_by(|&a, &b| (v - pal[a]).abs().total_cmp(&(v - pal[b]).abs())).unwrap_or(0);
        bits |= (index as u64) << (3 * i);
    }

    let b = bits.to_le_bytes();
    [best.1 as u8, best.2 as u8, b[0], b[1], b[2], b[3], b[4], b[5]]
}

/// Compresses an image, `w * h` pixels of red, green, blue and alpha from 0 to 255, rows top to bottom. A block over the edge repeats the
/// image. With [`DxtFormat::Dxt1`] an alpha under 128 is clear.
pub fn encode(px: &[[f32; 4]], w: usize, h: usize, format: DxtFormat) -> Vec<u8> {
    assert_eq!(px.len(), w * h, "an image of {w} x {h}");
    let (across, size) = (w.div_ceil(4), format.block_bytes());
    let mut out = vec![0u8; across * h.div_ceil(4) * size];
    if out.is_empty() {
        return out;
    }

    out.par_chunks_mut(across * size).enumerate().for_each(|(by, row)| {
        for (bx, to) in row.chunks_exact_mut(size).enumerate() {
            let block: [[f32; 4]; 16] = std::array::from_fn(|i| px[(by * 4 + i / 4) % h * w + (bx * 4 + i % 4) % w]);
            let alpha = block.map(|c| c[3]);
            match format {
                DxtFormat::Dxt1 => {
                    let used = alpha.iter().enumerate().fold(0u16, |m, (i, a)| m | u16::from(*a >= 128.0) << i);
                    to.copy_from_slice(&encode_colours(&block, used, true));
                }
                DxtFormat::Dxt3 => {
                    for (i, a) in alpha.iter().enumerate() {
                        to[i / 2] |= ((a / 17.0).round() as u8).min(15) << (4 * (i % 2));
                    }

                    to[8..].copy_from_slice(&encode_colours(&block, u16::MAX, false));
                }
                DxtFormat::Dxt5 => {
                    to[..8].copy_from_slice(&encode_alphas(&alpha));
                    to[8..].copy_from_slice(&encode_colours(&block, u16::MAX, false));
                }
            }
        }
    });
    out
}
