//! The ground a battle map's tiles need under them (Creative Assembly's guide to Terry, "Low Frequency Map"): level under settlements,
//! ports, crossings, fords, swamps and a lake's water, at the beach's height along the shore. What is off is found ([`Beds::find`]) and put
//! right ([`Beds::apply`]); the rivers that climb on their way to the sea are only told of (the game's own map has them too).
//!
//! How far each reaches was measured in the heights of the game's `main_attila_map` (docs/re/terry.md, "The heights under the tiles").

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::PathBuf;

use wce_terrain::lf_edit::LfStroke;
use wce_terrain::paged::PagedU16;
use wce_tile::battle_map::context::{MapPlacement, PlacedMap};
use wce_tile::battle_map::fill::rotate_in_tile_space;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::tile_project::TileProject;

use super::town_tiles::{Facing, Lie, SIDE, levelled};

/// The heights the game's maps keep under the coasts and the ports (metres; the guide's).
pub const BEACH: f64 = 1.88144;
pub const PORT: f64 = 0.141909;

/// Off by no more is let be (metres).
pub const TOLERANCE: f64 = 1.0;

/// A sea lying higher everywhere (metres) is a lake painted with the sea's tiles: its shores and ports have heights of their own.
const SEA: f64 = 20.0;

/// The most of the way for a sample that goes with a tile's ground but isn't held to it: the game's own maps leave it as it comes.
const LOOSE: f64 = 0.99;

/// A river that climbs no more on its way down is let be (metres): one step in five climbs over a metre on the game's own map.
const RIVER: f64 = 5.0;

/// A swamp less even than this over most of its ground (metres) isn't made level: the land about it would be torn.
const SWAMP: f64 = 10.0;

/// What needs its ground so. Where two meet, the ground is the first one's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Port,
    Settlement,
    Crossing,
    Ford,
    Beach,
    Mouth,
    Lake,
    Swamp,

    /// A stretch of a river that climbs towards the sea: not put right.
    River,
}

impl Kind {
    pub const ALL: [Self; 9] =
        [Self::Settlement, Self::Port, Self::Beach, Self::Mouth, Self::Ford, Self::Crossing, Self::Lake, Self::Swamp, Self::River];
}

/// A tile (or a swamp, or a stretch of a river) and what its ground is off by.
#[derive(Clone, Debug, PartialEq)]
pub struct Bed {
    pub kind: Kind,

    /// The tile: its set and size.
    pub name: String,

    /// The cells it covers (x0, y0, x1, y1; the ends not in it).
    pub cells: [i32; 4],

    /// The most its ground is off by; how much a river climbs (metres).
    pub off: f64,

    /// The height it goes to; that a river climbs to (metres).
    pub to: f64,

    /// Why it can't be put right here; empty: it can.
    pub left: &'static str,

    /// The samples it moves (their index in the field, row by row) and how much of the way.
    samples: Vec<(u32, f32)>,
}

impl Bed {
    pub fn centre(&self) -> (i32, i32) {
        ((self.cells[0] + self.cells[2]) / 2, (self.cells[1] + self.cells[3]) / 2)
    }

    pub fn within(&self, r: [f64; 4]) -> bool {
        let c = self.cells.map(f64::from);
        c[0] < r[2] && c[2] > r[0] && c[1] < r[3] && c[3] > r[1]
    }
}

/// What a map's ground is off by, the worst first in each kind.
#[derive(Clone, Debug, Default)]
pub struct Beds {
    pub list: Vec<Bed>,

    /// Metres as raw values: `raw = (metres + offset) * per`.
    per: f64,
    offset: f64,
}

const UNEVEN: &str = "too uneven to be made level whole: the land about it would be torn. Sculpt it, or paint it smaller";
const NO_WATER: &str = "its tile is in no project or kit, so where its water is isn't known";
const CLIMBS: &str = "a river is not put right by itself: sculpt its bed down towards the sea";

