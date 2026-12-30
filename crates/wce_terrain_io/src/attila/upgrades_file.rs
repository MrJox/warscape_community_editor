//! The battle `tile_upgrades.xml` edited: lines and groups by their place in it ([`At`]), the rest of the file byte for byte; and what a
//! case of the settlements' table (`town_upgrades`) needs changed to end on another tile.

use wce_formats::xml_doc::{XmlDoc, encode_entities};
use wce_game_lists::tile_upgrades;

use super::battle_checks::People;
use super::town_upgrades::{At, Kind, Problem, Upgrades, group_level, told};

const GROUP: &str = "UPGRADE_GROUP";
const LINE: &str = "UPGRADE";

#[derive(Clone)]
pub struct UpgradesFile {
    doc: XmlDoc,
}

fn wrong(e: wce_formats::xml_doc::XmlError) -> String {
    format!("tile_upgrades.xml: {e}")
}

fn written(s: &str) -> String {
    String::from_utf8_lossy(&encode_entities(s.as_bytes(), b'\'')).into_owned()
}

fn line_text(src: &str, dst: &str) -> String {
    format!("<{LINE} src='{}' dst='{}' />", written(src), written(dst))
}

impl UpgradesFile {
    /// # Errors
    ///
    /// Not well-formed, or with lines outside the groups: what is edited would not be what the table shows.
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        let out = Self { doc: XmlDoc::parse(bytes).map_err(wrong)? };
        let shown: Vec<usize> = tile_upgrades::read(&out.text()).iter().map(|g| g.upgrades.len()).collect();
        let found: Vec<usize> = out.groups().iter().map(|&g| out.lines(g).len()).collect();
        if shown != found || out.doc.roots().len() != 1 {
            return Err("tile_upgrades.xml: its groups and lines are not laid out as the game's file has them".to_owned());
        }

