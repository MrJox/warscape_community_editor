//! Which battle tile a campaign's settlement is fought on: the painted one, changed by the battle `tile_upgrades.xml` for the people who
//! built its main building and for the building's level, as the game does it (docs/re/tile_upgrades.md), and what is wrong with the file.
//! The game says nothing of a wrong line: it goes on to the next group, or leaves the painted tile.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use wce_game_lists::tile_upgrades::{self, Group};
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;

use super::battle_checks::{Battles, People, Settlement};
use super::upgrades_lines::{Purpose, purpose};

/// Where the battle tiles are, as the file writes it.
const TILES: &str = "terrain\\tiles\\battle\\";

/// The most targets of a source the game keeps in a group.
pub const TARGETS: usize = 7;

/// A path as the game compares a target's: lower case, backslashes, none at the end.
fn plain(path: &str) -> String {
    let mut p = path.replace('/', "\\").to_lowercase();
    if p.ends_with('\\') {
        p.pop();
    }
    p
}

/// A tile as it is told of: without the battle tiles' folder.
pub fn told(tile: &str) -> &str {
    tile.strip_prefix(TILES).unwrap_or(tile)
}

/// A tile's folder without its variation, and the variation.
pub fn split(tile: &str) -> (&str, &str) {
    tile.rsplit_once('\\').unwrap_or(("", tile))
}

/// The groups' level for a main building's level (1 and up): half of it in a province's capital, a third elsewhere, rounded up.
pub fn group_level(level: u32, capital: bool) -> u32 {
    let share: f32 = if capital { 0.5 } else { 0.33 };
    (level as f32 * share).ceil() as u32
}

/// A line of the file: its group and its place there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct At {
    pub group: usize,
    pub upgrade: usize,
}

/// A tile the game may take, and the line that says so; none: the painted one stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub tile: String,
    pub by: Option<At>,
}

/// What the game makes of a tile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// More than one: the place of the battle chooses.
    pub hits: Vec<Hit>,

    /// The lines it passes over: their targets are no tiles.
    pub passed: Vec<At>,
}

impl Outcome {
    pub fn tile(&self) -> &str {
        self.hits.first().map_or("", |h| &h.tile)
    }

    /// No line is about it.
    pub fn stays(&self) -> bool {
        self.hits.iter().any(|h| h.by.is_none())
    }
}

/// A tile of the database: its cells and its set.
struct Known {
    size: (i32, i32),
    set: String,

    /// As the database writes it: how a line's source must.
    exact: String,
}

/// The file with the tiles it is about.
pub struct Upgrades {
    pub groups: Vec<Group>,
    tiles: Arc<HashMap<String, Known>>,

    /// Name -> its first group (the only one the game looks in), then source -> its lines there.
    first: HashMap<String, usize>,
    lines: Vec<HashMap<String, Vec<usize>>>,
}

impl Upgrades {
    pub fn new(xml: &str, db: &TileDatabase) -> Self {
        let mut tiles = HashMap::new();
        for t in &db.tiles {
            let set = t.set.map(|s| db.sets[s].name.clone()).unwrap_or_default();
            for v in &t.variations {
                let exact = format!("{}\\{}", t.location.replace('/', "\\"), v.location);
                tiles.insert(plain(&exact), Known { size: (t.width, t.height), set: set.clone(), exact });
            }
        }

        Self::of(xml, Arc::new(tiles))
    }

    /// Another file (this one edited) with the same tiles.
    pub fn with(&self, xml: &str) -> Self {
        Self::of(xml, self.tiles.clone())
    }

    fn of(xml: &str, tiles: Arc<HashMap<String, Known>>) -> Self {
        let groups = tile_upgrades::read(xml);
        let mut first = HashMap::new();
        let mut lines = vec![];
        for (i, g) in groups.iter().enumerate() {
            first.entry(g.name.clone()).or_insert(i);
            let mut of: HashMap<String, Vec<usize>> = HashMap::new();
            for (k, u) in g.upgrades.iter().enumerate() {
                let targets = of.entry(u.src.clone()).or_default();
                if targets.len() < TARGETS {
                    targets.push(k);
                }
            }
            lines.push(of);
        }

        Self { groups, tiles, first, lines }
    }

    pub fn group(&self, at: At) -> &Group {
        &self.groups[at.group]
    }

    pub fn is_tile(&self, path: &str) -> bool {
        self.tiles.contains_key(&plain(path))
    }