/// The place of a tile's set in the rules.
fn kind_of(db: &TileDatabase, set: &str) -> Option<Kind> {
    let link = db.set_from_name(set).map(|s| db.sets[s].link_name().to_lowercase());
    match set {
        "river_ford" => Some(Kind::Ford),
        "river_crossing" => Some(Kind::Crossing),
        "river_mouth" => Some(Kind::Mouth),
        "lakes" => Some(Kind::Lake),
        "sea_coast" | "sea_coast_landing" => Some(Kind::Beach),
        // (A mod's settlements are sets of its own: `tdd_settlement_elven_cities`.)
        _ if set.contains("settlement") && (set.contains("ports") || link.as_deref() == Some("sea_coast")) => Some(Kind::Port),
        _ if set.contains("settlement") => Some(Kind::Settlement),
        _ if ["swamp", "marsh"].iter().any(|w| set.contains(w)) => Some(Kind::Swamp),
        _ => None,
    }
}

/// `terrain\tiles\battle\<set>\<size>`: the set and the size.
fn set_and_size(location: &str) -> (String, String) {
    let parts: Vec<&str> = location.split(['\\', '/']).filter(|p| !p.is_empty()).skip(3).collect();
    let last = parts.get(1..).map(|p| p.join("/")).unwrap_or_default();
    (parts.first().copied().unwrap_or_default().to_lowercase(), last)
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of the way a shore's sample goes, by how far from the sea it is (samples): the game's are at the beach's height for three
/// samples, and free after six. Many on the sea's very edge go down with its floor.
fn shore(d: f64) -> f64 {
    if d < 0.5 { LOOSE } else { smooth((6.0 - d) / 3.5) }
}

/// A ford's, by how far from its middle (samples).
fn ford(d: f64) -> f64 {
    smooth((6.0 - d) / 3.5)
}

/// How far a sample is from a rectangle of samples.
fn away(r: [i32; 4], x: i32, y: i32) -> f64 {
    f64::from((r[0] - x).max(x - r[2]).max(0)).hypot(f64::from((r[1] - y).max(y - r[3]).max(0)))
}

/// The map as the rules read it.
struct Ground<'a> {
    db: &'a TileDatabase,
    placed: &'a PlacedMap,
    v: &'a [u16],

    /// The field's size, and its samples a cell.
    size: (i32, i32),
    step: i32,

    /// The placement on each cell; its set's place in `sets`.
    cells: Vec<u32>,
    sets: Vec<String>,
    set_of: Vec<u16>,

    /// The sea's cells, but those of lakes painted with its tiles.
    sea: HashSet<(i32, i32)>,
}

const NONE: u32 = u32::MAX;

impl<'a> Ground<'a> {
    fn new(db: &'a TileDatabase, placed: &'a PlacedMap, v: &'a [u16], size: (i32, i32)) -> Self {
        let (w, h) = (placed.width as i32, placed.height as i32);
        let mut cells = vec![NONE; (w * h) as usize];
        let (mut sets, mut by_location): (Vec<String>, HashMap<&str, u16>) = (vec![], HashMap::new());
        let mut set_of = Vec::with_capacity(placed.placements.len());
        for (n, p) in placed.placements.iter().enumerate() {
            let set = *by_location.entry(&p.location).or_insert_with(|| {
                let (set, _) = set_and_size(&p.location);
                sets.iter().position(|s| *s == set).unwrap_or_else(|| {
                    sets.push(set);
                    sets.len() - 1
                }) as u16
            });
            set_of.push(set);
            let r = p.rect();
            for y in r[1].max(0)..r[3].min(h) {
                for x in r[0].max(0)..r[2].min(w) {
                    cells[(y * w + x) as usize] = n as u32;
                }
            }
        }

        let mut g = Self { db, placed, v, size, step: size.0 / w.max(1), cells, sets, set_of, sea: HashSet::new() };
        let low = |c: &(i32, i32)| g.index(c.0 * g.step + g.step / 2, c.1 * g.step + g.step / 2).is_some_and(|i| g.height(i) <= SEA);
        let seas = g.bodies(|s| s == "sea");
        g.sea = seas.into_iter().filter(|b| b.iter().any(low)).flatten().collect();
        g
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let (w, h) = (self.placed.width as i32, self.placed.height as i32);
        let on = x >= 0 && y >= 0 && x < w && y < h;
        on.then(|| self.cells[(y * w + x) as usize]).filter(|&n| n != NONE).map(|n| n as usize)
    }

    fn set(&self, n: usize) -> &str {
        &self.sets[usize::from(self.set_of[n])]
    }

    fn is_sea(&self, x: i32, y: i32) -> bool {
        self.sea.contains(&(x, y))
    }

