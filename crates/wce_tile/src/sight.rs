//! Line of sight from the tile's sight points (`new_instances::SIGHT_POINT`, docs/tools/tile/sight_and_battle_checks.md, "Sight points"):
//! what an eye at a point sees of the tile, as a grid of cells over it, each seen whole (a man standing there, from his shins to his head),
//! partly (his head only) or not at all.
//!
//! What hides: the ground and the buildings as one solid surface (the terrain under the highest point of a building's top in each cell),
//! and the trees as foliage, a column over each tree's footprint from its foot to its top that a ray passes through
//! [`FOLIAGE_OPAQUE_M`] metres of before it is stopped. Geometry only: the game's own spotting rules (how a unit sees, hides in a forest,
//! what its stance changes) are not researched; this is what an eye there could see. The ground only, the tile's: nothing past its edges.

use rayon::prelude::*;

/// How many metres of foliage a ray goes through before it is stopped: about two trees' crowns, so that a lone tree hides little and a wood
/// hides what is in it. An assumption (not the game's rule).
pub const FOLIAGE_OPAQUE_M: f32 = 8.0;

/// The lower of the two points of a standing man a target cell is looked at: his shins (the higher is the target height, his head).
pub const LOW_M: f32 = 0.3;

/// How far from the eye a ray starts (the ground under the observer's feet does not hide him from himself).
const START_M: f32 = 0.5;

/// What the observer sees of a cell.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seen {
    /// Out of range, or off the tile.
    Out = 0,
    Hidden = 1,

    /// A man standing there shows his head only.
    Partly = 2,
    Whole = 3,
}

impl Seen {
    #[must_use]
    pub fn of(v: u8) -> Self {
        match v {
            1 => Self::Hidden,
            2 => Self::Partly,
            3 => Self::Whole,
            _ => Self::Out,
        }
    }
}

/// The cells over the tile (metres, the tile's frame): the ground, the solid surface (the ground and the buildings on it) and the foliage
/// columns. Cell (i, j) is centred at (x0 + (i + 0.5) cell, z0 + (j + 0.5) cell); rows along +z.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub x0: f32,
    pub z0: f32,
    pub cell: f32,
    pub nx: usize,
    pub nz: usize,
    pub ground: Vec<f32>,
    pub solid: Vec<f32>,

    /// The foliage over each cell, from `crown_lo` to `crown_hi` (none: `lo` > `hi`).
    pub crown_lo: Vec<f32>,
    pub crown_hi: Vec<f32>,

    /// The metres one of the grid's units is (1: the grid is in metres; a battle tile's scene: 2, its units being half the game's
    /// metres): the fixed lengths here (a man's eye and height, the foliage that stops a ray) are metres, divided by it.
    pub metres: f32,
}

impl Grid {
    /// A grid over the rectangle from (x0, z0), `nx` x `nz` cells of `cell` metres, the ground at each cell's centre from `ground`.
    pub fn new(x0: f32, z0: f32, cell: f32, nx: usize, nz: usize, ground: &dyn Fn(f32, f32) -> f32) -> Self {
        let ground = (0..nz)
            .flat_map(|j| (0..nx).map(move |i| (i, j)))
            .map(|(i, j)| ground(x0 + (i as f32 + 0.5) * cell, z0 + (j as f32 + 0.5) * cell))
            .collect::<Vec<_>>();
        let n = nx * nz;
        Self {
            x0,
            z0,
            cell,
            nx,
            nz,
            solid: ground.clone(),
            ground,
            crown_lo: vec![f32::INFINITY; n],
            crown_hi: vec![f32::NEG_INFINITY; n],
            metres: 1.0,
        }
    }

    /// The grid with `metres` metres to one of its units (see [`Self::metres`]).
    #[must_use]
    pub fn with_metres(mut self, metres: f32) -> Self {
        self.metres = metres.max(1e-6);
        self
    }

    /// A length in metres in the grid's units.
    pub fn units(&self, metres: f32) -> f32 {
        metres / self.metres
    }

    /// The cell size for a tile of `extent` metres: about `cells` a side, never finer than a metre.
    #[must_use]
    pub fn cell_for(extent: (f64, f64), cells: usize) -> f32 {
        (extent.0.max(extent.1) as f32 / cells.max(1) as f32).max(1.0)
    }

    /// The centre of cell (i, j): (x, z).
    #[must_use]
    pub fn centre(&self, i: usize, j: usize) -> (f32, f32) {
        (self.x0 + (i as f32 + 0.5) * self.cell, self.z0 + (j as f32 + 0.5) * self.cell)
    }

    /// The centre of the cell numbered `c` (j * nx + i): (x, z).
    #[must_use]
    pub fn centre_of(&self, c: usize) -> (f32, f32) {
        self.centre(c % self.nx, c / self.nx)
    }

    /// The cell under (x, z), none off the grid.
    #[must_use]
    pub fn index(&self, x: f32, z: f32) -> Option<usize> {
        let (fi, fj) = ((x - self.x0) / self.cell, (z - self.z0) / self.cell);
        if fi < 0.0 || fj < 0.0 {
            return None;
        }

        let (i, j) = (fi as usize, fj as usize);
        (i < self.nx && j < self.nz).then_some(j * self.nx + i)
    }

    /// The cell under (x, z), the nearest one off the grid.
    fn clamped(&self, x: f32, z: f32) -> usize {
        let i = (((x - self.x0) / self.cell).max(0.0) as usize).min(self.nx - 1);
        let j = (((z - self.z0) / self.cell).max(0.0) as usize).min(self.nz - 1);
        j * self.nx + i
    }

