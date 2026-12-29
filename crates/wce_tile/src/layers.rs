//! A biome's layers (docs/plans/shore_biomes.md, step 2): what a biome lays, one kind of thing each, over a region (an area, a water's
//! edge), and the one generator that lays them.
//!
//! - **Grid layers** draw on a half-metre grid over the region: each place of it ([`CELL`]) takes its numbers from the seed and the place
//!   ([`cell_numbers`]), so a place keeps what it has when something elsewhere changes. A layer holds where its zone holds (ranges of the
//!   signed distance to the region's edge, the depth under the water, the height over it), as many as its density, thinned by its clumps
//!   (a smooth noise over a threshold: the reed beds, the stones' runs), its thinning up a bank and its edge band (an area's boundary).
//!   Layers of salt 0 **share** a place: its numbers and its spot, and the first of them that places there takes it, in order. Other
//!   layers draw on their own (their own numbers, their own spot), each at most one thing a place.
//! - **Edge layers** are walked along a water's edge every few metres, either side of a river: a decal over the waterline, a clump of
//!   decals under the water, a rock along the bank.
//!
//! What is not a layer (a river's fords, cliff banks, rapids) is the region's [`Features`]: they take places of the grid, skip stretches of
//! the walk, and lay their own things at its stations.

use crate::placing::Placed;
use crate::scatter::{cell_numbers, noise};
use crate::vegetation_sets::VegetationSet;

/// The grid's cell, metres: one draw a cell.
pub const CELL: f32 = 0.5;

/// What a layer's things are in the tile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Vegetation,
    Building,
    Decal,
    Vfx,
}

/// The amounts a layer may be scaled by (a water's shore settings: the Inspector's rows); none: not scaled, always on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    None,
    Reeds,
    Stones,
    Decals,
    BedDecals,
}

/// How many [`Group`]s there are.
pub const GROUPS: usize = 5;

/// The amounts of the groups at a place (0 .. 1; [`Group::None`]'s is 1).
pub type Amounts = [f32; GROUPS];

/// Every amount 1.
pub const FULL: Amounts = [1.0; GROUPS];

/// Which of a place's numbers: the first four of its hash (A .. D), the next four (E .. H) another hash's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Num {
    A,
    B,
    C,
    #[default]
    D,
    E,
    F,
    G,
    H,
}

/// A range of a value, either end open (none: any), either end excluded or not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Span {
    pub lo: Option<f32>,
    pub hi: Option<f32>,
    pub lo_open: bool,
    pub hi_open: bool,
}

impl Span {
    /// Any value.
    pub const ANY: Span = Span { lo: None, hi: None, lo_open: false, hi_open: false };

    /// `lo ..= hi`.
    #[must_use]
    pub const fn closed(lo: f32, hi: f32) -> Self {
        Self { lo: Some(lo), hi: Some(hi), lo_open: false, hi_open: false }
    }

    /// `..= hi` and `.. hi`.
    #[must_use]
    pub const fn at_most(hi: f32) -> Self {
        Self { lo: None, hi: Some(hi), lo_open: false, hi_open: false }
    }

    #[must_use]
    pub const fn under(hi: f32) -> Self {
        Self { lo: None, hi: Some(hi), lo_open: false, hi_open: true }
    }

    /// Over `lo` (excluded), up to `hi` (included; none: any).
    #[must_use]
    pub const fn over(lo: f32, hi: Option<f32>) -> Self {
        Self { lo: Some(lo), hi, lo_open: true, hi_open: false }
    }

    /// Whether a value is in it (NaN is in none but [`Span::ANY`]).
    #[must_use]
    pub fn holds(&self, v: f32) -> bool {
        self.lo.is_none_or(|lo| if self.lo_open { v > lo } else { v >= lo })
            && self.hi.is_none_or(|hi| if self.hi_open { v < hi } else { v <= hi })
    }
}

/// A layer's clumps: where a smooth noise (`size` metres across, of the seed with `salt`) is over a threshold (`base` less the amount
/// times `factor`: more of the shore taken the more there is), thinning over `soft` of its range past it (0: a hard edge). On a ford's
/// water past its first 2 m, the factor is `ford`'s (a ford's crossing kept open).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clump {
    pub salt: u64,
    pub size: f32,
    pub base: f32,
    pub factor: f32,
    pub soft: f32,
    pub ford: Option<f32>,
}

impl Clump {
    /// How much of a clump a place is (0 .. 1).
    fn heart(&self, seed: u64, x: f32, z: f32, amount: f32, ford: bool) -> f32 {
        let n = noise(seed ^ self.salt, x, z, self.size);
        let threshold = match self.ford {
            Some(f) if ford => self.base - amount * f,
            _ => self.base - amount * self.factor,
        };
        if self.soft > 0.0 {
            ((n - threshold) / self.soft).clamp(0.0, 1.0)
        } else if n > threshold {
            1.0
        } else {
            0.0
        }
    }
}

/// An area's edge band (metres in from its boundary): at the boundary a layer is `density` times as dense and `scale` times as big as
/// inside; smoothly between.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Band {
    pub width: f32,
    pub density: f32,
    pub scale: f32,
}

impl Band {
    /// How far in a place is: 0 at the boundary, 1 from the band's inner side, smoothly between (`edge`: negative inside).
    fn depth(&self, edge: f32) -> f32 {
        if self.width <= 0.0 {
            return 1.0;
        }

        let t = (-edge / self.width).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How a layer picks its key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// The list's key at the number times its length.
    Index(Num),

    /// The list's key at the number times `stride` (wrapped).
    Stride(Num, f32),

    /// Mostly one by a coarse noise (each clump mostly of one kind), else (the number over `keep`) one by the number times `stride`.
    Kinds { salt: u64, size: f32, keep: f32, num: Num, stride: f32 },

    /// By the set's weights (and its entries' own sizes).
    Weighted(Num),
}

/// A thing's size: `base` and `spread` times a number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub base: f32,
    pub spread: f32,
    pub num: Num,
}

impl Size {
    pub const ONE: Size = Size { base: 1.0, spread: 0.0, num: Num::D };
}

/// Where a thing stands: on the ground, sunk by some metres; or floating on the water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stand {
    Ground(f32),
    Water,
}

/// How a grid layer draws: a place takes one where its number is under the chance (`Low`) or over one less it (`High`: layers sharing
/// a place draw from either end of its number).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Draw {
    #[default]
    Low,
    High,
}

