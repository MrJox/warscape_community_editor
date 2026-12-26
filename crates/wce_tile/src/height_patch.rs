//! Height patches (docs/plans/tile_generator.md, P1): a hill, a plateau, a ridge, an escarpment or a basin over a closed outline, as a
//! `WceHeightPatch` element holds them; its heights go in a height layer it owns (`height_patch#<id>`), made again when it changes.
//! Pure: x and z are the tile's metres from its corner (TEd's frame, as the editor shows them), a patch's height in those metres too;
//! [`HeightPatch::raster`] writes them in the height map's units (the game's: times the tile's `unit_scale`).
//!
//! Every shape is read from how far a place is inside the outline:
//! - a **dome** and a **ridge** by that distance over the deepest one (an elongated outline makes a ridge along its middle; a ridge has
//!   a sharper crest);
//! - a **plateau** by that distance over the side's width (`rim_width`): sides that rise to a flat top;
//! - an **escarpment** as a plateau whose sides facing `facing` keep that width (the steep face) and the others are six times wider
//!   (the gentle back);
//! - a **basin** as a plateau going down.
//!
//! The sides' profile (`rim`) is smooth, steep (straight, the slope the height over the width) or terraced. `roughness` pulls the base
//! inwards here and there and ruffles the top, by the seed: the base never leaves the outline, so the outline is the patch's base
//! (where its foot meets the ground) for what goes round or on it (a wood starting at a hill's foot).

use crate::tile_gen::Grid;

/// The owner of a patch's height layer starts with this: `height_patch#<id>[@<variation>]#<signature>`.
pub const OWNER: &str = "height_patch#";
use crate::tile_gen::noise::fbm;

/// A patch's shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shape {
    #[default]
    Dome,
    Plateau,
    Ridge,
    Escarpment,
    Basin,
}

impl Shape {
    pub const ALL: [Self; 5] = [Self::Dome, Self::Plateau, Self::Ridge, Self::Escarpment, Self::Basin];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Dome => "dome",
            Self::Plateau => "plateau",
            Self::Ridge => "ridge",
            Self::Escarpment => "escarpment",
            Self::Basin => "basin",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// How a patch's sides fall.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rim {
    #[default]
    Smooth,
    Steep,
    Terraced,
}

impl Rim {
    pub const ALL: [Self; 3] = [Self::Smooth, Self::Steep, Self::Terraced];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Steep => "steep",
            Self::Terraced => "terraced",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The side's height (0 to 1) at a share of its width (0 at the foot, 1 at the shoulder).
    #[must_use]
    pub fn profile(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
        match self {
            Self::Smooth => smooth(t),
            Self::Steep => t,
            Self::Terraced => {
                // Three steps, each a steep rise and a level.
                let k = t * TERRACES;
                let step = k.floor().min(TERRACES - 1.0);
                let rise = ((k - step) / 0.45).clamp(0.0, 1.0);
                (step + smooth(rise)) / TERRACES
            }
        }
    }
}

const TERRACES: f64 = 3.0;

/// A patch's settings (a `WceHeightPatch`'s attributes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub shape: Shape,

    /// How high it rises (a basin: how deep it goes), metres.
    pub height: f64,
    pub rim: Rim,

    /// How wide its sides are, metres (a plateau's, an escarpment's face, a basin's).
    pub rim_width: f64,

    /// Which way an escarpment's face looks (degrees, 0 along +x, 90 along +z).
    pub facing: f64,

    /// How rough its base and top are (0 to 1).
    pub roughness: f64,
    pub seed: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { shape: Shape::Dome, height: 10.0, rim: Rim::Smooth, rim_width: 30.0, facing: 0.0, roughness: 0.3, seed: 0 }
    }
}

