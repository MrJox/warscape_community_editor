//! A biome's small plants round its rocks (`Biome::rock_plants`): of those laid near a rock some move to its base, more of them the nearer
//! they were and fewer on one side of it, and nothing is left standing inside one. Works on what the biome's layers laid (`crate::biomes`),
//! each plant's draws from its own place, so a block of a painted area gets what the whole has there.

use std::collections::HashMap;

use crate::biomes::Items;
use crate::placing::Placed;
use crate::scatter::inside;

/// Metres from a rock's base the plants that may move to it stand within.
pub const REACH: f32 = 5.0;

/// Metres from the base a moved plant stands (least, most), and moved plants keep from each other.
const GAP: (f32, f32) = (0.15, 0.6);
const APART: f32 = 0.35;

/// Metres a tree keeps from a rock.
const TREE_GAP: f32 = 0.3;

/// Metres above the ground a rock's base is cut at: the game's rocks go as deep under it as they rise, widest about there.
const CUT: f32 = 0.2;

/// The rocks' base outlines by key (metres round the model's origin at scale 1; convex).
pub type Bases = HashMap<String, Vec<(f32, f32)>>;

/// The outline of a model's base, of its triangles (metres; the ground at 0): the convex hull of where the ground cuts them, none when it
/// cuts none.
#[must_use]
pub fn base_outline(triangles: impl Iterator<Item = [[f32; 3]; 3]>) -> Option<Vec<(f32, f32)>> {
    let mut cuts = vec![];
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if (a[1] < CUT) != (b[1] < CUT) {
                let f = (CUT - a[1]) / (b[1] - a[1]);
                cuts.push([f64::from(a[0] + (b[0] - a[0]) * f), f64::from(a[2] + (b[2] - a[2]) * f)]);
            }
        }
    }

    let hull = crate::vegetation::convex_hull(cuts);
    (hull.len() >= 3).then(|| hull.into_iter().map(|[x, z]| (x as f32, z as f32)).collect())
}

/// The farthest a point of an outline is from the model's origin.
#[must_use]
pub fn radius(base: &[(f32, f32)]) -> f32 {
    base.iter().map(|&(x, z)| x.hypot(z)).fold(0.0, f32::max)
}

/// A point round a model's origin (x, z) as an instance turned `yaw` degrees has it.
#[must_use]
pub fn turned((x, z): (f32, f32), yaw: f32) -> (f32, f32) {
    let (sin, cos) = yaw.to_radians().sin_cos();
    (x * cos + z * sin, z * cos - x * sin)
}

/// A rock's base on the ground.
struct Base {
    /// Which of the rocks it is.
    rock: usize,
    x: f32,
    z: f32,
    radius: f32,
    outline: Vec<(f32, f32)>,

    /// The way its barer side faces (a unit vector).
    bare: (f32, f32),
}

impl Base {
    fn of(i: usize, rock: &Placed, base: &[(f32, f32)], seed: u64) -> Self {
        let s = rock.scale;
        let outline = base.iter().map(|&p| turned(p, rock.yaw)).map(|(x, z)| (rock.x + x * s, rock.z + z * s)).collect();
        let (bz, bx) = (draw(seed, 4, rock.x, rock.z) * std::f32::consts::TAU).sin_cos();
        Self { rock: i, x: rock.x, z: rock.z, radius: radius(base) * s, outline, bare: (bx, bz) }
    }

    /// How far a place is from the base (negative: inside it), and the nearest point of its edge.
    fn near(&self, x: f32, z: f32) -> (f32, (f32, f32)) {
        let mut best = (f32::MAX, (x, z));
        for (i, &a) in self.outline.iter().enumerate() {
            let b = self.outline[(i + 1) % self.outline.len()];
            let (dx, dz) = (b.0 - a.0, b.1 - a.1);
            let t = (((x - a.0) * dx + (z - a.1) * dz) / (dx * dx + dz * dz).max(1e-9)).clamp(0.0, 1.0);
            let n = (a.0 + dx * t, a.1 + dz * t);
            let d = (x - n.0).hypot(z - n.1);
            if d < best.0 {
                best = (d, n);
            }
        }

        if inside(&self.outline, x, z) { (-best.0, best.1) } else { best }
    }
}