        Ok(out)
    }

    pub fn save(&self) -> Vec<u8> {
        self.doc.save()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.save()).into_owned()
    }

    /// The groups' elements, in the file's order.
    fn groups(&self) -> Vec<usize> {
        self.doc.elements_named(GROUP).to_vec()
    }

    fn lines(&self, group: usize) -> Vec<usize> {
        let all = self.doc.elements();
        all[group].children.iter().copied().filter(|&c| all[c].name == LINE).collect()
    }

    fn element(&self, at: At) -> Result<usize, String> {
        let group = self.groups().get(at.group).copied();
        group.and_then(|g| self.lines(g).get(at.upgrade).copied()).ok_or_else(|| "the file has no such line".to_owned())
    }

    /// Sets an attribute of a line (`src`, `dst`).
    pub(super) fn set(&mut self, at: At, name: &str, value: &str) -> Result<(), String> {
        let e = self.element(at)?;
        self.doc.set(e, name, value);
        Ok(())
    }

    pub(super) fn remove(&mut self, lines: &[At]) -> Result<(), String> {
        let mut of = lines.iter().map(|&at| self.element(at)).collect::<Result<Vec<_>, _>>()?;
        self.remove_elements(&mut of)
    }

    /// Whole groups.
    pub(super) fn remove_groups(&mut self, groups: &[usize]) -> Result<(), String> {
        let all = self.groups();
        let mut of = groups.iter().map(|&g| all.get(g).copied().ok_or("no such group")).collect::<Result<Vec<_>, _>>()?;
        self.remove_elements(&mut of)
    }

    fn group_at(&self, group: usize) -> Result<usize, String> {
        self.groups().get(group).copied().ok_or_else(|| "the file has no such group".to_owned())
    }

    pub(super) fn set_group(&mut self, group: usize, name: &str, value: &str) -> Result<(), String> {
        let e = self.group_at(group)?;
        self.doc.set(e, name, value);
        Ok(())
    }

    /// Text put in at an offset of the file as it is now.
    fn put(&mut self, at: usize, text: Vec<u8>) -> Result<(), String> {
        self.doc = self.doc.with_spans_replaced(vec![(at, at, text)]).map_err(wrong)?;
        Ok(())
    }

    /// The edits made part of the text: what is found by offsets is then where it says.
    fn baked(&mut self) -> Result<(), String> {
        self.doc = self.doc.baked_copy().map_err(wrong)?;
        Ok(())
    }

    /// Where the line of an element that ends at `at` ends, a comment after it included (it is about it).
    fn line_end(&self, at: usize) -> usize {
        let rest = &self.doc.original_text()[at..];
        let end = rest.iter().position(|b| matches!(b, b'\r' | b'\n')).unwrap_or(rest.len());
        let after = rest[..end].trim_ascii();
        let comment = after.starts_with(b"<!--") && after.ends_with(b"-->");
        if comment || after.is_empty() { at + end } else { at }
    }

    /// A line in a group, after one of its own (none: after its last).
    pub(super) fn put_line(&mut self, group: usize, after: Option<usize>, src: &str, dst: &str) -> Result<(), String> {
        self.baked()?;
        let e = self.group_at(group)?;
        let lines = self.lines(e);
        let text = line_text(src, dst).into_bytes();
        let el = &self.doc.elements()[e];
        let near = after.and_then(|k| lines.get(k)).or(lines.last()).map(|&l| &self.doc.elements()[l]);
        match near {
            Some(l) => self.put(self.line_end(l.end_off), [self.doc.eol(), &self.doc.indent_at(l.start_off), &text].concat()),
            // (A group of comments alone keeps them, after it.)
            None if !el.self_closing => self.put(el.start_end, [self.doc.eol(), &self.doc.indent_at(el.start_off), b"\t", &text].concat()),
            None => {
                self.doc = self.doc.with_child_text(e, &text).map_err(wrong)?.0;
                Ok(())
            }
        }
    }

    /// A group without lines, after another (none: at the file's end); `attributes`: its name first.
    pub(super) fn put_group(&mut self, after: Option<usize>, attributes: &[(&str, String)]) -> Result<(), String> {
        self.baked()?;
        let of: String = attributes.iter().map(|(k, v)| format!(" {k}='{}'", written(v))).collect();
        let eol = self.doc.eol();
        match after {
            Some(g) => {
                let el = &self.doc.elements()[self.group_at(g)?];
                let indent = self.doc.indent_at(el.start_off);
                let text = [eol, &indent, format!("<{GROUP}{of}>").as_bytes(), eol, &indent, format!("</{GROUP}>").as_bytes()].concat();
                self.put(el.end_off, text)
            }
            None => {
                let root = self.doc.roots()[0];
                self.doc = self.doc.with_child_text(root, format!("<{GROUP}{of}/>").as_bytes()).map_err(wrong)?.0;
                Ok(())
            }
        }
    }

    /// A copy of a group under another name, after it, its comments and all; not its custom battle's colour.
    pub(super) fn copy_group(&mut self, group: usize, name: &str) -> Result<(), String> {
        let (mut doc, copy) = self.doc.duplicated_element(self.group_at(group)?).map_err(wrong)?;
        for a in ["id", "red", "green", "blue"] {
            if let Some(at) = doc.find_attr(copy, a) {
                doc = doc.without_attr(copy, at).map_err(wrong)?;
            }
        }
        doc.set(copy, "name", name);
        self.doc = doc;
        self.baked()
    }

    /// Two groups in each other's place; what is between them stays there.
    pub(super) fn swap_groups(&mut self, a: usize, b: usize) -> Result<(), String> {
        self.baked()?;
        self.swap(self.group_at(a)?, self.group_at(b)?)
    }

    pub(super) fn swap_lines(&mut self, a: At, b: At) -> Result<(), String> {
        self.baked()?;
        self.swap(self.element(a)?, self.element(b)?)
    }

    fn swap(&mut self, a: usize, b: usize) -> Result<(), String> {
        let of = |e: usize| {
            let e = &self.doc.elements()[e];
            (e.start_off, e.end_off, self.doc.original_text()[e.start_off..e.end_off].to_vec())
        };
        let (a, b) = (of(a), of(b));
        self.doc = self.doc.with_spans_replaced(vec![(a.0, a.1, b.2), (b.0, b.1, a.2)]).map_err(wrong)?;
        Ok(())
    }

    fn remove_elements(&mut self, of: &mut Vec<usize>) -> Result<(), String> {
        of.sort_unstable();
        of.dedup();
        // (From the last: those before keep their places.)
        for &e in of.iter().rev() {
            self.doc = self.doc.removed_element(e).map_err(wrong)?;
        }
        Ok(())
    }

    /// Lines (group, source, target) at the end of their groups, in this order; the groups there are none of are made at the file's end.
    pub(super) fn with_lines(&self, lines: &[(String, String, String)]) -> Result<Self, String> {
        let mut out = self.clone();
        let mut names: Vec<&String> = vec![];
        for (name, ..) in lines {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        // The first of each group as one alone, the others after it: read again once.
        let mut rest = vec![];
        for name in names {
            let mut of = lines.iter().filter(|l| l.0 == *name);
            let Some((_, src, dst)) = of.next() else { continue };
            out.add(name, src, dst)?;
            rest.push((name, of.collect::<Vec<_>>()));
        }

        out.doc = out.doc.baked_copy().map_err(wrong)?;
        let mut spans = vec![];
        for (name, of) in rest {
            let group = out.group_named(name).ok_or("no such group")?;
            let &last = out.lines(group).last().ok_or("an empty group")?;
            let at = &out.doc.elements()[last];
            let lead = [out.doc.eol(), &out.doc.indent_at(at.start_off)].concat();
            let text = of.iter().flat_map(|(_, src, dst)| [lead.clone(), line_text(src, dst).into_bytes()].concat()).collect();
            spans.push((at.end_off, at.end_off, text));
        }
        out.doc = out.doc.with_spans_replaced(spans).map_err(wrong)?;
        Ok(out)
    }

    fn group_named(&self, name: &str) -> Option<usize> {
        self.groups().into_iter().find(|&g| self.doc.get(g, "name").as_deref() == Some(name))
    }

    /// A line at the end of the first group of this name, made at the file's end when there is none.
    fn add(&mut self, group: &str, src: &str, dst: &str) -> Result<(), String> {
        let parent = match self.group_named(group) {
            Some(g) => g,
            None => {
                let root = self.doc.roots()[0];
                let (doc, g) = self.doc.with_child_text(root, format!("<{GROUP} name='{}'/>", written(group)).as_bytes()).map_err(wrong)?;
                self.doc = doc;
                g
            }
        };
        self.doc = self.doc.with_child_text(parent, line_text(src, dst).as_bytes()).map_err(wrong)?.0;
        Ok(())
    }
}

