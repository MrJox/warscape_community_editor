//! A settlement's tile on its campaign's battle map: which one, and where (docs/plans/terrain_battle_finish.md, Phase 5).
//!
//! **Which** is learnt from the map's own settlements, not fixed: the tile set goes by the owner's subculture (177 of Attila's 186), a
//! region with a port has a tile of the ports' set (all of them), and the size goes by whether the region is its province's capital
//! (Attila's capitals are painted `small` and the rest `minor`, 184 of 186; TDD paints `minor` nearly everywhere).
//!
//! **Where**: a town's tile is about its place (half of the game's are within 2 cells). Some tiles have a river through them, and the
//! fill takes them on nothing else: the game's 22 have it straight through their middle two cells and touch no other, and its 97 others
//! touch none but one at a corner. A port's is on a straight piece of coast: all of the game's 67 have sea along one side and, on both
//! flanks from the sea inland, four cells of sea and two of coast.

use std::collections::{BTreeMap, HashMap, HashSet};

use wce_terrain::bca::rules::is_settlement;
use wce_tile::battle_map::context::{MapPlacement, PlacedMap};
use wce_tile::battle_map::tile_db::{LinkTest, TileDatabase};

use super::battle_checks::Settlement;

/// A settlement tile's side, in cells.
pub const SIDE: i32 = 8;

/// How far a tile's middle is put from its settlement, in cells: its edge is then beside it (`battle_checks::BESIDE`).
pub const NEAR: i32 = 8;

/// How far a place for a port is looked for to tell of, in cells.
const LOOKED: i32 = 40;

/// How long a port's coast is on each flank (its tiles are 2 by 2), and its rows there, from the sea: past the tile it may bend.
const FLANK: i32 = 2;
const COAST: std::ops::Range<i32> = 4..6;

/// The cells of a side a town's river goes through.
const MIDDLE: std::ops::Range<i32> = 3..5;

/// A settlement tile: its index in the database, and its size's (the variation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pick {
    pub tile: usize,
    pub variation: usize,
}

type Rgb = [u8; 3];
type Cell = (i32, i32);

fn rgb(c: [f32; 3]) -> Rgb {
    c.map(|v| v as u8)
}

impl Pick {
    /// The colour that paints it.
    pub fn colour(self, db: &TileDatabase) -> Rgb {
        rgb(db.tiles[self.tile].variations[self.variation].colour)
    }

    pub fn tile_name(self, db: &TileDatabase) -> &str {
        db.tiles[self.tile].location.rsplit(['\\', '/']).next().unwrap_or_default()
    }

    pub fn size(self, db: &TileDatabase) -> &str {
        &db.tiles[self.tile].variations[self.variation].location
    }

    /// Whether the tile has a river through it.
    pub fn has_river(self, db: &TileDatabase) -> bool {
        let river = |set: Option<usize>| set.is_some_and(|s| db.sets[s].link_name() == "river");
        db.tiles[self.tile].links.iter().any(|l| l.test == LinkTest::Equals && river(l.set))
    }

    /// The tile a placement is.
    pub fn of(db: &TileDatabase, p: &MapPlacement) -> Option<Self> {
        let tile = db.tiles.iter().position(|t| t.location.eq_ignore_ascii_case(&p.location))?;
        let variation = db.tiles[tile].variations.iter().position(|v| v.location.eq_ignore_ascii_case(&p.variation))?;
        Some(Self { tile, variation })
    }
}

/// Whether a settlements' set is the ports'.
fn is_ports(set: &str) -> bool {
    set.to_ascii_lowercase().contains("port")
}

/// The settlement tiles there are for a region with a port, or one without: each size with a colour of its own.
pub fn picks(db: &TileDatabase, port: bool) -> Vec<Pick> {
    let ours = |set: usize| {
        let name = db.sets[set].name.to_ascii_lowercase();
        is_settlement(&name) && is_ports(&name) == port
    };
    let tiles = db.tiles.iter().enumerate().filter(|(_, t)| t.set.is_some_and(ours) && (t.width, t.height) == (SIDE, SIDE));
    let painted = |c: [f32; 3]| c.iter().all(|v| *v >= 0.0) && c != [0.0; 3];
    let sizes = |(tile, t): (usize, &wce_tile::battle_map::tile_db::Tile)| {
        let named = t.variations.iter().enumerate().filter(|(_, v)| painted(v.colour));
        named.map(move |(variation, _)| Pick { tile, variation }).collect::<Vec<_>>()
    };
    tiles.flat_map(sizes).collect()
}

