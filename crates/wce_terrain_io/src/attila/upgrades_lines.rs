//! The battle `tile_upgrades.xml` line by line, for what the settlements' table can't say: what each group is for ([`Purpose`]), its lines
//! and groups made, changed, moved, copied and taken out, and a culture's whole set of groups made from another's ([`Copied`]). What the
//! game would pass over without a word is refused here (docs/re/tile_upgrades.md); a group nothing asks for is only told of.

use std::collections::{BTreeMap, BTreeSet};

use wce_game_lists::tile_upgrades::Group;

use super::battle_checks::People;
use super::town_upgrades::{At, TARGETS, Upgrades, split, told};
use super::upgrades_file::UpgradesFile;

/// The most custom battle groups the game tells apart: a bit of the map's mask each.
pub const CUSTOM: usize = 5;

/// The farms the game asks for, by its code; and for whom.
pub const FARMS: [(&str, &str, &str); 4] = [
    ("farm_western", "att_sub_cult_roman_west", "Western Romans"),
    ("farm_eastern", "att_sub_cult_roman_east", "Eastern Romans"),
    ("farm_nordic", "att_cult_barbarian", "barbarians"),
    ("farm_sassanid", "att_cult_eastern", "eastern peoples"),
];

/// When a group is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Purpose {
    /// `level<n>_<people>`, `<people>`: a settlement.
    Settlement,

    /// `level<n>`: a settlement outside a campaign.
    Level,
    Encampment,
    Farm,
    Road,
    Naval,

    /// A group with an `id`: a custom battle on a campaign's map.
    Custom,
    Unasked,
}

impl Purpose {
    pub const ALL: [Self; 8] =
        [Self::Settlement, Self::Level, Self::Encampment, Self::Farm, Self::Road, Self::Naval, Self::Custom, Self::Unasked];

    /// Short, for a list; then when the game looks in such a group.
    pub fn told(self) -> (&'static str, &'static str) {
        match self {
            Self::Settlement => ("Settlements", "At a settlement, by the people who built its main building and its level"),
            Self::Level => ("Settlements, no campaign", "At a settlement in a custom battle, by the level chosen there"),
            Self::Encampment => ("Encampments", "Where the defender is encamped: the camp is put in the middle of the battle"),
            Self::Farm => ("Farms", "Near farmland or a town's outskirts, by the people the region was first of"),
            Self::Road => ("Roads", "On a road"),
            Self::Naval => ("Sea battles", "In a sea battle, before anything else"),
            Self::Custom => ("Custom battles by place", "In a custom battle placed on the campaign's map, where its colour is painted"),
            Self::Unasked => ("Never used", "Nothing in the game asks for a group of this name"),
        }
    }
}

/// `level<n>_<who>` or `<who>`.
pub fn level_of(name: &str) -> (Option<u32>, &str) {
    let level = name.strip_prefix("level").and_then(|r| r.split_once('_'));
    level.and_then(|(n, who)| Some((Some(n.parse().ok()?), who))).unwrap_or((None, name))
}

pub fn purpose(group: &Group, peoples: &[People]) -> Purpose {
    if group.id.is_some() { Purpose::Custom } else { purpose_of(&group.name, peoples) }
}

/// By a group's name alone.
pub fn purpose_of(name: &str, peoples: &[People]) -> Purpose {
    let (level, who) = level_of(name);
    let camp = |c: &str| c == "rom_Roman" || peoples.iter().any(|p| p.culture == c);
    match name {
        "road" => Purpose::Road,
        "naval_normal" => Purpose::Naval,
        _ if FARMS.iter().any(|f| f.0 == name) => Purpose::Farm,
        _ if name.strip_prefix("encampment_").is_some_and(camp) => Purpose::Encampment,
        _ if name.strip_prefix("level").and_then(|n| n.parse().ok()).is_some_and(|n: u32| (1..=4).contains(&n)) => Purpose::Level,
        _ if level.is_none_or(|n| (1..=9).contains(&n)) && peoples.iter().any(|p| p.key == who || p.culture == who) => Purpose::Settlement,
        _ => Purpose::Unasked,
    }
}

