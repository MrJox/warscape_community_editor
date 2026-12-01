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

/// A layer: its name, the list its things go to (`bucket`: the caller's), what they are, its keys (resolved: the caller's), its group.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub bucket: String,
    pub kind: Kind,
    pub group: Group,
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
                    let c = Cell { i, j, n, x, z, here };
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
                    let c = Cell { i, j, n, x, z, here };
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
    let amount = amounts[layer.group as usize];
    if (layer.group != Group::None && amount <= 0.0) || (gr.off_ford_banks && flags.ford_bank) || l.keys[li].is_empty() {
        return Laid::No;
    }

    let (edge, level) = (c.here.edge, c.here.level);
    if !gr.edge.holds(edge) || !gr.depth.holds(level - g) || !gr.over.holds(g - level) {
        return Laid::No;
    }

    let heart = gr.clump.map(|cl| cl.heart(l.seed, c.x, c.z, amount, flags.on_ford && edge < -2.0));
    let thin = gr.thin.map(|w| (if edge <= 0.0 { 1.0 } else { 1.0 - edge / w }).max(0.0));
    let t = gr.band.map(|b| b.depth(edge));
    let mut p = gr.density;
    if gr.by_amount {
        p *= amount;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tree_layer(density: f32, spacing: f32) -> Layer {
        Layer {
            name: "trees".into(),
            bucket: "trees".into(),
            kind: Kind::Vegetation,
            group: Group::None,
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
}