/// The commonest, the first of equals; none of none.
fn commonest<T: Ord + Copy>(of: impl Iterator<Item = T>) -> Option<T> {
    let mut n: BTreeMap<T, usize> = BTreeMap::new();
    of.for_each(|v| *n.entry(v).or_default() += 1);
    n.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(v, _)| v)
}

/// The tile a settlement would have on a map, by the other settlements' (`tiles`: each one's, as `Battles::tiles`), one with a river
/// through it or not (`river`, when its set has both); none: the database has none for it.
pub fn suggest(db: &TileDatabase, settlements: &[Settlement], tiles: &[Option<Pick>], which: usize, river: bool) -> Option<Pick> {
    let s = &settlements[which];
    let port = s.places.len() > 1;
    let offered = picks(db, port);
    let others: Vec<(&Settlement, Pick)> =
        settlements.iter().zip(tiles).enumerate().filter(|(i, _)| *i != which).filter_map(|(_, (o, t))| Some((o, (*t)?))).collect();
    let set_of = |p: Pick| db.tiles[p.tile].set;
    let away = |o: &Settlement| match (o.place(), s.place()) {
        (Some(a), Some(b)) => (a.0 - b.0).hypot(a.1 - b.1),
        _ => f64::INFINITY,
    };

    // The set: its people's of the same kind, else theirs of the other kind turned to this one, else the nearest settlement's.
    let has = |set: &usize| offered.iter().any(|p| set_of(*p) == Some(*set));
    let twin = |set: usize| {
        let name = db.sets[set].name.to_ascii_lowercase();
        let name = if port { name.replace("cities", "ports") } else { name.replace("ports", "cities") };
        db.sets.iter().position(|s| s.name.eq_ignore_ascii_case(&name)).filter(has)
    };
    let theirs = |same: bool| {
        let people =
            others.iter().filter(move |(o, _)| !s.people.is_empty() && o.people == s.people && (o.places.len() > 1) == (port == same));
        commonest(people.filter_map(|(_, p)| set_of(*p)))
    };
    let mut near: Vec<&(&Settlement, Pick)> = others.iter().collect();
    near.sort_by(|a, b| away(a.0).total_cmp(&away(b.0)));
    let set = theirs(true)
        .filter(has)
        .or_else(|| theirs(false).and_then(twin))
        .or_else(|| near.iter().filter_map(|(_, p)| set_of(*p)).find_map(|set| Some(set).filter(has).or_else(|| twin(set))))?;

    // The size: what the others of its standing have.
    let alike = others.iter().filter(|(o, _)| o.capital == s.capital);
    let size = commonest(alike.map(|(_, p)| p.size(db))).unwrap_or("minor");

    // Of the set's tiles, the one whose nearest use is furthest, so that neighbours differ. One the map uses once is a town's own (Rome's).
    let of_set: Vec<Pick> = offered.into_iter().filter(|p| set_of(*p) == Some(set)).collect();
    let suited: Vec<Pick> = of_set.iter().copied().filter(|p| p.has_river(db) == river).collect();
    let of_set = if suited.is_empty() { of_set } else { suited };
    let uses = |tile: usize| others.iter().filter(move |(_, p)| p.tile == tile);
    let common = of_set.iter().any(|p| uses(p.tile).count() > 1);
    let tile = of_set
        .iter()
        .filter(|p| !common || uses(p.tile).count() > 1)
        .map(|p| (uses(p.tile).map(|(o, _)| away(o)).fold(f64::INFINITY, f64::min), p.tile))
        .fold(None, |best: Option<(f64, usize)>, t| if best.is_some_and(|b| b.0 >= t.0) { best } else { Some(t) })?
        .1;
    let sizes: Vec<Pick> = of_set.into_iter().filter(|p| p.tile == tile).collect();
    sizes.iter().find(|p| p.size(db).eq_ignore_ascii_case(size)).or(sizes.first()).copied()
}

/// A side of a tile, towards the sea.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    North,
    East,
    South,
    West,
}

impl Facing {
    pub(super) const ALL: [Self; 4] = [Self::North, Self::East, Self::South, Self::West];

    /// The map cell at `along` the shore and `inland` from the sea of a tile whose corner is `at` (each 0 to 7 on the tile).
    fn cell(self, at: Cell, along: i32, inland: i32) -> Cell {
        let last = SIDE - 1;
        let (x, y) = match self {
            Self::North => (along, inland),
            Self::South => (last - along, last - inland),
            Self::West => (inland, last - along),
            Self::East => (last - inland, along),
        };
        (at.0 + x, at.1 + y)
    }