/// What a line is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Nothing: its target is put in the middle of the battle.
    Middle,
    Tile,

    /// All the tiles of a set.
    Set,
}

pub fn source(src: &str) -> Source {
    match src {
        "" => Source::Middle,
        s if s.contains(['\\', '/']) => Source::Tile,
        _ => Source::Set,
    }
}

/// The folder of a tile's set: the one below the battle tiles'.
fn folder(tile: &str) -> &str {
    told(tile).split('\\').next().unwrap_or_default()
}

/// A layout's letter: `orc_city_a` is of the series `orc_city`. None: a place with a name.
fn letter(layout: &str) -> Option<&str> {
    layout.rsplit_once('_').map(|l| l.1).filter(|l| l.len() == 1)
}

/// A culture's (or a people's) groups made from another's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub lines: Vec<CopiedLine>,

    /// What the other's lines lead to (a layout, an encampment), what it is for this one (none: to be chosen), and by how many lines.
    pub layouts: Vec<(String, Option<String>, usize)>,

    /// Lines left out: this one has its own about their sources already.
    pub kept: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiedLine {
    pub group: String,
    pub src: String,

    /// The other's target, and this one's; none: no layout is chosen for it, or it has no tile of that size.
    pub of: String,
    pub dst: Option<String>,
}

impl Copied {
    pub fn ready(&self) -> usize {
        self.lines.iter().filter(|l| l.dst.is_some()).count()
    }
}

/// What is chosen for a [`Copied`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swaps {
    /// A set's folder -> the one that takes its place.
    pub sets: BTreeMap<String, String>,

    /// A layout -> another, over what the sets give it.
    pub layouts: BTreeMap<String, String>,
}

impl Upgrades {
    /// The tiles of a set that have a counterpart under another's name, of those it has.
    pub fn counterparts(&self, set: &str, to: &str) -> (usize, usize) {
        let of: Vec<(&str, (i32, i32))> = self.known().filter(|k| !set.is_empty() && k.2 == set).map(|k| (k.0, k.1)).collect();
        let has = |(tile, size): &&(&str, (i32, i32))| self.size(&tile.replacen(set, to, 1)) == Some(*size);
        (of.iter().filter(has).count(), of.len())
    }

    /// The database's tiles, [`told`].
    pub fn tiles(&self) -> Vec<String> {
        let mut of: Vec<String> = self.known().map(|k| told(k.0).to_owned()).collect();
        of.sort_unstable();
        of
    }

    /// The names of the database's sets that have tiles.
    pub fn sets(&self) -> Vec<String> {
        let of: BTreeSet<&str> = self.known().map(|k| k.2).filter(|s| !s.is_empty()).collect();
        of.into_iter().map(str::to_owned).collect()
    }

    /// The folders sets' tiles are in: what a set can become.
    pub fn folders(&self) -> Vec<String> {
        let of: BTreeSet<&str> = self.known().map(|k| folder(k.0)).collect();
        of.into_iter().map(str::to_owned).collect()
    }

    /// The folders with counterparts of a set's tiles, those with the most first.
    pub fn set_targets(&self, set: &str) -> Vec<String> {
        let mut of: Vec<(usize, String)> = self.folders().into_iter().map(|f| (self.counterparts(set, &f).0, f)).collect();
        of.retain(|f| f.0 > 0 && f.1 != set);
        of.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        of.into_iter().map(|f| f.1).collect()
    }