    /// The ground's height at (x, z): the nearest cell's (off the grid, the nearest one's).
    #[must_use]
    pub fn ground_at(&self, x: f32, z: f32) -> f32 {
        if self.ground.is_empty() { 0.0 } else { self.ground[self.clamped(x, z)] }
    }

    /// A building's top point: the solid surface rises to it in its cell.
    pub fn raise(&mut self, x: f32, z: f32, y: f32) {
        if let Some(c) = self.index(x, z) {
            self.solid[c] = self.solid[c].max(y);
        }
    }

    /// A tree: foliage from `lo` to `hi` over the cells whose centres are within `radius` of (x, z).
    pub fn add_crown(&mut self, x: f32, z: f32, radius: f32, lo: f32, hi: f32) {
        if self.nx == 0 || self.nz == 0 || lo > hi || radius <= 0.0 {
            return;
        }

        let r = radius.max(self.cell * 0.5);
        let cell_of = |v: f32, o: f32, n: usize| (((v - o) / self.cell).floor().max(0.0) as usize).min(n - 1);
        let (i0, i1) = (cell_of(x - r, self.x0, self.nx), cell_of(x + r, self.x0, self.nx));
        let (j0, j1) = (cell_of(z - r, self.z0, self.nz), cell_of(z + r, self.z0, self.nz));
        for j in j0..=j1 {
            for i in i0..=i1 {
                let (cx, cz) = self.centre(i, j);
                if (cx - x).hypot(cz - z) > r {
                    continue;
                }

                let c = j * self.nx + i;
                self.crown_lo[c] = self.crown_lo[c].min(lo);
                self.crown_hi[c] = self.crown_hi[c].max(hi);
            }
        }
    }

    /// The solid surface's height at (x, z) (a man standing there stands on it), the nearest cell's off the grid.
    #[must_use]
    pub fn surface(&self, x: f32, z: f32) -> f32 {
        if self.solid.is_empty() { 0.0 } else { self.solid[self.clamped(x, z)] }
    }

    /// Whether nothing hides `to` from `from` (metres): the solid surface stays under the ray from [`START_M`] past `from` to most of a
    /// cell short of `to` (the target's own cell does not hide it), and it goes through less than [`FOLIAGE_OPAQUE_M`] of foliage.
    #[must_use]
    pub fn clear(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let rise = to[1] - from[1];
        self.march(from, to, |_, f| from[1] + rise * f)
    }

    /// Whether a path from `from` over the ground towards `to` clears the solid surface and goes through less than
    /// [`FOLIAGE_OPAQUE_M`] of foliage, from [`START_M`] out to most of a cell short of `to`: its height at `s` metres out (flat), the
    /// share `f` of the way, is `height(s, f)`.
    fn march(&self, from: [f32; 3], to: [f32; 3], height: impl Fn(f32, f32) -> f32) -> bool {
        let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
        let flat = dx.hypot(dz);
        let end = flat - self.cell * 0.75;
        let start = self.units(START_M);
        if end <= start {
            return true;
        }

        let step = self.cell;
        let opaque = self.units(FOLIAGE_OPAQUE_M);
        let mut foliage = 0.0;
        let mut s = start;
        while s < end {
            let f = s / flat;
            let (x, z, y) = (from[0] + dx * f, from[2] + dz * f, height(s, f));
            let c = self.clamped(x, z);
            if y < self.solid[c] {
                return false;
            }

            if y >= self.crown_lo[c] && y <= self.crown_hi[c] {
                foliage += step;
                if foliage >= opaque {
                    return false;
                }
            }

            s += step;
        }

        true
    }
}

/// A sight point: where it stands (x, z, metres), how high its eye is over the surface there, how tall the men it looks for are, and how
/// far it looks (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observer {
    pub x: f32,
    pub z: f32,
    pub eye: f32,
    pub target: f32,
    pub range: f32,
}

impl Observer {
    /// The eye, over the solid surface under the point (on a wall's walk, the wall's top).
    #[must_use]
    pub fn eye_at(&self, g: &Grid) -> [f32; 3] {
        [self.x, g.surface(self.x, self.z) + self.eye, self.z]
    }
}

/// How many cells in range an observer sees whole, partly and not at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub whole: usize,
    pub partly: usize,
    pub hidden: usize,
}

impl Counts {
    /// The cells of a view ([`Seen`] values) counted.
    #[must_use]
    pub fn of(seen: &[u8]) -> Self {
        let mut c = Self::default();
        for &v in seen {
            match Seen::of(v) {
                Seen::Whole => c.whole += 1,
                Seen::Partly => c.partly += 1,
                Seen::Hidden => c.hidden += 1,
                Seen::Out => {}
            }
        }

        c
    }

    #[must_use]
    pub fn total(&self) -> usize {
        self.whole + self.partly + self.hidden
    }

    /// A share of the cells in range, in percent.
    #[must_use]
    pub fn percent(&self, n: usize) -> f64 {
        if self.total() == 0 { 0.0 } else { 100.0 * n as f64 / self.total() as f64 }
    }
}