    /// The first group of a name: the one the game looks in.
    pub(super) fn first_of(&self, name: &str) -> Option<usize> {
        self.first.get(name).copied()
    }

    /// A tile, whole or as it is [`told`], as the database writes it.
    pub fn exact(&self, tile: &str) -> Option<&str> {
        let known = self.tiles.get(&plain(tile)).or_else(|| self.tiles.get(&plain(&format!("{TILES}{tile}"))));
        known.map(|k| k.exact.as_str())
    }

    /// A layout (a tile's folder) as it is [`told`] or whole, whole.
    pub fn whole_layout(&self, layout: &str) -> String {
        if layout.starts_with(TILES) { layout.to_owned() } else { format!("{TILES}{layout}") }
    }

    /// The database's tiles: as it writes each, its cells and its set.
    pub(super) fn known(&self) -> impl Iterator<Item = (&str, (i32, i32), &str)> {
        self.tiles.values().map(|k| (k.exact.as_str(), k.size, k.set.as_str()))
    }

    /// Whether a layout has a tile.
    pub(super) fn is_layout(&self, layout: &str) -> bool {
        self.tiles.keys().any(|t| split(t).0 == layout)
    }

    /// A tile's cells.
    pub fn size(&self, tile: &str) -> Option<(i32, i32)> {
        self.tiles.get(&plain(tile)).map(|k| k.size)
    }

    /// The tiles that may take the place of one (all, when it is not known), [`told`]: the layout it becomes now (`near`), the others of
    /// that one's set, its own layout, those the file leads to, then the others.
    pub fn fitting(&self, tile: &str, near: &str) -> Vec<String> {
        let size = self.size(tile);
        let (tile, near) = (plain(tile), plain(near));
        let folder = |p: &str| split(p).0.to_owned();
        let (own, now) = (folder(&tile), folder(&near));
        let set = self.tiles.get(&near).map(|k| k.set.as_str()).filter(|s| !s.is_empty());
        let led: HashSet<String> = self.groups.iter().flat_map(|g| &g.upgrades).map(|u| plain(&u.dst)).collect();
        let place = |path: &str, k: &Known| match split(path).0 {
            f if f == now => 0,
            _ if Some(k.set.as_str()) == set => 1,
            f if f == own => 2,
            _ => 4 - u8::from(led.contains(path)),
        };
        let fit = self.tiles.iter().filter(|(_, k)| size.is_none_or(|s| s == k.size));
        let mut out: Vec<(u8, &str)> = fit.map(|(path, k)| (place(path, k), told(path))).collect();
        out.sort_unstable();
        out.into_iter().map(|t| t.1.to_owned()).collect()
    }

    /// What a tile (`terrain\tiles\battle\<set>\<tile>\<variation>`) becomes with these groups asked for, in their order.
    pub fn resolve(&self, tile: &str, asked: &[String]) -> Outcome {
        let mut out = Outcome::default();
        let known = self.tiles.get(&plain(tile));
        let exact = known.map_or(tile, |k| &k.exact);
        let mut stays = true;
        for &group in asked.iter().filter_map(|n| self.first.get(n)) {
            // A line about the tile, else one about its set, whose name it changes in the tile's path.
            let set = known.map(|k| k.set.as_str()).filter(|s| !s.is_empty());
            let (lines, set) = match (self.lines[group].get(exact), set.and_then(|s| Some((self.lines[group].get(s)?, s)))) {
                (Some(l), _) => (l, None),
                (None, Some((l, s))) => (l, Some(s)),
                (None, None) => continue,
            };

            let mut all = true;
            for &upgrade in lines {
                let at = At { group, upgrade };
                let dst = &self.groups[group].upgrades[upgrade].dst;
                let to = plain(&set.map_or_else(|| dst.clone(), |s| exact.replacen(s, dst, 1)));
                if !self.tiles.contains_key(&to) {
                    all = false;
                    // (A set's line is about all its tiles: some have no counterpart.)
                    if set.is_none() {
                        out.passed.push(at);
                    }
                } else if out.hits.iter().all(|h| h.tile != to) {
                    out.hits.push(Hit { tile: to, by: Some(at) });
                }
            }

            if all {
                stays = false;
                break;
            }
        }

        if stays {
            out.hits.push(Hit { tile: plain(tile), by: None });
        }
        out
    }

    /// The groups the campaign asks for at a settlement of these people, its main building at `level`.
    pub fn asked(people: &People, level: u32, capital: bool) -> Vec<String> {
        Self::asked_at(people, group_level(level, capital))
    }