impl Settings {
    /// A `WceHeightPatch`'s settings from its attributes (`get`), the defaults for those it lacks or that do not read.
    #[must_use]
    pub fn from_attributes(get: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::default();
        let num = |a: &str, v: f64| get(a).and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(v);
        Self {
            shape: get("patch_shape").and_then(|s| Shape::named(&s)).unwrap_or(d.shape),
            height: num("patch_height", d.height),
            rim: get("patch_rim").and_then(|s| Rim::named(&s)).unwrap_or(d.rim),
            rim_width: num("patch_rim_width", d.rim_width).max(0.1),
            facing: num("patch_facing", d.facing),
            roughness: num("patch_roughness", d.roughness).clamp(0.0, 1.0),
            seed: get("patch_seed").and_then(|s| s.trim().parse().ok()).unwrap_or(d.seed),
        }
    }

    /// The attributes a `WceHeightPatch` holds them in.
    #[must_use]
    pub fn attributes(&self) -> Vec<(&'static str, String)> {
        let n = |v: f64| crate::ted_scene::format_number(v);
        vec![
            ("patch_shape", self.shape.name().to_owned()),
            ("patch_height", n(self.height)),
            ("patch_rim", self.rim.name().to_owned()),
            ("patch_rim_width", n(self.rim_width)),
            ("patch_facing", n(self.facing)),
            ("patch_roughness", n(self.roughness)),
            ("patch_seed", self.seed.to_string()),
        ]
    }
}

/// A patch: its outline (closed: the last point is not the first again) and settings.
#[derive(Clone, Debug, PartialEq)]
pub struct HeightPatch {
    pub outline: Vec<[f64; 2]>,
    pub settings: Settings,
}

/// How much an escarpment's back is wider than its face.
const BACK_WIDTH: f64 = 6.0;

/// How far the roughness pulls the base in at most, as a share of the side's width (a dome's: of its depth).
const BASE_PULL: f64 = 0.5;

/// How much the roughness ruffles the top, as a share of the height.
const TOP_RUFFLE: f64 = 0.12;

impl HeightPatch {
    /// The outline's box (x0, z0, x1, z1), None without three points.
    #[must_use]
    pub fn bounds(&self) -> Option<[f64; 4]> {
        (self.outline.len() >= 3).then(|| {
            self.outline
                .iter()
                .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
        })
    }

    /// The deepest place's distance inside the outline (metres), on a grid over its box.
    #[must_use]
    pub fn depth(&self) -> f64 {
        let Some(b) = self.bounds() else { return 0.0 };
        const N: usize = 48;
        let mut best = 0.0f64;
        for j in 0..=N {
            for i in 0..=N {
                let p = [b[0] + (b[2] - b[0]) * i as f64 / N as f64, b[1] + (b[3] - b[1]) * j as f64 / N as f64];
                best = best.max(inside_distance(p, &self.outline, &|_| 1.0));
            }
        }

        best
    }

    /// The patch's height at a place (0 outside its outline), `depth` its [`Self::depth`] (worked out once for many places).
    #[must_use]
    pub fn height_at(&self, p: [f64; 2], depth: f64) -> f64 {
        let s = &self.settings;
        if self.outline.len() < 3 || s.height == 0.0 {
            return 0.0;
        }

        let facing = [s.facing.to_radians().cos(), s.facing.to_radians().sin()];
        let width = |outward: [f64; 2]| match s.shape {
            Shape::Escarpment => {
                let along = (outward[0] * facing[0] + outward[1] * facing[1]).max(0.0);
                s.rim_width * (BACK_WIDTH + (1.0 - BACK_WIDTH) * along)
            }
            _ => s.rim_width,
        };

        // How far in, in sides' widths (a dome and a ridge: in the deepest distance), the base pulled in by the roughness.
        let (d, scale) = match s.shape {
            Shape::Dome | Shape::Ridge => (inside_distance(p, &self.outline, &|_| 1.0), depth.max(1e-6)),
            _ => (inside_distance(p, &self.outline, &|n| width(n).max(1e-6)), 1.0),
        };
        if d <= 0.0 {
            return 0.0;
        }

        let rough = s.roughness.clamp(0.0, 1.0);
        let pull = rough * BASE_PULL * (fbm(s.seed ^ BASE_SALT, p[0], p[1], 60.0) * 0.5 + 0.5);
        let t = match s.shape {
            Shape::Dome | Shape::Ridge => (d / scale - pull).max(0.0) / (1.0 - pull).max(1e-6),
            _ => d - pull,
        };
        if t <= 0.0 {
            return 0.0;
        }

        let up = match s.shape {
            Shape::Dome => {
                let r = s.rim.profile(t);
                // A rounded top: level at the deepest place.
                if s.rim == Rim::Smooth { 1.0 - (1.0 - t).powi(2) } else { r }
            }
            Shape::Ridge => {
                let r = s.rim.profile(t);
                // A soft foot and a crest that keeps its edge (still rising at the top).
                if s.rim == Rim::Smooth { t * t * (2.2 - 1.2 * t) } else { r }
            }
            _ => s.rim.profile(t),
        };
        let top = 1.0 + rough * TOP_RUFFLE * fbm(s.seed ^ TOP_SALT, p[0], p[1], 40.0) * up;
        let h = s.height * up * top;
        if s.shape == Shape::Basin { -h } else { h }
    }