/// What `o` sees of each cell of `g` ([`Seen`] as bytes, the grid's order) and the counts. Rows in parallel.
#[must_use]
pub fn viewshed(g: &Grid, o: &Observer) -> (Vec<u8>, Counts) {
    let mut out = vec![Seen::Out as u8; g.nx * g.nz];
    if g.nx == 0 || g.nz == 0 {
        return (out, Counts::default());
    }

    let eye = o.eye_at(g);
    let range = o.range.max(0.0);
    out.par_chunks_mut(g.nx).enumerate().for_each(|(j, row)| {
        let cz = g.centre(0, j).1;
        if (cz - o.z).abs() > range {
            return;
        }

        for (i, v) in row.iter_mut().enumerate() {
            let cx = g.centre(i, j).0;
            if (cx - o.x).hypot(cz - o.z) > range {
                continue;
            }

            let base = g.solid[j * g.nx + i];
            *v = if !g.clear(eye, [cx, base + o.target, cz]) {
                Seen::Hidden
            } else if g.clear(eye, [cx, base + g.units(LOW_M), cz]) {
                Seen::Whole
            } else {
                Seen::Partly
            } as u8;
        }
    });

    let counts = Counts::of(&out);
    (out, counts)
}

/// The world's gravity (m/s²) for a projectile whose table gives none: the engine's `EMPIRECOMMON::PROJECTILE_GRAVITY_VECTOR` = (0, -9.8, 0)
/// (Attila's projectile records have no gravity field).
pub const GRAVITY: f32 = 9.8;

impl Projectile {
    /// The projectile in a grid's units (`metres` metres to one: [`Grid::metres`]): its ranges, speed and gravity divided by it, the
    /// same shots scaled (a parabola's heights and lengths scale with them).
    #[must_use]
    pub fn in_units(self, metres: f32) -> Self {
        let m = metres.max(1e-6);
        Self { range: self.range / m, min_range: self.min_range / m, velocity: self.velocity / m, gravity: self.gravity / m, ..self }
    }
}

/// Where a shot is aimed: this share of the target's height over his feet (his chest).
pub const AIM: f32 = 0.55;

/// What a unit shoots (its `projectiles` row): how far (metres, `effective_range` and `minimum_range`), how steep at most (radians,
/// `max_elevation`), how fast (m/s, `muzzle_velocity`) and the gravity it falls by (m/s², positive). A shot is a plain
/// parabola at the muzzle velocity (the game's trajectory preview, Linux `FIRST_PERSON_MANAGER::calculate_trajectory_path`:
/// `p0 + v t + g t² / 2`); ASSUMPTION: the flight itself has no air resistance either (`high_air_resistance` is not used); a shot
/// takes the low arc that lands on the target, and the high one too only with `high_arc` (a unit lobbing over what is in its way). How the engine picks its arc, and when it
/// refuses to fire, is not traced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projectile {
    pub range: f32,
    pub min_range: f32,
    pub max_elevation: f32,
    pub velocity: f32,
    pub gravity: f32,
    pub high_arc: bool,
}

impl Projectile {
    /// The gravity a shot falls by (never quite none: the arcs' sums divide by it).
    fn fall_gravity(&self) -> f32 {
        self.gravity.max(1e-3)
    }

    /// The elevations (as tangents) of the arcs from `from` that pass through `to`, the low one first (the high one only with
    /// [`Self::high_arc`]), those not steeper than [`Self::max_elevation`]. None when the speed can't carry it there.
    #[must_use]
    pub fn arcs(&self, from: [f32; 3], to: [f32; 3]) -> Vec<f32> {
        let (d, h) = ((to[0] - from[0]).hypot(to[2] - from[2]), to[1] - from[1]);
        let (v2, g) = (self.velocity * self.velocity, self.fall_gravity());
        if d < 1e-3 || self.velocity <= 0.0 {
            return vec![];
        }

        let disc = v2 * v2 - g * (g * d * d + 2.0 * h * v2);
        if disc < 0.0 {
            return vec![];
        }

        let max = self.max_elevation.tan();
        let root = disc.sqrt();
        let (low, high) = ((v2 - root) / (g * d), (v2 + root) / (g * d));
        let mut out = vec![];
        for t in if self.high_arc { vec![low, high] } else { vec![low] } {
            if t <= max + 1e-6 && out.last() != Some(&t) {
                out.push(t);
            }
        }

        out
    }
}

impl Grid {
    /// Whether the arc of elevation `tan` (its tangent) from `from` towards `to` clears the solid surface and goes through less than
    /// [`FOLIAGE_OPAQUE_M`] of foliage, up to most of a cell short of `to` (as [`Grid::clear`]).
    #[must_use]
    pub fn arc_clear(&self, from: [f32; 3], to: [f32; 3], tan: f32, p: &Projectile) -> bool {
        let fall = p.fall_gravity() * (1.0 + tan * tan) / (2.0 * p.velocity * p.velocity);
        self.march(from, to, |s, _| from[1] + s * tan - fall * s * s)
    }

    /// Whether a shot from `from` can land on `to`: within the range, by one of its arcs ([`Projectile::arcs`]) that nothing stops.
    #[must_use]
    pub fn reaches(&self, from: [f32; 3], to: [f32; 3], p: &Projectile) -> bool {
        let d = (to[0] - from[0]).hypot(to[2] - from[2]);
        d >= p.min_range && d <= p.range && p.arcs(from, to).into_iter().any(|t| self.arc_clear(from, to, t, p))
    }
}