    fn metres(&self, raw: f64) -> f64 {
        raw * self.placed.lf_height / 65535.0 - self.placed.vertical_offset
    }

    fn index(&self, x: i32, y: i32) -> Option<u32> {
        (x >= 0 && y >= 0 && x < self.size.0 && y < self.size.1).then(|| (y * self.size.0 + x) as u32)
    }

    fn height(&self, i: u32) -> f64 {
        self.metres(f64::from(self.v[i as usize]))
    }

    fn rect(&self, p: &MapPlacement) -> [i32; 4] {
        p.rect().map(|c| c * self.step)
    }

    /// The samples of a rectangle and `past` samples about it, by a weight; those past it only where no sea is.
    fn about(&self, r: [i32; 4], past: i32, weight: impl Fn(i32, i32) -> f64) -> Vec<(u32, f32)> {
        let mut out = vec![];
        for y in r[1] - past..=r[3] + past {
            for x in r[0] - past..=r[2] + past {
                let (Some(i), k) = (self.index(x, y), weight(x, y)) else { continue };
                let inside = x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3];
                if k > 0.0 && (inside || !self.by_the_sea(x, y)) {
                    out.push((i, k as f32));
                }
            }
        }
        out
    }

    /// Whether a sample is of a sea's or a coast's cell: they have heights of their own.
    fn by_the_sea(&self, x: i32, y: i32) -> bool {
        let about = |v: i32| [(v - 1).div_euclid(self.step), v.div_euclid(self.step)];
        about(y).iter().any(|&cy| {
            about(x).iter().any(|&cx| self.at(cx, cy).is_some_and(|n| self.set(n) == "sea" || self.set(n).starts_with("sea_coast")))
        })
    }

    /// The middle height of the samples moved all the way.
    fn middle(&self, samples: &[(u32, f32)]) -> f64 {
        let mut v: Vec<u16> = samples.iter().filter(|s| s.1 >= 1.0).map(|s| self.v[s.0 as usize]).collect();
        v.sort_unstable();
        v.get(v.len() / 2).map_or(0.0, |&r| self.metres(f64::from(r)))
    }

    fn settlement(&self, p: &MapPlacement) -> Vec<(u32, f32)> {
        let (r, past) = (self.rect(p), 2 * self.step);
        self.about(r, past, |x, y| smooth(1.0 - away(r, x, y) / f64::from(past)))
    }

    fn port(&self, p: &MapPlacement) -> Vec<(u32, f32)> {
        let (r, c) = (self.rect(p), p.rect());
        // The sea is where most of the cells beside it are sea.
        let sea = |f: Facing| {
            let beside = |k: i32| match f {
                Facing::North => (c[0] + k, c[1] - 1),
                Facing::South => (c[0] + k, c[3]),
                Facing::West => (c[0] - 1, c[1] + k),
                Facing::East => (c[2], c[1] + k),
            };
            (0..SIDE).filter(|&k| self.is_sea(beside(k).0, beside(k).1)).count()
        };
        let facing = Facing::ALL.into_iter().max_by_key(|&f| sea(f)).filter(|&f| sea(f) > 0);
        let Some(f) = facing.filter(|_| (p.w, p.h) == (SIDE, SIDE)) else { return vec![] };
        let cell = |v: i32, from: i32| f64::from(v - from) / f64::from(self.step);
        // The game's are level from the second cell off the sea to the last but one, and a cell in from the sides.
        self.about(r, 2 * self.step, |x, y| {
            let (x, y) = (cell(x, r[0]), cell(y, r[1]));
            let (along, inland) = f.from_sea(x, y);
            let k = levelled(x, y, Lie::Coast(f));
            if (1.0..=7.0).contains(&along) && (2.0..=6.5).contains(&inland) { k } else { k.min(LOOSE) }
        })
    }

    fn coast(&self, p: &MapPlacement) -> Vec<(u32, f32)> {
        let (c, r) = (p.rect(), self.rect(p));
        let near = (c[1] - 2..c[3] + 2).flat_map(|y| (c[0] - 2..c[2] + 2).map(move |x| (x, y)));
        let s = self.step;
        let sea: Vec<[i32; 4]> = near.filter(|&(x, y)| self.is_sea(x, y)).map(|(x, y)| [x * s, y * s, (x + 1) * s, (y + 1) * s]).collect();
        self.about(r, 0, |x, y| shore(sea.iter().map(|&q| away(q, x, y)).fold(f64::INFINITY, f64::min)))
    }

    fn across(&self, p: &MapPlacement, ford_only: bool) -> Vec<(u32, f32)> {
        let r = self.rect(p);
        let mid = (f64::from(r[0] + r[2]) / 2.0, f64::from(r[1] + r[3]) / 2.0);
        let past = self.step / 2;
        self.about(r, if ford_only { 0 } else { past }, |x, y| {
            if ford_only {
                ford((f64::from(x) - mid.0).hypot(f64::from(y) - mid.1))
            } else {
                smooth(1.0 - away(r, x, y) / f64::from(past + 1))
            }
        })
    }

    /// The samples under a lake's water and one about them, from its tile's own ground (`water`: [`Self::water`]).
    fn lake(&self, p: &MapPlacement, water: &HashSet<(i32, i32)>) -> Vec<(u32, f32)> {
        let to_map = p.to_map();
        let metres = wce_tile::battle_map::context::CELL / f64::from(self.step);
        let on: HashSet<(i32, i32)> = water
            .iter()
            .map(|&(x, z)| {
                let (x, y) = to_map.apply(f64::from(x) * metres, f64::from(z) * metres);
                ((x * f64::from(self.step)).round() as i32, (y * f64::from(self.step)).round() as i32)
            })
            .collect();
        let mut best: HashMap<(i32, i32), f64> = HashMap::new();
        for &(x, y) in &on {
            for dy in -3i32..=3 {
                for dx in -3i32..=3 {
                    let k = smooth((4.0 - f64::from(dx).hypot(f64::from(dy))) / 3.0);
                    let b = best.entry((x + dx, y + dy)).or_default();
                    *b = b.max(k);
                }
            }
        }
        best.into_iter().filter(|b| b.1 > 0.0).filter_map(|((x, y), k)| Some((self.index(x, y)?, k as f32))).collect()
    }

    /// Where a lake's tile has its ground under its water, on the heights' grid from its corner.
    fn water(&self, p: &MapPlacement, roots: &[PathBuf]) -> HashSet<(i32, i32)> {
        let rel = format!("{}/{}", p.location.replace('\\', "/"), p.variation);
        let dir = roots.iter().map(|r| r.join(&rel)).find(|d| d.join("tile.ted").is_file());
        let Some((text, tile)) = dir.and_then(|d| Some((std::fs::read_to_string(d.join("tile.ted")).ok()?, TileProject::open(&d).ok()?)))
        else {
            return HashSet::new();
        };

        let planes = text.split('<').filter(|t| t.starts_with("SIMPLE_MESH_INSTANCE") && t.to_lowercase().contains("water_plane"));
        let level = planes.filter_map(plane_height).fold(f64::NEG_INFINITY, f64::max);
        let metres = wce_tile::battle_map::context::CELL / f64::from(self.step);
        let all = (0..=p.h * self.step).flat_map(|z| (0..=p.w * self.step).map(move |x| (x, z)));
        all.filter(|&(x, z)| tile.height_at(f64::from(x) * metres, f64::from(z) * metres) < level).collect()
    }

    /// The cells of some sets that touch, together.
    fn bodies(&self, of: impl Fn(&str) -> bool) -> Vec<Vec<(i32, i32)>> {
        let (w, h) = (self.placed.width as i32, self.placed.height as i32);
        let kinds: Vec<bool> = self.sets.iter().map(|s| of(s)).collect();
        let is = |x: i32, y: i32| self.at(x, y).is_some_and(|n| kinds[usize::from(self.set_of[n])]);
        let mut seen = vec![false; (w * h) as usize];
        let mut out = vec![];
        for at in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
            if !is(at.0, at.1) || std::mem::replace(&mut seen[(at.1 * w + at.0) as usize], true) {
                continue;
            }
            let (mut all, mut next) = (vec![], vec![at]);
            while let Some((x, y)) = next.pop() {
                all.push((x, y));
                let beside = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)];
                next.extend(beside.into_iter().filter(|&(x, y)| is(x, y) && !std::mem::replace(&mut seen[(y * w + x) as usize], true)));
            }
            out.push(all);
        }
        out
    }

    fn swamp(&self, cells: &[(i32, i32)]) -> Vec<(u32, f32)> {
        let mut best: HashMap<u32, f32> = HashMap::new();
        let on: HashSet<(i32, i32)> = cells.iter().copied().collect();
        // Its rim is loose.
        let rim = |x: i32, y: i32| {
            let about = |v: i32| [(v - 1).div_euclid(self.step), v.div_euclid(self.step)];
            about(y).iter().any(|&cy| about(x).iter().any(|&cx| !on.contains(&(cx, cy))))
        };
        for &(x, y) in cells {
            let s = self.step;
            let r = [x * s, y * s, (x + 1) * s, (y + 1) * s];
            for (i, k) in self.about(r, s, |x, y| smooth(1.0 - away(r, x, y) / f64::from(s)).min(if rim(x, y) { LOOSE } else { 1.0 })) {
                let b = best.entry(i).or_default();
                *b = b.max(k);
            }
        }
        best.into_iter().collect()
    }

    /// The stretches of the rivers that climb on their way down. Each tile's way down is the one that climbs least, over the tiles' links,
    /// to where a river ends: a mouth, or an end that is no source and that the river comes down to (into a lake, off the map); for a river
    /// with neither, where it is lowest. The heights are those where one tile's river meets the next's.
    fn climbs(&self) -> Vec<Bed> {
        let river = self.db.set_from_name("river");
        let by_location: HashMap<String, usize> = self.db.tiles.iter().enumerate().map(|(i, t)| (norm(&t.location), i)).collect();
        // Each river tile's neighbours over its links, with the height where they meet.
        let mut links: HashMap<usize, Vec<(usize, (i32, i32))>> = HashMap::new();
        let mut known: HashMap<&str, Option<usize>> = HashMap::new();
        for (n, p) in self.placed.placements.iter().enumerate() {
            let tile = *known.entry(&p.location).or_insert_with(|| {
                let t = by_location.get(&norm(&p.location)).copied()?;
                self.db.tiles[t].links.iter().any(|l| l.set.is_some() && l.set == river).then_some(t)
            });
            let Some(t) = tile else { continue };
            for l in self.db.tiles[t].links.iter().filter(|l| l.set == river) {
                let (x, y) = rotate_in_tile_space(p.w, p.h, p.rotation, l.x, l.y);
                let (x, y) = (p.x + x, p.y + y);
                if let Some(k) = self.at(x, y).filter(|&k| k != n) {
                    links.entry(n).or_default().push((k, (x, y)));
                }
            }
        }

        // Both ways only; where they meet: between the two tiles' link cells.
        let mut joins: HashMap<usize, Vec<(usize, f64)>> = HashMap::new();
        for (&n, to) in &links {
            for &(k, there) in to {
                let back = links.get(&k).and_then(|b| b.iter().find(|b| b.0 == n));
                let Some(&(_, here)) = back else { continue };
                let mid = |a: i32, b: i32| (a + b + 1) * self.step / 2;
                if let Some(i) = self.index(mid(here.0, there.0), mid(here.1, there.1)) {
                    joins.entry(n).or_default().push((k, self.height(i)));
                }
            }
        }

        let mut order: Vec<usize> = joins.keys().copied().collect();
        order.sort_unstable();
        let ends = |&n: &usize| {
            let set = self.set(n);
            let far = |k: usize| joins[&k].iter().filter(|j| j.0 != n).map(|j| j.1).fold(f64::NEG_INFINITY, f64::max);
            let end = !set.starts_with("river_start") && joins[&n].len() == 1 && joins[&n][0].1 < far(joins[&n][0].0);
            end || kind_of(self.db, set) == Some(Kind::Mouth)
        };
        let mut ways = Ways::default();
        ways.from(order.iter().copied().filter(ends), &joins);
        let low = |n: usize| joins[&n].iter().map(|j| j.1).fold(f64::INFINITY, f64::min);
        let mut rest: Vec<usize> = order.iter().copied().filter(|n| !ways.down.contains_key(n)).collect();
        rest.sort_by(|&a, &b| low(a).total_cmp(&low(b)).then(a.cmp(&b)));
        for n in rest {
            if !ways.down.contains_key(&n) {
                ways.from([n], &joins);
            }
        }

        // The stretches that climb, each from the tile nothing climbs into on down; two that come together are the one that climbs more.
        let (ways, joins) = (&ways, &joins);
        let above = |n: usize| joins[&n].iter().filter(move |j| ways.is_down(j.0, n));
        let comes = move |n: usize| above(n).map(|j| j.1).reduce(f64::min);
        let climbs = move |n: usize| ways.down[&n].zip(comes(n)).is_some_and(|((_, leaves), c)| leaves > c);
        let mut runs = vec![];
        for &first in order.iter().filter(|&&n| climbs(n) && !above(n).any(|j| climbs(j.0))) {
            let from = comes(first).unwrap_or_default();
            let (mut last, mut height) = (first, from);
            while let Some((next, leaves)) = ways.down[&last].filter(|d| d.1 > height) {
                height = leaves;
                if ways.down[&next].is_none_or(|d| d.1 <= height) {
                    break;
                }
                last = next;
            }
            runs.push((height - from, height, first, last));
        }
        runs.retain(|r| r.0 > RIVER);
        runs.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
        let mut ended = HashSet::new();
        runs.retain(|r| ended.insert(r.3));
        runs.into_iter().map(|(off, to, first, last)| self.climb(off, to, first, last)).collect()
    }

    fn climb(&self, off: f64, to: f64, first: usize, last: usize) -> Bed {
        let (a, b) = (self.placed.placements[first].rect(), self.placed.placements[last].rect());
        let cells = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        Bed { kind: Kind::River, name: self.set(first).to_owned(), cells, off, to, left: CLIMBS, samples: vec![] }
    }
}

