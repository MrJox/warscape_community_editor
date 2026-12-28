//! LF brushes on a paged field (docs/plans/terrain_editor.md, Phase 3): a stroke is dabs of an operation under a brush; it keeps a float
//! copy of the pages it touches (the dabs add up there, the field gets them rounded: many small dabs do not lose to rounding) and their
//! samples as they were, so that the finished stroke is an undo record of those pages alone (a 256-sample brush keeps about 80 pages,
//! 650 KB, where a copy of the campaign map's field is 93 MB).
//!
//! The brush is the Tile tool's (`wce_tile::height_field::Brush`: falloff, falloff curve, image) with Terry's aspect ratio and rotation.
//! Values are the field's raw units (0 .. 65535; metres = raw / 65535 * lf_height - vertical_offset).

use std::collections::BTreeMap;

use wce_tile::height_field::{Brush, PinchPull, fractal_noise, terrace_height};

use crate::paged::{PAGE, PAGE_LEN, PagedU16};

/// A brush on the field: the Tile tool's brush (centre and radius in samples) stretched along its own x by `aspect` and turned by
/// `rotation` (radians).
#[derive(Clone, Debug, Default)]
pub struct LfBrush {
    pub brush: Brush,
    pub aspect: f64,
    pub rotation: f64,
}

impl LfBrush {
    /// Its weight at an offset (samples) from the centre.
    pub fn weight(&self, dx: f64, dy: f64) -> f64 {
        let (s, c) = self.rotation.sin_cos();
        let (u, v) = (c * dx + s * dy, -s * dx + c * dy);
        let aspect = if self.aspect > 0.0 { self.aspect } else { 1.0 };
        self.brush.weight(u / aspect, v)
    }

    /// The samples it can reach: x0, y0, x1, y1 (inclusive), clipped to a `w` x `h` field.
    fn reach(&self, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        let r = self.brush.radius * self.aspect.max(1.0) + 1.0;
        let (cx, cy) = (self.brush.cx, self.brush.cy);
        let (x0, y0) = ((cx - r).floor().max(0.0), (cy - r).floor().max(0.0));
        let (x1, y1) = ((cx + r).ceil().min(f64::from(w) - 1.0), (cy + r).ceil().min(f64::from(h) - 1.0));
        (x0 <= x1 && y0 <= y1).then_some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
    }
}

/// What a dab does at full weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LfOp {
    /// Adds raw units (negative lowers).
    Raise(f64),

    /// Towards the mean of the samples around, as far as the Tile tool's Smooth looks (`wce_tile::smoothing::kernel_radius`).
    Smooth,

    /// Towards a height (raw).
    Flatten(f64),

    /// Towards the height at the brush's centre.
    Level,

    /// Towards a staircase of treads `step` raw units apart, one of them at `zero` (`terrace_height`).
    Terrace { zero: f64, step: f64, sharpness: f64 },

    /// Pulled towards the line through the centre along `dir` (samples), and `lift` raw units added along it (`PinchPull`).
    Pinch { dir: Option<(f64, f64)>, amount: f64, lift: f64 },

    /// Adds fractal noise of `amount` raw units, features `scale` samples across (the same pattern wherever the brush goes).
    Noise { amount: f64, scale: f64 },
}

/// A stroke being painted.
#[derive(Debug, Default)]
pub struct LfStroke {
    /// The touched pages: their samples before the stroke and their float copy.
    before: BTreeMap<u32, Box<[u16]>>,
    shadow: BTreeMap<u32, Box<[f32]>>,

    /// What the stroke changed so far (x0, y0, x1, y1; end exclusive).
    rect: Option<[u32; 4]>,
}

/// A finished stroke: the pages it changed, before and after, and the samples it changed.
#[derive(Clone, Debug, Default)]
pub struct LfRecord {
    pub rect: [u32; 4],
    pages: Vec<(u32, Box<[u16]>, Box<[u16]>)>,
}

