//! A biome's small plants round its rocks (`Biome::rock_plants`): of those laid near a rock some move to its base, more of them the nearer
//! they were and fewer on one side of it, and nothing is left standing inside one. Works on what the biome's layers laid (`crate::biomes`),
//! each plant's draws from its own place, so a block of a painted area gets what the whole has there. Where a plant left, another may grow.
//! The rocks are sunk into the ground here too, each by its own share of its height.

use std::collections::HashMap;

use crate::biomes::Items;
use crate::placing::Placed;
use crate::scatter::inside;
use crate::vegetation_sets::VegetationSet;

/// Metres from a rock's base the plants that may move to it stand within.
pub const REACH: f32 = 5.0;

/// Metres from the base a moved plant stands (least, most), and moved plants keep from each other.
const GAP: (f32, f32) = (0.15, 0.6);
const APART: f32 = 0.35;

/// Metres a tree keeps from a rock.
const TREE_GAP: f32 = 0.3;

/// Metres above the ground a rock's base is cut at: the game's rocks go as deep under it as they rise, widest about there.
const CUT: f32 = 0.2;

/// The rocks' shapes by key.
pub type Bases = HashMap<String, RockShape>;

/// The deepest a rock may be sunk: this share of its height over the ground.
pub const SINK_MOST: f32 = 0.8;

/// The sinkings a rock's outline is kept at: this many, evenly from none to [`SINK_MOST`].
const LEVELS: usize = 9;

/// What a rock is at the ground, at scale 1 (metres).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RockShape {
    /// How high it rises over the ground.
    pub height: f32,

    /// Where the ground cuts it, round the model's origin (convex), the deeper it is sunk ([`LEVELS`]; at least one).
    outlines: Vec<Vec<(f32, f32)>>,
}

impl RockShape {
    /// Of a model's triangles (metres; the ground at 0): the convex hulls of where the ground cuts them, none when it cuts none.
    #[must_use]
    pub fn of(triangles: &[[[f32; 3]; 3]]) -> Option<Self> {
        let height = triangles.iter().flatten().map(|p| p[1]).fold(0.0, f32::max);
        let mut outlines = vec![outline_at(triangles, CUT)?];
        for k in 1..LEVELS {
            let at = height * SINK_MOST * k as f32 / (LEVELS - 1) as f32;
            let outline = if at > CUT { outline_at(triangles, at) } else { None };
            outlines.push(outline.unwrap_or_else(|| outlines[k - 1].clone()));
        }

        Some(Self { height, outlines })
    }

    /// The outline when it is sunk by a share of its height.
    #[must_use]
    pub fn outline(&self, sink: f32) -> &[(f32, f32)] {
        let k = (sink / SINK_MOST * (LEVELS - 1) as f32).round().max(0.0) as usize;
        self.outlines.get(k.min(self.outlines.len().max(1) - 1)).map_or(&[], Vec::as_slice)
    }

    /// The farthest a point of its outlines is from the model's origin.
    #[must_use]
    pub fn radius(&self) -> f32 {
        self.outlines.iter().map(|o| radius(o)).fold(0.0, f32::max)
    }
}

/// The convex hull of where a level cuts triangles.
fn outline_at(triangles: &[[[f32; 3]; 3]], level: f32) -> Option<Vec<(f32, f32)>> {
    let mut cuts = vec![];
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if (a[1] < level) != (b[1] < level) {
                let f = (level - a[1]) / (b[1] - a[1]);
                cuts.push([f64::from(a[0] + (b[0] - a[0]) * f), f64::from(a[2] + (b[2] - a[2]) * f)]);
            }
        }
    }

    let hull = crate::vegetation::convex_hull(cuts);
    (hull.len() >= 3).then(|| hull.into_iter().map(|[x, z]| (x as f32, z as f32)).collect())
}

/// The farthest a point of an outline is from the model's origin.
fn radius(base: &[(f32, f32)]) -> f32 {
    base.iter().map(|&(x, z)| x.hypot(z)).fold(0.0, f32::max)
}

/// The share of its height a rock is sunk by, between two (0 .. [`SINK_MOST`]): its place's own.
fn sink_of(rock: &Placed, (lo, hi): (f32, f32), seed: u64) -> f32 {
    (lo + (hi - lo) * draw(seed, 6, rock.x, rock.z)).clamp(0.0, SINK_MOST)
}