/// The rivers' ways down.
#[derive(Default)]
struct Ways {
    /// The next tile down and the height where the river leaves for it; none: it ends there.
    down: HashMap<usize, Option<(usize, f64)>>,
}

impl Ways {
    /// The tiles up from these, each by the way down that climbs least (then the shortest).
    fn from(&mut self, ends: impl IntoIterator<Item = usize>, joins: &HashMap<usize, Vec<(usize, f64)>>) {
        // Millimetres climbed, tiles gone through, the tile, and its way down.
        type Step = Reverse<(u64, u32, usize, Option<(usize, u64)>)>;
        let mut next: BinaryHeap<Step> = ends.into_iter().map(|n| Reverse((0, 0, n, None))).collect();
        while let Some(Reverse((climbed, far, n, way))) = next.pop() {
            if self.down.contains_key(&n) {
                continue;
            }
            let leaves = way.map(|(k, bits)| (k, f64::from_bits(bits)));
            self.down.insert(n, leaves);
            for &(k, h) in joins.get(&n).into_iter().flatten().filter(|j| !self.down.contains_key(&j.0)) {
                let more = leaves.map_or(0.0, |l| (l.1 - h).max(0.0));
                next.push(Reverse((climbed + (more * 1000.0) as u64, far + 1, k, Some((n, h.to_bits())))));
            }
        }
    }