    /// The patch's heights on a height map's pixels: (x, y, height map units) for each pixel it raises or lowers.
    #[must_use]
    pub fn raster(&self, grid: &Grid) -> Vec<(u32, u32, f32)> {
        let Some(b) = self.bounds() else { return vec![] };
        let depth = self.depth();
        let px = |v: f64, m: f64| ((v + grid.border) / m).floor();
        let (x0, x1) = (px(b[0], grid.mpp.0).max(0.0) as u32, (px(b[2], grid.mpp.0) + 1.0).min(f64::from(grid.w) - 1.0).max(0.0) as u32);
        let (y0, y1) = (px(b[1], grid.mpp.1).max(0.0) as u32, (px(b[3], grid.mpp.1) + 1.0).min(f64::from(grid.h) - 1.0).max(0.0) as u32);
        let mut out = vec![];
        for y in y0..=y1 {
            for x in x0..=x1 {
                let h = self.height_at(grid.place(x, y), depth) * grid.unit_scale;
                if h != 0.0 {
                    out.push((x, y, h as f32));
                }
            }
        }

        out
    }
}

const BASE_SALT: u64 = 0xba5e_0000_0000_0021;
const TOP_SALT: u64 = 0x7009_0000_0000_0022;

/// How far a place is inside a closed outline (0 or less outside), each edge's distance divided by `width` of its outward normal.
#[must_use]
pub fn inside_distance(p: [f64; 2], outline: &[[f64; 2]], width: &dyn Fn([f64; 2]) -> f64) -> f64 {
    let n = outline.len();
    if n < 3 {
        return 0.0;
    }

    // The winding's sign: outward normals point away from the inside whatever way the outline runs.
    let area2 = (0..n).map(|i| outline[i][0] * outline[(i + 1) % n][1] - outline[(i + 1) % n][0] * outline[i][1]).sum::<f64>();
    let turn = if area2 >= 0.0 { 1.0 } else { -1.0 };
    let mut inside = false;
    let mut best = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (outline[i], outline[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }

        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dz * dz;
        if l2 <= 0.0 {
            continue;
        }

        let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0);
        let d = (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dz);
        let l = l2.sqrt();
        let outward = [turn * dz / l, -turn * dx / l];
        best = best.min(d / width(outward));
    }

    if inside { best } else { 0.0 }
}

/// A noisy ellipse's outline round a centre (`radii` along its turned axes, `turn` in degrees), its radius swelling and shrinking by a
/// noise of the seed by up to `wobble` of itself; `points` points.
#[must_use]
pub fn ellipse_outline(centre: [f64; 2], radii: [f64; 2], turn: f64, wobble: f64, points: usize, seed: u64) -> Vec<[f64; 2]> {
    let (c, s) = (turn.to_radians().cos(), turn.to_radians().sin());
    (0..points)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / points as f64;
            let (ca, sa) = (a.cos(), a.sin());
            let r = 1.0 + wobble * fbm(seed ^ OUTLINE_SALT, ca * 100.0, sa * 100.0, 70.0);
            let (u, v) = (ca * radii[0] * r, sa * radii[1] * r);
            [centre[0] + u * c - v * s, centre[1] + u * s + v * c]
        })
        .collect()
}

