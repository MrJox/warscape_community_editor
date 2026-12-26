//! For whom a change of an animation's events is. The game's animations share the files of their events: one is named by the lines of many
//! animations and units. A unit gets its own instead: files in `animations/units/wce_<unit>`, named by its own fragments
//! ([`super::clips`]); no other unit's change.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use wce_formats::anim_tables::parse_fragment;
use wce_import::events::{ENDINGS, stem};
use wce_render::unit_catalog::UnitCatalog;
use wce_vfs::Vfs;

use super::clips::{file_path, fragment_path};
use super::file_name;

/// Whose the events of the clip on the timeline are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Whose {
    /// An imported clip's: beside it, and beside its source.
    Import,

    /// The clip was picked by itself, for no action: its files are those beside it.
    Clip,

    /// Files that only this animation of this unit uses.
    Unit,

    /// Files that other units or animations use too.
    Shared,

    /// The unit's action names none.
    Unnamed,
}

/// Where the project keeps the events of the units' own.
pub(super) const UNITS: &str = "animations/units/";

/// Those of one unit, by the name of its own table.
pub(super) fn folder(own_table: &str) -> String {
    format!("{UNITS}{own_table}")
}

/// New files for a unit's own events of a clip: of its name, with a number where that is taken.
pub(super) fn new_files(vfs: &Vfs, own_table: &str, clip: &str) -> [String; 2] {
    let name = file_name(clip).to_lowercase();
    let start = format!("{}/{}", folder(own_table), name.trim_end_matches(".anim"));
    free(&start, |p| vfs.owner(p).is_some())
}

fn free(start: &str, taken: impl Fn(&str) -> bool) -> [String; 2] {
    let named = |n: usize| ENDINGS.map(|e| if n < 2 { format!("{start}{e}") } else { format!("{start}_{n}{e}") });
    (1..).map(named).find(|files| !files.iter().any(|f| taken(f))).expect("some number is free")
}

/// The two files of a line that names one or both: the other is called after it.
pub(super) fn both(named: &[String; 2]) -> [String; 2] {
    let one = if named[0].is_empty() { &named[1] } else { &named[0] };
    [0, 1].map(|k| if named[k].is_empty() { format!("{}{}", stem(one), ENDINGS[k]) } else { named[k].clone() })
}

/// Who else uses the files of an animation's events.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Others {
    pub units: usize,

    /// Animation tables of no unit (officers', crews').
    pub tables: usize,

    /// The names of the other animations.
    pub clips: Vec<String>,
}

impl Others {
    pub fn none(&self) -> bool {
        *self == Self::default()
    }

    /// As it is told: `3 other units and 2 other animations use them too: walk, run`.
    pub fn told(&self) -> String {
        let count = |n: usize, what: &str| (n > 0).then(|| format!("{n} other {what}{}", if n == 1 { "" } else { "s" }));
        let all = [count(self.units, "unit"), count(self.tables, "animation table"), count(self.clips.len(), "animation")];
        let mut all: Vec<String> = all.into_iter().flatten().collect();
        let one = self.units + self.tables + self.clips.len() == 1;
        let last = all.pop().unwrap_or_default();
        let who = if all.is_empty() { last } else { format!("{} and {last}", all.join(", ")) };
        let names = self.clips.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        let more = if self.clips.len() > 8 { ", ..." } else { "" };
        let of = if names.is_empty() { String::new() } else { format!(": {names}{more}") };
        format!("{who} {} them too{of}", if one { "uses" } else { "use" })
    }
}

/// Which animations and tables name each file of events.
#[derive(Default)]
pub(super) struct Uses {
    /// By file: its fragments (indices into `tables`) and its clips.
    files: HashMap<String, (BTreeSet<usize>, BTreeSet<String>)>,

    /// By fragment: the tables that have it.
    tables: Vec<Vec<String>>,

    /// By table: its units, with their `land_units` keys.
    units: HashMap<String, Vec<(String, String)>>,
}