/// What a unit at `o` can shoot ([`Seen`] as bytes, as [`viewshed`]): within its range (none under its minimum or past its effective
/// range), [`Seen::Whole`] where a shot lands on a man's chest and he is seen, [`Seen::Partly`] where a shot lands there but he is not
/// seen (an arc over what hides him), [`Seen::Hidden`] where nothing gets there. The counts as those.
#[must_use]
pub fn reach(g: &Grid, o: &Observer, p: &Projectile) -> (Vec<u8>, Counts) {
    let mut out = vec![Seen::Out as u8; g.nx * g.nz];
    if g.nx == 0 || g.nz == 0 {
        return (out, Counts::default());
    }

    let eye = o.eye_at(g);
    out.par_chunks_mut(g.nx).enumerate().for_each(|(j, row)| {
        let cz = g.centre(0, j).1;
        if (cz - o.z).abs() > p.range {
            return;
        }

        for (i, v) in row.iter_mut().enumerate() {
            let cx = g.centre(i, j).0;
            let d = (cx - o.x).hypot(cz - o.z);
            if d > p.range || d < p.min_range {
                continue;
            }

            let base = g.solid[j * g.nx + i];
            *v = if !g.reaches(eye, [cx, base + o.target * AIM, cz], p) {
                Seen::Hidden
            } else if g.clear(eye, [cx, base + o.target, cz]) {
                Seen::Whole
            } else {
                Seen::Partly
            } as u8;
        }
    });

    let counts = Counts::of(&out);
    (out, counts)
}

/// How far either side of a firing position's facing a unit there shoots (radians): the ground a wall's check looks at. ASSUMPTION.
pub const FIRING_ARC: f32 = std::f32::consts::FRAC_PI_4;

/// How much of the ground in front of a firing position a unit there can shoot at: the cells within its range and [`FIRING_ARC`] of
/// `facing` (x, z), every `stride`-th cell each way; (reachable, looked at).
#[must_use]
pub fn coverage(g: &Grid, from: [f32; 3], facing: [f32; 2], target: f32, p: &Projectile, stride: usize) -> (usize, usize) {
    let l = facing[0].hypot(facing[1]);
    if l < 1e-6 || g.nx == 0 || g.nz == 0 {
        return (0, 0);
    }

    let f = [facing[0] / l, facing[1] / l];
    let cos = FIRING_ARC.cos();
    let stride = stride.max(1);
    let (mut hit, mut all) = (0, 0);
    let span = |o: f32, c: f32, n: usize| {
        let lo = (((c - p.range - o) / g.cell).floor().max(0.0) as usize).min(n);
        let hi = (((c + p.range - o) / g.cell).ceil().max(0.0) as usize).min(n);
        (lo, hi)
    };
    let ((i0, i1), (j0, j1)) = (span(g.x0, from[0], g.nx), span(g.z0, from[2], g.nz));
    for j in (j0..j1).step_by(stride) {
        for i in (i0..i1).step_by(stride) {
            let (cx, cz) = g.centre(i, j);
            let (dx, dz) = (cx - from[0], cz - from[2]);
            let d = dx.hypot(dz);
            if d > p.range || d < p.min_range.max(g.cell) || (dx * f[0] + dz * f[1]) < cos * d {
                continue;
            }

            all += 1;
            let base = g.solid[j * g.nx + i];
            if g.reaches(from, [cx, base + target * AIM, cz], p) {
                hit += 1;
            }
        }
    }

    (hit, all)
}

/// Several observers' views as one: each cell as well seen as the best of them sees it.
pub fn combine(into: &mut [u8], other: &[u8]) {
    for (a, &b) in into.iter_mut().zip(other) {
        *a = (*a).max(b);
    }
}

/// A firing position as the walls' checks take it: the shooter's eye and the way he faces (x, z; none: every way).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Post {
    pub eye: [f32; 3],
    pub facing: Option<[f32; 2]>,
}

impl Post {
    /// Whether (x, z) is in front of it, within [`FIRING_ARC`] of its facing (`d`: the flat distance to it).
    fn faces(&self, x: f32, z: f32, d: f32) -> bool {
        let Some(f) = self.facing else { return true };
        let l = f[0].hypot(f[1]);
        l < 1e-6 || ((x - self.eye[0]) * f[0] + (z - self.eye[2]) * f[1]) >= FIRING_ARC.cos() * d * l
    }
}

/// The posts by square buckets of the range's size: a cell's bucket lists every post that may be within the range of it (each post is in
/// its own bucket and the eight around it).
struct Buckets {
    size: f32,
    x0: f32,
    z0: f32,
    nx: usize,
    nz: usize,
    lists: Vec<Vec<u32>>,
}

impl Buckets {
    fn new(g: &Grid, posts: &[Post], range: f32) -> Self {
        let size = range.max(g.cell * 4.0).max(1.0);
        let (x0, z0) = (g.x0, g.z0);
        let nx = ((g.nx as f32 * g.cell) / size).ceil().max(1.0) as usize;
        let nz = ((g.nz as f32 * g.cell) / size).ceil().max(1.0) as usize;
        let mut lists = vec![vec![]; nx * nz];
        for (k, p) in posts.iter().enumerate() {
            let i = ((p.eye[0] - x0) / size).floor() as i64;
            let j = ((p.eye[2] - z0) / size).floor() as i64;
            for dj in -1..=1 {
                for di in -1..=1 {
                    let (a, b) = (i + di, j + dj);
                    if a >= 0 && b >= 0 && (a as usize) < nx && (b as usize) < nz {
                        lists[b as usize * nx + a as usize].push(k as u32);
                    }
                }
            }
        }

        Self { size, x0, z0, nx, nz, lists }
    }

    fn near(&self, x: f32, z: f32) -> &[u32] {
        let i = (((x - self.x0) / self.size).floor().max(0.0) as usize).min(self.nx - 1);
        let j = (((z - self.z0) / self.size).floor().max(0.0) as usize).min(self.nz - 1);
        &self.lists[j * self.nx + i]
    }
}