/// Whom a case is changed for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Whom {
    #[default]
    People,

    /// All the peoples of its culture.
    Culture,
}

/// A settlement's painted tile, built by a people, its main building at a level.
#[derive(Clone, Copy)]
pub struct Case<'a> {
    pub painted: &'a str,
    pub people: &'a People,
    pub level: u32,
    pub capital: bool,

    /// The highest level a main building of the campaign has.
    pub top: u32,
}

impl Case<'_> {
    fn who(&self, whom: Whom) -> &str {
        if whom == Whom::People { &self.people.key } else { &self.people.culture }
    }

    /// The group of its level.
    fn group(&self, whom: Whom) -> String {
        format!("level{}_{}", group_level(self.level, self.capital), self.who(whom))
    }

    fn asked(&self) -> Vec<String> {
        Upgrades::asked(self.people, self.level, self.capital)
    }
}

impl Upgrades {
    /// The group a case's line is changed in or added to: its level's; or the one for every level, when it has the line and the other
    /// levels have lines of their own (the game's files keep the first level's there).
    pub fn place(&self, case: Case, whom: Whom) -> String {
        let src = self.exact(case.painted).unwrap_or(case.painted);
        let has = |group: &str| !self.lines_of(group, src).is_empty();
        let level = case.group(whom);
        let who = case.who(whom);
        // What the game asks for before it, and would find.
        let before = match whom {
            Whom::People => has(&case.group(Whom::Culture)),
            Whom::Culture => has(&case.people.key),
        };
        let n = group_level(case.level, case.capital);
        let mut others = (1..=group_level(case.top, true)).filter(|&o| o != n);
        if !has(&level) && !before && has(who) && others.all(|o| has(&format!("level{o}_{who}"))) { who.to_owned() } else { level }
    }