const OUTLINE_SALT: u64 = 0x0071_0000_0000_0023;

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]]
    }

    fn patch(shape: Shape, rim: Rim) -> HeightPatch {
        HeightPatch { outline: square(200.0), settings: Settings { shape, rim, roughness: 0.0, height: 20.0, ..Settings::default() } }
    }

    #[test]
    fn the_inside_distance_is_the_nearest_edges_whatever_way_the_outline_runs() {
        let mut sq = square(100.0);
        assert!((inside_distance([30.0, 50.0], &sq, &|_| 1.0) - 30.0).abs() < 1e-9);
        sq.reverse();
        assert!((inside_distance([30.0, 50.0], &sq, &|_| 1.0) - 30.0).abs() < 1e-9);
        assert_eq!(inside_distance([130.0, 50.0], &sq, &|_| 1.0), 0.0);
        // The edge facing -x (x = 0) counted twice as wide: the nearest is now another.
        let d = inside_distance([30.0, 50.0], &sq, &|n| if n[0] < -0.5 { 2.0 } else { 1.0 });
        assert!((d - 15.0).abs() < 1e-9, "{d}");
    }

    #[test]
    fn each_shape_rises_inside_its_outline_and_is_flat_outside() {
        for shape in Shape::ALL {
            for rim in Rim::ALL {
                let p = patch(shape, rim);
                let depth = p.depth();
                assert!((depth - 100.0).abs() < 3.0, "{depth}");
                assert_eq!(p.height_at([-5.0, 100.0], depth), 0.0);
                assert!(p.height_at([0.5, 100.0], depth).abs() < 1.0, "{shape:?} {rim:?}: at its foot");
                let mid = p.height_at([100.0, 100.0], depth);
                let want = if shape == Shape::Basin { -20.0 } else { 20.0 };
                if shape == Shape::Escarpment {
                    // Its gentle back (six sides wide) still rising in the middle.
                    assert!(mid > 5.0 && mid < 20.0, "{shape:?} {rim:?}: {mid}");
                } else {
                    assert!((mid - want).abs() < 0.5, "{shape:?} {rim:?}: {mid}");
                }
            }
        }
    }

    #[test]
    fn a_plateau_is_level_past_its_sides_and_an_escarpment_steep_only_on_its_face() {
        let p = patch(Shape::Plateau, Rim::Steep);
        let depth = p.depth();
        assert!((p.height_at([40.0, 100.0], depth) - 20.0).abs() < 1e-6, "level past its 30 m sides");
        assert!((p.height_at([15.0, 100.0], depth) - 10.0).abs() < 1e-6, "halfway up its straight side");

        // Facing -x: steep from x = 0, gentle from the other edges.
        let mut e = patch(Shape::Escarpment, Rim::Steep);
        e.settings.facing = 180.0;
        let depth = e.depth();
        let face = e.height_at([15.0, 100.0], depth);
        let back = e.height_at([185.0, 100.0], depth);
        assert!(face > 3.0 * back, "{face} against {back}");
    }

    #[test]
    fn roughness_keeps_the_base_inside_the_outline_and_changes_with_the_seed() {
        let mut p = patch(Shape::Dome, Rim::Smooth);
        p.settings.roughness = 1.0;
        let depth = p.depth();
        assert_eq!(p.height_at([-1.0, 50.0], depth), 0.0);
        let mut q = p.clone();
        q.settings.seed = 5;
        assert_ne!(p.height_at([60.0, 70.0], depth), q.height_at([60.0, 70.0], depth));

        let o = ellipse_outline([100.0, 100.0], [60.0, 20.0], 90.0, 0.0, 16, 1);
        assert!((o[0][0] - 100.0).abs() < 1e-9 && (o[0][1] - 160.0).abs() < 1e-9, "turned: {:?}", o[0]);
        let grid = Grid { w: 65, h: 65, mpp: (4.0, 4.0), border: 0.0, extent: (256.0, 256.0), unit_scale: 2.0 };
        let raster = patch(Shape::Dome, Rim::Smooth).raster(&grid);
        assert!(raster.iter().all(|&(x, y, _)| x <= 50 && y <= 50) && raster.len() > 1500);
    }
}
