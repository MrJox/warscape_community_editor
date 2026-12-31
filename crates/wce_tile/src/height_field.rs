//! The tile height map as the editor edits it: height_map_0.png (16-bit grey) <-> metres.
//!
//! metres = min_height + raw / 65535 * scale, with min_height and scale taken from the tile's VARIATION in the tile database (TILES/*.xml).
//! The heights are kept in metres, so brushes are not bound by the range; saving fits the range to them as TEd does (`fit_range`). Brushes
//! work in pixels; every edit goes through an undo record holding the touched rectangle, so edit + undo restores the exact samples (and the
//! PNG bytes, through the kit-exact encoder).

use std::sync::Arc;

use rayon::prelude::*;
use wce_formats::png_file::PngFile;

use crate::brush_image::BrushImage;
use crate::falloff::FalloffLut;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Brush {
    /// Centre in pixels.
    pub cx: f64,
    pub cy: f64,

    /// Pixels.
    pub radius: f64,

    /// 0..1 multiplier.
    pub strength: f64,

    /// 0 = hard edge, 1 = smooth bell over the whole radius.
    pub falloff: f64,

    /// A falloff curve instead of `falloff` (the Brush Falloff editor).
    pub curve: Option<FalloffLut>,

    /// An image brush and its turn (radians): its brightness over the square the radius spans is the weight (instead of the falloff or the
    /// curve).
    pub image: Option<(Arc<BrushImage>, f64)>,
}

impl Brush {
    /// The brush's weight at an offset (pixels) from its centre: 0 outside the radius.
    pub fn weight(&self, dx: f64, dy: f64) -> f64 {
        if let Some((image, angle)) = &self.image {
            return self.strength * image.at(dx, dy, self.radius, *angle);
        }

        let d = (dx * dx + dy * dy).sqrt() / self.radius;
        if d >= 1.0 {
            return 0.0;
        }

        if let Some(c) = &self.curve {
            return self.strength * c.at(d);
        }

        // Hard edge at falloff 0, cosine bell at falloff 1.
        let bell = 0.5 * (1.0 + (d * std::f64::consts::PI).cos());
        self.strength * (self.falloff * bell + (1.0 - self.falloff))
    }
}

impl Default for Brush {
    fn default() -> Self {
        Self { cx: 0.0, cy: 0.0, radius: 8.0, strength: 1.0, falloff: 0.5, curve: None, image: None }
    }
}

/// A height's place on a staircase of treads at whole `step`s, whose risers are halfway between them (`HeightField::terrace`). `sharpness` 1:
/// the nearest tread; lower, each riser takes that much more of a step (a smoothstep); 0: a gentle wave.
pub fn terrace_height(height: f64, step: f64, sharpness: f64) -> f64 {
    let riser = (1.0 - sharpness.clamp(0.0, 1.0)).max(1.0e-6);
    let t = height / step;
    let (k, f) = (t.floor(), t - t.floor());
    let up = ((f - 0.5) / riser + 0.5).clamp(0.0, 1.0);
    (k + up * up * (3.0 - 2.0 * up)) * step
}

/// A dab of the pinch brush (`HeightField::pinch`) over a grid of samples, as they were before it.
pub struct PinchPull {
    before: Vec<f32>,

    /// The samples it has: x0, y0, x1, y1 (inclusive).
    of: (i32, i32, i32, i32),
    centre: (f64, f64),
    radius: f64,
    normal: Option<(f64, f64)>,
    amount: f64,
    lift: f64,
}

impl PinchPull {
    /// The dab of brush `b`, which reaches `reach` samples, on a `size` grid; `row` fills a run of samples of row y from x0 on. `None` off
    /// the grid.
    pub fn new(
        size: (u32, u32),
        b: &Brush,
        reach: f64,
        dir: Option<(f64, f64)>,
        amount: f64,
        lift: f64,
        row: impl Fn(u32, u32, &mut [f32]),
    ) -> Option<Self> {
        // A little wider than the brush: a pull reaches past its edge.
        let m = (reach * 0.5).ceil() as i32 + 2;
        let bx0 = ((b.cx - reach).floor() as i32 - m).max(0);
        let bx1 = ((b.cx + reach).ceil() as i32 + m).min(size.0 as i32 - 1);
        let by0 = ((b.cy - reach).floor() as i32 - m).max(0);
        let by1 = ((b.cy + reach).ceil() as i32 + m).min(size.1 as i32 - 1);
        if bx1 < bx0 || by1 < by0 {
            return None;
        }

        let bw = (bx1 - bx0 + 1) as usize;
        let mut before = vec![0.0; bw * (by1 - by0 + 1) as usize];
        for (y, out) in (by0..=by1).zip(before.chunks_exact_mut(bw)) {
            row(y as u32, bx0 as u32, out);
        }

        // The line's normal; a sample's signed distance from the line is along it.
        let normal = dir.and_then(|(dx, dy)| {
            let len = dx.hypot(dy);
            (len > 1e-9).then_some((-dy / len, dx / len))
        });
        Some(Self { before, of: (bx0, by0, bx1, by1), centre: (b.cx, b.cy), radius: b.radius, normal, amount, lift })
    }