/// A grid layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// 0: it shares its places with the other layers of salt 0 (their numbers and spots; the first to place takes it); else its own.
    pub salt: u64,
    pub draw: Draw,

    /// Per square metre where everything holds; times its group's amount if `by_amount`.
    pub density: f32,
    pub by_amount: bool,

    /// Where it holds: the signed distance to the region's edge (metres, negative inside the water or the area), the depth under the
    /// water and the height over it (no water: NaN, in none but any).
    pub edge: Span,
    pub depth: Span,
    pub over: Span,

    pub clump: Option<Clump>,

    /// Thinner away from the water: none past this many metres out from its edge, linearly.
    pub thin: Option<f32>,

    pub band: Option<Band>,

    /// Metres from the layer's others at least.
    pub spacing: f32,

    pub pick: Pick,
    pub size: Size,
    pub yaw: Num,
    pub stand: Stand,

    /// Whether a place it draws at but may not lay (`blocked`) is taken all the same (nothing else there).
    pub blocked_takes: bool,

    /// None where units leave a ford (its banks past its ends).
    pub off_ford_banks: bool,

    /// Taken away when within this many metres of a thing of the layer named (after everything is laid).
    pub clear_of: Option<(String, f32)>,

    /// The ground's slope (degrees) it lays on, as a weight on its chance (none: any).
    pub slope: Option<crate::texture_rules::Range>,
}

/// How likely an edge layer lays at a station: its number under (`Low`) or over one less (`High`) its group's amount times `factor`
/// (at most `cap`), where a noise along the edge is in a range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chance {
    pub num: Num,
    pub draw: Draw,
    pub factor: f32,
    pub cap: Option<f32>,
    pub noise: Option<(u64, f32, Span)>,
}

/// Where along a station's line out from the water an edge layer lays: from the waterline (`waterline`; none there: nothing) or the
/// water's drawn edge, `base` metres, and `size_frac` of the thing's size and `num_frac` of a number further out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    pub waterline: bool,
    pub base: f32,
    pub size_frac: f32,
    pub num_frac: f32,
    pub num: Num,
}

/// What an edge layer lays at a station.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// One thing: its size (its scale), how deep it is sunk, its turn off the edge's way (degrees, times a number less a half).
    Single { size: Size, sink: f32, turn: Option<(f32, Num)> },

    /// Three to six decals round the place, up to `radius` metres off, overlapping (most of one kind).
    Clump { radius: f32 },
}

/// An edge layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub salt: u64,

    /// The station's numbers' second coordinate on a river's right side and on its left (a lake's outline: the second).
    pub ids: [i64; 2],

    pub chance: Chance,
    pub offset: Offset,
    pub shape: Shape,
    pub pick: Pick,

    /// None by a ford (where units step on and off it).
    pub off_fords: bool,
}

/// How a layer lays.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Grid(Grid),
    Edge(Edge),
}

/// A layer: its name, the list its things go to (`bucket`: the caller's), what they are, its group, its keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub bucket: String,
    pub kind: Kind,
    pub group: Group,

    /// What it lays: a set by name, or keys of its own (resolved by the caller: [`Keys::of_props`]).
    pub keys: crate::biomes::Props,
    pub place: Place,
}

/// A layer's keys: a list (for [`Pick::Index`], [`Pick::Stride`], [`Pick::Kinds`]) and a set (for [`Pick::Weighted`]).
#[derive(Clone, Debug, Default)]
pub struct Keys {
    pub list: Vec<String>,
    pub set: VegetationSet,
}

impl Keys {
    #[must_use]
    pub fn of_list(list: &[String]) -> Self {
        Self { list: list.to_vec(), set: VegetationSet::from_keys("", list.iter().map(String::as_str)) }
    }

    #[must_use]
    pub fn of_set(set: VegetationSet) -> Self {
        Self { list: set.entries.iter().map(|e| e.key.clone()).collect(), set }
    }

    /// A layer's keys: its set's among `sets`, or its own keys as a list (in their order, each once a time it is there).
    #[must_use]
    pub fn of_props(p: &crate::biomes::Props, sets: &[VegetationSet]) -> Self {
        if p.set.is_empty() { Self::of_list(&p.keys) } else { Self::of_set(p.resolve(sets)) }
    }

    fn is_empty(&self) -> bool {
        self.list.is_empty() && self.set.entries.is_empty()
    }

    /// A key and its own size range, if its set entry has one.
    fn pick(&self, pick: &Pick, n: &dyn Fn(Num) -> f32, kinds: &dyn Fn(u64, f32) -> f32) -> Option<(String, Option<(f32, f32)>)> {
        let at = |i: usize| (!self.list.is_empty()).then(|| (self.list[i % self.list.len()].clone(), None));
        match *pick {
            Pick::Index(num) => at((n(num) * self.list.len() as f32) as usize),
            Pick::Stride(num, stride) => at((n(num) * stride) as usize),
            Pick::Kinds { salt, size, keep, num, stride } => {
                let d = n(num);
                if d < keep { at((kinds(salt, size) * self.list.len() as f32) as usize) } else { at((d * stride) as usize) }
            }
            Pick::Weighted(num) => self.set.pick(n(num)).map(|e| (e.key.clone(), e.scale)),
        }
    }
}

/// Where a place is against a region: how far outside its edge (negative: inside the water or the area), the water's height there
/// (none: NaN), how far along a river and where across it (-1 .. 1; NaN elsewhere).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Here {
    pub edge: f32,
    pub level: f32,
    pub along: f32,
    pub across: f32,
}

/// A station of the walk along a water's edge: its count, how far along, and its place on the middle line (or the edge), the way along
/// there and how far out its edge is (none: past the line's ends).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Station {
    pub k: i64,
    pub along: f32,
    pub at: Option<([f32; 2], [f32; 2], f32)>,
}

/// What a biome is laid over.
pub trait Region {
    /// Its bounds (x0, z0, x1, z1), grown by `grow` metres.
    fn bounds(&self, grow: f32) -> Option<[f32; 4]>;

    /// A place against it.
    fn here(&self, x: f32, z: f32) -> Here;

    /// How much of the layers' density a place has (0 .. 1; a painted area's fringe).
    fn fade(&self, _x: f32, _z: f32) -> f32 {
        1.0
    }

    /// The walk along its edge every `step` metres (none: no walk).
    fn stations(&self, _step: f32) -> Vec<Station> {
        vec![]
    }

    /// The sides a station's things go to (a river: both; an outline: out of it).
    fn sides(&self) -> &[f32] {
        &[1.0]
    }
}

/// An area: a polygon (x, z).
pub struct Area<'a>(pub &'a [(f32, f32)]);

impl Region for Area<'_> {
    fn bounds(&self, grow: f32) -> Option<[f32; 4]> {
        self.0
            .iter()
            .map(|&(x, z)| [x - grow, z - grow, x + grow, z + grow])
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
    }

    fn here(&self, x: f32, z: f32) -> Here {
        let d = crate::scatter::boundary_distance(self.0, x, z);
        let edge = if crate::scatter::inside(self.0, x, z) { -d } else { d };
        Here { edge, level: f32::NAN, along: f32::NAN, across: f32::NAN }
    }
}

