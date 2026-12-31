//! The lines a new tile or people lacks in the battle `tile_upgrades.xml`: what the settlements' table has no line for ([`Gap`]), which
//! layout the file's other lines say it becomes ([`Offer`]: only where all that is known agrees, never a guess), and the lines written.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wce_terrain::bca::rules::in_settlement;

use super::battle_checks::People;
use super::town_upgrades::{Table, Upgrades, group_level, split, told};
use super::upgrades_file::{UpgradesFile, Whom};

/// A layout (a tile's folder) no line is about for some peoples, at some of its painted sizes and levels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The peoples' places in the table: all of a culture, or one.
    pub owners: Vec<usize>,
    pub whom: Whom,
    pub layout: String,

    /// The painted tiles and the groups' levels without a line.
    pub missing: Vec<(String, u32)>,

    /// The settlements painted with it: their places in the table.
    pub towns: Vec<usize>,
    /// The layouts these peoples' lines lead to: their own towns, and those everyone keeps.
    pub led: Vec<String>,
    pub offer: Option<Offer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub layout: String,
    pub why: Why,
}

/// What says that a layout becomes another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// These peoples' lines for its other sizes or levels.
    Itself,

    /// It stays itself for every other culture.
    Everyone,

    /// The other named towns of its set stay themselves.
    Named,

    /// The other layouts of its series (`..._a`, `..._b`) go letter to letter.
    Series,
}

impl Why {
    /// Short, for a list; then what it means.
    pub fn told(self) -> (&'static str, &'static str) {
        match self {
            Self::Itself => ("as at other levels", "Their lines for its other sizes and levels say so"),
            Self::Everyone => ("as for the others", "It stays itself for every other culture"),
            Self::Named => ("a named town", "The other named towns of its set stay themselves for them"),
            Self::Series => ("letter to letter", "The others of its series all go to the same letter of this one, for them"),
        }
    }
}

/// (Groups' level, painted size) -> the size it becomes there.
pub type Sizes = HashMap<(u32, String), String>;

/// What the lines of some peoples make of the layouts: each, all it becomes.
type Learned = BTreeMap<String, BTreeSet<String>>;

/// The series of a layout and its letter: `orc_city_a` is `orc_city` and `a`. None: a town with a name.
fn series(layout: &str) -> Option<(&str, &str)> {
    layout.rsplit_once('_').filter(|(_, l)| l.len() == 1)
}

/// A group's level, if it is of one, and whose it is.
fn level_and_name(group: &str) -> (Option<u32>, &str) {
    let level = group.strip_prefix("level").and_then(|r| r.split_once('_'));
    level.and_then(|(n, who)| Some((Some(n.parse().ok()?), who))).unwrap_or((None, group))
}

impl Upgrades {
    fn learned(&self, who: &[&str]) -> Learned {
        let mut out = Learned::new();
        for (_, g) in self.groups.iter().enumerate().filter(|(i, g)| self.first_of(&g.name) == Some(*i)) {
            if !who.contains(&level_and_name(&g.name).1) {
                continue;
            }
            for u in &g.upgrades {
                if let (Some(src), Some(dst)) = (self.exact(&u.src), self.exact(&u.dst)) {
                    out.entry(split(src).0.to_lowercase()).or_default().insert(split(dst).0.to_lowercase());
                }
            }
        }

        out
    }

    /// The size a painted one becomes at a groups' level: what most of the file's lines say; none: no line says.
    pub fn sizes(&self) -> Sizes {
        let mut count: BTreeMap<(u32, String), BTreeMap<String, usize>> = BTreeMap::new();
        for (_, g) in self.groups.iter().enumerate().filter(|(i, g)| self.first_of(&g.name) == Some(*i)) {
            let n = level_and_name(&g.name).0.unwrap_or(1);
            for u in g.upgrades.iter().filter(|u| in_settlement(&u.src)) {
                if let (Some(src), Some(dst)) = (self.exact(&u.src), self.exact(&u.dst)) {
                    let to = count.entry((n, split(src).1.to_lowercase())).or_default();
                    *to.entry(split(dst).1.to_lowercase()).or_default() += 1;
                }
            }
        }

        let most = |of: BTreeMap<String, usize>| of.into_iter().max_by_key(|c| c.1).map(|c| c.0);
        count.into_iter().filter_map(|(k, of)| Some((k, most(of)?))).collect()
    }