    /// The tiles that can be a camp: those the file's groups lead to, those beside them, then the others.
    pub fn camps(&self) -> Vec<String> {
        let led: BTreeSet<&str> =
            self.groups.iter().flat_map(|g| &g.upgrades).filter(|u| u.src.is_empty()).filter_map(|u| self.exact(&u.dst)).collect();
        let beside: BTreeSet<&str> = led.iter().map(|t| folder(t)).collect();
        let mut of: Vec<(u8, &str)> =
            self.known().map(|k| (if led.contains(k.0) { 0 } else { 2 - u8::from(beside.contains(folder(k.0))) }, told(k.0))).collect();
        of.sort_unstable();
        of.into_iter().map(|t| t.1.to_owned()).collect()
    }

    /// A line as the game takes it (its source and target as the database writes them), for a group; `at`: the line it takes the place of.
    ///
    /// # Errors
    ///
    /// The game would pass over it, or it is there already.
    fn line_of(&self, group: usize, src: &str, dst: &str, at: Option<usize>) -> Result<(String, String), String> {
        let g = self.groups.get(group).ok_or("no such group")?;
        let tile =
            |t: &str| self.exact(t).map(str::to_owned).ok_or_else(|| format!("{}: no such tile", if t.is_empty() { "(none)" } else { t }));
        let others = || g.upgrades.iter().enumerate().filter(|(k, _)| Some(*k) != at).map(|(_, u)| u);
        let (src, dst) = match source(src) {
            Source::Middle => {
                if !g.name.starts_with("encampment_") {
                    return Err("only an encampment's line has no source".to_owned());
                }
                (String::new(), tile(dst)?)
            }
            // (A tile is known by its shorter name too: a set's has no `\`.)
            Source::Tile => {
                let (src, dst) = (tile(src)?, tile(dst)?);
                self.fits(&src, &dst)?;
                (src, dst)
            }
            Source::Set => match self.counterparts(src, dst) {
                (_, 0) => return Err(format!("{src}: no such tile set")),
                (0, _) => return Err(format!("no tile of {src} has one of its size in {dst}")),
                _ => (src.to_owned(), dst.to_owned()),
            },
        };
        if g.name.starts_with("encampment_") && (!src.is_empty() || others().next().is_some()) {
            return Err("an encampment has one line, its camp".to_owned());
        }
        let same: Vec<_> = others().filter(|u| u.src == src).collect();
        if same.iter().any(|u| u.dst == dst || self.exact(&u.dst) == Some(&dst)) {
            return Err("the group has this line already".to_owned());
        }
        if same.len() >= TARGETS {
            return Err(format!("it has {TARGETS} targets already, the most the game keeps"));
        }
        Ok((src, dst))
    }

    /// The file with a line more, after one of its group (none: after its last).
    ///
    /// # Errors
    ///
    /// The game would pass over it, or it is there already.
    pub fn line_added(&self, f: &UpgradesFile, group: usize, after: Option<usize>, src: &str, dst: &str) -> Result<UpgradesFile, String> {
        let (src, dst) = self.line_of(group, src, dst, None)?;
        let mut out = f.clone();
        out.put_line(group, after, &src, &dst)?;
        Ok(out)
    }

    /// The file with another source and target for a line.
    ///
    /// # Errors
    ///
    /// The game would pass over it, or it is there already.
    pub fn line_set(&self, f: &UpgradesFile, at: At, src: &str, dst: &str) -> Result<UpgradesFile, String> {
        let (src, dst) = self.line_of(at.group, src, dst, Some(at.upgrade))?;
        let mut out = f.clone();
        out.set(at, "src", &src)?;
        out.set(at, "dst", &dst)?;
        Ok(out)
    }

    /// The file without these lines.
    ///
    /// # Errors
    ///
    /// There is no such line.
    pub fn lines_removed(&self, f: &UpgradesFile, of: &[At]) -> Result<UpgradesFile, String> {
        let mut out = f.clone();
        out.remove(of)?;
        Ok(out)
    }

    /// The file with a line in the place of the one before it, or after.
    ///
    /// # Errors
    ///
    /// There is none that way.
    pub fn line_moved(&self, f: &UpgradesFile, at: At, down: bool) -> Result<UpgradesFile, String> {
        let to = if down { Some(at.upgrade + 1) } else { at.upgrade.checked_sub(1) };
        let to = to.filter(|&k| k < self.group(at).upgrades.len()).ok_or("no line that way")?;
        let mut out = f.clone();
        out.swap_lines(at, At { upgrade: to, ..at })?;
        Ok(out)
    }