    /// Where a point of the tile (0 to 8 each way) is: along the shore, and inland from the sea.
    pub fn from_sea(self, x: f64, y: f64) -> (f64, f64) {
        let side = f64::from(SIDE);
        match self {
            Self::North => (x, y),
            Self::South => (side - x, side - y),
            Self::West => (side - y, x),
            Self::East => (y, side - x),
        }
    }
}

/// What a settlement's tile stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lie {
    Dry,

    /// A river through its middle: from north to south, or from west to east.
    River {
        south: bool,
    },
    Coast(Facing),
}

/// Where a tile goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    /// Its north-west cell.
    pub at: Cell,
    pub lie: Lie,

    /// Cells it covers that are more than plain ground (a road, a bridge...); 0 for a port and on a river.
    pub covers: usize,
}

pub fn block(at: Cell) -> [i32; 4] {
    [at.0, at.1, at.0 + SIDE, at.1 + SIDE]
}

fn overlap(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// A map's ground tiles of more than one cell whose set has none of one cell: cut, the rest of one can't be filled again.
#[derive(Default)]
pub struct Pieces {
    /// Those a settlement's tile may not cut, their cells: the other settlements', those made for one place (they have a colour of their
    /// own, or are larger than a settlement's; up to 40 by 36 cells).
    pub kept: HashSet<Cell>,

    /// The small ones' (a swamp's are 2 by 2 and more), by tile.
    pub small: Vec<Vec<Cell>>,
}

impl Pieces {
    /// Those of the map's placements; `cell`: the tile map's colours, which say which of its box's cells a masked one has.
    pub fn of(db: &TileDatabase, placed: &PlacedMap, cell: &dyn Fn(i32, i32) -> Rgb) -> Self {
        struct Kind {
            colours: Vec<Rgb>,
            set: Rgb,
            in_ones: bool,
        }

        let ones: HashSet<usize> = db.tiles.iter().filter(|t| (t.width, t.height) == (1, 1)).filter_map(|t| t.set).collect();
        let kind = |p: &MapPlacement| {
            let t = db.tiles.iter().find(|t| t.location.eq_ignore_ascii_case(&p.location))?;
            let set = t.set.map_or([0; 3], |s| rgb(db.sets[s].colour));
            let colours = t.variations.iter().map(|v| rgb(v.colour)).chain([rgb(t.colour), set]).filter(|c| *c != [0; 3]).collect();
            Some(Kind { colours, set, in_ones: t.set.is_some_and(|s| ones.contains(&s)) })
        };
        // A tile's placements share its location's text.
        let mut known: HashMap<*const u8, Option<Kind>> = HashMap::new();
        let mut out = Self::default();
        for p in placed.placements.iter().filter(|p| p.w * p.h > 1) {
            let Some(kind) = known.entry(p.location.as_ptr()).or_insert_with(|| kind(p)) else { continue };
            let r = p.rect();
            let all = (r[1]..r[3]).flat_map(|y| (r[0]..r[2]).map(move |x| (x, y)));
            let cells: Vec<(Cell, Rgb)> = all.map(|c| (c, cell(c.0, c.1))).filter(|c| kind.colours.contains(&c.1)).collect();
            let own = cells.iter().any(|c| c.1 != kind.set);
            let cells = cells.into_iter().map(|c| c.0);
            if own || (!kind.in_ones && p.w.max(p.h) > SIDE) {
                out.kept.extend(cells);
            } else if !kind.in_ones {
                out.small.push(cells.collect());
            }
        }
        out
    }
}

/// The map a tile is put on.
pub struct Ground<'a> {
    pub size: (i32, i32),

    /// The tile map's colour of a cell.
    pub cell: &'a dyn Fn(i32, i32) -> Rgb,

    /// The colours of plain ground.
    pub plain: &'a HashSet<Rgb>,
    pub sea: Rgb,

    /// The coast's and the rivers' colours.
    pub coast: Vec<Rgb>,
    pub river: Vec<Rgb>,

    /// Where it may not go: the other settlements' tiles, and the map's own pieces ([`Pieces::kept`]).
    pub taken: &'a HashSet<Cell>,

    /// The generator makes no battle areas this near the map's edges.
    pub border: i32,
}