    fn is_down(&self, from: usize, to: usize) -> bool {
        self.down.get(&from).copied().flatten().is_some_and(|d| d.0 == to)
    }
}

fn norm(location: &str) -> String {
    location.replace('/', "\\").trim_matches('\\').to_lowercase()
}

/// A `.ted` instance's height.
fn plane_height(tag: &str) -> Option<f64> {
    let i = tag.find(" position=\"")? + 11;
    let v = tag[i..].split('"').next()?.trim_start_matches("vector(").trim_end_matches(')');
    v.split(',').nth(1)?.trim().parse().ok()
}

impl Beds {
    /// What the ground of a battle map is off by. `roots`: the kits' `raw_data` folders, in the data source order (the lakes' tiles).
    pub fn find(db: &TileDatabase, placed: &PlacedMap, field: &PagedU16, roots: &[PathBuf]) -> Self {
        let samples = field.grid().read();
        let g = Ground::new(db, placed, &samples, (field.width() as i32, field.height() as i32));
        let out = Self { list: vec![], per: 65535.0 / placed.lf_height.max(1e-6), offset: placed.vertical_offset };
        if placed.width == 0 || g.step < 2 || g.size.1 != placed.height as i32 * g.step {
            return out;
        }

        let kinds: Vec<Option<Kind>> = g.sets.iter().map(|s| kind_of(db, s)).collect();
        let mut all: Vec<Bed> = vec![];
        let mut water: HashMap<(&str, &str), HashSet<(i32, i32)>> = HashMap::new();
        for (n, p) in placed.placements.iter().enumerate() {
            let Some(kind) = kinds[usize::from(g.set_of[n])] else { continue };
            let mut left = "";
            let samples = match kind {
                Kind::Settlement => g.settlement(p),
                Kind::Port => g.port(p),
                Kind::Beach | Kind::Mouth => g.coast(p),
                Kind::Ford => g.across(p, true),
                Kind::Crossing => g.across(p, false),
                Kind::Lake => {
                    let water = water.entry((&p.location, &p.variation)).or_insert_with(|| g.water(p, roots));
                    left = if water.is_empty() { NO_WATER } else { "" };
                    g.lake(p, water)
                }
                Kind::Swamp | Kind::River => continue,
            };
            let to = match kind {
                Kind::Port => PORT,
                Kind::Beach | Kind::Mouth => BEACH,
                _ => g.middle(&samples),
            };
            let (set, size) = set_and_size(&p.location);
            all.push(Bed { kind, name: format!("{set}, {size}"), cells: p.rect(), off: 0.0, to, left, samples });
        }

        for cells in g.bodies(|s| kind_of(db, s) == Some(Kind::Swamp)) {
            let samples = g.swamp(&cells);
            // (A narrow one is all rim.)
            if samples.iter().all(|s| s.1 < 1.0) {
                continue;
            }
            let mut v: Vec<f64> = samples.iter().filter(|s| s.1 >= 1.0).map(|s| g.height(s.0)).collect();
            v.sort_by(f64::total_cmp);
            let uneven = v[(v.len() - 1) * 9 / 10] - v[v.len() / 10] > SWAMP;
            let r =
                cells.iter().fold([i32::MAX, i32::MAX, 0, 0], |r, c| [r[0].min(c.0), r[1].min(c.1), r[2].max(c.0 + 1), r[3].max(c.1 + 1)]);
            let name = g.at(cells[0].0, cells[0].1).map_or_else(String::new, |n| format!("{}, {} cells", g.set(n), cells.len()));
            let left = if uneven { UNEVEN } else { "" };
            all.push(Bed { kind: Kind::Swamp, name, cells: r, off: 0.0, to: g.middle(&samples), left, samples });
        }

        // A sample two of them move is the one's that moves it all the way (the first kind's), else the one's that moves it more.
        let mut whose: HashMap<u32, (f32, Kind, u32)> = HashMap::new();
        for (n, b) in all.iter().enumerate() {
            for &(i, k) in &b.samples {
                let e = whose.entry(i).or_insert((k, b.kind, n as u32));
                if k > e.0 || (k == e.0 && b.kind < e.1) {
                    *e = (k, b.kind, n as u32);
                }
            }
        }

        for (n, b) in all.iter_mut().enumerate() {
            b.samples.retain(|s| whose[&s.0].2 == n as u32);
            b.samples.sort_unstable_by_key(|s| s.0);
            b.off = b.samples.iter().filter(|s| s.1 >= 1.0).map(|s| (g.height(s.0) - b.to).abs()).fold(0.0, f64::max);
        }

        all.retain(|b| b.off > TOLERANCE || b.left == NO_WATER);
        all.extend(g.climbs());
        all.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.off.total_cmp(&a.off)).then(a.cells.cmp(&b.cells)));
        Self { list: all, ..out }
    }

    /// Puts the ground right under those of them; how many samples changed.
    pub fn apply(&self, which: impl Fn(&Bed) -> bool, field: &mut PagedU16, stroke: &mut LfStroke) -> usize {
        let mut changed = 0;
        let w = field.width();
        for b in self.list.iter().filter(|b| b.left.is_empty() && which(b)) {
            let to = (b.to + self.offset) * self.per;
            for &(i, k) in &b.samples {
                let (x, y) = (i % w, i / w);
                let was = f64::from(field.at(x, y));
                let now = (was + (to - was) * f64::from(k)).round().clamp(0.0, 65535.0) as u16;
                changed += usize::from(stroke.set(field, x, y, now));
            }
        }
        changed
    }
}

#[cfg(test)]
#[path = "bedding_test.rs"]
mod tests;