    /// The height before the dab at a point between the samples.
    fn at(&self, x: f64, y: f64) -> f64 {
        let (bx0, by0, bx1, by1) = self.of;
        let bw = (bx1 - bx0 + 1) as usize;
        let x = x.clamp(f64::from(bx0), f64::from(bx1));
        let y = y.clamp(f64::from(by0), f64::from(by1));
        let (x0, y0) = (x.floor() as i32, y.floor() as i32);
        let (x1, y1) = ((x0 + 1).min(bx1), (y0 + 1).min(by1));
        let (fx, fy) = (x - f64::from(x0), y - f64::from(y0));
        let v = |x: i32, y: i32| f64::from(self.before[(y - by0) as usize * bw + (x - bx0) as usize]);
        let top = v(x0, y0) + (v(x1, y0) - v(x0, y0)) * fx;
        let bottom = v(x0, y1) + (v(x1, y1) - v(x0, y1)) * fx;
        top + (bottom - top) * fy
    }

    /// What a sample becomes, at the brush's weight `w` there, from `cur`.
    pub fn height(&self, x: i32, y: i32, w: f64, cur: f64) -> f64 {
        let (dx, dy) = (f64::from(x) - self.centre.0, f64::from(y) - self.centre.1);
        let (h, near) = match self.normal {
            Some((nx, ny)) => {
                let d = dx * nx + dy * ny;
                let k = (self.amount * w).clamp(-0.5, 0.5);
                (self.at(f64::from(x) + nx * d * k, f64::from(y) + ny * d * k), (1.0 - d.abs() / self.radius).max(0.0))
            }

            None => (cur, (1.0 - dx.hypot(dy) / self.radius).max(0.0)),
        };
        h + self.lift * w * near
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Record {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    before: Vec<f32>,
    after: Vec<f32>,
    serial: u64,
}

/// Green and alpha of a pixel of a Three Kingdoms tile's `normal.dds` (z and x) as BOB makes them: the Sobel of the heights around it (`at`,
/// metres, one pixel to either side), normalise(gx / 8, gy / 8, 1 / `strength`), to bytes by truncation.
pub fn three_kingdoms_normal(at: impl Fn(isize, isize) -> f32, strength: f32) -> [u8; 2] {
    let z = 1.0 / strength;
    let gx = (at(-1, -1) - at(1, -1) + 2.0 * (at(-1, 0) - at(1, 0)) + (at(-1, 1) - at(1, 1))) / 8.0;
    let gy = (at(-1, -1) - at(-1, 1) + 2.0 * (at(0, -1) - at(0, 1)) + (at(1, -1) - at(1, 1))) / 8.0;
    let inv = 1.0 / (gx * gx + gy * gy + z * z).sqrt();
    [gy, gx].map(|g| ((g * inv + 1.0) * 127.5) as i32 as u8)
}

/// TEd's height range of a map that is flat (every sample the same): the range is `[h, h + 50]` (`TerrainIO.cpp`, docs/formats/tile_ted.md).
pub const FLAT_SCALE: f64 = 50.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeightField {
    w: u32,
    h: u32,

    /// The range the samples are stored with in the file: the entry's min_height / scale as the map was read, or as it was last fitted.
    min: f64,
    scale: f64,

    /// The heights in metres, as offsets from `base` (the min_height they were read with): 32-bit floats keep a sample within 1e-7 of the
    /// range, far below a 16-bit step. Edits are not bound by the range: the range follows the heights when the map is saved (`fit_range`).
    base: f64,
    v: Vec<f32>,
    editing: bool,

    /// Touched rectangle of the open edit (exclusive end).
    tx0: u32,
    ty0: u32,
    tx1: u32,
    ty1: u32,
    touched: bool,

    /// Copy of the samples at `begin_edit`.
    snapshot: Vec<f32>,

    /// Goes up with every change of a sample (`version`).
    changes: u64,

    /// The samples changed since `take_changed` (x0, y0, x1, y1; end exclusive).
    pending: Option<(u32, u32, u32, u32)>,

    /// The same since `take_edited`, for the terrain layers; the composite they write is not in it.
    edited: Option<(u32, u32, u32, u32)>,
    undo: Vec<Record>,
    redo: Vec<Record>,

    /// The last record's serial.
    serial: u64,
}

impl HeightField {
    /// # Errors
    ///
    /// The image is not 16-bit grey, or has fewer pixels than its size says.
    pub fn from_png(png: &PngFile, min_height: f64, scale: f64) -> Result<Self> {
        if png.bit_depth != 16 || png.color_type != 0 {
            return Err("height map must be 16-bit grey".to_owned());
        }

        // Checked: a header's width and height can make the byte count wrap past the length check.
        let bytes = (png.width as usize).checked_mul(png.height as usize).and_then(|n| n.checked_mul(2));
        let Some(n) = bytes.filter(|&b| png.pixels.len() >= b).map(|b| b / 2) else {
            return Err(format!("height map of {} x {} with {} bytes of pixels", png.width, png.height, png.pixels.len()));
        };

        let v =
            png.pixels.as_chunks::<2>().0.iter().take(n).map(|p| (f64::from(u16::from_be_bytes(*p)) / 65535.0 * scale) as f32).collect();
        Ok(Self { w: png.width, h: png.height, min: min_height, scale, base: min_height, v, ..Default::default() })
    }

    /// A flat map at `metres`, with the range TEd gives it (`[metres, metres + FLAT_SCALE]`, every sample 0).
    pub fn flat(w: u32, h: u32, metres: f64) -> Self {
        Self { w, h, min: metres, scale: FLAT_SCALE, base: metres, v: vec![0.0; w as usize * h as usize], ..Default::default() }
    }

    /// The samples as 16-bit values of the range (min_height, scale), rounded to nearest and clamped.
    pub fn quantized(&self, min_height: f64, scale: f64) -> Vec<u16> {
        self.v.par_iter().with_min_len(1 << 14).map(|&o| quantize(self.base + f64::from(o), min_height, scale)).collect()
    }

    /// Replaces the pixels of `base` (header, chunk layout stay) with the samples in the field's range and returns a PNG that `write`
    /// encodes with the kit encoder.
    pub fn to_png(&self, base: &PngFile) -> PngFile {
        let mut p = base.clone();
        p.pixels = self.quantized(self.min, self.scale).iter().flat_map(|r| r.to_be_bytes()).collect();
        p.pixels_edited = true;
        p
    }

    /// A blank 16-bit grey PNG of the field's size, for [`Self::to_png`].
    pub fn blank_png(&self) -> PngFile {
        PngFile { width: self.w, height: self.h, bit_depth: 16, color_type: 0, ..Default::default() }
    }

    pub fn width(&self) -> u32 {
        self.w
    }

    pub fn height(&self) -> u32 {
        self.h
    }

    /// The 16-bit sample in the field's range.
    pub fn raw(&self, x: u32, y: u32) -> u16 {
        self.to_raw(self.metres(x, y))
    }

    pub fn metres(&self, x: u32, y: u32) -> f64 {
        self.base + f64::from(self.v[y as usize * self.w as usize + x as usize])
    }

    pub fn to_metres(&self, r: u16) -> f64 {
        self.min + f64::from(r) / 65535.0 * self.scale
    }

    /// Clamped, rounded to nearest.
    pub fn to_raw(&self, m: f64) -> u16 {
        quantize(m, self.min, self.scale)
    }

    /// Another min_height / scale for the same 16-bit samples (before any edit: the samples are read again with these numbers).
    pub fn recalibrate(&mut self, min_height: f64, scale: f64) {
        let raw = self.quantized(self.min, self.scale);
        self.v = raw.iter().map(|&r| (f64::from(r) / 65535.0 * scale) as f32).collect();
        self.changed((0, 0, self.w, self.h));
        self.base = min_height;
        self.min = min_height;
        self.scale = scale;
    }

    /// The range the heights are stored with from now on (the heights stay).
    pub fn set_range(&mut self, min_height: f64, scale: f64) {
        self.min = min_height;
        self.scale = scale;
    }

    /// Whether every sample is inside the field's range (to half a step): stored with it, none is clamped.
    pub fn holds_range(&self) -> bool {
        let half_step = self.scale.abs() / 65535.0 * 0.5;
        let (lo, hi) = (self.min.min(self.min + self.scale) - half_step, self.min.max(self.min + self.scale) + half_step);
        self.v.iter().all(|&o| (lo..=hi).contains(&(self.base + f64::from(o))))
    }

    /// The range TEd saves the heights with (`TerrainIO.cpp`): min_height = the lowest sample, scale = the highest minus the lowest, no padding
    /// (a flat map: `FLAT_SCALE`). While the lowest and highest samples are within half a step of the field's range, that range is kept, so
    /// that a map that was not edited is saved with the numbers it was read with, bytes and entry unchanged.
    pub fn fit_range(&self) -> (f64, f64) {
        let (lo, hi) = self
            .v
            .par_chunks(1 << 14)
            .map(|c| c.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &o| (lo.min(o), hi.max(o))))
            .reduce(|| (f32::INFINITY, f32::NEG_INFINITY), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        if self.v.is_empty() {
            return (self.min, self.scale);
        }

        let (lo, hi) = (self.base + f64::from(lo), self.base + f64::from(hi));
        let half_step = self.scale.abs() / 65535.0 * 0.5;
        if (lo - self.min).abs() <= half_step && (hi - (self.min + self.scale)).abs() <= half_step {
            return (self.min, self.scale);
        }

        (lo, if hi > lo { hi - lo } else { FLAT_SCALE })
    }

    pub fn min_height(&self) -> f64 {
        self.min
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// A hash of the samples `sample` reads for points in the pixel rectangle `x0..x1`, `y0..y1` (clamped to the map) and of their base:
    /// equal while none of them changed (a cache of what was worked out from the heights there).
    pub fn region_hash(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> u64 {
        let clamp = |v: f64, n: u32| (v.max(0.0) as u32).min(n.saturating_sub(1));
        let (a, b) = (clamp(x0.floor(), self.w), clamp(x1.floor() + 1.0, self.w));
        let (c, d) = (clamp(y0.floor(), self.h), clamp(y1.floor() + 1.0, self.h));
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ self.base.to_bits();
        for y in c..=d {
            let row = y as usize * self.w as usize;
            for &s in &self.v[row + a as usize..=row + b as usize] {
                h = (h ^ u64::from(s.to_bits())).wrapping_mul(0x0100_0000_01b3);
            }
        }

        h
    }

    /// Bilinear, metres.
    pub fn sample(&self, x: f64, y: f64) -> f64 {
        let x = x.clamp(0.0, f64::from(self.w - 1));
        let y = y.clamp(0.0, f64::from(self.h - 1));
        let (x0, y0) = (x as u32, y as u32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - f64::from(x0), y - f64::from(y0));
        let a = self.metres(x0, y0) * (1.0 - fx) + self.metres(x1, y0) * fx;
        let b = self.metres(x0, y1) * (1.0 - fx) + self.metres(x1, y1) * fx;
        a * (1.0 - fy) + b * fy
    }

    /// What the samples are: equal while none changed (this field's data and its count of changes; another field has other data).
    pub fn version(&self) -> (usize, u64) {
        (self.v.as_ptr() as usize, self.changes)
    }

    /// The rectangle of samples changed since the last call (x0, y0, x1, y1; end exclusive), none when nothing did.
    pub fn take_changed(&mut self) -> Option<(u32, u32, u32, u32)> {
        self.pending.take()
    }

    /// The rectangle of samples edited since the last call (x0, y0, x1, y1; end exclusive), for the terrain layers: `take_changed` belongs to
    /// the display. None while an edit is open.
    pub fn take_edited(&mut self) -> Option<(u32, u32, u32, u32)> {
        if self.editing { None } else { self.edited.take() }
    }

    /// Writes a sample of the composite of the terrain layers: neither an edit nor undoable, the display is told.
    pub fn compose_metres(&mut self, x: u32, y: u32, metres: f64) {
        let i = y as usize * self.w as usize + x as usize;
        let v = (metres - self.base) as f32;
        if self.v[i] != v {
            self.v[i] = v;
            let keep = self.edited;
            self.changed((x, y, x + 1, y + 1));
            self.edited = keep;
        }
    }

    /// The serial of the last edit undo would take back, 0 with none, for the terrain layers.
    pub fn top_id(&self) -> u64 {
        self.undo.last().map_or(0, |r| r.serial)
    }

    fn changed(&mut self, (x0, y0, x1, y1): (u32, u32, u32, u32)) {
        self.edited = Some(self.edited.map_or((x0, y0, x1, y1), |p| (p.0.min(x0), p.1.min(y0), p.2.max(x1), p.3.max(y1))));
        self.changes = self.changes.wrapping_add(1);
        self.pending = Some(self.pending.map_or((x0, y0, x1, y1), |p| (p.0.min(x0), p.1.min(y0), p.2.max(x1), p.3.max(y1))));
    }

    fn touch(&mut self, x: u32, y: u32) {
        self.changed((x, y, x + 1, y + 1));
        if !self.touched {
            (self.tx0, self.ty0, self.tx1, self.ty1, self.touched) = (x, y, x + 1, y + 1, true);
            return;
        }

        self.tx0 = self.tx0.min(x);
        self.ty0 = self.ty0.min(y);
        self.tx1 = self.tx1.max(x + 1);
        self.ty1 = self.ty1.max(y + 1);
    }

    /// Runs `f` over the samples under the brush: (field, x, y, weight, offset now) -> the new offset (metres above `base`).
    fn apply(&mut self, b: &Brush, f: impl Fn(&Self, i32, i32, f64, f64) -> f64) -> Result<()> {
        if !self.editing {
            return Err("begin_edit() before editing".to_owned());
        }

        let x0 = ((b.cx - b.radius).floor() as i32).max(0);
        let x1 = ((b.cx + b.radius).ceil() as i32).min(self.w as i32 - 1);
        let y0 = ((b.cy - b.radius).floor() as i32).max(0);
        let y1 = ((b.cy + b.radius).ceil() as i32).min(self.h as i32 - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let wgt = b.weight(f64::from(x) - b.cx, f64::from(y) - b.cy);
                if wgt <= 0.0 {
                    continue;
                }

                let i = y as usize * self.w as usize + x as usize;
                let before = self.v[i];
                let after = f(self, x, y, wgt, f64::from(before)) as f32;
                if after != before {
                    self.v[i] = after;
                    self.touch(x as u32, y as u32);
                }
            }
        }

        Ok(())
    }

    /// Adds metres (negative lowers).
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn raise(&mut self, b: &Brush, metres: f64) -> Result<()> {
        self.apply(b, |_, _, _, w, cur| cur + metres * w)
    }

    /// Adds fractal noise (four octaves of value noise, -1 .. 1, features `scale` pixels across), `metres` at full weight: the same pattern
    /// wherever the brush goes (a function of the pixel), so that dabs deepen the same bumps.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn noise(&mut self, b: &Brush, metres: f64, scale: f64) -> Result<()> {
        let scale = scale.max(1.0);
        self.apply(b, |_, x, y, w, cur| cur + metres * w * fractal_noise(f64::from(x) / scale, f64::from(y) / scale))
    }

    /// Sets one sample to a height (metres, absolute) during an edit.
    ///
    /// # Errors
    ///
    /// No edit is open, or no such sample.
    pub fn set_metres(&mut self, x: u32, y: u32, metres: f64) -> Result<()> {
        if !self.editing {
            return Err("begin_edit() before editing".to_owned());
        }

        if x >= self.w || y >= self.h {
            return Err("no such sample".to_owned());
        }

        let i = y as usize * self.w as usize + x as usize;
        let v = (metres - self.base) as f32;
        if self.v[i] != v {
            self.v[i] = v;
            self.touch(x, y);
        }

        Ok(())
    }

    /// Mirrors the heights about the tile's middle during an edit: columns (`across_x`) or rows, each sample taking
    /// `pixel_layer::mirror_source`'s (`corners`: the bordered map, whose samples sit at its pixels' corners). The samples changed.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn mirror(&mut self, across_x: bool, corners: bool) -> Result<usize> {
        if !self.editing {
            return Err("begin_edit() before editing".to_owned());
        }

        let src = self.v.clone();
        let (w, h) = (self.w, self.h);
        let mut changed = 0;
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = if across_x {
                    (crate::pixel_layer::mirror_source(w, x, corners), y)
                } else {
                    (x, crate::pixel_layer::mirror_source(h, y, corners))
                };
                let v = src[sy as usize * w as usize + sx as usize];
                let i = y as usize * w as usize + x as usize;
                if self.v[i] != v {
                    self.v[i] = v;
                    self.touch(x, y);
                    changed += 1;
                }
            }
        }