/// What a place of the grid or a station of the walk is, as the region's features say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// On a ford's water (its clumps thinner, [`Clump::ford`]).
    pub on_ford: bool,

    /// Where units leave a ford ([`Grid::off_ford_banks`]).
    pub ford_bank: bool,

    /// By a ford, at a station ([`Edge::off_fords`]).
    pub near_ford: bool,
}

/// A thing laid: the bucket it goes to and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub bucket: String,
    pub placed: Placed,
}

/// A place of the grid: its cell, its numbers, its spot and where it is against the region.
pub struct Cell {
    pub i: i64,
    pub j: i64,
    pub n: [f32; 4],
    pub x: f32,
    pub z: f32,
    pub here: Here,
    pub fade: f32,
}

/// What is not a layer: the region's own things (a river's fords, cliffs).
pub trait Features {
    /// Whether a place of the shared grid is looked at, and how (none: nothing there).
    fn cell(&self, c: &Cell) -> Option<Flags>;

    /// After the ground's height there (`g`): whether a feature takes the place (laying what it does).
    fn take(&self, _c: &Cell, _g: f32, _flags: &Flags, _out: &mut Vec<Item>) -> bool {
        false
    }

    /// A station's side (`side`): how (none: skipped).
    fn station(&self, _along: f32, _side: f32) -> Option<Flags> {
        Some(Flags::default())
    }

    /// After a station's sides: what it lays there.
    fn after_station(&self, _s: &Station, _out: &mut Vec<Item>) {}
}

/// No features: places within `outer` metres outside the edge and `inner` inside it (an area: inside it).
pub struct Plain {
    pub outer: f32,
    pub inner: f32,
}

impl Features for Plain {
    fn cell(&self, c: &Cell) -> Option<Flags> {
        (c.here.edge <= self.outer && c.here.edge >= self.inner).then(Flags::default)
    }
}

/// What a lay needs besides the region and its features.
pub struct Lay<'a> {
    pub layers: &'a [Layer],

    /// Each layer's keys, in the layers' order.
    pub keys: &'a [Keys],
    pub seed: u64,

    /// The ground's height, and where nothing may go (a building, a road).
    pub height: &'a dyn Fn(f32, f32) -> f32,
    pub blocked: &'a dyn Fn(f32, f32) -> bool,

    /// The groups' amounts along a river (elsewhere: at NaN).
    pub amounts: &'a dyn Fn(f32) -> Amounts,

    /// How far past the region's edge the grid reaches (metres), and the walk's step (metres).
    pub reach: f32,
    pub step: f32,
}

/// A grid layer at a place: whether it lays there (and what), or takes the place without laying.
enum Laid {
    No,
    Taken,
    Placed(Placed),
}

/// The places' second four numbers, of another hash.
const SECOND: u64 = 0x2f0e_1a2b_3c4d_5e6f;