/// Sinks rocks into the ground, each by its own share of its height between two; one without a shape stays.
pub fn sink(rocks: &mut [Placed], range: (f32, f32), bases: &Bases, seed: u64) {
    for r in rocks {
        if let Some(shape) = bases.get(&r.key) {
            r.y -= sink_of(r, range, seed) * shape.height * r.scale;
        }
    }
}

/// What a biome says of its rocks and the plants round them.
#[derive(Clone, Copy)]
pub struct Settings<'a> {
    /// How many (0 .. 1) of the plants right by a rock move to its base.
    pub share: f32,

    /// The shares of its height a rock is sunk by, least and most.
    pub sink: (f32, f32),
    pub bases: &'a Bases,

    /// The small plants and their sizes, for those that come where one left.
    pub plants: &'a VegetationSet,
    pub plant_size: (f32, f32),
}

impl Settings<'_> {
    /// The plant that grows where `left` stood before it moved to a rock: one of its own, not a copy.
    #[must_use]
    pub fn replacement(&self, left: &Placed, seed: u64) -> Option<Placed> {
        let n = |what: u64| draw(seed, what, left.x, left.z);
        let entry = self.plants.pick(n(7))?;
        let (lo, hi) = entry.scale.unwrap_or(self.plant_size);
        Some(Placed { key: entry.key.clone(), scale: lo + (hi - lo) * n(8), yaw: 360.0 * n(9), ..left.clone() })
    }
}

/// Whether the plant that grows where one left is there, at a share (0 .. 1) of the most there can be.
#[must_use]
pub fn grown_back(left: &Placed, share: f32, seed: u64) -> bool {
    draw(seed, 5, left.x, left.z) < share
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

    /// It stands at `to` instead, by the rock of that number; `leaves` room where it stood (it was not in the rock).
    Moves {
        to: (f32, f32),
        rock: usize,
        leaves: bool,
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
    /// A share of the plants right by a rock ([`Settings::share`]) move to its base, on its fuller side; the rocks not sunk yet. None: nothing to gather at (a rock without a
    /// base in `bases` is left alone).
    #[must_use]
    pub fn new(rocks: &[Placed], s: &Settings, free: &'a dyn Fn(f32, f32) -> bool, seed: u64) -> Option<Self> {
        let base = |i: usize, r: &Placed| Some(Base::of(i, r, s.bases.get(&r.key)?.outline(sink_of(r, s.sink, seed)), seed));
        let rocks = rocks.iter().enumerate().filter_map(|(i, r)| base(i, r)).collect::<Vec<_>>();
        (!rocks.is_empty() && s.share > 0.0).then_some(Self { rocks, share: s.share, seed, free, taken: vec![] })
    }

    /// Whether a tree or a bush has room there.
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
        Fate::Moves { to, rock: rock.rock, leaves: d > 0.0 }
    }
}