    /// The tile of `layout` for a painted tile at a groups' level: of the size the file gives, else the biggest it has below that.
    pub fn sized(&self, sizes: &Sizes, layout: &str, painted: &str, level: u32) -> Option<String> {
        const SIZES: [&str; 3] = ["minor", "small", "medium"];
        let from = split(painted).1.to_lowercase();
        let want = sizes.get(&(level, from.clone())).cloned().unwrap_or(from);
        let has = |size: &str| self.exact(&format!("{layout}\\{size}")).map(str::to_owned);
        has(&want).or_else(|| {
            let top = SIZES.iter().position(|s| *s == want)?;
            SIZES[..top].iter().rev().find_map(|s| has(s))
        })
    }

    /// The people have groups of their own: their lines are not their culture's.
    fn has_own(&self, p: &People) -> bool {
        self.groups.iter().any(|g| level_and_name(&g.name).1 == p.key)
    }

    /// The names of the groups with a people's lines.
    fn own_names<'a>(&self, p: &'a People) -> &'a str {
        if self.has_own(p) { &p.key } else { &p.culture }
    }

    /// A people with groups of their own that go by their culture's here.
    fn borrowed(&self, p: &People, painted: &str, n: u32) -> bool {
        let made = self.resolve(painted, &Self::asked_at(p, n));
        self.has_own(p) && made.hits.iter().any(|h| h.by.is_some_and(|at| level_and_name(&self.group(at).name).1 == p.culture))
    }

    /// The tile a people's settlement stops at: a groups' level above the first has no line, the one for every level answers, and the file's
    /// other lines give its layout a bigger size there.
    fn stunted(&self, sizes: &Sizes, p: &People, painted: &str, n: u32) -> bool {
        let made = self.resolve(painted, &Self::asked_at(p, n));
        let [hit] = &made.hits[..] else { return false };
        let every = hit.by.is_some_and(|at| level_and_name(&self.group(at).name).0.is_none());
        n > 1 && every && self.sized(sizes, split(&hit.tile).0, painted, n).is_some_and(|t| Some(&*t) != self.exact(&hit.tile))
    }

    /// What no line is about, or none for a level above the first, for every people and painted settlement tile: the peoples of a culture together where they lack the same.
    pub fn gaps(&self, table: &Table) -> Vec<Gap> {
        let most = table.towns.iter().map(|t| group_level(t.settlement.top, true)).max().unwrap_or(1);
        let mut towns: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, t) in table.towns.iter().enumerate() {
            towns.entry(&t.painted).or_default().push(i);
        }

        let sizes = self.sizes();
        // Culture and layout -> what each of its peoples lacks.
        type Lacks = BTreeMap<usize, Vec<(String, u32)>>;
        let mut lacks: BTreeMap<(&str, &str), Lacks> = BTreeMap::new();
        for painted in towns.keys() {
            for (o, owner) in table.peoples.iter().enumerate() {
                let p = &owner.people;
                for n in 1..=most {
                    let stays = self.resolve(painted, &Self::asked_at(p, n)).stays();
                    if stays || self.stunted(&sizes, p, painted, n) || self.borrowed(p, painted, n) {
                        let of = lacks.entry((&p.culture, split(painted).0)).or_default();
                        of.entry(o).or_default().push(((*painted).to_owned(), n));
                    }
                }
            }
        }

        let mut out = vec![];
        for ((_, layout), of) in lacks {
            // Those with groups of their own apart; the others go by their culture's.
            let (own, rest): (Vec<_>, Vec<_>) = of.into_iter().partition(|(o, _)| self.has_own(&table.peoples[*o].people));
            let at: Vec<usize> = towns.iter().filter(|(p, _)| split(p).0 == layout).flat_map(|(_, t)| t.iter().copied()).collect();
            let gap = |owners, whom, missing| Gap {
                owners,
                whom,
                layout: layout.to_owned(),
                missing,
                towns: at.clone(),
                led: vec![],
                offer: None,
            };
            if let Some((_, first)) = rest.first() {
                out.push(gap(rest.iter().map(|r| r.0).collect(), Whom::Culture, first.clone()));
            }
            out.extend(own.into_iter().map(|(o, missing)| gap(vec![o], Whom::People, missing)));
        }

        out.sort_by(|a, b| a.layout.cmp(&b.layout));
        let cultures: BTreeSet<&str> = table.peoples.iter().map(|p| p.people.culture.as_str()).collect();
        let all: Vec<(&str, Learned)> = cultures.into_iter().map(|c| (c, self.learned(&Self::names(table, c)))).collect();
        for g in &mut out {
            let people = &table.peoples[g.owners[0]].people;
            let mine = self.learned(&[self.own_names(people)]);
            let others: Vec<&Learned> = all.iter().filter(|(c, l)| *c != people.culture && !l.is_empty()).map(|(_, l)| l).collect();
            g.led = mine.values().flatten().cloned().collect::<BTreeSet<_>>().into_iter().collect();
            g.offer = self.offer(&g.layout, &mine, &others);
        }
        out
    }

    /// The names the groups of a culture's peoples go by.
    fn names<'a>(table: &'a Table, culture: &'a str) -> Vec<&'a str> {
        let peoples = table.peoples.iter().map(|p| &p.people).filter(|p| p.culture == culture);
        peoples.map(|p| p.key.as_str()).chain([culture]).collect()
    }

    fn offer(&self, layout: &str, mine: &Learned, others: &[&Learned]) -> Option<Offer> {
        let only = |of: &BTreeSet<String>| (of.len() == 1).then(|| of.first().cloned()).flatten();
        let give = |layout: String, why| Some(Offer { layout, why });
        if let Some(of) = mine.get(layout) {
            // (Two answers: which is to be chosen.)
            return only(of).and_then(|l| give(l, Why::Itself));
        }

        let itself = |l: &Learned| l.get(layout).map(|of| only(of).as_deref() == Some(layout));
        let told: Vec<bool> = others.iter().filter_map(|l| itself(l)).collect();
        if told.len() > 1 && told.iter().all(|t| *t) {
            return give(layout.to_owned(), Why::Everyone);
        }

        let (set, name) = split(layout);
        let siblings = |of: &dyn Fn(&str) -> bool| -> Vec<(String, Option<String>)> {
            let of = mine.iter().filter(|(l, _)| split(l).0 == set && of(split(l).1));
            of.map(|(l, to)| (l.clone(), only(to))).collect()
        };
        let Some((stem, letter)) = series(name) else {
            let named = siblings(&|n| series(n).is_none());
            let stay = named.len() > 1 && named.iter().all(|(l, to)| to.as_ref() == Some(l));
            return if stay { give(layout.to_owned(), Why::Named) } else { None };
        };

        let of = siblings(&|n| series(n).is_some_and(|s| s.0 == stem));
        let to: Option<BTreeSet<String>> = of
            .iter()
            .map(|(l, to)| {
                let (stem, to_letter) = series(to.as_ref()?)?;
                (series(l)?.1 == to_letter).then(|| stem.to_owned())
            })
            .collect();
        let to = to.filter(|t| of.len() > 1 && t.len() == 1)?.pop_first()?;
        let to = format!("{to}_{letter}");
        // (There may be no such letter.)
        self.is_layout(&to).then_some(Offer { layout: to, why: Why::Series })
    }

    /// The layouts that fit a gap's, by the folders: the one offered, those these peoples' lines lead to with the towns of most of them
    /// first, then in [`Upgrades::fitting`]'s order.
    pub fn layouts(&self, gap: &Gap) -> Vec<String> {
        let near = gap.offer.as_ref().map_or(&gap.layout, |o| &o.layout);
        let sizes = self.sizes();
        let tile = |l: &str| gap.missing.first().and_then(|(p, n)| self.sized(&sizes, l, p, *n)).unwrap_or_default();
        let mut out: Vec<String> = vec![];
        for t in self.fitting(&gap.missing[0].0, &tile(near)) {
            let l = split(&t).0.to_owned();
            if !out.contains(&l) {
                out.push(l);
            }
        }

        let mut sets: HashMap<&str, usize> = HashMap::new();
        gap.led.iter().for_each(|l| *sets.entry(split(l).0).or_default() += 1);
        out.sort_by_cached_key(|l| {
            let whole = self.whole_layout(l);
            let offered = gap.offer.as_ref().is_some_and(|o| o.layout == whole);
            let named = series(split(&whole).1).is_none();
            let led = gap.led.contains(&whole).then(|| sets[split(&whole).0]);
            (!offered, led.is_none(), named, std::cmp::Reverse(led))
        });
        out
    }

    /// What the painted settlements' layout becomes for a people: another's example. None: no line, or not one answer.
    pub fn becomes(&self, people: &People, layout: &str) -> Option<String> {
        let of = self.learned(&[self.own_names(people)]);
        of.get(layout).filter(|t| t.len() == 1).and_then(|t| t.first().cloned())
    }

    /// The file with the lines of these gaps, each made the layout beside it.
    ///
    /// # Errors
    ///
    /// A layout without a tile of the size, or a case that would not end on it.
    pub fn filled(&self, file: &UpgradesFile, table: &Table, gaps: &[(&Gap, &str)]) -> Result<UpgradesFile, String> {
        let most = table.towns.iter().map(|t| group_level(t.settlement.top, true)).max().unwrap_or(1);
        let sizes = self.sizes();
        let mut lines: Vec<(String, String, String)> = vec![];
        let mut meant: Vec<(&People, &str, u32, String)> = vec![];
        for (g, layout) in gaps {
            let people = &table.peoples[g.owners[0]].people;
            let who = if g.whom == Whom::Culture { &people.culture } else { &people.key };
            for (painted, n) in &g.missing {
                let layout = self.whole_layout(layout);
                let to = self
                    .sized(&sizes, &layout, painted, *n)
                    .ok_or_else(|| format!("{}: it has no tile for {}", told(&layout), told(painted)))?;
                self.fits(painted, &to)?;
                // The first level's lines are where the file has these peoples' others: in the group for every level, or the level's.
                let level = format!("level{n}_{who}");
                let rest = (2..=most).all(|m| g.missing.iter().any(|(p, k)| p == painted && *k == m));
                let every = *n == 1 && rest && self.first_of(&level).is_none() && self.first_of(who).is_some();
                let src = self.exact(painted).unwrap_or(painted).to_owned();
                lines.push((if every { who.clone() } else { level }, src, to.clone()));
                meant.extend(g.owners.iter().map(|&o| (&table.peoples[o].people, painted.as_str(), *n, to.clone())));
            }
        }

        let out = file.with_lines(&lines)?;
        let now = self.with(&out.text());
        for (people, painted, n, to) in meant {
            let made = now.resolve(painted, &Self::asked_at(people, n));
            if now.exact(made.tile()) != Some(&to) {
                return Err(format!("{} of {} at groups' level {n} would still become {}", told(painted), people.name, told(made.tile())));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "upgrades_fill_test.rs"]
mod tests;