    /// The file with a case ending on the tile `to`: its line changed, or one added. The other lines of its group for the same painted
    /// tile go, and for the culture the people's own line too: it is asked for first.
    ///
    /// # Errors
    ///
    /// `to` is no tile, or not of the painted one's size; or another line would still decide.
    pub fn changed(&self, file: &UpgradesFile, case: Case, whom: Whom, to: &str) -> Result<UpgradesFile, String> {
        let to = self.exact(to).ok_or_else(|| format!("{to}: no such tile"))?.to_owned();
        self.fits(case.painted, &to)?;
        let src = self.exact(case.painted).unwrap_or(case.painted).to_owned();
        let mut out = file.clone();
        let group = self.place(case, whom);
        let mut gone = if whom == Whom::Culture { self.lines_of(&case.group(Whom::People), &src) } else { vec![] };
        let lines = self.lines_of(&group, &src);
        match lines.split_first() {
            Some((&first, others)) => {
                out.set(first, "dst", &to)?;
                gone.extend(others);
                out.remove(&gone)?;
            }
            None => {
                out.remove(&gone)?;
                out.add(&group, &src, &to)?;
            }
        }

        let now = self.with(&out.text());
        let made = now.resolve(case.painted, &case.asked());
        if made.hits.len() == 1 && now.exact(made.tile()) == Some(&to) {
            return Ok(out);
        }

        let by = made.hits.first().and_then(|h| h.by).map(|at| (now.group(at).name.clone(), now.line(at)));
        Err(by.map_or_else(
            || "the game would still not take the line".to_owned(),
            |(name, line)| format!("line {line} (group {name}) would still decide: change it for this people alone"),
        ))
    }

    /// The file without the lines that decide a case: the next group does, or the painted tile stays.
    ///
    /// # Errors
    ///
    /// No line decides it, or one about a whole set of tiles.
    pub fn undecided(&self, file: &UpgradesFile, case: Case) -> Result<UpgradesFile, String> {
        let lines: Vec<At> = self.resolve(case.painted, &case.asked()).hits.iter().filter_map(|h| h.by).collect();
        let src = self.exact(case.painted).unwrap_or(case.painted);
        if lines.is_empty() {
            return Err("no line is about it".to_owned());
        }
        if let Some(at) = lines.iter().find(|&&at| self.group(at).upgrades[at.upgrade].src != src) {
            return Err(format!("line {} is about a whole set of tiles: it stays", self.line(*at)));
        }

        let mut out = file.clone();
        out.remove(&lines)?;
        Ok(out)
    }

    /// The file without these problems: a source spelled as the database has it, and what does nothing taken out. The game does the same
    /// with it otherwise.
    ///
    /// # Errors
    ///
    /// One of them has no such way out ([`Kind::is_fixable`]).
    pub fn fixed(&self, file: &UpgradesFile, problems: &[Problem]) -> Result<UpgradesFile, String> {
        let mut out = file.clone();
        let (mut lines, mut groups) = (vec![], vec![]);
        for p in problems {
            match p.kind {
                Kind::Spelling => {
                    for &at in &p.at {
                        let exact = self.exact(&self.group(at).upgrades[at.upgrade].src).ok_or("no such tile")?;
                        out.set(at, "src", exact)?;
                    }
                }
                Kind::NoSource => lines.extend(&p.at),
                Kind::Again | Kind::Unasked => groups.extend(p.at.iter().map(|at| at.group)),
                _ => return Err(format!("{}: there is a choice to make", p.kind.told())),
            }
        }

        // (Lines first: the groups' places are the file's as it was.)
        out.remove(&lines)?;
        out.remove_groups(&groups)?;
        Ok(out)
    }

    /// The file with another target for a problem's lines.
    ///
    /// # Errors
    ///
    /// `to` is no tile, or not of the sources' size.
    pub fn retargeted(&self, file: &UpgradesFile, lines: &[At], to: &str) -> Result<UpgradesFile, String> {
        let to = self.exact(to).ok_or_else(|| format!("{to}: no such tile"))?;
        let mut out = file.clone();
        for &at in lines {
            self.fits(&self.group(at).upgrades[at.upgrade].src, to)?;
            out.set(at, "dst", to)?;
        }
        Ok(out)
    }

    /// The lines of the group the game looks in under this name whose source is `src`.
    pub fn lines_of(&self, group: &str, src: &str) -> Vec<At> {
        let Some(group) = self.first_of(group) else { return vec![] };
        let ups = self.groups[group].upgrades.iter().enumerate();
        ups.filter(|(_, u)| u.src == src).map(|(upgrade, _)| At { group, upgrade }).collect()
    }

    pub fn line(&self, at: At) -> usize {
        self.group(at).upgrades[at.upgrade].line
    }

    pub(super) fn fits(&self, from: &str, to: &str) -> Result<(), String> {
        match (self.size(from), self.size(to)) {
            (Some(a), Some(b)) if a != b => Err(format!(
                "{} is {} x {} cells, and {} is {} x {}: it would not fill the place, or cover the tiles beside it",
                told(to),
                b.0,
                b.1,
                told(from),
                a.0,
                a.1
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "upgrades_file_test.rs"]
mod tests;