/// Over every `stride`-th cell each way (the cells between take the nearest one's), the best of what `one` says of the cell (its centre
/// on the solid surface) from each post within `range` that faces it; [`Seen::Out`] where none does.
fn union(g: &Grid, posts: &[Post], range: f32, stride: usize, one: &(dyn Fn(&Post, [f32; 3]) -> Seen + Sync)) -> Vec<u8> {
    let mut out = vec![Seen::Out as u8; g.nx * g.nz];
    if g.nx == 0 || g.nz == 0 || posts.is_empty() {
        return out;
    }

    let s = stride.max(1);
    let buckets = Buckets::new(g, posts, range);
    let (bx, bz) = (g.nx.div_ceil(s), g.nz.div_ceil(s));
    let coarse: Vec<u8> = (0..bx * bz)
        .into_par_iter()
        .map(|k| {
            let (ci, cj) = (((k % bx) * s + s / 2).min(g.nx - 1), ((k / bx) * s + s / 2).min(g.nz - 1));
            let (x, z) = g.centre(ci, cj);
            let cell = [x, g.solid[cj * g.nx + ci], z];
            let mut best = Seen::Out;
            for &q in buckets.near(x, z) {
                let post = &posts[q as usize];
                let d = (x - post.eye[0]).hypot(z - post.eye[2]);
                if d > range || !post.faces(x, z, d) {
                    continue;
                }

                best = best.max(one(post, cell).max(Seen::Hidden));
                if best == Seen::Whole {
                    break;
                }
            }

            best as u8
        })
        .collect();

    for j in 0..g.nz {
        for i in 0..g.nx {
            out[j * g.nx + i] = coarse[(j / s) * bx + i / s];
        }
    }

    out
}

/// What the posts can shoot together (their unit's projectile, at men `target` tall), each cell as the best of them: [`Seen::Whole`] hit
/// and seen, [`Seen::Partly`] hit by an arc only, [`Seen::Hidden`] in front of one within its range but hit by none (ground no defender
/// can shoot at), [`Seen::Out`] in front of none. Every `stride`-th cell is worked out.
#[must_use]
pub fn reach_union(g: &Grid, posts: &[Post], target: f32, p: &Projectile, stride: usize) -> Vec<u8> {
    union(g, posts, p.range, stride, &|post, c| {
        let d = (c[0] - post.eye[0]).hypot(c[2] - post.eye[2]);
        if d < p.min_range.max(g.cell) || !g.reaches(post.eye, [c[0], c[1] + target * AIM, c[2]], p) {
            Seen::Hidden
        } else if g.clear(post.eye, [c[0], c[1] + target, c[2]]) {
            Seen::Whole
        } else {
            Seen::Partly
        }
    })
}

/// What the posts see together within `range`, as [`viewshed`] (a man there seen whole, his head only, not at all), each cell as the best
/// of them; [`Seen::Out`] in front of none.
#[must_use]
pub fn sight_union(g: &Grid, posts: &[Post], target: f32, range: f32, stride: usize) -> Vec<u8> {
    union(g, posts, range, stride, &|post, c| {
        if !g.clear(post.eye, [c[0], c[1] + target, c[2]]) {
            Seen::Hidden
        } else if g.clear(post.eye, [c[0], c[1] + g.units(LOW_M), c[2]]) {
            Seen::Whole
        } else {
            Seen::Partly
        }
    })
}

/// How near (metres) a unit with `p` standing at one of `from` (its eyes) can be and still land a shot on `to` (a man's chest); `None`:
/// from none of them. The nearest are tried first.
#[must_use]
pub fn exposed(g: &Grid, from: &[[f32; 3]], to: [f32; 3], p: &Projectile) -> Option<f32> {
    let mut near: Vec<(f32, [f32; 3])> =
        from.iter().map(|&f| ((f[0] - to[0]).hypot(f[2] - to[2]), f)).filter(|(d, _)| *d <= p.range && *d >= p.min_range).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter().find(|(_, f)| g.reaches(*f, to, p)).map(|(d, _)| d)
}

/// A deployment zone as the fairness check takes it: its alliance and its cells (the grid's).
#[derive(Clone, Debug, Default)]
pub struct Zone {
    pub alliance: String,
    pub cells: Vec<u32>,
}

/// A deployment zone against the other: how big it is (m²), how high (its mean ground over the tile's, metres), the share of it higher
/// than the other's mean, the share under cover (a tree's crown, a building), the share of the other zone it sees (a man standing there
/// seen at least to his head from somewhere in it), and its middle (x, z).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoneStats {
    pub alliance: String,
    pub area: f32,
    pub height: f32,
    pub high_share: f32,
    pub cover_share: f32,
    pub sees_other: f32,
    pub centre: [f32; 2],
}

/// From about how many points of a zone the other is looked at (spread over it), and every how many of the other's cells are looked at.
const ZONE_EYES: usize = 64;
const ZONE_TARGET_STRIDE: usize = 3;