        Ok(changed)
    }

    /// Blends towards the local average (of the samples before this stroke step): a box `smoothing::kernel_radius` of the brush's
    /// radius each way, so that a wide brush evens out wide bumps.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn smooth(&mut self, b: &Brush) -> Result<()> {
        if !self.editing {
            return Err("begin_edit() before editing".to_owned());
        }

        let x0 = ((b.cx - b.radius).floor() as i64).clamp(0, i64::from(self.w) - 1) as u32;
        let x1 = ((b.cx + b.radius).ceil() as i64).clamp(0, i64::from(self.w) - 1) as u32;
        let y0 = ((b.cy - b.radius).floor() as i64).clamp(0, i64::from(self.h) - 1) as u32;
        let y1 = ((b.cy + b.radius).ceil() as i64).clamp(0, i64::from(self.h) - 1) as u32;
        let k = crate::smoothing::kernel_radius(b.radius);
        let w = self.w as usize;
        let avg = crate::smoothing::box_average((self.w, self.h), (x0, y0, x1, y1), k, 1, |x, y, o| {
            o[0] = f64::from(self.v[y as usize * w + x as usize]);
        });
        let ow = (x1 - x0 + 1) as usize;
        self.apply(b, |_, x, y, wgt, cur| {
            let (ox, oy) = (x as u32 - x0, y as u32 - y0);
            let a = avg[oy as usize * ow + ox as usize];
            cur + (a - cur) * wgt.min(1.0)
        })
    }

    /// Blends towards a level.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn flatten(&mut self, b: &Brush, target_metres: f64) -> Result<()> {
        let target = target_metres - self.base;
        self.apply(b, |_, _, _, w, cur| cur + (target - cur) * w.min(1.0))
    }

    /// Steps the ground into terraces `step` metres high (as World Machine's Terrace, under the brush): each sample goes towards its
    /// height on a staircase whose treads are at whole steps and whose risers are halfway between them, blended by the brush's weight as
    /// `flatten` is, so no sample moves more than half a step (the ground around the brush is not dug into). `sharpness` 1 gives flat treads
    /// and upright risers (the nearest tread); lower, each riser takes that much more of a step (a smoothstep), 0 a gentle wave.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn terrace(&mut self, b: &Brush, step: f64, sharpness: f64) -> Result<()> {
        if step <= 0.0 {
            return Ok(());
        }

        let base = self.base;
        self.apply(b, |_, _, _, w, cur| {
            let target = terrace_height(base + cur, step, sharpness) - base;
            cur + (target - cur) * w.min(1.0)
        })
    }

    /// Pinches the ground towards the line through the brush's centre along `dir` (pixels, any length; `None`: no line, nothing is pulled),
    /// as a sculpting Pinch brush does: each sample takes the height from `amount` x its weight further from the line (from the samples
    /// as they were before the dab), so what is under the line (a ridge, a gully) narrows and its sides steepen; a negative `amount`
    /// spreads it instead. `lift` (field units) is added along the line, at the weight times how near the line the sample is: a ridge
    /// (positive) or a gully (negative) creased in.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn pinch(&mut self, b: &Brush, dir: Option<(f64, f64)>, amount: f64, lift: f64) -> Result<()> {
        let w = self.w as usize;
        let row = |y: u32, x0: u32, out: &mut [f32]| {
            let from = y as usize * w + x0 as usize;
            out.copy_from_slice(&self.v[from..from + out.len()]);
        };
        let Some(pull) = PinchPull::new((self.w, self.h), b, b.radius, dir, amount, lift, row) else { return Ok(()) };
        self.apply(b, |_, x, y, w, cur| pull.height(x, y, w, cur))
    }

    /// Flattens to the height at the brush centre.
    ///
    /// # Errors
    ///
    /// No edit is open.
    pub fn set_level_under(&mut self, b: &Brush) -> Result<()> {
        let cx = b.cx.clamp(0.0, f64::from(self.w - 1)) as u32;
        let cy = b.cy.clamp(0.0, f64::from(self.h - 1)) as u32;
        self.flatten(b, self.metres(cx, cy))
    }

    /// A strip between two points, from `m0` to `m1` metres, with a linear edge falloff.
    ///
    /// # Errors
    ///
    /// No edit is open.
    #[allow(clippy::too_many_arguments, reason = "the C++ signature: a segment, its width and two heights")]
    pub fn ramp(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, width: f64, m0: f64, m1: f64) -> Result<()> {
        if !self.editing {
            return Err("begin_edit() before editing".to_owned());
        }

        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        if len2 <= 0.0 {
            return Ok(());
        }

        let xa = ((x0.min(x1) - width).floor() as i32).max(0);
        let xb = ((x0.max(x1) + width).ceil() as i32).min(self.w as i32 - 1);
        let ya = ((y0.min(y1) - width).floor() as i32).max(0);
        let yb = ((y0.max(y1) + width).ceil() as i32).min(self.h as i32 - 1);
        for y in ya..=yb {
            for x in xa..=xb {
                let (fx, fy) = (f64::from(x), f64::from(y));
                let t = ((fx - x0) * dx + (fy - y0) * dy) / len2;
                if !(0.0..=1.0).contains(&t) {
                    continue;
                }

                let (px, py) = (x0 + t * dx, y0 + t * dy);
                let d = (fx - px).hypot(fy - py);
                if d > width {
                    continue;
                }

                let (target, k) = (m0 + (m1 - m0) * t - self.base, 1.0 - d / width);
                let i = y as usize * self.w as usize + x as usize;
                let cur = self.v[i];
                let after = (f64::from(cur) + (target - f64::from(cur)) * k) as f32;
                if after != cur {
                    self.v[i] = after;
                    self.touch(x as u32, y as u32);
                }
            }
        }

        Ok(())
    }

    /// Marks the start of an operation for undo.
    ///
    /// # Errors
    ///
    /// An edit is already open.
    pub fn begin_edit(&mut self) -> Result<()> {
        if self.editing {
            return Err("edit already open".to_owned());
        }

        self.editing = true;
        self.touched = false;
        self.snapshot = self.v.clone();
        Ok(())
    }

    /// Stores the touched rectangle of the open operation.
    pub fn end_edit(&mut self) {
        if !self.editing {
            return;
        }

        self.editing = false;
        if !self.touched {
            return;
        }

        let mut r = Record { x0: self.tx0, y0: self.ty0, x1: self.tx1, y1: self.ty1, ..Default::default() };
        for y in self.ty0..self.ty1 {
            for x in self.tx0..self.tx1 {
                let i = y as usize * self.w as usize + x as usize;
                r.before.push(self.snapshot[i]);
                r.after.push(self.v[i]);
            }
        }

        self.serial += 1;
        r.serial = self.serial;
        self.undo.push(r);
        self.redo.clear();
        self.snapshot.clear();
    }

    fn put(&mut self, r: &Record, values: &[f32]) {
        self.changed((r.x0, r.y0, r.x1, r.y1));
        let mut it = values.iter();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                self.v[y as usize * self.w as usize + x as usize] = *it.next().expect("a value per touched sample");
            }
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(r) = self.undo.pop() else { return false };
        self.put(&r, &r.before);
        self.redo.push(r);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(r) = self.redo.pop() else { return false };
        self.put(&r, &r.after);
        self.undo.push(r);
        true
    }

    pub fn is_editing(&self) -> bool {
        self.editing
    }

    /// The samples the open edit changed so far (x0, y0, x1, y1; ends excluded); `None` when it changed none or none is open.
    #[must_use]
    pub fn touched_rect(&self) -> Option<(u32, u32, u32, u32)> {
        (self.editing && self.touched).then_some((self.tx0, self.ty0, self.tx1, self.ty1))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn edit_depth(&self) -> usize {
        self.undo.len()
    }

    /// The 16-bit samples in the field's range.
    pub fn samples(&self) -> Vec<u16> {
        self.quantized(self.min, self.scale)
    }
}