    /// A name a group can have.
    fn free(&self, name: &str) -> Result<(), String> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
            return Err("a group's name is of letters, digits, _ and -".to_owned());
        }
        match self.first_of(name) {
            Some(g) => Err(format!("{name} is there, on line {}: the game looks in the first group of a name only", self.groups[g].line)),
            None => Ok(()),
        }
    }

    /// The file with an empty group more, after the last of its purpose.
    ///
    /// # Errors
    ///
    /// The name is taken, or can't be one.
    pub fn group_added(&self, f: &UpgradesFile, name: &str, peoples: &[People]) -> Result<UpgradesFile, String> {
        self.free(name)?;
        let is = purpose_of(name, peoples);
        let after = self.groups.iter().rposition(|g| purpose(g, peoples) == is);
        let mut out = f.clone();
        out.put_group(after, &[("name", name.to_owned())])?;
        Ok(out)
    }

    /// The file with a group's copy after it, under another name.
    ///
    /// # Errors
    ///
    /// The name is taken, or can't be one.
    pub fn group_copied(&self, f: &UpgradesFile, group: usize, name: &str) -> Result<UpgradesFile, String> {
        self.free(name)?;
        let mut out = f.clone();
        out.copy_group(group, name)?;
        Ok(out)
    }

    /// The file with another name for a group.
    ///
    /// # Errors
    ///
    /// The name is taken, or can't be one.
    pub fn group_renamed(&self, f: &UpgradesFile, group: usize, name: &str) -> Result<UpgradesFile, String> {
        self.free(name)?;
        let mut out = f.clone();
        out.set_group(group, "name", name)?;
        Ok(out)
    }

    /// The file without a group.
    ///
    /// # Errors
    ///
    /// There is no such group.
    pub fn group_removed(&self, f: &UpgradesFile, group: usize) -> Result<UpgradesFile, String> {
        let mut out = f.clone();
        out.remove_groups(&[group])?;
        self.numbered(out)
    }

    /// The file with a group in the place of the one before it (or after) of its purpose.
    ///
    /// # Errors
    ///
    /// There is none that way.
    pub fn group_moved(&self, f: &UpgradesFile, group: usize, down: bool, peoples: &[People]) -> Result<UpgradesFile, String> {
        let to = self.beside(group, down, peoples).ok_or("no group that way")?;
        let mut out = f.clone();
        out.swap_groups(group.min(to), group.max(to))?;
        self.numbered(out)
    }

    /// The group before or after one, of its purpose.
    pub fn beside(&self, group: usize, down: bool, peoples: &[People]) -> Option<usize> {
        let is = purpose(self.groups.get(group)?, peoples);
        let of = |g: &usize| purpose(&self.groups[*g], peoples) == is;
        if down { (group + 1..self.groups.len()).find(of) } else { (0..group).rev().find(of) }
    }

    /// The custom battle groups with a colour, in the file's order: the map's mask has a bit for each of the first five.
    pub fn customs(&self) -> Vec<usize> {
        (0..self.groups.len()).filter(|&g| self.groups[g].id.is_some() && self.groups[g].colour.is_some()).collect()
    }

    /// Why the game never asks for a custom battle group: it takes the one whose `id` is the place of its colour among the file's.
    pub(super) fn custom_wrong(&self, group: usize) -> Option<String> {
        let g = &self.groups[group];
        let id = g.id?;
        let of = self.customs();
        let Some(at) = of.iter().position(|&x| x == group) else { return Some("it has no colour".to_owned()) };
        if let Some(&other) = of[..at].iter().find(|&&o| self.groups[o].colour == g.colour) {
            return Some(format!("{} has the same colour", self.groups[other].name));
        }
        if at >= CUSTOM {
            return Some(format!("the game tells the first {CUSTOM} apart, and this is number {}", at + 1));
        }
        (id != at as i32).then(|| format!("its id is {id}, and it is number {at} of those with a colour: the two have to be the same"))
    }

    /// The custom battle groups' ids by their places, as the game counts them: those whose place `f` changed. The others keep the id
    /// they came with, whatever it is (Thrones of Britannia's only one has 4).
    fn numbered(&self, mut f: UpgradesFile) -> Result<UpgradesFile, String> {
        let now = self.with(&f.text());
        let were: Vec<&str> = self.customs().into_iter().map(|g| self.groups[g].name.as_str()).collect();
        for (k, g) in now.customs().into_iter().enumerate() {
            let moved = were.get(k) != Some(&now.groups[g].name.as_str());
            if moved && now.groups[g].id != Some(k as i32) {
                f.set_group(g, "id", &k.to_string())?;
            }
        }
        Ok(f)
    }

    /// The file with a custom battle group more: the last of them, without lines.
    ///
    /// # Errors
    ///
    /// The name or the colour is taken, or there are as many as the game tells apart.
    pub fn custom_added(&self, f: &UpgradesFile, name: &str, colour: [u8; 3]) -> Result<UpgradesFile, String> {
        self.free(name)?;
        let of = self.customs();
        if of.len() >= CUSTOM {
            return Err(format!("there are {}, and the game tells {CUSTOM} apart: change one of those, or take one out first", of.len()));
        }
        self.free_colour(None, colour)?;
        let [r, g, b] = colour.map(|c| c.to_string());
        let mut out = f.clone();
        out.put_group(
            of.last().copied(),
            &[("name", name.to_owned()), ("red", r), ("green", g), ("blue", b), ("id", of.len().to_string())],
        )?;
        self.numbered(out)
    }

    fn free_colour(&self, but: Option<usize>, colour: [u8; 3]) -> Result<(), String> {
        let taken = self.customs().into_iter().find(|&g| Some(g) != but && self.groups[g].colour == Some(colour));
        taken.map_or(Ok(()), |g| Err(format!("{} has this colour", self.groups[g].name)))
    }

    /// The file with another colour for a custom battle group.
    ///
    /// # Errors
    ///
    /// Another has it, or it isn't a custom battle's.
    pub fn custom_coloured(&self, f: &UpgradesFile, group: usize, colour: [u8; 3]) -> Result<UpgradesFile, String> {
        self.free_colour(Some(group), colour)?;
        if self.groups.get(group).is_none_or(|g| g.id.is_none()) {
            return Err("not a custom battle's group".to_owned());
        }
        let mut out = f.clone();
        for (name, v) in ["red", "green", "blue"].into_iter().zip(colour) {
            out.set_group(group, name, &v.to_string())?;
        }
        Ok(out)
    }

    /// The groups with lines of a culture's or a people's own, encampment included.
    pub fn groups_for(&self, who: &str) -> Vec<usize> {
        let is = |n: &str| level_of(n).1 == who || n.strip_prefix("encampment_") == Some(who);
        (0..self.groups.len()).filter(|&i| self.first_of(&self.groups[i].name) == Some(i) && is(&self.groups[i].name)).collect()
    }

    /// The folders of the layouts a culture's or a people's settlements become.
    pub fn folders_for(&self, who: &str) -> Vec<String> {
        let of = self.groups_for(who).into_iter().flat_map(|g| &self.groups[g].upgrades).filter(|u| source(&u.src) == Source::Tile);
        let of: BTreeSet<&str> = of.filter_map(|u| self.exact(&u.dst)).map(folder).collect();
        of.into_iter().map(str::to_owned).collect()
    }

    /// The layouts (or camps) of a tile's size that may take its layout's place; [`told`].
    pub fn layouts_like(&self, layout: &str) -> Vec<String> {
        let Some(size) = self.known().find(|k| split(k.0).0 == layout).map(|k| k.1) else { return vec![] };
        let own = folder(layout);
        let of: BTreeSet<(bool, &str)> = self.known().filter(|k| k.1 == size).map(|k| (folder(k.0) != own, told(split(k.0).0))).collect();
        of.into_iter().map(|l| l.1.to_owned()).collect()
    }

    /// A layout after the sets' swap: the one of the same letter in the other set, a place with a name itself. None: to be chosen.
    fn swapped(&self, layout: &str, swaps: &Swaps) -> Option<String> {
        if let Some(l) = swaps.layouts.get(layout) {
            return Some(l.clone());
        }
        let name = split(layout).1;
        let Some((to, mine)) = swaps.sets.get(folder(layout)).zip(letter(name)) else { return Some(layout.to_owned()) };
        let of: BTreeSet<&str> =
            self.known().map(|k| split(k.0).0).filter(|l| folder(l) == to && letter(split(l).1) == Some(mine)).collect();
        let mut of = of.into_iter();
        of.next().filter(|_| of.next().is_none()).map(str::to_owned)
    }

    /// What `to`'s groups would be, made from `from`'s (each a culture, or a people): only the lines `to` has none for.
    pub fn copied(&self, from: &str, to: &str, swaps: &Swaps) -> Copied {
        let mut out = Copied::default();
        let mut layouts: BTreeMap<String, (Option<String>, usize)> = BTreeMap::new();
        for g in self.groups_for(from) {
            let g = &self.groups[g];
            let Some(start) = g.name.strip_suffix(from) else { continue };
            let group = format!("{start}{to}");
            for u in &g.upgrades {
                if !self.lines_of(&group, &u.src).is_empty()
                    || u.src.is_empty() && self.first_of(&group).is_some_and(|g| !self.groups[g].upgrades.is_empty())
                {
                    out.kept += 1;
                    continue;
                }

                let of = u.dst.clone();
                let mut line = |dst| out.lines.push(CopiedLine { group: group.clone(), src: u.src.clone(), of: of.clone(), dst });
                if source(&u.src) == Source::Set {
                    let dst = swaps.sets.get(&u.dst).unwrap_or(&u.dst);
                    line((self.counterparts(&u.src, dst).0 > 0).then(|| dst.clone()));
                    continue;
                }

                // (What the game passes over isn't copied.)
                let (Some(tile), true) = (self.exact(&u.dst), u.src.is_empty() || self.exact(&u.src) == Some(&u.src)) else { continue };
                let (layout, size) = split(tile);
                let new = self.swapped(layout, swaps);
                let place = layouts.entry(layout.to_owned()).or_insert_with(|| (new.clone(), 0));
                place.1 += 1;
                let sized = |l: &String| self.exact(&format!("{l}\\{size}")).map(str::to_owned);
                // (A camp's one tile has its folder's name.)
                let only = |l: &String| self.known().map(|k| k.0).filter(|t| split(t).0 == l).min().map(str::to_owned);
                let dst = new.as_ref().and_then(|l| sized(l).or_else(|| u.src.is_empty().then(|| only(l)).flatten()));
                line(dst.filter(|d| u.src.is_empty() || self.size(d) == self.size(&u.src)));
            }
        }

        out.layouts = layouts.into_iter().map(|(l, (to, n))| (l, to, n)).collect();
        out
    }

    /// The file with a [`Copied`]'s lines that have a target.
    ///
    /// # Errors
    ///
    /// None has.
    pub fn with_copied(&self, f: &UpgradesFile, copied: &Copied) -> Result<UpgradesFile, String> {
        let of = copied.lines.iter().filter_map(|l| Some((l.group.clone(), l.src.clone(), l.dst.clone()?)));
        let of: Vec<_> = of.collect();
        if of.is_empty() {
            return Err("no line has a target".to_owned());
        }
        f.with_lines(&of)
    }
}

#[cfg(test)]
#[path = "upgrades_lines_test.rs"]
mod tests;