impl<'a> Ground<'a> {
    /// `cell` of a map of `size` cells; none: the database has no sea or no coast.
    pub fn new(
        db: &TileDatabase,
        size: (i32, i32),
        cell: &'a dyn Fn(i32, i32) -> Rgb,
        plain: &'a HashSet<Rgb>,
        taken: &'a HashSet<Cell>,
        border: i32,
    ) -> Option<Self> {
        let of = |name: &'static str| db.sets.iter().filter(move |s| s.link_name() == name).map(|s| rgb(s.colour));
        let (sea, coast) = (of("sea").next()?, of("sea_coast").collect::<Vec<_>>());
        // The towns' own sets link as rivers.
        let rivers = db.sets.iter().filter(|s| s.link_name() == "river" && !s.name.to_ascii_lowercase().contains("settlement"));
        let river = rivers.map(|s| rgb(s.colour)).collect();
        (!coast.is_empty()).then_some(Self { size, cell, plain, sea, coast, river, taken, border })
    }

    fn is_sea(&self, c: Cell) -> bool {
        (self.cell)(c.0, c.1) == self.sea
    }

    fn is_coast(&self, c: Cell) -> bool {
        self.coast.contains(&(self.cell)(c.0, c.1))
    }

    fn is_river(&self, c: Cell) -> bool {
        self.river.contains(&(self.cell)(c.0, c.1))
    }