/// Four octaves of value noise at (x, y) (one lattice cell a unit at the first octave), -1 .. 1, the octaves halving in weight.
pub fn fractal_noise(x: f64, y: f64) -> f64 {
    fn hash(i: i64, j: i64) -> f64 {
        let mut h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (j as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        h ^= h >> 31;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 29;
        (h >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    }

    fn value(x: f64, y: f64) -> f64 {
        let (i, j) = (x.floor() as i64, y.floor() as i64);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let s = |t: f64| t * t * (3.0 - 2.0 * t);
        let (sx, sy) = (s(fx), s(fy));
        let a = hash(i, j) + (hash(i + 1, j) - hash(i, j)) * sx;
        let b = hash(i, j + 1) + (hash(i + 1, j + 1) - hash(i, j + 1)) * sx;
        a + (b - a) * sy
    }

    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    for octave in 0..4 {
        // Each octave shifted, so that the lattices do not line up.
        let shift = f64::from(octave) * 17.31;
        sum += amp * value(x * freq + shift, y * freq - shift);
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }

    sum / norm
}

/// A height as a 16-bit sample of the range (min_height, scale): rounded to nearest, clamped.
pub(crate) fn quantize(m: f64, min_height: f64, scale: f64) -> u16 {
    let r = (m - min_height) / scale * 65535.0;
    r.clamp(0.0, 65535.0).round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_three_kingdoms_normal_leans_away_from_the_slope() {
        assert_eq!(three_kingdoms_normal(|_, _| 5.0, 2.0), [127, 127]);
        // a metre up a pixel, at a strength of 1: 45 degrees
        assert_eq!(three_kingdoms_normal(|x, _| x as f32, 1.0), [127, 37]);
        assert_eq!(three_kingdoms_normal(|_, y| -y as f32, 1.0), [217, 127]);
    }

    #[test]
    fn the_pinch_brush_narrows_a_ridge_under_its_line_and_creases_it() {
        // A rounded ridge along y at x 20 (a bell 8 samples wide each side), 41 x 41.
        let ridge = |x: u32| {
            let d = (f64::from(x) - 20.0) / 8.0;
            if d.abs() < 1.0 { 4.0 * (0.5 + 0.5 * (d * std::f64::consts::PI).cos()) } else { 0.0 }
        };
        let field = || {
            let mut f = HeightField::flat(41, 41, 0.0);
            f.begin_edit().unwrap();
            for y in 0..41 {
                for x in 0..41 {
                    f.set_metres(x, y, ridge(x)).unwrap();
                }
            }

            f
        };

        let b = Brush { cx: 20.0, cy: 20.0, radius: 15.0, strength: 1.0, falloff: 0.0, ..Default::default() };
        let along = Some((0.0, 1.0));
        let mut f = field();
        f.pinch(&b, along, 0.4, 0.0).unwrap();
        assert!((f.metres(20, 20) - 4.0).abs() < 1e-6, "the crest stays");
        assert!(f.metres(24, 20) < ridge(24) - 0.3, "its side is nearer the line: lower ({} against {})", f.metres(24, 20), ridge(24));
        assert!((0..41).all(|x| f.metres(x, 20) <= 4.0 + 1e-6 && f.metres(x, 20) >= -1e-6), "no new heights");

        // Spreading widens it; a crease raises the line itself; no line, no pull.
        let mut g = field();
        g.pinch(&b, along, -0.4, 0.0).unwrap();
        assert!(g.metres(24, 20) > ridge(24) + 0.1);
        let mut h = field();
        h.pinch(&b, along, 0.0, 1.0).unwrap();
        assert!((h.metres(20, 20) - 5.0).abs() < 1e-6 && (h.metres(30, 20) - (ridge(30) + 1.0 / 3.0)).abs() < 1e-6);
        // Dabs compound: a stroke's worth of gentle ones narrows it step by step, the crest kept.
        let mut s = field();
        for _ in 0..4 {
            for y in (0..41).step_by(2) {
                s.pinch(&Brush { cy: f64::from(y), ..b.clone() }, along, 0.01, 0.0).unwrap();
            }
        }

        assert!((s.metres(20, 20) - 4.0).abs() < 1e-6);
        let (now, was) = (s.metres(23, 20), ridge(23));
        assert!(now < was - 0.2 && now > 0.5, "narrower, not gone: {now} against {was}");

        let mut n = field();
        n.pinch(&b, None, 0.4, 0.0).unwrap();
        assert!((0..41).all(|x| (n.metres(x, 20) - ridge(x)).abs() < 1e-6));
    }

    #[test]
    fn the_terrace_brush_steps_a_slope_into_treads_a_step_apart() {
        // A slope from 0 to 20 m along x, 41 samples.
        let mut f = HeightField::flat(41, 3, 0.0);
        f.begin_edit().unwrap();
        for x in 0..41 {
            for y in 0..3 {
                f.set_metres(x, y, f64::from(x) * 0.5).unwrap();
            }
        }

        let b = Brush { cx: 20.0, cy: 1.0, radius: 100.0, strength: 1.0, falloff: 0.0, ..Default::default() };
        f.terrace(&b, 5.0, 1.0).unwrap();
        let row: Vec<f64> = (0..41).map(|x| f.metres(x, 1)).collect();
        // (A sample halfway between two treads is on the riser: left out.)
        for (x, h) in row.iter().enumerate().filter(|(x, _)| (*x as f64 * 0.5) % 5.0 != 2.5) {
            let expected = (x as f64 * 0.5 / 5.0).round() * 5.0;
            assert!((h - expected).abs() < 1e-3, "x {x}: {h} against {expected}");
        }

        // Softer: the risers are slopes, the treads still flat, the heights still between the steps.
        let mut g = HeightField::flat(41, 3, 0.0);
        g.begin_edit().unwrap();
        for x in 0..41 {
            g.set_metres(x, 1, f64::from(x) * 0.5).unwrap();
        }

        g.terrace(&b, 5.0, 0.5).unwrap();
        assert!((g.metres(2, 1) - 0.0).abs() < 1e-3, "a tread is flat");
        assert!((g.metres(5, 1) - 2.5).abs() < 1e-3, "a riser's middle is halfway between the treads");
        let near = g.metres(6, 1);
        assert!(near > 2.5 && near < 5.0, "a riser climbs: {near}");
        assert!((0..40).all(|x| g.metres(x + 1, 1) >= g.metres(x, 1) - 1e-6), "never down the slope");

        // Half the weight goes half the way; nothing moves more than half a step.
        let mut h = HeightField::flat(41, 3, 0.0);
        h.begin_edit().unwrap();
        h.set_metres(9, 1, 4.5).unwrap();
        h.terrace(&Brush { strength: 0.5, ..b.clone() }, 5.0, 1.0).unwrap();
        assert!((h.metres(9, 1) - 4.75).abs() < 1e-3);
        assert!(row.iter().enumerate().all(|(x, h)| (h - x as f64 * 0.5).abs() <= 2.5 + 1e-6));
    }

    #[test]
    fn a_height_map_shorter_than_its_size_is_an_error() {
        let png =
            |pixels: usize| PngFile { width: 4, height: 4, bit_depth: 16, color_type: 0, pixels: vec![0; pixels], ..Default::default() };
        assert!(HeightField::from_png(&png(31), 0.0, 1.0).is_err());
        let f = HeightField::from_png(&png(32), 0.0, 1.0).unwrap();
        assert_eq!((f.width(), f.height(), f.metres(3, 3)), (4, 4, 0.0));
    }

    /// A 16-bit grey PNG through the kit encoder, read back as a height field, then truncated, its IHDR's width and height set to hostile
    /// values, and mutated by a seeded xorshift: every input is an error or a field whose samples are all there, never a panic.
    #[test]
    fn a_malformed_height_map_png_is_an_error_not_a_panic() {
        let mut png = PngFile { width: 6, height: 5, bit_depth: 16, color_type: 0, idat_chunk_size: 24, ..Default::default() };
        png.pixels = (0..6 * 5 * 2).map(|i| (i * 53 % 256) as u8).collect();
        let valid = png.encode().unwrap();
        let read = |b: &[u8]| {
            let Ok(p) = PngFile::parse(b) else { return };
            let Ok(f) = HeightField::from_png(&p, -10.0, 100.0) else { return };
            assert_eq!(f.samples().len(), f.width() as usize * f.height() as usize);
            if f.width() > 0 && f.height() > 0 {
                assert!(f.metres(f.width() - 1, f.height() - 1).is_finite());
            }
        };

        let f = HeightField::from_png(&PngFile::parse(&valid).unwrap(), -10.0, 100.0).unwrap();
        assert_eq!((f.width(), f.height(), f.raw(5, 4)), (6, 5, u16::from_be_bytes([png.pixels[58], png.pixels[59]])));
        for n in 0..valid.len() {
            read(&valid[..n]);
        }

        // The IHDR's width at 16, its height at 20 (big endian).
        for at in [16, 20] {
            for v in [0, 1, 0xFFFF, 0x8000_0000, u32::MAX] {
                let mut b = valid.clone();
                b[at..at + 4].copy_from_slice(&u32::to_be_bytes(v));
                read(&b);
            }
        }

        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize
        };
        for _ in 0..3000 {
            let mut b = valid.clone();
            for _ in 0..1 + next() % 4 {
                let at = next() % b.len();
                match next() % 3 {
                    0 => b[at] ^= 1 << (next() % 8),
                    1 => b[at] = next() as u8,
                    _ => b.truncate(at.max(1)),
                }
            }

            read(&b);
        }
    }

    #[test]
    fn a_height_map_png_struct_of_hostile_size_is_an_error() {
        let png = |width: u32, height: u32, pixels: usize| PngFile {
            width,
            height,
            bit_depth: 16,
            color_type: 0,
            pixels: vec![0; pixels],
            ..Default::default()
        };
        assert!(HeightField::from_png(&png(u32::MAX, u32::MAX, 0), 0.0, 1.0).is_err());
        assert!(HeightField::from_png(&png(u32::MAX, 2, 64), 0.0, 1.0).is_err());
        assert!(HeightField::from_png(&png(0x8000_0000, 0x8000_0000, 0), 0.0, 1.0).is_err());
        assert!(HeightField::from_png(&png(4, 4, 32), 0.0, 1.0).is_ok());
        let mut eight_bit = png(4, 4, 32);
        eight_bit.bit_depth = 8;
        assert!(HeightField::from_png(&eight_bit, 0.0, 1.0).is_err());
    }

    /// 3,062,868,337 x 3,011,351,133 is 2^63 + 13 samples, whose byte count (`n * 2`) wraps to 26: a `PngFile` built by hand (`PngFile::parse`
    /// never gives one, its pixels are always the full size) passes the size check with 26 bytes, and `metres` then indexes past the samples.
    #[test]
    fn a_height_map_whose_byte_count_wraps_is_an_error() {
        let png = PngFile {
            width: 3_062_868_337,
            height: 3_011_351_133,
            bit_depth: 16,
            color_type: 0,
            pixels: vec![0; 26],
            ..Default::default()
        };
        assert!(HeightField::from_png(&png, 0.0, 1.0).is_err());
    }

    #[test]
    fn the_noise_is_bounded_repeatable_and_not_flat() {
        let samples = (0..4000).map(|i| fractal_noise(f64::from(i % 63) * 0.37, f64::from(i / 63) * 0.41)).collect::<Vec<_>>();
        assert!(samples.iter().all(|v| (-1.0..=1.0).contains(v)));
        assert_eq!(fractal_noise(3.3, -7.1), fractal_noise(3.3, -7.1));
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        let spread = samples.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / samples.len() as f64;
        assert!(mean.abs() < 0.1 && spread.sqrt() > 0.1, "mean {mean}, deviation {}", spread.sqrt());
    }

    #[test]
    fn a_noise_stroke_roughens_inside_the_brush_only() {
        let mut f = HeightField::flat(64, 64, 10.0);
        f.begin_edit().unwrap();
        f.noise(&Brush { cx: 32.0, cy: 32.0, radius: 12.0, strength: 1.0, falloff: 0.5, ..Default::default() }, 4.0, 4.0).unwrap();
        f.end_edit();
        let inside = (24..40).flat_map(|y| (24..40).map(move |x| (x, y))).map(|(x, y)| (f.metres(x, y) - 10.0).abs()).fold(0.0, f64::max);
        assert!(inside > 0.5, "inside {inside}");
        assert_eq!(f.metres(2, 2), 10.0);
        assert!(f.undo() && f.metres(32, 32) == 10.0);
    }
}