    /// The same, by the groups' level.
    pub(super) fn asked_at(people: &People, n: u32) -> Vec<String> {
        let (sub, culture) = (&people.key, &people.culture);
        vec![format!("level{n}_{sub}"), format!("level{n}_{culture}"), sub.clone(), culture.clone()]
    }

    /// Those of [`Upgrades::asked`] the file has: what a battle has to name for the game to make the same of its tiles.
    pub fn asked_of(&self, people: &People, level: u32, capital: bool) -> Vec<String> {
        Self::asked(people, level, capital).into_iter().filter(|n| self.first.contains_key(n)).collect()
    }

    /// Every settlement's tiles, for every people and level.
    pub fn table(&self, battles: &Battles, placed: &PlacedMap) -> Table {
        let tiles = battles.tiles(placed);
        let owners: BTreeSet<&str> = battles.settlements.iter().map(|s| s.people.as_str()).filter(|p| !p.is_empty()).collect();
        let mut peoples: Vec<Owner> =
            battles.peoples.iter().map(|p| Owner { people: p.clone(), starts: owners.contains(p.key.as_str()) }).collect();
        peoples.sort_by_key(|p| !p.starts);
        // Few tiles are painted for many settlements.
        let mut done: HashMap<(String, usize, u32), Outcome> = HashMap::new();
        let mut towns = vec![];
        for (s, t) in battles.settlements.iter().zip(tiles) {
            let Some(t) = t else { continue };
            let painted = format!("{}\\{}", t.location.replace('/', "\\"), t.variation);
            let mut cells = vec![];
            for (p, o) in peoples.iter().enumerate() {
                let of = (1..=s.top).map(|level| {
                    let key = (painted.clone(), p, group_level(level, s.capital));
                    done.entry(key).or_insert_with(|| self.resolve(&painted, &Self::asked(&o.people, level, s.capital))).clone()
                });
                cells.push(of.collect());
            }
            towns.push(Town { settlement: s.clone(), rect: t.rect(), painted: plain(&painted), cells });
        }

        Table { peoples, towns }
    }

    /// What is wrong with the file, whoever fights: errors first, then by its lines.
    pub fn problems(&self, battles: &Battles) -> Vec<Problem> {
        let mut out = vec![];
        self.wrong_paths(&mut out);
        self.wrong_groups(battles, &mut out);
        out.sort_by_key(|p| (!p.kind.is_error(), p.kind, p.line));
        out
    }

    fn wrong_paths(&self, out: &mut Vec<Problem>) {
        // Target or source -> its lines. A path without a tile's four folders is a set's, or a part of one.
        let mut gone: BTreeMap<(Kind, &str), Vec<At>> = BTreeMap::new();
        for (i, g) in self.groups.iter().enumerate().filter(|(i, g)| self.first.get(&g.name) == Some(i)) {
            for (k, u) in g.upgrades.iter().enumerate() {
                let at = At { group: i, upgrade: k };
                let whole = |p: &str| p.matches(['\\', '/']).count() >= 5;
                if (u.src.is_empty() || whole(&u.src)) && !self.is_tile(&u.dst) {
                    gone.entry((Kind::NoTarget, &u.dst)).or_default().push(at);
                }
                if !whole(&u.src) {
                    if u.src.is_empty() {
                        continue;
                    }
                    // A set's line: by its name alone.
                    match self.counterparts(&u.src, &u.dst) {
                        (_, 0) => gone.entry((Kind::NoSource, &u.src)).or_default().push(at),
                        (0, _) => out.push(Problem {
                            kind: Kind::NoTarget,
                            text: format!("{} becomes {}: no tile of the set has one there, so the line does nothing", u.src, u.dst),
                            line: u.line,
                            lines: 1,
                            at: vec![],
                        }),
                        _ => {}
                    }
                    continue;
                }

                match self.tiles.get(&plain(&u.src)) {
                    None => gone.entry((Kind::NoSource, &u.src)).or_default().push(at),
                    Some(k) if k.exact != u.src => gone.entry((Kind::Spelling, &u.src)).or_default().push(at),
                    Some(k) => {
                        if let Some(to) = self.tiles.get(&plain(&u.dst)).filter(|t| t.size != k.size) {
                            let text = format!(
                                "{} is {} x {} cells and becomes {}, {} x {}: it doesn't fill the place, or covers the tiles beside it",
                                told(&u.src),
                                k.size.0,
                                k.size.1,
                                told(&u.dst),
                                to.size.0,
                                to.size.1
                            );
                            out.push(Problem { kind: Kind::Footprint, text, line: u.line, lines: 1, at: vec![at] });
                        }
                    }
                }
            }

            for (src, first) in g.upgrades.iter().map(|u| (&u.src, u.line)) {
                let n = g.upgrades.iter().filter(|u| u.src == *src).count();
                if n > TARGETS && self.lines[i][src].first().is_some_and(|&k| g.upgrades[k].line == first) {
                    let text = format!("{}: {} has {n} targets, and the game keeps the first {TARGETS}", g.name, told(src));
                    out.push(Problem { kind: Kind::Targets, text, line: first, lines: n, at: vec![] });
                }
            }
        }

        for ((kind, path), lines) in gone {
            let what = match kind {
                Kind::NoSource if path.matches(['\\', '/']).count() < 5 => {
                    "no tile set's name (the game compares the name alone, without a path), so these lines do nothing"
                }
                Kind::NoSource => "no such tile, so these lines do nothing",
                Kind::Spelling => "not written as the tile database has it (capitals, or / for \\): the game doesn't find these lines",
                _ => "no such tile: the game passes over these lines, and takes the next group's or leaves the painted tile",
            };
            let path = if path.is_empty() { "(nothing)" } else { told(path) };
            out.push(Problem { kind, text: format!("{path}: {what}"), line: self.line(lines[0]), lines: lines.len(), at: lines });
        }
    }