impl LfRecord {
    /// Plan an exact region replacement without mutating the field. Only changed pages are kept; no-op returns no record.
    pub fn replacement(field: &PagedU16, region: crate::lf_region::LfRegion, samples: &[u16]) -> Result<Option<Self>, String> {
        use crate::paged::PAGE;
        let [x0, y0, x1, y1] = region.validate(field)?;
        if samples.len() != region.width as usize * region.height as usize {
            return Err("LF region sample count does not match its dimensions".into());
        }
        let (w, h, pw) = (field.width(), field.height(), field.pages().0);
        let grid = field.grid().read();
        let mut pages = Vec::new();
        for py in y0 / PAGE..=(y1 - 1) / PAGE {
            for px in x0 / PAGE..=(x1 - 1) / PAGE {
                let p = py * pw + px;
                let before = crate::paged::page_of(&grid, w, h, pw, p);
                let mut after = before.clone();
                let (left, right) = (x0.max(px * PAGE), x1.min((px + 1) * PAGE));
                for y in y0.max(py * PAGE)..y1.min((py + 1) * PAGE) {
                    let src = (y - y0) as usize * region.width as usize + (left - x0) as usize;
                    let dst = ((y % PAGE) * PAGE + left % PAGE) as usize;
                    after[dst..dst + (right - left) as usize].copy_from_slice(&samples[src..src + (right - left) as usize]);
                }
                if before != after {
                    pages.push((p, before, after));
                }
            }
        }
        Ok((!pages.is_empty()).then_some(Self { rect: [x0, y0, x1, y1], pages }))
    }

    /// The field as the stroke left it.
    pub fn apply(&self, field: &mut PagedU16) {
        for (p, _, after) in &self.pages {
            field.write_page(*p, after);
        }
    }

    /// The field as it was before the stroke.
    pub fn revert(&self, field: &mut PagedU16) {
        for (p, before, _) in &self.pages {
            field.write_page(*p, before);
        }
    }

    /// The memory it keeps (bytes).
    pub fn bytes(&self) -> usize {
        self.pages.len() * PAGE_LEN * 4
    }
}

/// What an operation reads of the samples as they were before a dab.
enum Before {
    Nothing,

    /// The mean around each sample of the dab's rectangle.
    Means(Vec<f64>),

    /// The height at the brush's centre.
    Centre(f64),
    Pull(PinchPull),
}

impl Before {
    /// `row` fills a run of the samples of a row, from an x on.
    fn of(op: LfOp, b: &LfBrush, size: (u32, u32), (x0, y0, x1, y1): (u32, u32, u32, u32), row: impl Fn(u32, u32, &mut [f32])) -> Self {
        match op {
            LfOp::Smooth => {
                let k = wce_tile::smoothing::kernel_radius(b.brush.radius);
                // The rectangle and what the means reach around it.
                let (gx, gy) = (x0.saturating_sub(k), y0.saturating_sub(k));
                let (gw, gh) = (((x1 + k).min(size.0 - 1) - gx + 1) as usize, ((y1 + k).min(size.1 - 1) - gy + 1) as usize);
                let mut near = vec![0.0; gw * gh];
                near.chunks_exact_mut(gw).zip(gy..).for_each(|(out, y)| row(y, gx, out));
                Self::Means(wce_tile::smoothing::box_average(size, (x0, y0, x1, y1), k, 1, |x, y, o| {
                    o[0] = f64::from(near[(y - gy) as usize * gw + (x - gx) as usize]);
                }))
            }

            LfOp::Level => {
                let at = |c: f64, n: u32| c.clamp(0.0, f64::from(n - 1)) as u32;
                let mut centre = [0.0];
                row(at(b.brush.cy, size.1), at(b.brush.cx, size.0), &mut centre);
                Self::Centre(f64::from(centre[0]))
            }

            LfOp::Pinch { dir, amount, lift } => {
                let reach = b.brush.radius * b.aspect.max(1.0);
                PinchPull::new(size, &b.brush, reach, dir, amount, lift, row).map_or(Self::Nothing, Self::Pull)
            }

            _ => Self::Nothing,
        }
    }
}