/// Lays a region's layers: the grid (the shared places, then each layer of its own), then the walk; in the order laid. `features`: the
/// region's own.
pub fn lay(region: &dyn Region, features: &dyn Features, l: &Lay) -> Vec<Item> {
    let mut out = vec![];
    let shared = l.layers.iter().enumerate().filter(|(_, ly)| matches!(&ly.place, Place::Grid(g) if g.salt == 0)).map(|(i, _)| i);
    let shared = shared.collect::<Vec<_>>();
    let own = l.layers.iter().enumerate().filter(|(_, ly)| matches!(&ly.place, Place::Grid(g) if g.salt != 0)).map(|(i, _)| i);
    let own = own.collect::<Vec<_>>();
    // Where each layer's things are, by cell, for its spacing.
    let mut spaced: Vec<std::collections::HashMap<(i32, i32), Vec<usize>>> = vec![Default::default(); l.layers.len()];
    let area = CELL * CELL;

    if let Some([x0, z0, x1, z1]) = region.bounds(l.reach + CELL) {
        let (i0, i1) = ((x0 / CELL).floor() as i64, (x1 / CELL).ceil() as i64);
        let (j0, j1) = ((z0 / CELL).floor() as i64, (z1 / CELL).ceil() as i64);
        for j in j0..j1 {
            for i in i0..i1 {
                // The shared places.
                // (Run without layers too: the features may take places, a ford's stones.)
                if !shared.is_empty() || own.is_empty() {
                    let n = cell_numbers(l.seed, i, j);
                    let (x, z) = ((i as f32 + n[1]) * CELL, (j as f32 + n[2]) * CELL);
                    let here = region.here(x, z);
                    let c = Cell { i, j, n, x, z, here, fade: region.fade(x, z) };
                    if let Some(flags) = features.cell(&c) {
                        let g = (l.height)(x, z);
                        if !features.take(&c, g, &flags, &mut out) {
                            let amounts = (l.amounts)(here.along);
                            for &li in &shared {
                                match grid_at(l, li, &c, g, &flags, &amounts, area, &mut spaced, &out) {
                                    Laid::No => continue,
                                    Laid::Taken => break,
                                    Laid::Placed(p) => {
                                        out.push(Item { bucket: l.layers[li].bucket.clone(), placed: p });
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }

                // The layers of their own.
                for &li in &own {
                    let Place::Grid(gr) = &l.layers[li].place else { continue };
                    let n = cell_numbers(l.seed ^ gr.salt, i, j);
                    // Most places draw nothing: their number first, against the most there can be.
                    let most = gr.density * area * gr.band.map_or(1.0, |b| b.density.max(1.0));
                    let early = match gr.draw {
                        Draw::Low => n[0] >= most,
                        Draw::High => n[0] <= 1.0 - most,
                    };
                    if early {
                        continue;
                    }

                    let (x, z) = ((i as f32 + n[1]) * CELL, (j as f32 + n[2]) * CELL);
                    let here = region.here(x, z);
                    let c = Cell { i, j, n, x, z, here, fade: region.fade(x, z) };
                    let Some(flags) = features.cell(&c) else { continue };
                    let g = (l.height)(x, z);
                    let amounts = (l.amounts)(here.along);
                    if let Laid::Placed(p) = grid_at(l, li, &c, g, &flags, &amounts, area, &mut spaced, &out) {
                        out.push(Item { bucket: l.layers[li].bucket.clone(), placed: p });
                    }
                }
            }
        }
    }

    // The walk.
    let stations = region.stations(l.step);
    if !stations.is_empty() {
        let edges = l.layers.iter().enumerate().filter(|(_, ly)| matches!(ly.place, Place::Edge(_))).map(|(i, _)| i);
        let edges = edges.collect::<Vec<_>>();
        for s in &stations {
            if let Some((p, dir, h)) = s.at {
                let amounts = (l.amounts)(s.along);
                for &side in region.sides() {
                    let Some(flags) = features.station(s.along, side) else { continue };
                    for &li in &edges {
                        edge_at(l, li, region, s, (p, dir, h), side, &flags, &amounts, &mut out);
                    }
                }
            }

            features.after_station(s, &mut out);
        }
    }

    // Layers kept clear of others.
    for (li, ly) in l.layers.iter().enumerate() {
        let Place::Grid(Grid { clear_of: Some((other, dist)), .. }) = &ly.place else { continue };
        let Some(oi) = l.layers.iter().position(|o| &o.name == other) else { continue };
        let theirs = out.iter().filter(|it| it.bucket == l.layers[oi].bucket).map(|it| (it.placed.x, it.placed.z)).collect::<Vec<_>>();
        let bucket = &l.layers[li].bucket;
        out.retain(|it| &it.bucket != bucket || !theirs.iter().any(|&(x, z)| (x - it.placed.x).hypot(z - it.placed.z) < *dist));
    }

    out
}

/// Lays grid layers over a density that is painted (`density(x, z)`: how many times the layers' own a place has, up to `most`; what is
/// not vegetation never passes its own) in the square `[x0, z0, x1, z1]`: everything that can stand there, in the order it comes as the
/// density grows, each with whether it does. What finds room is settled among all that can come, wherever the density is, so a thing
/// comes when its own place gets dense enough, and neither goes nor changes while it stays so. For layers of their own salt drawing low
/// numbers, without clumps or a band.
pub fn lay_painted(rect: [f32; 4], density: &dyn Fn(f32, f32) -> f32, most: f32, l: &Lay) -> Vec<(Item, bool)> {
    let area = CELL * CELL;
    let mosts = l.layers.iter().map(|ly| if ly.kind == Kind::Vegetation { most } else { 1.0 }).collect::<Vec<_>>();
    // All there can be: the layers at their densest.
    let mut layers = l.layers.to_vec();
    for (ly, most) in layers.iter_mut().zip(&mosts) {
        if let Place::Grid(g) = &mut ly.place {
            debug_assert!(g.salt != 0 && g.draw == Draw::Low && g.clump.is_none() && g.band.is_none());
            g.density *= most;
        }
    }

    let full = Lay { layers: &layers, ..*l };
    let [i0, j0, i1, j1] = [rect[0], rect[1], rect[2] + CELL, rect[3] + CELL].map(|v| (v / CELL).floor() as i64);
    let mut places = vec![];
    for (li, ly) in layers.iter().enumerate() {
        let Place::Grid(g) = &ly.place else { continue };
        for j in j0..j1 {
            for i in i0..i1 {
                let n = cell_numbers(l.seed ^ g.salt, i, j);
                if n[0] < g.density * area {
                    places.push((n[0] * mosts[li], li, i, j, n));
                }
            }
        }
    }

    places.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| (a.1, a.3, a.2).cmp(&(b.1, b.3, b.2))));
    let mut spaced: Vec<std::collections::HashMap<(i32, i32), Vec<usize>>> = vec![Default::default(); layers.len()];
    let mut out = vec![];
    let mut stands = vec![];
    for (_, li, i, j, n) in places {
        let (x, z) = ((i as f32 + n[1]) * CELL, (j as f32 + n[2]) * CELL);
        let here = Here { edge: f32::MIN, level: f32::NAN, along: f32::NAN, across: f32::NAN };
        let c = Cell { i, j, n, x, z, here, fade: 1.0 };
        let (g, flags, amounts) = ((l.height)(x, z), Flags::default(), (l.amounts)(f32::NAN));
        let Some(p) = chance(&full, li, &c, g, &flags, &amounts, area) else { continue };
        if let Laid::Placed(placed) = grid_at(&full, li, &c, g, &flags, &amounts, area, &mut spaced, &out) {
            out.push(Item { bucket: layers[li].bucket.clone(), placed });
            stands.push(n[0] < p * (density(x, z) / mosts[li]).min(1.0));
        }
    }

    // Layers kept clear of others: of all that can come of them.
    let mut kept = vec![true; out.len()];
    for ly in &layers {
        let Place::Grid(Grid { clear_of: Some((other, dist)), .. }) = &ly.place else { continue };
        let Some(other) = layers.iter().find(|o| &o.name == other) else { continue };
        let at = |v: f32| (v / dist).floor() as i32;
        let mut theirs: std::collections::HashMap<(i32, i32), Vec<(f32, f32)>> = Default::default();
        for it in out.iter().filter(|it| it.bucket == other.bucket) {
            theirs.entry((at(it.placed.x), at(it.placed.z))).or_default().push((it.placed.x, it.placed.z));
        }

        for (it, kept) in out.iter().zip(&mut kept).filter(|(it, _)| it.bucket == ly.bucket) {
            let (x, z) = (it.placed.x, it.placed.z);
            let mut near = (-1..=1).flat_map(|a| (-1..=1).map(move |b| (a, b))).filter_map(|(a, b)| theirs.get(&(at(x) + a, at(z) + b)));
            *kept &= !near.any(|v| v.iter().any(|t| (t.0 - x).hypot(t.1 - z) < *dist));
        }
    }

    out.into_iter().zip(stands).zip(kept).filter(|(_, kept)| *kept).map(|(laid, _)| laid).collect()
}

/// How far apart the slope's samples are (metres either side).
const SLOPE_STEP: f32 = 1.0;

/// The ground's slope in degrees at a place (central differences [`SLOPE_STEP`] either side).
fn slope_at(height: &dyn Fn(f32, f32) -> f32, x: f32, z: f32) -> f32 {
    let gx = (height(x + SLOPE_STEP, z) - height(x - SLOPE_STEP, z)) / (2.0 * SLOPE_STEP);
    let gz = (height(x, z + SLOPE_STEP) - height(x, z - SLOPE_STEP)) / (2.0 * SLOPE_STEP);
    gx.hypot(gz).atan().to_degrees()
}

/// How likely a grid layer is to lay at a place; none: never.
fn chance(l: &Lay, li: usize, c: &Cell, g: f32, flags: &Flags, amounts: &Amounts, area: f32) -> Option<f32> {
    let layer = &l.layers[li];
    let Place::Grid(gr) = &layer.place else { return None };
    let amount = amounts[layer.group as usize];
    if (layer.group != Group::None && amount <= 0.0) || (gr.off_ford_banks && flags.ford_bank) || l.keys[li].is_empty() {
        return None;
    }

    let (edge, level) = (c.here.edge, c.here.level);
    if !gr.edge.holds(edge) || !gr.depth.holds(level - g) || !gr.over.holds(g - level) {
        return None;
    }

    let heart = gr.clump.map(|cl| cl.heart(l.seed, c.x, c.z, amount, flags.on_ford && edge < -2.0));
    let thin = gr.thin.map(|w| (if edge <= 0.0 { 1.0 } else { 1.0 - edge / w }).max(0.0));
    let t = gr.band.map(|b| b.depth(edge));
    let mut p = gr.density;
    if gr.by_amount {
        p *= amount;
    }

    if let Some(r) = &gr.slope {
        p *= r.weight(f64::from(slope_at(l.height, c.x, c.z))) as f32;
    }

    p *= area;
    if let Some(h) = heart {
        p *= h;
    }

    if let Some(w) = thin {
        p *= w;
    }

    if let (Some(b), Some(t)) = (gr.band, t) {
        p *= lerp(b.density, 1.0, t);
    }

    // What grows denser at the boundary (bushes) holds out past the rest.
    if c.fade < 1.0 {
        p *= if gr.band.is_some_and(|b| b.density > 1.0) { c.fade.sqrt() } else { c.fade * c.fade };
    }
    Some(p)
}

/// A grid layer at a place.
#[allow(clippy::too_many_arguments)]
fn grid_at(
    l: &Lay,
    li: usize,
    c: &Cell,
    g: f32,
    flags: &Flags,
    amounts: &Amounts,
    area: f32,
    spaced: &mut [std::collections::HashMap<(i32, i32), Vec<usize>>],
    out: &[Item],
) -> Laid {
    let layer = &l.layers[li];
    let Place::Grid(gr) = &layer.place else { return Laid::No };
    let Some(p) = chance(l, li, c, g, flags, amounts, area) else { return Laid::No };
    let level = c.here.level;
    let t = gr.band.map(|b| b.depth(c.here.edge));
    let a = c.n[0];
    let drawn = match gr.draw {
        Draw::Low => a < p,
        Draw::High => a > 1.0 - p,
    };
    if !drawn {
        return Laid::No;
    }

    if (l.blocked)(c.x, c.z) {
        return if gr.blocked_takes { Laid::Taken } else { Laid::No };
    }

    let cell = gr.spacing.max(CELL);
    let key = ((c.x / cell).floor() as i32, (c.z / cell).floor() as i32);
    if gr.spacing > 0.0 {
        let near = |o: &Item| (o.placed.x - c.x).hypot(o.placed.z - c.z) < gr.spacing;
        let crowded = (key.0 - 1..=key.0 + 1)
            .any(|gx| (key.1 - 1..=key.1 + 1).any(|gz| spaced[li].get(&(gx, gz)).is_some_and(|v| v.iter().any(|&o| near(&out[o])))));
        if crowded {
            return Laid::No;
        }
    }

    let second = std::cell::OnceCell::new();
    let n = |num: Num| -> f32 {
        let i = num as usize;
        if i < 4 { c.n[i] } else { second.get_or_init(|| cell_numbers(l.seed ^ gr.salt ^ SECOND, c.i, c.j))[i - 4] }
    };
    let kinds = |salt: u64, size: f32| noise(l.seed ^ salt, c.x, c.z, size);
    let Some((key_name, own)) = l.keys[li].pick(&gr.pick, &n, &kinds) else { return Laid::No };
    let mut scale = match own {
        Some((lo, hi)) => lo + (hi - lo) * n(gr.size.num),
        None => gr.size.base + gr.size.spread * n(gr.size.num),
    };
    if let (Some(b), Some(t)) = (gr.band, t) {
        scale *= lerp(b.scale, 1.0, t);
    }

    let y = match gr.stand {
        Stand::Ground(sink) => g - sink,
        Stand::Water => level,
    };
    if gr.spacing > 0.0 {
        spaced[li].entry(key).or_default().push(out.len());
    }

    Laid::Placed(Placed { key: key_name, x: c.x, y, z: c.z, scale, yaw: 360.0 * n(gr.yaw) })
}

/// An edge layer at a station's side.
#[allow(clippy::too_many_arguments)]
fn edge_at(
    l: &Lay,
    li: usize,
    region: &dyn Region,
    s: &Station,
    (p, dir, h): ([f32; 2], [f32; 2], f32),
    side: f32,
    flags: &Flags,
    amounts: &Amounts,
    out: &mut Vec<Item>,
) {
    let layer = &l.layers[li];
    let Place::Edge(e) = &layer.place else { return };
    let amount = amounts[layer.group as usize];
    if (layer.group != Group::None && amount <= 0.0) || (e.off_fords && flags.near_ford) {
        return;
    }

    let id = if side < 0.0 { e.ids[0] } else { e.ids[1] };
    let nums = cell_numbers(l.seed ^ e.salt, s.k, id);
    let second = std::cell::OnceCell::new();
    let n = |num: Num| -> f32 {
        let i = num as usize;
        if i < 4 { nums[i] } else { second.get_or_init(|| cell_numbers(l.seed ^ e.salt ^ SECOND, s.k, id))[i - 4] }
    };
    let ch = &e.chance;
    if let Some((salt, size, span)) = ch.noise
        && !span.holds(noise(l.seed ^ salt, s.along, side * 1000.0, size))
    {
        return;
    }

    let mut chance = amount * ch.factor;
    if let Some(cap) = ch.cap {
        chance = chance.min(cap);
    }

    let drawn = match ch.draw {
        Draw::Low => n(ch.num) < chance,
        Draw::High => n(ch.num) > 1.0 - chance,
    };
    if !drawn || l.keys[li].is_empty() {
        return;
    }

    // Out from the middle line: past the water's edge (`off` metres; on a river's side).
    let at = |off: f32| {
        let r = (h + off) * side;
        (p[0] - dir[1] * r, p[1] + dir[0] * r)
    };

    // The waterline: the seam of water and land as the ground has it (the bank's profile meets the water short of the drawn edge); none
    // where the ground is not under the water first (out from the middle) and over it then.
    let o = &e.offset;
    let from = if o.waterline {
        let level = region.here(p[0], p[1]).level;
        let mut wet = false;
        let found = (0..=24).map(|i| -10.0 + 0.5 * i as f32).find(|&off| {
            let (x, z) = at(off);
            let dry = (l.height)(x, z) >= level;
            let found = dry && wet;
            wet |= !dry;
            found
        });
        let Some(wl) = found else { return };
        wl + o.base
    } else {
        o.base
    };

    let yaw = -dir[1].atan2(dir[0]).to_degrees();
    let kinds = |salt: u64, size: f32| noise(l.seed ^ salt, s.along, side, size);
    match e.shape {
        Shape::Single { size, sink, turn } => {
            let size = size.base + size.spread * n(size.num);
            let (x, z) = at(from + size * o.size_frac + o.num_frac * n(o.num));
            if (l.blocked)(x, z) {
                return;
            }

            let Some((key, _)) = l.keys[li].pick(&e.pick, &n, &kinds) else { return };
            let yaw = match turn {
                Some((amp, num)) => yaw + amp * (n(num) - 0.5),
                None => yaw,
            };
            let placed = Placed { key, x, y: (l.height)(x, z) - sink, z, scale: size, yaw };
            out.push(Item { bucket: layer.bucket.clone(), placed });
        }

        Shape::Clump { radius } => {
            let (x, z) = at(from + o.num_frac * n(o.num));
            clump(out, &layer.bucket, x, z, radius, (s.k, id), &l.keys[li].list, l.height, l.blocked, l.seed);
        }
    }
}

/// A clump of decals round a place: three to six of them, each off its middle by up to `radius` metres, its own size and turn, most of
/// one kind (the clump's) and now and then another, so that they overlap into a patch of no set shape rather than squares scattered.
#[allow(clippy::too_many_arguments)]
pub fn clump(
    out: &mut Vec<Item>,
    bucket: &str,
    cx: f32,
    cz: f32,
    radius: f32,
    id: (i64, i64),
    keys: &[String],
    height: &dyn Fn(f32, f32) -> f32,
    blocked: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) {
    if keys.is_empty() {
        return;
    }

    let pick = |i: usize| &keys[i % keys.len()];
    let [q, kind, ..] = cell_numbers(seed ^ 0x5851_f42d, id.0, id.1);
    let n = 3 + (q * 4.0) as i64;
    let own = (kind * keys.len() as f32) as usize;
    for j in 0..n {
        let [r1, r2, r3, r4] = cell_numbers(seed ^ 0x2545_f491 ^ (j as u64).wrapping_mul(0x9e37), id.0, id.1);
        let (angle, dist) = (r1 * std::f32::consts::TAU, radius * r2.sqrt());
        let (x, z) = (cx + angle.cos() * dist, cz + angle.sin() * dist);
        if blocked(x, z) {
            continue;
        }

        let key = if r4 < 0.75 { pick(own) } else { pick((r4 * 97.0) as usize) };
        let placed = Placed { key: key.clone(), x, y: height(x, z), z, scale: 2.5 + 3.0 * r3, yaw: 360.0 * r4 };
        out.push(Item { bucket: bucket.to_owned(), placed });
    }
}

// ---- Text (a biome file's `<layer>` elements; docs/plans/shore_biomes.md, step 5) ----

/// A number as text, exactly (read back, the same `f32`).
fn num_text(v: f32) -> String {
    format!("{v}")
}

impl Num {
    const NAMES: [&'static str; 8] = ["a", "b", "c", "d", "e", "f", "g", "h"];

    fn text(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    fn parse(s: &str) -> Option<Self> {
        const ALL: [Num; 8] = [Num::A, Num::B, Num::C, Num::D, Num::E, Num::F, Num::G, Num::H];
        Self::NAMES.iter().position(|n| *n == s.trim()).map(|i| ALL[i])
    }
}

impl Kind {
    pub const NAMES: [&'static str; 4] = ["vegetation", "building", "decal", "vfx"];
    const ALL: [Kind; 4] = [Kind::Vegetation, Kind::Building, Kind::Decal, Kind::Vfx];

    #[must_use]
    pub fn text(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| *n == s.trim()).map(|i| Self::ALL[i])
    }
}

impl Group {
    pub const NAMES: [&'static str; GROUPS] = ["none", "reeds", "stones", "decals", "bed_decals"];
    const ALL: [Group; GROUPS] = [Group::None, Group::Reeds, Group::Stones, Group::Decals, Group::BedDecals];

    #[must_use]
    pub fn text(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().position(|n| *n == s.trim()).map(|i| Self::ALL[i])
    }
}

impl Draw {
    fn text(self) -> &'static str {
        match self {
            Draw::Low => "low",
            Draw::High => "high",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "low" => Some(Draw::Low),
            "high" => Some(Draw::High),
            _ => None,
        }
    }
}

impl Span {
    /// `lo hi`: `-` for an open end, `(` before an excluded low end, `)` after an excluded high end.
    #[must_use]
    pub fn text(&self) -> String {
        let lo = self.lo.map_or_else(|| "-".to_owned(), |v| format!("{}{}", if self.lo_open { "(" } else { "" }, num_text(v)));
        let hi = self.hi.map_or_else(|| "-".to_owned(), |v| format!("{}{}", num_text(v), if self.hi_open { ")" } else { "" }));
        format!("{lo} {hi}")
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let mut p = s.split_whitespace();
        let (lo, hi) = (p.next()?, p.next()?);
        let mut out = Span::ANY;
        if lo != "-" {
            out.lo_open = lo.starts_with('(');
            out.lo = Some(lo.trim_start_matches('(').parse().ok()?);
        }

        if hi != "-" {
            out.hi_open = hi.ends_with(')');
            out.hi = Some(hi.trim_end_matches(')').parse().ok()?);
        }

        Some(out)
    }
}

impl Size {
    fn text(&self) -> String {
        format!("{} {} {}", num_text(self.base), num_text(self.spread), self.num.text())
    }

    fn parse(s: &str) -> Option<Self> {
        let p = s.split_whitespace().collect::<Vec<_>>();
        Some(Size { base: p.first()?.parse().ok()?, spread: p.get(1)?.parse().ok()?, num: Num::parse(p.get(2)?)? })
    }
}

impl Pick {
    fn text(&self) -> String {
        match *self {
            Pick::Index(n) => format!("index {}", n.text()),
            Pick::Stride(n, s) => format!("stride {} {}", n.text(), num_text(s)),
            Pick::Kinds { salt, size, keep, num, stride } => {
                format!("kinds {salt:#x} {} {} {} {}", num_text(size), num_text(keep), num.text(), num_text(stride))
            }
            Pick::Weighted(n) => format!("weighted {}", n.text()),
        }
    }

    fn parse(s: &str) -> Option<Self> {
        let p = s.split_whitespace().collect::<Vec<_>>();
        match *p.first()? {
            "index" => Some(Pick::Index(Num::parse(p.get(1)?)?)),
            "stride" => Some(Pick::Stride(Num::parse(p.get(1)?)?, p.get(2)?.parse().ok()?)),
            "kinds" => Some(Pick::Kinds {
                salt: hex(p.get(1)?)?,
                size: p.get(2)?.parse().ok()?,
                keep: p.get(3)?.parse().ok()?,
                num: Num::parse(p.get(4)?)?,
                stride: p.get(5)?.parse().ok()?,
            }),
            "weighted" => Some(Pick::Weighted(Num::parse(p.get(1)?)?)),
            _ => None,
        }
    }
}

fn hex(s: &str) -> Option<u64> {
    u64::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn flag(b: bool) -> &'static str {
    if b { "1" } else { "0" }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

impl Layer {
    /// Its element's text (one line after `indent`).
    #[must_use]
    pub fn element_text(&self, indent: &str) -> String {
        let mut a: Vec<(&str, String)> = vec![
            ("name", self.name.clone()),
            ("bucket", self.bucket.clone()),
            ("kind", self.kind.text().to_owned()),
            ("group", self.group.text().to_owned()),
            ("keys", self.keys.text()),
        ];
        match &self.place {
            Place::Grid(g) => {
                a.push(("place", "grid".to_owned()));
                a.push(("salt", format!("{:#x}", g.salt)));
                a.push(("draw", g.draw.text().to_owned()));
                a.push(("density", num_text(g.density)));
                a.push(("by_amount", flag(g.by_amount).to_owned()));
                a.push(("edge", g.edge.text()));
                a.push(("depth", g.depth.text()));
                a.push(("over", g.over.text()));
                if let Some(c) = g.clump {
                    let ford = c.ford.map_or(String::new(), |f| format!(" {}", num_text(f)));
                    let t = format!(
                        "{:#x} {} {} {} {}{ford}",
                        c.salt,
                        num_text(c.size),
                        num_text(c.base),
                        num_text(c.factor),
                        num_text(c.soft)
                    );
                    a.push(("clump", t));
                }

                if let Some(t) = g.thin {
                    a.push(("thin", num_text(t)));
                }

                if let Some(b) = g.band {
                    a.push(("band", format!("{} {} {}", num_text(b.width), num_text(b.density), num_text(b.scale))));
                }

                a.push(("spacing", num_text(g.spacing)));
                a.push(("pick", g.pick.text()));
                a.push(("size", g.size.text()));
                a.push(("yaw", g.yaw.text().to_owned()));
                a.push((
                    "stand",
                    match g.stand {
                        Stand::Ground(s) => format!("ground {}", num_text(s)),
                        Stand::Water => "water".to_owned(),
                    },
                ));
                a.push(("blocked_takes", flag(g.blocked_takes).to_owned()));
                a.push(("off_ford_banks", flag(g.off_ford_banks).to_owned()));
                if let Some((other, d)) = &g.clear_of {
                    a.push(("clear_of", format!("{} {other}", num_text(*d))));
                }

                if let Some(r) = &g.slope {
                    a.push(("slope", r.text()));
                    a.push(("slope_fade", num_text(r.fade)));
                }
            }

            Place::Edge(e) => {
                a.push(("place", "edge".to_owned()));
                a.push(("salt", format!("{:#x}", e.salt)));
                a.push(("ids", format!("{} {}", e.ids[0], e.ids[1])));
                let c = &e.chance;
                let cap = c.cap.map_or(String::new(), |v| format!(" {}", num_text(v)));
                a.push(("chance", format!("{} {} {}{cap}", c.num.text(), c.draw.text(), num_text(c.factor))));
                if let Some((salt, size, span)) = c.noise {
                    a.push(("chance_noise", format!("{salt:#x} {} {}", num_text(size), span.text())));
                }

                let o = &e.offset;
                a.push((
                    "offset",
                    format!(
                        "{} {} {} {} {}",
                        flag(o.waterline),
                        num_text(o.base),
                        num_text(o.size_frac),
                        num_text(o.num_frac),
                        o.num.text()
                    ),
                ));
                a.push((
                    "shape",
                    match e.shape {
                        Shape::Single { size, sink, turn } => {
                            let turn = turn.map_or(String::new(), |(amp, n)| format!(" {} {}", num_text(amp), n.text()));
                            format!("single {} {}{turn}", size.text(), num_text(sink))
                        }
                        Shape::Clump { radius } => format!("clump {}", num_text(radius)),
                    },
                ));
                a.push(("pick", e.pick.text()));
                a.push(("off_fords", flag(e.off_fords).to_owned()));
            }
        }

        let attrs = a.iter().map(|(k, v)| format!("{k}=\"{}\"", xml_escape(v))).collect::<Vec<_>>().join(" ");
        format!("{indent}<layer {attrs}/>\n")
    }

    /// A layer from its element's attributes (`get`); none when one it needs is missing or wrong.
    #[must_use]
    pub fn from_attrs(get: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        let f = |k: &str| get(k).and_then(|v| v.trim().parse::<f32>().ok());
        let span = |k: &str| get(k).map_or(Some(Span::ANY), |v| Span::parse(&v));
        let place = match get("place")?.trim() {
            "grid" => {
                let clump = match get("clump") {
                    Some(v) if !v.trim().is_empty() => {
                        let p = v.split_whitespace().collect::<Vec<_>>();
                        Some(Clump {
                            salt: hex(p.first()?)?,
                            size: p.get(1)?.parse().ok()?,
                            base: p.get(2)?.parse().ok()?,
                            factor: p.get(3)?.parse().ok()?,
                            soft: p.get(4)?.parse().ok()?,
                            ford: p.get(5).and_then(|v| v.parse().ok()),
                        })
                    }
                    _ => None,
                };
                let band = get("band").and_then(|v| {
                    let p = v.split_whitespace().map(str::parse::<f32>).collect::<Result<Vec<_>, _>>().ok()?;
                    Some(Band { width: *p.first()?, density: *p.get(1)?, scale: *p.get(2)? })
                });
                let stand = match get("stand")?.trim() {
                    "water" => Stand::Water,
                    s => Stand::Ground(s.strip_prefix("ground")?.trim().parse().ok()?),
                };
                let clear_of = get("clear_of").and_then(|v| {
                    let (d, name) = v.trim().split_once(' ')?;
                    Some((name.to_owned(), d.parse().ok()?))
                });
                Place::Grid(Grid {
                    salt: hex(&get("salt")?)?,
                    draw: Draw::parse(&get("draw")?)?,
                    density: f("density")?,
                    by_amount: get("by_amount").as_deref().map(str::trim) == Some("1"),
                    edge: span("edge")?,
                    depth: span("depth")?,
                    over: span("over")?,
                    clump,
                    thin: f("thin"),
                    band,
                    spacing: f("spacing").unwrap_or(0.0),
                    pick: Pick::parse(&get("pick")?)?,
                    size: Size::parse(&get("size")?)?,
                    yaw: Num::parse(&get("yaw")?)?,
                    stand,
                    blocked_takes: get("blocked_takes").as_deref().map(str::trim) == Some("1"),
                    off_ford_banks: get("off_ford_banks").as_deref().map(str::trim) == Some("1"),
                    clear_of,
                    slope: get("slope").and_then(|v| crate::texture_rules::Range::parse(&v, f("slope_fade"))),
                })
            }

            "edge" => {
                let ids = get("ids")?.split_whitespace().map(str::parse::<i64>).collect::<Result<Vec<_>, _>>().ok()?;
                let c = get("chance")?;
                let c = c.split_whitespace().collect::<Vec<_>>();
                let noise = match get("chance_noise") {
                    Some(v) if !v.trim().is_empty() => {
                        let p = v.split_whitespace().collect::<Vec<_>>();
                        Some((hex(p.first()?)?, p.get(1)?.parse().ok()?, Span::parse(&p[2..].join(" "))?))
                    }
                    _ => None,
                };
                let chance = Chance {
                    num: Num::parse(c.first()?)?,
                    draw: Draw::parse(c.get(1)?)?,
                    factor: c.get(2)?.parse().ok()?,
                    cap: c.get(3).and_then(|v| v.parse().ok()),
                    noise,
                };
                let o = get("offset")?;
                let o = o.split_whitespace().collect::<Vec<_>>();
                let offset = Offset {
                    waterline: *o.first()? == "1",
                    base: o.get(1)?.parse().ok()?,
                    size_frac: o.get(2)?.parse().ok()?,
                    num_frac: o.get(3)?.parse().ok()?,
                    num: Num::parse(o.get(4)?)?,
                };
                let sh = get("shape")?;
                let sh = sh.split_whitespace().collect::<Vec<_>>();
                let shape = match *sh.first()? {
                    "single" => Shape::Single {
                        size: Size::parse(&sh.get(1..4)?.join(" "))?,
                        sink: sh.get(4)?.parse().ok()?,
                        turn: match (sh.get(5), sh.get(6)) {
                            (Some(a), Some(n)) => Some((a.parse().ok()?, Num::parse(n)?)),
                            _ => None,
                        },
                    },
                    "clump" => Shape::Clump { radius: sh.get(1)?.parse().ok()? },
                    _ => return None,
                };
                Place::Edge(Edge {
                    salt: hex(&get("salt")?)?,
                    ids: [*ids.first()?, *ids.get(1)?],
                    chance,
                    offset,
                    shape,
                    pick: Pick::parse(&get("pick")?)?,
                    off_fords: get("off_fords").as_deref().map(str::trim) == Some("1"),
                })
            }

            _ => return None,
        };
        Some(Layer {
            name: get("name").unwrap_or_default(),
            bucket: get("bucket").unwrap_or_default(),
            kind: Kind::parse(&get("kind")?)?,
            group: get("group").and_then(|g| Group::parse(&g)).unwrap_or_default(),
            keys: crate::biomes::Props::parse(&get("keys").unwrap_or_default()),
            place,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree_layer(density: f32, spacing: f32) -> Layer {
        Layer {
            name: "trees".into(),
            bucket: "trees".into(),
            kind: Kind::Vegetation,
            group: Group::None,
            keys: crate::biomes::Props::default(),
            place: Place::Grid(Grid {
                salt: 0x7472_6565,
                draw: Draw::Low,
                density,
                by_amount: false,
                edge: Span::under(0.0),
                depth: Span::ANY,
                over: Span::ANY,
                clump: None,
                thin: None,
                band: Some(Band { width: 12.0, density: 0.4, scale: 0.6 }),
                spacing,
                pick: Pick::Weighted(Num::E),
                size: Size { base: 0.85, spread: 0.3, num: Num::F },
                yaw: Num::G,
                stand: Stand::Ground(0.0),
                blocked_takes: false,
                off_ford_banks: false,
                clear_of: None,
                slope: None,
            }),
        }
    }

    #[test]
    fn an_areas_layer_lays_inside_it_by_its_density_and_spacing() {
        let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let layers = [tree_layer(0.02, 4.0)];
        let keys = [Keys::of_list(&["oak".to_owned()])];
        let lay_it = |blocked: &dyn Fn(f32, f32) -> bool| {
            let l = Lay { layers: &layers, keys: &keys, seed: 3, height: &|_, _| 2.0, blocked, amounts: &|_| FULL, reach: 0.0, step: 4.0 };
            lay(&Area(&square), &Plain { outer: 0.0, inner: f32::NEG_INFINITY }, &l)
        };
        let out = lay_it(&|_, _| false);
        assert!(out.len() > 100 && out.len() < 200, "{}", out.len());
        for (i, a) in out.iter().enumerate() {
            assert!((0.0..=100.0).contains(&a.placed.x) && (0.0..=100.0).contains(&a.placed.z) && a.placed.y == 2.0);
            assert!(out[i + 1..].iter().all(|b| (a.placed.x - b.placed.x).hypot(a.placed.z - b.placed.z) >= 4.0));
        }

        // A place's things stay where nothing changed: blocking a corner leaves the rest.
        let blocked = lay_it(&|x, z| x < 30.0 && z < 30.0);
        let far = |v: &[Item]| v.iter().filter(|i| i.placed.x > 40.0 || i.placed.z > 40.0).map(|i| i.placed.clone()).collect::<Vec<_>>();
        assert_eq!(far(&out), far(&blocked));
    }

    #[test]
    fn a_slope_condition_keeps_a_layer_off_steep_ground_and_reads_back() {
        let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let mut layer = tree_layer(0.02, 4.0);
        let Place::Grid(g) = &mut layer.place else { unreachable!() };
        g.slope = Some(crate::texture_rules::Range { lo: None, hi: Some(25.0), fade: 4.0 });
        let layers = [layer];
        let keys = [Keys::of_list(&["oak".to_owned()])];

        // The west half flat, the east half a 45 degree side.
        let ground = |x: f32, _: f32| (x - 50.0).max(0.0);
        let l = Lay {
            layers: &layers,
            keys: &keys,
            seed: 3,
            height: &ground,
            blocked: &|_, _| false,
            amounts: &|_| FULL,
            reach: 0.0,
            step: 4.0,
        };
        let out = lay(&Area(&square), &Plain { outer: 0.0, inner: f32::NEG_INFINITY }, &l);
        let east = out.iter().filter(|i| i.placed.x > 52.0).count();
        assert!(out.len() > 40 && east == 0, "{} laid, {east} on the side", out.len());

        let text = layers[0].element_text("");
        assert!(text.contains("slope=\"- 25\"") && text.contains("slope_fade=\"4\""), "{text}");
        let get = |k: &str| -> Option<String> {
            let re = format!("{k}=\"");
            let at = text.find(&format!(" {re}"))? + re.len() + 1;
            Some(text[at..at + text[at..].find('"')?].to_owned())
        };
        let back = Layer::from_attrs(&get).expect("parses");
        assert_eq!(back.place, layers[0].place);
    }
}