impl Uses {
    fn read(vfs: &Vfs, c: &UnitCatalog) -> Self {
        let units = c.land_units.iter().map(|(unit, l)| (unit.as_str(), l.land.as_str(), l.man_animation.as_str()));
        let tables = c.tables.iter().map(|(name, t)| (name.as_str(), t.fragments.as_slice()));
        Self::of(units, tables, |f| vfs.read(&fragment_path(f)).ok().map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    fn of<'a>(
        units: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
        tables: impl Iterator<Item = (&'a str, &'a [String])>,
        read: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let mut out = Self::default();
        for (unit, land, table) in units {
            out.units.entry(table.to_owned()).or_default().push((unit.to_owned(), land.to_owned()));
        }

        let mut fragments: HashMap<String, usize> = HashMap::new();
        for (table, names) in tables {
            for name in names {
                let next = fragments.len();
                let k = *fragments.entry(name.to_lowercase()).or_insert(next);
                if k == next {
                    out.tables.push(vec![]);
                    out.add(k, read(name));
                }

                out.tables[k].push(table.to_owned());
            }
        }

        out
    }

    fn add(&mut self, fragment: usize, text: Option<String>) {
        for line in text.and_then(|t| parse_fragment(&t)).into_iter().flat_map(|f| f.entries) {
            for file in [&line.metadata, &line.metadata_sound].into_iter().filter(|f| !f.is_empty()) {
                let (fragments, clips) = self.files.entry(file_path(file)).or_default();
                fragments.insert(fragment);
                clips.insert(file_path(&line.filename));
            }
        }
    }

    /// Who uses these files beside this clip of the units of `land`, whose men play by `table`.
    pub fn others(&self, files: &[String; 2], clip: &str, land: &str, table: &str) -> Others {
        let found: Vec<_> = files.iter().filter(|f| !f.is_empty()).filter_map(|f| self.files.get(&file_path(f))).collect();
        let tables: BTreeSet<&String> = found.iter().flat_map(|(fragments, _)| fragments).flat_map(|k| &self.tables[*k]).collect();
        let units = |t: &String| self.units.get(t).into_iter().flatten();
        let others: BTreeSet<&String> = tables.iter().flat_map(|t| units(t)).filter(|(_, l)| l != land).map(|(unit, _)| unit).collect();
        let nobodys = tables.iter().filter(|t| **t != table && units(t).next().is_none()).count();
        let clips: BTreeSet<&String> = found.iter().flat_map(|(_, clips)| clips).filter(|c| **c != file_path(clip)).collect();
        let name = |c: &String| file_name(c).trim_end_matches(".anim").to_owned();
        Others { units: others.len(), tables: nobodys, clips: clips.into_iter().map(name).collect() }
    }
}

/// [`Uses`], read on a thread whenever the unit tables are; until then those before.
#[derive(Default)]
pub(super) struct UsesReader {
    of: Option<Arc<UnitCatalog>>,
    rx: Option<Receiver<Uses>>,
    known: Option<Uses>,
}

impl UsesReader {
    pub fn update(&mut self, vfs: &Arc<Vfs>, catalog: &Arc<UnitCatalog>) {
        if self.of.as_ref().is_none_or(|of| !Arc::ptr_eq(of, catalog)) {
            let (tx, rx) = channel();
            let (vfs, c) = (vfs.clone(), catalog.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Uses::read(&vfs, &c));
            });
            self.of = Some(catalog.clone());
            self.rx = Some(rx);
        }

        if let Some(uses) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.known = Some(uses);
            self.rx = None;
        }
    }

    pub fn get(&self) -> Option<&Uses> {
        self.known.as_ref()
    }

    /// It is of the tables as they are now.
    pub fn ready(&self) -> bool {
        self.known.is_some() && self.rx.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[(&str, &str, &str, &str)]) -> String {
        let line = |(slot, clip, meta, sounds): &(&str, &str, &str, &str)| {
            format!("{slot}\t\tfilename = \"{clip}\"\t\tmetadata = \"{meta}\"\t\tmetadata_sound = \"{sounds}\"\t\tx = on, \r\n")
        };
        format!("version 1\r\nskeleton_type\t\tman\r\n{}", lines.iter().map(line).collect::<String>())
    }

    #[test]
    fn who_else_uses_the_events_of_an_animation() {
        let sword = text(&[
            ("STAND", "animations/stand.anim", "animations/Stand.meta", ""),
            ("WALK_1", "animations/walk.anim", "animations/walk.meta", "animations/walk.snd.meta"),
            ("RUN_1", "animations/run.anim", "animations/run.meta", "animations/walk.snd.meta"),
        ]);
        let own = text(&[("TAUNT", "animations/taunt.anim", "animations/taunt.meta", "")]);
        let officers = text(&[("STAND", "animations/stand.anim", "\\animations\\stand.meta", "")]);
        let names = |all: &[&str]| all.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let tables = [("a", names(&["sword", "own"])), ("b", names(&["Sword"])), ("c", names(&["officers"]))];
        let units = [("one", "land_one", "a"), ("one_elite", "land_one", "a"), ("two", "land_two", "b"), ("three", "land_three", "b")];
        let read = |f: &str| match f.to_lowercase().as_str() {
            "sword" => Some(sword.clone()),
            "own" => Some(own.clone()),
            _ => Some(officers.clone()),
        };
        let uses = Uses::of(units.into_iter(), tables.iter().map(|(n, f)| (*n, f.as_slice())), read);
        let others = |meta: &str, sounds: &str, clip: &str| uses.others(&[meta.to_owned(), sounds.to_owned()], clip, "land_one", "a");
        let walk = others("animations/walk.meta", "animations/walk.snd.meta", "animations/walk.anim");
        assert_eq!(walk, Others { units: 2, tables: 0, clips: vec!["run".to_owned()] });
        assert_eq!(walk.told(), "2 other units and 1 other animation use them too: run");
        let stand = others("animations/stand.meta", "", "animations/stand.anim");
        assert_eq!(stand, Others { units: 2, tables: 1, clips: vec![] });
        assert!(others("animations/taunt.meta", "", "animations/taunt.anim").none(), "units of the same men count as the unit");
        assert!(others("animations/new.meta", "", "animations/new.anim").none(), "nobody names it yet");
        assert_eq!(Others { units: 1, ..Others::default() }.told(), "1 other unit uses them too");
    }

    #[test]
    fn a_units_own_files_have_names_that_are_free() {
        let files = |s: &str| [format!("{s}.meta"), format!("{s}.snd.meta")];
        assert_eq!(free("u/walk", |_| false), files("u/walk"));
        assert_eq!(free("u/walk", |p| p == "u/walk.snd.meta" || p == "u/walk_2.meta"), files("u/walk_3"));
        assert_eq!(both(&["a/x.meta".to_owned(), String::new()]), files("a/x"));
        assert_eq!(both(&[String::new(), "a/x.snd.meta".to_owned()]), files("a/x"));
        assert_eq!(both(&["a/x.meta".to_owned(), "b/y.snd.meta".to_owned()]), ["a/x.meta", "b/y.snd.meta"]);
    }
}