/// [`ZoneStats`] of `a` against `b`: eyes 1.7 m over the surface, men 1.8 m tall, seen within `range` metres.
#[must_use]
pub fn zone_stats(g: &Grid, a: &Zone, b: &Zone, range: f32) -> ZoneStats {
    let n = a.cells.len().max(1) as f32;
    let centre_of = |c: u32| {
        let (x, z) = g.centre_of(c as usize);
        [x, z]
    };
    let mean = |z: &Zone| z.cells.iter().map(|&c| g.ground[c as usize]).sum::<f32>() / z.cells.len().max(1) as f32;
    let tile_mean = g.ground.iter().sum::<f32>() / g.ground.len().max(1) as f32;
    let (ma, mb) = (mean(a), mean(b));
    let high = a.cells.iter().filter(|&&c| g.ground[c as usize] > mb).count() as f32;
    let covered = a
        .cells
        .iter()
        .filter(|&&c| {
            let c = c as usize;
            g.solid[c] > g.ground[c] + 1.0 || g.crown_lo[c] <= g.crown_hi[c]
        })
        .count() as f32;
    let mut centre = [0.0f32; 2];
    for &c in &a.cells {
        let p = centre_of(c);
        centre = [centre[0] + p[0] / n, centre[1] + p[1] / n];
    }

    let k = (a.cells.len() / ZONE_EYES).max(1);
    let eyes: Vec<[f32; 3]> = a
        .cells
        .iter()
        .step_by(k)
        .map(|&c| {
            let p = centre_of(c);
            [p[0], g.solid[c as usize] + g.units(1.7), p[1]]
        })
        .collect();
    let targets: Vec<u32> = b.cells.iter().copied().step_by(ZONE_TARGET_STRIDE).collect();
    let seen = targets
        .par_iter()
        .filter(|&&c| {
            let p = centre_of(c);
            let to = [p[0], g.solid[c as usize] + g.units(1.8), p[1]];
            eyes.iter().any(|e| (e[0] - to[0]).hypot(e[2] - to[2]) <= range && g.clear(*e, to))
        })
        .count() as f32;
    ZoneStats {
        alliance: a.alliance.clone(),
        area: a.cells.len() as f32 * g.cell * g.cell,
        height: ma - tile_mean,
        high_share: high / n,
        cover_share: covered / n,
        sees_other: seen / targets.len().max(1) as f32,
        centre,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(n: usize) -> Grid {
        Grid::new(0.0, 0.0, 1.0, n, n, &|_, _| 0.0)
    }

    fn at(g: &Grid, seen: &[u8], x: f32, z: f32) -> Seen {
        Seen::of(seen[g.index(x, z).unwrap()])
    }

    const MAN: Observer = Observer { x: 10.5, z: 50.5, eye: 1.7, target: 1.8, range: 1000.0 };

    #[test]
    fn open_ground_is_seen_whole_within_range_only() {
        let g = flat(100);
        let (seen, counts) = viewshed(&g, &Observer { x: 50.5, range: 30.0, ..MAN });
        assert_eq!(at(&g, &seen, 70.5, 50.5), Seen::Whole);
        assert_eq!(at(&g, &seen, 90.5, 50.5), Seen::Out, "past the range");
        assert_eq!(counts.partly + counts.hidden, 0);
        let circle = std::f64::consts::PI * 30.0 * 30.0;
        assert!((counts.total() as f64 - circle).abs() < circle * 0.05, "{counts:?}");
    }

    #[test]
    fn a_wall_hides_what_is_behind_it_and_a_low_wall_shows_heads() {
        let mut g = flat(100);
        for z in 0..100 {
            g.raise(40.5, z as f32 + 0.5, 4.0);
            g.raise(20.5, z as f32 + 0.5, 1.2);
        }

        let (seen, _) = viewshed(&g, &MAN);
        assert_eq!(at(&g, &seen, 15.5, 50.5), Seen::Whole, "before the low wall");
        assert_eq!(at(&g, &seen, 21.5, 50.5), Seen::Partly, "just behind the low wall: the head shows");
        assert_eq!(at(&g, &seen, 42.5, 50.5), Seen::Hidden, "just behind the high wall");
        assert_eq!(at(&g, &seen, 40.5, 50.5), Seen::Whole, "on top of the high wall");
    }

    #[test]
    fn the_eye_on_a_wall_sees_over_it() {
        let mut g = flat(100);
        for z in 0..100 {
            g.raise(40.5, z as f32 + 0.5, 4.0);
        }

        let on_wall = Observer { x: 40.5, ..MAN };
        let (seen, _) = viewshed(&g, &on_wall);
        assert_eq!(at(&g, &seen, 60.5, 50.5), Seen::Whole);
        assert_eq!(at(&g, &seen, 20.5, 50.5), Seen::Whole);
    }

    #[test]
    fn a_hill_hides_the_far_side() {
        let g = Grid::new(0.0, 0.0, 1.0, 200, 100, &|x, _| (10.0 - (x - 60.0).abs()).max(0.0));
        let (seen, _) = viewshed(&g, &MAN);
        assert_eq!(at(&g, &seen, 55.5, 50.5), Seen::Whole, "the near slope");
        assert_eq!(at(&g, &seen, 72.5, 50.5), Seen::Hidden, "behind the top");

        // From high up the far side shows.
        let (seen, _) = viewshed(&g, &Observer { eye: 40.0, ..MAN });
        assert_eq!(at(&g, &seen, 150.5, 50.5), Seen::Whole, "far past the hill, from 40 m up");
    }

    #[test]
    fn one_tree_hides_little_and_a_wood_hides_what_is_in_it() {
        let mut g = flat(120);
        g.add_crown(30.0, 50.5, 3.0, 0.0, 12.0);
        let (seen, _) = viewshed(&g, &MAN);
        assert_eq!(at(&g, &seen, 40.5, 50.5), Seen::Whole, "behind one tree");

        let mut g = flat(120);
        for k in 0..6 {
            g.add_crown(30.0 + k as f32 * 5.0, 50.5, 3.0, 0.0, 12.0);
        }

        let (seen, _) = viewshed(&g, &MAN);
        assert_eq!(at(&g, &seen, 70.5, 50.5), Seen::Hidden, "behind a wood");
        assert_eq!(at(&g, &seen, 20.5, 50.5), Seen::Whole, "before it");
    }

    const BOW: Projectile = Projectile {
        range: 150.0,
        min_range: 5.0,
        max_elevation: std::f32::consts::FRAC_PI_4,
        velocity: 60.0,
        gravity: GRAVITY,
        high_arc: true,
    };

    #[test]
    fn the_arcs_land_where_they_are_aimed() {
        let arcs = BOW.arcs([0.0, 2.0, 0.0], [100.0, 1.0, 0.0]);
        assert_eq!(arcs.len(), 1, "the high arc is steeper than 45 degrees: {arcs:?}");
        let t = arcs[0];
        let y = 2.0 + 100.0 * t - GRAVITY * (1.0 + t * t) / (2.0 * 3600.0) * 100.0 * 100.0;
        assert!((y - 1.0).abs() < 1e-2, "{y}");
        let steep = Projectile { max_elevation: 1.5, ..BOW };
        assert_eq!(steep.arcs([0.0, 2.0, 0.0], [100.0, 1.0, 0.0]).len(), 2);
        assert_eq!(Projectile { high_arc: false, ..steep }.arcs([0.0, 2.0, 0.0], [100.0, 1.0, 0.0]), [t], "the low arc only");
        assert!(Projectile { velocity: 20.0, ..BOW }.arcs([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]).is_empty(), "too slow to get there");
    }

    #[test]
    fn a_bow_reaches_open_ground_in_its_range_only() {
        let g = Grid::new(0.0, 0.0, 1.0, 400, 100, &|_, _| 0.0);
        let (shot, counts) = reach(&g, &MAN, &BOW);
        assert_eq!(at(&g, &shot, 100.5, 50.5), Seen::Whole);
        assert_eq!(at(&g, &shot, 12.5, 50.5), Seen::Out, "under the minimum range");
        assert_eq!(at(&g, &shot, 200.5, 50.5), Seen::Out, "past the range");
        assert_eq!(counts.partly + counts.hidden, 0);
    }

    #[test]
    fn an_arc_goes_over_a_wall_a_flat_shot_does_not() {
        let mut g = Grid::new(0.0, 0.0, 1.0, 200, 100, &|_, _| 0.0);
        for z in 0..100 {
            g.raise(60.5, z as f32 + 0.5, 6.0);
        }

        // Slow enough that its high arc (61 degrees) drops behind the wall.
        let steep = Projectile { max_elevation: 1.4, velocity: 25.0, ..BOW };
        let (shot, _) = reach(&g, &MAN, &steep);
        assert_eq!(at(&g, &shot, 64.5, 50.5), Seen::Partly, "behind the wall: dropped on, not seen");
        assert_eq!(at(&g, &shot, 40.5, 50.5), Seen::Whole);

        let flat = Projectile { max_elevation: 0.05, velocity: 200.0, ..BOW };
        let (shot, _) = reach(&g, &MAN, &flat);
        assert_eq!(at(&g, &shot, 64.5, 50.5), Seen::Hidden, "a flat shot hits the wall");

        let low = Projectile { high_arc: false, ..steep };
        let (shot, _) = reach(&g, &MAN, &low);
        assert_eq!(at(&g, &shot, 64.5, 50.5), Seen::Hidden, "the low arc hits the wall");
    }

    #[test]
    fn a_parapet_too_high_leaves_the_ground_in_front_out_of_reach() {
        // A wall walk at 8 m, its parapet 1 m in front; the ground beyond.
        let walk = |parapet: f32| {
            let mut g = Grid::new(0.0, 0.0, 1.0, 200, 60, &|_, _| 0.0);
            for z in 0..60 {
                for x in 10..13 {
                    g.raise(x as f32 + 0.5, z as f32 + 0.5, 8.0);
                }

                g.raise(13.5, z as f32 + 0.5, parapet);
            }

            g
        };

        let from = [11.5, 8.0 + 1.5, 30.5];
        let flat = Projectile { max_elevation: 0.2, velocity: 200.0, ..BOW };
        let (hit, all) = coverage(&walk(9.0), from, [1.0, 0.0], 1.8, &flat, 2);
        // The foot of the wall is out of a flat shot's reach (16 %): the rest is reached.
        assert!(all > 100 && hit * 4 > all * 3, "a low parapet: {hit} of {all}");
        let (hit, all) = coverage(&walk(12.0), from, [1.0, 0.0], 1.8, &flat, 2);
        assert!(all > 100 && hit * 10 < all, "a parapet over the shooter's head: {hit} of {all}");
    }

    #[test]
    fn views_combine_to_the_best_seen() {
        let mut a = vec![Seen::Out as u8, Seen::Hidden as u8, Seen::Whole as u8];
        combine(&mut a, &[Seen::Partly as u8, Seen::Whole as u8, Seen::Hidden as u8]);
        assert_eq!(a, [Seen::Partly as u8, Seen::Whole as u8, Seen::Whole as u8]);
    }

    fn post(x: f32, z: f32, facing: Option<[f32; 2]>) -> Post {
        Post { eye: [x, 1.7, z], facing }
    }

    const SHORT_BOW: Projectile =
        Projectile { range: 40.0, min_range: 0.0, max_elevation: 1.2, velocity: 50.0, gravity: GRAVITY, high_arc: false };

    #[test]
    fn a_half_size_grid_told_its_units_sees_and_shoots_as_the_same_ground_in_metres() {
        // A wall 6 m high at x 50 and a wood at x 70, in metres; the same at half size (a battle tile's scene), told 2 m a unit.
        let build = |k: f32| {
            let mut g = Grid::new(0.0, 0.0, 1.0 / k, 100, 100, &|_, _| 0.0).with_metres(k);
            for z in 0..100 {
                g.raise(50.5 / k, (z as f32 + 0.5) / k, 6.0 / k);
                g.add_crown(70.5 / k, (z as f32 + 0.5) / k, 2.0 / k, 2.0 / k, 14.0 / k);
            }

            g
        };
        let (m, half) = (build(1.0), build(2.0));
        let bow = Projectile { range: 60.0, min_range: 0.0, max_elevation: 0.8, velocity: 45.0, gravity: GRAVITY, high_arc: false };
        let post = |k: f32| Post { eye: [30.5 / k, 1.7 / k, 50.5 / k], facing: Some([1.0, 0.0]) };
        let a = reach_union(&m, &[post(1.0)], 1.8, &bow, 1);
        let b = reach_union(&half, &[post(2.0)], 1.8 / 2.0, &bow.in_units(2.0), 1);
        assert_eq!(a, b, "the same cells hit");
        let (sa, sb) = (sight_union(&m, &[post(1.0)], 1.8, 80.0, 1), sight_union(&half, &[post(2.0)], 0.9, 40.0, 1));
        assert_eq!(sa, sb, "and seen (the wood's foliage and a man's head as many metres)");
    }

    #[test]
    fn the_posts_together_reach_what_one_alone_does_not_and_dead_ground_behind_a_wall_shows() {
        let mut g = flat(100);
        // A wall at x 50, 6 m high: what is behind it is dead ground for a post facing +x from x 30.
        for z in 0..100 {
            g.raise(50.5, z as f32 + 0.5, 6.0);
        }

        let posts = [post(30.5, 50.5, Some([1.0, 0.0])), post(80.5, 50.5, Some([-1.0, 0.0]))];
        let u = reach_union(&g, &posts, 1.8, &SHORT_BOW, 1);
        assert_eq!(at(&g, &u, 45.5, 50.5), Seen::Whole, "before the wall, from the first");
        assert_eq!(at(&g, &u, 60.5, 50.5), Seen::Whole, "behind it, from the second");
        assert_eq!(at(&g, &u, 20.5, 50.5), Seen::Out, "behind the first: it faces away");
        let alone = reach_union(&g, &posts[..1], 1.8, &SHORT_BOW, 1);
        assert_eq!(at(&g, &alone, 52.5, 50.5), Seen::Hidden, "just behind the wall: in range, hit by nothing");

        // A coarser stride gives nearly the same picture.
        let coarse = reach_union(&g, &posts, 1.8, &SHORT_BOW, 3);
        let same = u.iter().zip(&coarse).filter(|(a, b)| a == b).count() as f32 / u.len() as f32;
        assert!(same > 0.9, "{same}");
        let seen = sight_union(&g, &posts[..1], 1.8, 40.0, 1);
        assert_eq!((at(&g, &seen, 45.5, 50.5), at(&g, &seen, 55.5, 50.5)), (Seen::Whole, Seen::Hidden));
    }

    #[test]
    fn a_post_is_exposed_to_the_nearest_point_that_reaches_it() {
        let mut g = flat(100);
        for z in 0..100 {
            g.raise(60.5, z as f32 + 0.5, 8.0);
        }

        let to = [50.5, 1.0, 50.5];
        // One point behind the wall (hidden), one in the open further off, one out of range.
        let from = [[65.5, 1.7, 50.5], [50.5, 1.7, 80.5], [50.5, 1.7, 99.5]];
        assert_eq!(exposed(&g, &from, to, &SHORT_BOW), Some(30.0));
        assert_eq!(exposed(&g, &from[..1], to, &SHORT_BOW), None);
    }

    #[test]
    fn a_zone_on_a_hill_is_higher_and_sees_more_of_the_other() {
        // A hill at x < 30 (10 m), a wood in the middle; zone a on the hill, b in the valley.
        let mut g = Grid::new(0.0, 0.0, 1.0, 100, 40, &|x, _| if x < 30.0 { 10.0 } else { 0.0 });
        for z in 0..40 {
            g.add_crown(50.5, z as f32 + 0.5, 0.5, 0.5, 12.0);
        }

        let cells = |x0: usize, x1: usize| (0..40).flat_map(|j| (x0..x1).map(move |i| (j * 100 + i) as u32)).collect::<Vec<_>>();
        let a = Zone { alliance: "0".into(), cells: cells(0, 20) };
        let b = Zone { alliance: "1".into(), cells: cells(70, 100) };
        let (sa, sb) = (zone_stats(&g, &a, &b, 1000.0), zone_stats(&g, &b, &a, 1000.0));
        assert!(sa.height > sb.height && (sa.high_share - 1.0).abs() < 1e-6 && sb.high_share == 0.0, "{sa:?} {sb:?}");
        assert!(sa.sees_other > sb.sees_other, "from the hill over the wood: {sa:?} {sb:?}");
        assert!((sa.area - 800.0).abs() < 1e-3 && (sa.centre[0] - 10.0).abs() < 1e-3);
    }
}