    /// The corners a tile may have about a place, with how far its middle then is from it.
    fn corners(&self, place: (f64, f64), reach: i32) -> Vec<(f64, Cell)> {
        let half = SIDE / 2;
        let edge = self.border.max(half + FLANK);
        let mid = (place.0.round() as i32, place.1.round() as i32);
        let near = |c: i32, end: i32| (c - reach).max(edge)..=(c + reach).min(end - edge);
        let mut out = vec![];
        for y in near(mid.1, self.size.1) {
            for x in near(mid.0, self.size.0) {
                let at = (x - half, y - half);
                let away = (f64::from(x) - place.0).hypot(f64::from(y) - place.1);
                let mut cells = (at.1..at.1 + SIDE).flat_map(|y| (at.0..at.0 + SIDE).map(move |x| (x, y)));
                if away <= f64::from(reach) && !cells.any(|c| self.taken.contains(&c)) {
                    out.push((away, at));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        out
    }

    /// Which way the river goes through the middle of a tile and touches it nowhere else; none: it doesn't.
    fn river_through(&self, at: Cell) -> Option<Lie> {
        let side = |south: bool, end: i32, k: i32| self.is_river(if south { (at.0 + k, at.1 + end) } else { (at.0 + end, at.1 + k) });
        let ways = [true, false].into_iter().find(|&south| {
            [-1, SIDE].iter().all(|&end| (0..SIDE).all(|k| side(south, end, k) == MIDDLE.contains(&k) && !side(!south, end, k)))
        });
        ways.map(|south| Lie::River { south })
    }

    /// Whether no river touches a tile there, and it cuts no coast.
    fn is_dry(&self, at: Cell) -> bool {
        let wet = |c| self.is_sea(c) || self.is_coast(c);
        (0..SIDE).all(|k| {
            let pairs = [((k, -1), (k, 0)), ((k, SIDE), (k, SIDE - 1)), ((-1, k), (0, k)), ((SIDE, k), (SIDE - 1, k))];
            let on = |c: Cell| (at.0 + c.0, at.1 + c.1);
            pairs.iter().all(|&(out, inside)| !self.is_river(on(out)) && !(wet(on(out)) && wet(on(inside))))
        })
    }

    /// Where a town's tile goes, one with a `river` through it or a dry one, and how far that is: the nearest its place, a dry one a
    /// cell further off for each cell of a road or a bridge it need not cover.
    fn best(&self, place: (f64, f64), river: bool, reach: i32) -> Option<(f64, Site)> {
        let mut best: Option<(f64, Site)> = None;
        for (away, at) in self.corners(place, reach) {
            if best.is_some_and(|b| b.0 <= away) {
                break;
            }

            let site = if river {
                self.river_through(at).map(|lie| Site { at, lie, covers: 0 })
            } else {
                let [x0, y0, x1, y1] = block(at);
                let cells = || (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y)));
                let covers = || cells().filter(|c| !self.plain.contains(&(self.cell)(c.0, c.1))).count();
                self.is_dry(at).then(|| Site { at, lie: Lie::Dry, covers: covers() })
            };
            let Some(site) = site else { continue };
            let cost = away + site.covers as f64;
            if best.is_none_or(|b| cost < b.0) {
                best = Some((cost, site));
            }
        }
        best
    }

    /// Whether a town's place is on a river: a tile with one through it fits there as near as a dry one.
    pub fn on_river(&self, place: (f64, f64)) -> bool {
        self.best(place, true, NEAR).is_some_and(|r| self.best(place, false, NEAR).is_none_or(|d| r.0 <= d.0))
    }

    /// Where a town's tile goes, one with a `river` through it or a dry one.
    ///
    /// # Errors
    ///
    /// Another settlement's tile, the map's edge or a river leaves it no room, or there is no river for it.
    pub fn town(&self, place: (f64, f64), river: bool) -> Result<Site, String> {
        if let Some((_, site)) = self.best(place, river, NEAR) {
            return Ok(site);
        }

        Err(if river {
            let needs = format!(
                "this tile has a river through it, and none within {NEAR} cells of the settlement runs straight for the tile's 8 cells"
            );
            match self.best(place, true, LOOKED) {
                Some((_, s)) => {
                    let mid = (s.at.0 + SIDE / 2, s.at.1 + SIDE / 2);
                    format!(
                        "{needs}. The nearest that does is at cell {}, {}: choose a tile without a river, or move the town",
                        mid.0, mid.1
                    )
                }
                None => format!("{needs}: choose a tile without a river"),
            }
        } else {
            format!(
                "there is no room for it within {NEAR} cells of the settlement: a river, a coast or other settlements' tiles are there, \
                 or the map's edge, within {} cells of which the generator makes no battle areas",
                self.border
            )
        })
    }

    /// Whether the coast about a tile is a port's, facing so: sea along that side, sea then coast on both flanks,
    /// and no other coast that the tile would cut (one may run by, behind it).
    fn suits(&self, at: Cell, facing: Facing) -> bool {
        let cell = |along, inland| facing.cell(at, along, inland);
        let wet = |c| self.is_sea(c) || self.is_coast(c);
        let cut = |outside, inside| wet(outside) && wet(inside);
        (0..SIDE).all(|k| self.is_sea(cell(k, -1)))
            && (0..SIDE).all(|k| !cut(cell(k, SIDE), cell(k, SIDE - 1)))
            && (COAST.end..SIDE).all(|k| !cut(cell(-1, k), cell(0, k)) && !cut(cell(SIDE, k), cell(SIDE - 1, k)))
            && [-1, SIDE].iter().all(|&along| (0..COAST.start).all(|i| self.is_sea(cell(along, i))))
            && (1..=FLANK).flat_map(|f| [-f, SIDE - 1 + f]).all(|along| COAST.clone().all(|i| self.is_coast(cell(along, i))))
    }

    fn harbour(&self, place: (f64, f64), reach: i32) -> Option<Site> {
        self.corners(place, reach)
            .into_iter()
            .find_map(|(_, at)| Some(Site { at, lie: Lie::Coast(Facing::ALL.into_iter().find(|f| self.suits(at, *f))?), covers: 0 }))
    }

    /// Where a port's tile goes: the nearest straight piece of coast.
    ///
    /// # Errors
    ///
    /// There is none beside the settlement: it says where the nearest is.
    pub fn port(&self, place: (f64, f64)) -> Result<Site, String> {
        if let Some(site) = self.harbour(place, NEAR) {
            return Ok(site);
        }

        let needs = "a port's tile needs a straight piece of coast 12 cells long, sea in front, with room for its 8 by 8 cells";
        Err(match self.harbour(place, LOOKED) {
            Some(s) => {
                let mid = (s.at.0 + SIDE / 2, s.at.1 + SIDE / 2);
                format!(
                    "{needs}, and there is none within {NEAR} cells of the port. The nearest is at cell {}, {}: move the port there on the \
                     campaign map, or paint the coast here straight",
                    mid.0, mid.1
                )
            }
            None => format!("{needs}, and there is none within {LOOKED} cells of the port: paint the coast there straight"),
        })
    }

    /// What the rest of the small ground tiles a tile cuts is painted (`small`: [`Pieces::small`]): the nearest plain ground. Rivers and
    /// coasts are left alone.
    pub fn trimmed(&self, small: &[Vec<Cell>], at: Cell) -> HashMap<Cell, Rgb> {
        let r = block(at);
        let on = |c: &Cell| overlap([c.0, c.1, c.0 + 1, c.1 + 1], r);
        let colour = |c: Cell| (self.cell)(c.0, c.1);
        let mut out = HashMap::new();
        for &(x, y) in small.iter().filter(|p| p.iter().any(on)).flatten().filter(|c| !on(c)) {
            if self.is_sea((x, y)) || self.is_coast((x, y)) || self.is_river((x, y)) {
                continue;
            }

            let about = (y - SIDE..=y + SIDE).flat_map(|v| (x - SIDE..=x + SIDE).map(move |u| (u, v)));
            let ground = about.filter(|c| !on(c) && self.plain.contains(&colour(*c)));
            if let Some(near) = ground.min_by_key(|g| ((g.0 - x).pow(2) + (g.1 - y).pow(2), g.1, g.0)) {
                out.insert((x, y), colour(near));
            }
        }
        out
    }

    /// What a tile that is there stands on: a port's has the sea along the whole of a side.
    pub fn lie(&self, at: Cell) -> Lie {
        let sea = Facing::ALL.into_iter().find(|f| (0..SIDE).all(|k| self.is_sea(f.cell(at, k, -1))));
        sea.map(Lie::Coast).or_else(|| self.river_through(at)).unwrap_or(Lie::Dry)
    }

    /// What a tile's cells are painted when it is taken away: a port's, its coast from flank to flank; a town's, the nearest plain
    /// ground, and its river from side to side.
    pub fn cleared(&self, at: Cell) -> HashMap<Cell, Rgb> {
        let mut out = HashMap::new();
        let colour = |c: Cell| (self.cell)(c.0, c.1);
        let lie = self.lie(at);
        if let Lie::Coast(f) = lie {
            for inland in 0..SIDE {
                for along in 0..SIDE {
                    let from = if along < SIDE / 2 { -1 } else { SIDE };
                    out.insert(f.cell(at, along, inland), colour(f.cell(at, from, inland)));
                }
            }
            return out;
        }

        let r = block(at);
        let inside = |x: i32, y: i32| x >= 0 && y >= 0 && x < self.size.0 && y < self.size.1;
        let mut ring: Vec<Cell> = vec![];
        for d in 1..=4 {
            let all = (r[1] - d..r[3] + d).flat_map(|y| (r[0] - d..r[2] + d).map(move |x| (x, y)));
            ring =
                all.filter(|&(x, y)| inside(x, y) && !overlap([x, y, x + 1, y + 1], r) && self.plain.contains(&colour((x, y)))).collect();
            if !ring.is_empty() {
                break;
            }
        }
        for y in r[1]..r[3] {
            for x in r[0]..r[2] {
                let nearest = ring.iter().min_by_key(|c| ((c.0 - x).pow(2) + (c.1 - y).pow(2), c.1, c.0));
                if let Some(&c) = nearest {
                    out.insert((x, y), colour(c));
                }
            }
        }
        if let Lie::River { south } = lie {
            let on = |k: i32, along: i32| if south { (at.0 + k, at.1 + along) } else { (at.0 + along, at.1 + k) };
            for k in MIDDLE {
                for along in 0..SIDE {
                    out.insert(on(k, along), colour(on(k, if along < SIDE / 2 { -1 } else { SIDE })));
                }
            }
        }
        out
    }
}

/// How much of the way a point of a tile's surroundings goes to the tile's level (1: all): `x`, `y` in cells from the tile's corner. A
/// town's 8 by 8 cells are level to their edges in the game's maps, and a port's but for its last cell inland and on the land's flanks; the
/// ground goes back to what it was in `RAMP` cells.
pub fn levelled(x: f64, y: f64, lie: Lie) -> f64 {
    const RAMP: f64 = 2.0;
    let side = f64::from(SIDE);
    let from = |r: [f64; 4], x: f64, y: f64| (r[0] - x).max(x - r[2]).max(0.0).hypot((r[1] - y).max(y - r[3]).max(0.0));
    let away = match lie {
        Lie::Dry | Lie::River { .. } => from([0.0, 0.0, side, side], x, y),
        Lie::Coast(f) => {
            let (along, inland) = f.from_sea(x, y);
            let shore = from([0.0, 0.0, side, f64::from(COAST.start)], along, inland);
            shore.min(from([1.0, 0.0, side - 1.0, side - 1.0], along, inland))
        }
    };
    let t = (1.0 - away / RAMP).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
#[path = "town_tiles_test.rs"]
mod tests;