impl LfStroke {
    /// A run of the samples of row `y` from `x0` on, as the stroke has them (its float copy where it has one); the field's width and its
    /// pages across.
    fn row(&self, v: &[u16], (fw, pw): (u32, u32), y: u32, x0: u32, out: &mut [f32]) {
        let mut x = x0;
        let end = x0 + out.len() as u32;
        while x < end {
            // The run that is in one page.
            let to = ((x / PAGE + 1) * PAGE).min(end);
            let run = &mut out[(x - x0) as usize..(to - x0) as usize];
            if let Some(page) = self.shadow.get(&(y / PAGE * pw + x / PAGE)) {
                let k = ((y % PAGE) * PAGE + x % PAGE) as usize;
                run.copy_from_slice(&page[k..k + run.len()]);
            } else {
                let i = (y * fw + x) as usize;
                run.iter_mut().zip(&v[i..]).for_each(|(o, &s)| *o = f32::from(s));
            }
            x = to;
        }
    }

    /// One dab: the samples under the brush moved by the operation, by the brush's weight. The samples it changed (x0, y0, x1, y1; end
    /// exclusive), none when it changed none.
    pub fn dab(&mut self, field: &mut PagedU16, b: &LfBrush, op: LfOp) -> Option<[u32; 4]> {
        let (x0, y0, x1, y1) = b.reach(field.width(), field.height())?;
        let mut changed: Option<[u32; 4]> = None;
        // The samples under one lock for the dab (they are shared with the views).
        let (fw, fh, pw) = (field.width(), field.height(), field.pages().0);
        let grid = field.grid().clone();
        let mut v = grid.write();
        let before = Before::of(op, b, (fw, fh), (x0, y0, x1, y1), |y, x, out| self.row(&v, (fw, pw), y, x, out));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let w = b.weight(f64::from(x) - b.brush.cx, f64::from(y) - b.brush.cy);
                if w <= 0.0 {
                    continue;
                }

                let (p, k) = field.locate(x, y);
                if let std::collections::btree_map::Entry::Vacant(e) = self.shadow.entry(p) {
                    let page = crate::paged::page_of(&v, fw, fh, pw, p);
                    e.insert(page.iter().map(|&v| f32::from(v)).collect());
                    self.before.insert(p, page);
                }

                let cur = f64::from(self.shadow[&p][k]);
                let new = match op {
                    LfOp::Raise(d) => cur + d * w,
                    LfOp::Flatten(t) => cur + (t - cur) * w,
                    LfOp::Noise { amount, scale } => {
                        cur + amount * w * fractal_noise(f64::from(x) / scale.max(1.0), f64::from(y) / scale.max(1.0))
                    }
                    LfOp::Terrace { zero, step, sharpness } if step > 0.0 => {
                        cur + (zero + terrace_height(cur - zero, step, sharpness) - cur) * w.min(1.0)
                    }

                    LfOp::Terrace { .. } => cur,
                    LfOp::Smooth | LfOp::Level | LfOp::Pinch { .. } => match &before {
                        Before::Means(means) => {
                            let i = (y - y0) as usize * (x1 - x0 + 1) as usize + (x - x0) as usize;
                            cur + (means[i] - cur) * w.min(1.0)
                        }

                        Before::Centre(t) => cur + (t - cur) * w.min(1.0),
                        Before::Pull(pull) => pull.height(x as i32, y as i32, w, cur),
                        Before::Nothing => cur,
                    },
                };

                let new = new.clamp(0.0, 65535.0);
                self.shadow.get_mut(&p).expect("made above")[k] = new as f32;
                let q = new.round() as u16;
                let i = (y * fw + x) as usize;
                if q != v[i] {
                    v[i] = q;
                    changed = Some(changed.map_or([x, y, x + 1, y + 1], |c| [c[0].min(x), c[1].min(y), c[2].max(x + 1), c[3].max(y + 1)]));
                }
            }
        }

        if let Some(c) = changed {
            self.rect = Some(self.rect.map_or(c, |r| [r[0].min(c[0]), r[1].min(c[1]), r[2].max(c[2]), r[3].max(c[3])]));
        }

        changed
    }

    /// One sample set (an LF patch's): recorded as a dab's are. Whether it changed.
    pub fn set(&mut self, field: &mut PagedU16, x: u32, y: u32, value: u16) -> bool {
        if field.at(x, y) == value {
            return false;
        }

        let (p, k) = field.locate(x, y);
        if let std::collections::btree_map::Entry::Vacant(e) = self.shadow.entry(p) {
            let page = field.page_at(p);
            e.insert(page.iter().map(|&v| f32::from(v)).collect());
            self.before.insert(p, page);
        }

        self.shadow.get_mut(&p).expect("made above")[k] = f32::from(value);
        field.set(x, y, value);
        let c = [x, y, x + 1, y + 1];
        self.rect = Some(self.rect.map_or(c, |r| [r[0].min(c[0]), r[1].min(c[1]), r[2].max(c[2]), r[3].max(c[3])]));
        true
    }

    /// The stroke's undo record: the pages it touched that changed (none when nothing did).
    pub fn finish(self, field: &PagedU16) -> Option<LfRecord> {
        let rect = self.rect?;
        let pages: Vec<(u32, Box<[u16]>, Box<[u16]>)> = self
            .before
            .into_iter()
            .filter_map(|(p, before)| {
                let after = field.page_at(p);
                (*before != *after).then_some((p, before, after))
            })
            .collect();

        (!pages.is_empty()).then_some(LfRecord { rect, pages })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_plan_is_pure_and_records_only_changed_pages() {
        use crate::lf_region::LfRegion;
        let mut field = PagedU16::filled(130, 67, 100);
        let original = field.to_vec();
        let region = LfRegion { x: 63, y: 63, width: 67, height: 4 };
        let mut samples = vec![100; 67 * 4];
        assert!(LfRecord::replacement(&field, region, &samples).unwrap().is_none());
        samples[0] = 0;
        samples[267] = 65535;
        let record = LfRecord::replacement(&field, region, &samples).unwrap().unwrap();
        assert_eq!(field.to_vec(), original);
        assert_eq!(record.bytes(), 2 * PAGE_LEN * 4);
        assert!(LfRecord::replacement(&field, region, &samples[..267]).is_err());
        record.apply(&mut field);
        assert_eq!(field.at(63, 63), 0);
        assert_eq!(field.at(129, 66), 65535);
        assert_eq!(field.at(64, 63), 100);
        record.revert(&mut field);
        assert_eq!(field.to_vec(), original);
    }

    fn brush(cx: f64, cy: f64, r: f64) -> LfBrush {
        LfBrush { brush: Brush { cx, cy, radius: r, strength: 1.0, falloff: 1.0, ..Default::default() }, aspect: 1.0, rotation: 0.0 }
    }

    #[test]
    fn small_dabs_add_up_and_undo_restores() {
        let mut f = PagedU16::filled(200, 150, 1000);
        let original = f.to_le_rows();
        let mut s = LfStroke::default();
        // A tenth of a raw unit at a time: rounded each dab it would never move.
        for _ in 0..50 {
            s.dab(&mut f, &brush(100.0, 75.0, 20.0), LfOp::Raise(0.1));
        }

        assert_eq!(f.at(100, 75), 1005);
        let r = s.finish(&f).expect("a record");
        // Inside the brush (the bell's edge moved less than a unit), around its centre.
        assert!(r.rect[0] >= 80 && r.rect[2] <= 121 && r.rect[0] <= 100 && r.rect[2] > 100, "{:?}", r.rect);
        assert!(r.bytes() <= 4 * PAGE_LEN * 4);
        let after = f.to_le_rows();
        r.revert(&mut f);
        assert_eq!(f.to_le_rows(), original);
        r.apply(&mut f);
        assert_eq!(f.to_le_rows(), after);
    }

    #[test]
    fn flatten_smooth_and_the_aspect() {
        let mut f =
            PagedU16::from_le_rows(64, 64, &(0..64 * 64).flat_map(|i: u32| ((i % 64) as u16 * 100).to_le_bytes()).collect::<Vec<_>>());
        let mut s = LfStroke::default();
        for _ in 0..30 {
            s.dab(&mut f, &brush(32.0, 32.0, 6.0), LfOp::Flatten(2000.0));
        }

        assert_eq!(f.at(32, 32), 2000);
        s.dab(&mut f, &brush(10.0, 10.0, 4.0), LfOp::Smooth);
        assert!(s.finish(&f).is_some());

        // Level: towards the height at the centre, as it was before the dab.
        let at = f.at(40, 20);
        let mut s = LfStroke::default();
        s.dab(&mut f, &brush(40.0, 20.0, 5.0), LfOp::Level);
        assert_eq!(f.at(40, 20), at);
        assert!(f.at(42, 20) < 4200 && f.at(38, 20) > 3800, "{} {}", f.at(42, 20), f.at(38, 20));

        // Stretched along x: reaches 2 radii across, 1 down.
        let b = LfBrush { aspect: 2.0, ..brush(0.0, 0.0, 10.0) };
        assert!(b.weight(15.0, 0.0) > 0.0);
        assert_eq!(b.weight(0.0, 15.0), 0.0);
        let t = LfBrush { rotation: std::f64::consts::FRAC_PI_2, ..b };
        assert!(t.weight(0.0, 15.0) > 0.0);
    }

    /// The Tile tool's brushes do to the field what they do to a tile's heights: raw units here, metres there.
    #[test]
    fn the_brushes_are_the_tile_tools() {
        use wce_tile::height_field::HeightField;
        let (w, h) = (150u32, 140u32);
        let start = |x: u32, y: u32| (30000.0 + 9000.0 * (f64::from(x) * 0.21).sin() + 7000.0 * (f64::from(y) * 0.13).cos()).round();
        // Dabs across the edges of four pages, on top of each other.
        let dabs = [(60.0, 62.0), (66.0, 66.0), (70.0, 61.0)];
        let dir = Some((3.0, 1.0));
        type Tile<'a> = &'a dyn Fn(&mut HeightField, &Brush);
        let cases: [(LfOp, Tile); 5] = [
            (LfOp::Smooth, &|f, b| f.smooth(b).unwrap()),
            (LfOp::Level, &|f, b| f.set_level_under(b).unwrap()),
            (LfOp::Terrace { zero: 0.0, step: 2500.0, sharpness: 0.7 }, &|f, b| f.terrace(b, 2500.0, 0.7).unwrap()),
            (LfOp::Pinch { dir, amount: 0.3, lift: 40.0 }, &|f, b| f.pinch(b, dir, 0.3, 40.0).unwrap()),
            (LfOp::Pinch { dir: None, amount: 0.3, lift: -40.0 }, &|f, b| f.pinch(b, None, 0.3, -40.0).unwrap()),
        ];
        for (op, tile) in cases {
            let samples: Vec<u8> = (0..w * h).flat_map(|i| (start(i % w, i / w) as u16).to_le_bytes()).collect();
            let mut field = PagedU16::from_le_rows(w, h, &samples);
            let mut heights = HeightField::flat(w, h, 0.0);
            heights.begin_edit().unwrap();
            for y in 0..h {
                for x in 0..w {
                    heights.set_metres(x, y, start(x, y)).unwrap();
                }
            }
            heights.end_edit();
            heights.begin_edit().unwrap();
            let mut stroke = LfStroke::default();
            for (cx, cy) in dabs {
                let b = LfBrush { brush: Brush { strength: 0.8, falloff: 0.6, ..brush(cx, cy, 17.0).brush }, aspect: 1.0, rotation: 0.0 };
                stroke.dab(&mut field, &b, op);
                tile(&mut heights, &b.brush);
            }
            let mut moved = 0;
            for y in 0..h {
                for x in 0..w {
                    let (a, b) = (f64::from(field.at(x, y)), heights.metres(x, y));
                    assert!((a - b).abs() <= 0.51, "{op:?} at {x}, {y}: {a} and {b}");
                    moved += usize::from((b - start(x, y)).abs() > 1.0);
                }
            }
            assert!(moved > 200, "{op:?} moved {moved}");
        }
    }
}