    fn wrong_groups(&self, battles: &Battles, out: &mut Vec<Problem>) {
        for (i, g) in self.groups.iter().enumerate() {
            let first = &self.groups[self.first[&g.name]];
            let (kind, text) = if self.first[&g.name] != i {
                let text = format!("{}: the game looks in the first group of this name only, on line {}", g.name, first.line);
                (Kind::Again, text)
            } else if !battles.peoples.is_empty() && purpose(g, &battles.peoples) == Purpose::Unasked {
                (Kind::Unasked, format!("{}: no campaign battle asks for a group of this name", g.name))
            } else if let Some(why) = self.custom_wrong(i) {
                (Kind::Custom, format!("{}: {why}", g.name))
            } else {
                continue;
            };
            out.push(Problem { kind, text, line: g.line, lines: g.upgrades.len(), at: vec![At { group: i, upgrade: 0 }] });
        }
    }
}

/// What is wrong with a line or a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    NoTarget,
    NoSource,
    Spelling,
    Footprint,
    Targets,
    Again,
    Unasked,
    Custom,
}

impl Kind {
    pub const ALL: [Self; 8] =
        [Self::NoTarget, Self::NoSource, Self::Spelling, Self::Footprint, Self::Targets, Self::Again, Self::Unasked, Self::Custom];

    /// The game doesn't do what the lines say; the others change nothing, or may be meant.
    pub fn is_error(self) -> bool {
        matches!(self, Self::NoTarget | Self::Spelling | Self::Footprint)
    }

    /// There is one way out, and the game does the same after it, or what the line says (`Upgrades::fixed`).
    pub fn is_fixable(self) -> bool {
        matches!(self, Self::NoSource | Self::Spelling | Self::Again)
    }

    /// Another target puts it right: which is to be chosen.
    pub fn wants_target(self) -> bool {
        matches!(self, Self::NoTarget | Self::Footprint)
    }

    pub fn told(self) -> &'static str {
        match self {
            Self::NoTarget => "Targets that are no tile",
            Self::NoSource => "Sources that are no tile or set",
            Self::Spelling => "Sources spelled another way",
            Self::Footprint => "Targets of another size",
            Self::Targets => "Too many targets",
            Self::Again => "Groups never looked in: their name is taken",
            Self::Unasked => "Groups nothing asks for",
            Self::Custom => "Custom battle groups the game never reaches",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub kind: Kind,
    pub text: String,

    /// Its (first) line in the file, and how many it is about.
    pub line: usize,
    pub lines: usize,

    /// Those lines; a group's, its first.
    pub at: Vec<At>,
}

/// A people of the table.
#[derive(Clone, Debug)]
pub struct Owner {
    pub people: People,

    /// It has a settlement at the campaign's start.
    pub starts: bool,
}

/// A settlement of the table.
pub struct Town {
    pub settlement: Settlement,
    pub rect: [i32; 4],

    /// Its painted tile.
    pub painted: String,