/// Moves plants of the undergrowth to the bases of the rocks near them ([`Gathering`]), others growing where they stood, and sinks the
/// rocks. Trees, bushes and plants inside a rock go (the plants to its base, those there is room for). `free(x, z)`: whether a plant may
/// stand there; `height` the ground.
pub fn gather(items: &mut Items, s: &Settings, free: &dyn Fn(f32, f32) -> bool, height: &dyn Fn(f32, f32) -> f32, seed: u64) {
    if let Some(mut g) = Gathering::new(&items.rocks, s, free, seed) {
        items.trees.retain(|t| g.tree(t.x, t.z));
        items.bushes.retain(|t| g.tree(t.x, t.z));
        let mut grown = vec![];
        items.undergrowth.retain_mut(|p| match g.plant(p.x, p.z) {
            Fate::Stays => true,
            Fate::Goes => false,
            Fate::Moves { to, leaves, .. } => {
                if leaves {
                    grown.extend(s.replacement(p, seed));
                }

                (p.x, p.z) = to;
                p.y = height(to.0, to.1);
                true
            }
        });
        items.undergrowth.append(&mut grown);
    }

    sink(&mut items.rocks, s.sink, s.bases, seed);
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
        let base = RockShape::of(&walls.chain([slab]).collect::<Vec<_>>()).unwrap();
        assert!((crate::biomes::polygon_area(base.outline(0.0)) - 8.0).abs() < 1e-4, "its base only");
        assert_eq!(base.height, 3.0);
        assert_eq!(RockShape::of(&[slab]), None, "nothing at the ground");
        Bases::from([("rock".to_owned(), base)])
    }

    fn settings<'a>(share: f32, bases: &'a Bases, plants: &'a VegetationSet) -> Settings<'a> {
        Settings { share, sink: (0.0, 0.0), bases, plants, plant_size: (1.0, 1.0) }
    }

    fn plants() -> VegetationSet {
        VegetationSet::from_keys("", ["new"])
    }

    /// Plants every 0.8 m and a tree every 2 m round a rock turned a quarter and twice its size.
    fn items() -> Items {
        let at = |x: f32, z: f32| Placed { key: "k".to_owned(), x, z, scale: 1.0, ..Placed::default() };
        let grid = |step: f32| {
            (0..(40.0 / step) as i32).flat_map(move |i| (0..(40.0 / step) as i32).map(move |j| (i as f32 * step, j as f32 * step)))
        };
        Items {
            trees: grid(2.0).map(|(x, z)| at(x, z)).collect(),
            bushes: grid(2.0).map(|(x, z)| at(x, z)).collect(),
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
        gather(&mut made, &settings(0.8, &bases(), &plants()), &|_, _| true, &|x, _| x, 5);
        let count = |list: &[Placed], lo: f32, hi: f32| list.iter().filter(|p| off(p) > lo && off(p) <= hi).count();
        assert_eq!(
            (count(&made.trees, -9.0, 0.25) + count(&made.bushes, -9.0, 0.25), count(&made.undergrowth, -9.0, 0.0)),
            (0, 0),
            "none inside"
        );
        let (was, now) = (count(&items().undergrowth, 0.0, 0.7), count(&made.undergrowth, 0.0, 0.7));
        assert!(now > 2 * was && was > 0, "{was} at its base, then {now}");
        assert_eq!(count(&made.undergrowth, 0.7, REACH), count(&items().undergrowth, 0.7, REACH), "the room they left taken again");
        let grown = made.undergrowth.iter().filter(|p| p.key == "new").collect::<Vec<_>>();
        assert!(!grown.is_empty() && grown.iter().all(|g| items().undergrowth.iter().any(|o| (o.x, o.z) == (g.x, g.z))));
        assert_eq!(count(&made.undergrowth, REACH, 99.0), count(&items().undergrowth, REACH, 99.0), "none from farther");
        assert!(made.undergrowth.iter().filter(|p| off(p) <= 0.7).any(|p| p.y == p.x), "on the ground where they went");
    }

    #[test]
    fn plants_go_only_where_they_may_and_without_a_share_nothing_moves() {
        let mut made = items();
        gather(&mut made, &settings(1.0, &bases(), &plants()), &|x, _| x < 20.0, &|_, _| 0.0, 5);
        let old = items().undergrowth;
        assert!(made.undergrowth.iter().all(|p| p.x < 20.0 || old.iter().any(|o| (o.x, o.z) == (p.x, p.z))));
        for (share, bases) in [(0.0, bases()), (1.0, Bases::default())] {
            let mut made = items();
            gather(&mut made, &settings(share, &bases, &plants()), &|_, _| true, &|_, _| 0.0, 5);
            assert_eq!(made, items());
        }
    }

    #[test]
    fn rocks_sink_by_shares_of_their_height_and_the_plants_follow_their_outline() {
        // A pyramid: 8 m wide at the ground, 4 m high.
        let c = [[-8.0f32, -4.0, -8.0], [8.0, -4.0, -8.0], [8.0, -4.0, 8.0], [-8.0, -4.0, 8.0]];
        let shape = RockShape::of(&[0, 1, 2, 3].map(|i| [c[i], c[(i + 1) % 4], [0.0, 4.0, 0.0]])).unwrap();
        let wide = |s: f32| shape.outline(s).iter().map(|p| p.0).fold(0.0, f32::max);
        assert!((wide(0.0) - 3.8).abs() < 1e-3 && (wide(0.4) - 2.4).abs() < 1e-3 && (wide(0.8) - 0.8).abs() < 1e-3, "narrower as it sinks");
        let bases = Bases::from([("rock".to_owned(), shape)]);
        let mut rocks =
            (0..50).map(|i| Placed { key: "rock".into(), x: i as f32, y: 10.0, scale: 2.0, ..Placed::default() }).collect::<Vec<_>>();
        sink(&mut rocks, (0.1, 0.6), &bases, 3);
        let deep = rocks.iter().map(|r| (10.0 - r.y) / 8.0).collect::<Vec<_>>();
        assert!(deep.iter().all(|d| (0.1..=0.6).contains(d)), "{deep:?}");
        assert!(deep.iter().any(|d| *d < 0.25) && deep.iter().any(|d| *d > 0.45), "at different depths");
    }
}