/// The nearest base within `reach` of a place, how far it is and the nearest point of its edge.
fn nearest(bases: &[Base], x: f32, z: f32, reach: f32) -> Option<(&Base, f32, (f32, f32))> {
    bases
        .iter()
        .filter(|b| (b.x - x).hypot(b.z - z) <= b.radius + reach)
        .map(|b| {
            let (d, n) = b.near(x, z);
            (b, d, n)
        })
        .filter(|&(_, d, _)| d <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// A number (0 .. 1) of a place's own.
fn draw(seed: u64, what: u64, x: f32, z: f32) -> f32 {
    let mut v = (u64::from(x.to_bits()) << 32 | u64::from(z.to_bits())) ^ (seed ^ what << 56).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2 {
        v = (v ^ (v >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        v ^= v >> 31;
    }

    (v >> 40) as f32 / (1u64 << 24) as f32
}

/// What becomes of a plant by the rocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate {
    Stays,
    Goes,

    /// It stands at `to` instead, by the rock of that number.
    Moves {
        to: (f32, f32),
        rock: usize,
    },
}

/// Rocks, and the plants gathered at their bases so far.
pub struct Gathering<'a> {
    rocks: Vec<Base>,
    share: f32,
    seed: u64,

    /// Whether a plant may stand at a place.
    free: &'a dyn Fn(f32, f32) -> bool,
    taken: Vec<(f32, f32)>,
}

impl<'a> Gathering<'a> {
    /// `share` (0 .. 1) of the plants right by a rock move to its base, on its fuller side. None: nothing to gather at (a rock without a
    /// base in `bases` is left alone).
    #[must_use]
    pub fn new(rocks: &[Placed], share: f32, bases: &Bases, free: &'a dyn Fn(f32, f32) -> bool, seed: u64) -> Option<Self> {
        let rocks = rocks.iter().enumerate().filter_map(|(i, r)| Some(Base::of(i, r, bases.get(&r.key)?, seed))).collect::<Vec<_>>();
        (!rocks.is_empty() && share > 0.0).then_some(Self { rocks, share, seed, free, taken: vec![] })
    }

    /// Whether a tree has room there.
    #[must_use]
    pub fn tree(&self, x: f32, z: f32) -> bool {
        nearest(&self.rocks, x, z, TREE_GAP).is_none()
    }

    /// What the next plant, laid at `(x, z)`, does. One inside a rock goes, to its base if there is room.
    pub fn plant(&mut self, x: f32, z: f32) -> Fate {
        let Some((rock, d, edge)) = nearest(&self.rocks, x, z, REACH) else { return Fate::Stays };
        // Where it would go: straight off the edge's nearest point (a plant inside: out through it).
        let out = if d < 0.0 { (edge.0 - x, edge.1 - z) } else { (x - edge.0, z - edge.1) };
        let len = out.0.hypot(out.1);
        let out = if len > 1e-4 { (out.0 / len, out.1 / len) } else { (0.0, 0.0) };
        let side = 0.5 - 0.5 * (out.0 * rock.bare.0 + out.1 * rock.bare.1);
        let chance = self.share * (0.3 + 0.7 * side) * (1.0 - 0.5 * d.max(0.0) / REACH);
        let otherwise = if d > 0.0 { Fate::Stays } else { Fate::Goes };
        if draw(self.seed, 1, x, z) >= chance {
            return otherwise;
        }

        let gap = GAP.0 + (GAP.1 - GAP.0) * draw(self.seed, 2, x, z);
        let to = (edge.0 + out.0 * gap, edge.1 + out.1 * gap);
        let room = self.taken.iter().all(|t| (t.0 - to.0).hypot(t.1 - to.1) >= APART);
        if !room || !(self.free)(to.0, to.1) || nearest(&self.rocks, to.0, to.1, 0.0).is_some() {
            return otherwise;
        }

        self.taken.push(to);
        Fate::Moves { to, rock: rock.rock }
    }
}

/// Moves plants of the undergrowth to the bases of the rocks near them ([`Gathering`]). Trees and plants inside a rock go (the plants to
/// its base, those there is room for). `free(x, z)`: whether a plant may stand there; `height` the ground.
pub fn gather(items: &mut Items, share: f32, bases: &Bases, free: &dyn Fn(f32, f32) -> bool, height: &dyn Fn(f32, f32) -> f32, seed: u64) {
    let Some(mut g) = Gathering::new(&items.rocks, share, bases, free, seed) else { return };
    items.trees.retain(|t| g.tree(t.x, t.z));
    items.undergrowth.retain_mut(|p| match g.plant(p.x, p.z) {
        Fate::Stays => true,
        Fate::Goes => false,
        Fate::Moves { to, .. } => {
            (p.x, p.z) = to;
            p.y = height(to.0, to.1);
            true
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bases() -> Bases {
        // Walls of 4 x 2 m going into the ground, a slab wider than them above it.
        let corners = [(-2.0f32, -1.0f32), (2.0, -1.0), (2.0, 1.0), (-2.0, 1.0)];
        let walls = (0..4).flat_map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            let at = |p: (f32, f32), y: f32| [p.0, y, p.1];
            [[at(a, -1.0), at(b, -1.0), at(b, 2.0)], [at(a, -1.0), at(b, 2.0), at(a, 2.0)]]
        });
        let slab = [[-9.0, 3.0, -9.0], [9.0, 3.0, -9.0], [9.0, 3.0, 9.0]];
        let base = base_outline(walls.chain([slab])).unwrap();
        assert!((crate::biomes::polygon_area(&base) - 8.0).abs() < 1e-4, "its base only");
        assert_eq!(base_outline([slab].into_iter()), None, "nothing at the ground");
        Bases::from([("rock".to_owned(), base)])
    }

    /// Plants every 0.8 m and a tree every 2 m round a rock turned a quarter and twice its size.
    fn items() -> Items {
        let at = |x: f32, z: f32| Placed { key: "k".to_owned(), x, z, scale: 1.0, ..Placed::default() };
        let grid = |step: f32| {
            (0..(40.0 / step) as i32).flat_map(move |i| (0..(40.0 / step) as i32).map(move |j| (i as f32 * step, j as f32 * step)))
        };
        Items {
            trees: grid(2.0).map(|(x, z)| at(x, z)).collect(),
            undergrowth: grid(0.8).map(|(x, z)| at(x, z)).collect(),
            rocks: vec![Placed { key: "rock".to_owned(), x: 20.0, z: 20.0, scale: 2.0, yaw: 90.0, ..Placed::default() }],
        }
    }

    /// How far a place is from the rock: 4 m across x and 8 m along z as it is turned.
    fn off(p: &Placed) -> f32 {
        let (dx, dz) = ((p.x - 20.0).abs() - 2.0, (p.z - 20.0).abs() - 4.0);
        if dx < 0.0 && dz < 0.0 { dx.max(dz) } else { dx.max(0.0).hypot(dz.max(0.0)) }
    }

    #[test]
    fn plants_gather_at_the_base_and_nothing_stands_inside() {
        let mut made = items();
        gather(&mut made, 0.8, &bases(), &|_, _| true, &|x, _| x, 5);
        let count = |list: &[Placed], lo: f32, hi: f32| list.iter().filter(|p| off(p) > lo && off(p) <= hi).count();
        assert_eq!((count(&made.trees, -9.0, 0.25), count(&made.undergrowth, -9.0, 0.0)), (0, 0), "none inside");
        let (was, now) = (count(&items().undergrowth, 0.0, 0.7), count(&made.undergrowth, 0.0, 0.7));
        assert!(now > 2 * was && was > 0, "{was} at its base, then {now}");
        assert!(count(&made.undergrowth, 0.7, REACH) < count(&items().undergrowth, 0.7, REACH), "taken from round it");
        assert_eq!(count(&made.undergrowth, REACH, 99.0), count(&items().undergrowth, REACH, 99.0), "none from farther");
        assert!(made.undergrowth.iter().filter(|p| off(p) <= 0.7).any(|p| p.y == p.x), "on the ground where they went");
    }

    #[test]
    fn plants_go_only_where_they_may_and_without_a_share_nothing_moves() {
        let mut made = items();
        gather(&mut made, 1.0, &bases(), &|x, _| x < 20.0, &|_, _| 0.0, 5);
        let old = items().undergrowth;
        assert!(made.undergrowth.iter().all(|p| p.x < 20.0 || old.iter().any(|o| (o.x, o.z) == (p.x, p.z))));
        for (share, bases) in [(0.0, bases()), (1.0, Bases::default())] {
            let mut made = items();
            gather(&mut made, share, &bases, &|_, _| true, &|_, _| 0.0, 5);
            assert_eq!(made, items());
        }
    }
}