    /// By owner ([`Table::peoples`]), then by the main building's level, from 1.
    pub cells: Vec<Vec<Outcome>>,
}

/// Every settlement with a tile, every owner, every level. Those that have a settlement at the start are the first owners.
pub struct Table {
    pub peoples: Vec<Owner>,
    pub towns: Vec<Town>,
}

/// What may be wrong with a settlement's tiles for an owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Doubt {
    /// A line's target is no tile: the game goes on without it.
    Passed,

    /// No line is about the painted tile.
    Stays,

    /// Its layout is not the same at every level.
    Layout,

    /// It gets smaller at a higher level.
    Shrinks,

    /// The place of the battle chooses among more than one.
    Several,
}

impl Doubt {
    pub const ALL: [Self; 5] = [Self::Passed, Self::Stays, Self::Layout, Self::Shrinks, Self::Several];

    /// Short, for a list; then what it means.
    pub fn told(self) -> (&'static str, &'static str) {
        match self {
            Self::Passed => ("Target missing", "A line for it leads to no tile: the game goes on without it"),
            Self::Stays => ("No line", "No line of the file is about the painted tile for this owner: it stays as it is painted"),
            Self::Layout => ("Layout changes", "It becomes another town, not a bigger one, when its main building grows"),
            Self::Shrinks => ("Gets smaller", "A higher main building gives it a smaller size"),
            Self::Several => ("Several targets", "More than one target for the same tile: the place of the battle chooses"),
        }
    }
}

/// A settlement's size by its tile's variation; none: not one of the game's three.
fn size(tile: &str) -> Option<usize> {
    ["minor", "small", "medium"].iter().position(|s| *s == split(tile).1)
}

impl Town {
    /// What may be wrong with it for an owner (the owner's place in the table).
    pub fn doubts(&self, owner: usize) -> Vec<Doubt> {
        let cells = &self.cells[owner];
        let pairs = || cells.iter().zip(cells.iter().skip(1));
        let is = |d: Doubt| match d {
            Doubt::Passed => cells.iter().any(|o| !o.passed.is_empty()),
            Doubt::Stays => cells.iter().any(Outcome::stays),
            Doubt::Layout => pairs().any(|(a, b)| split(a.tile()).0 != split(b.tile()).0),
            Doubt::Shrinks => pairs().any(|(a, b)| matches!((size(a.tile()), size(b.tile())), (Some(a), Some(b)) if b < a)),
            Doubt::Several => cells.iter().any(|o| o.hits.len() > 1),
        };
        Doubt::ALL.into_iter().filter(|&d| is(d)).collect()
    }
}

impl Table {
    /// The owners asked about: those with a settlement at the start, or all.
    pub fn owners(&self, all: bool) -> impl Iterator<Item = usize> + '_ {
        (0..self.peoples.len()).filter(move |&i| all || self.peoples[i].starts)
    }

    /// The cases (settlement, owner, level) that end on other tiles than in another table of the same settlements.
    pub fn changes(&self, other: &Self) -> Vec<(usize, usize, u32)> {
        let mut out = vec![];
        for (t, (a, b)) in self.towns.iter().zip(&other.towns).enumerate() {
            for (o, (a, b)) in a.cells.iter().zip(&b.cells).enumerate() {
                let tiles = |c: &Outcome| c.hits.iter().map(|h| h.tile.clone()).collect::<Vec<_>>();
                let of = a.iter().zip(b).enumerate().filter(|(_, (a, b))| tiles(a) != tiles(b));
                out.extend(of.map(|(l, _)| (t, o, l as u32 + 1)));
            }
        }

        out
    }

    /// The tiles these owners' settlements are fought on, with the cases (settlement, owner, level) of each; the most used first.
    pub fn tiles(&self, all: bool) -> Vec<(String, Vec<(usize, usize, u32)>)> {
        let mut out: HashMap<&str, Vec<(usize, usize, u32)>> = HashMap::new();
        for (t, town) in self.towns.iter().enumerate() {
            for o in self.owners(all) {
                for (l, cell) in town.cells[o].iter().enumerate() {
                    for h in &cell.hits {
                        out.entry(&h.tile).or_default().push((t, o, l as u32 + 1));
                    }
                }
            }
        }

        let mut out: Vec<_> = out.into_iter().map(|(t, c)| (t.to_owned(), c)).collect();
        out.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        out
    }
}

#[cfg(test)]
#[path = "town_upgrades_test.rs"]
pub(super) mod tests;
