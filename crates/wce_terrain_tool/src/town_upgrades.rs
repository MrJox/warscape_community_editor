//! The window of the battle `tile_upgrades.xml` (`wce_terrain_io::attila::town_upgrades`): which tile each settlement of the campaign is
//! fought on, by who built it and its main building's level, with the line of the file that says so; the tiles they are all fought on;
//! what is wrong with the file; the lines it lacks, proposed where its others agree; and the file itself, group by group and line by line
//! (`upgrade_lines.rs`). Edited as a draft: *Save* writes the projects' own copy, whichever file it came from.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, pickers, styled, theme};
use wce_game_lists::tile_upgrades::FILE;
use wce_terrain::map::LayerRole;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::battle_checks::Battles;
use wce_terrain_io::attila::town_upgrades::{At, Doubt, Kind, Outcome, Problem, Table, Upgrades, group_level, split, told};
use wce_terrain_io::attila::upgrades_file::{Case as Fought, UpgradesFile, Whom};
use wce_terrain_io::attila::upgrades_fill::{Gap, Sizes};
use wce_tile::battle_map::context::PlacedMap;

use super::TerrainTool;

#[path = "upgrade_lines.rs"]
mod lines;

const TITLE: &str = "Settlement battle tiles###town_upgrades";

/// The picture's key prefix in the editor's images.
const PICTURE: &str = "town_upgrades:";

/// The widths of the side panes.
const OWNERS: f32 = 210.0;
const DETAIL: f32 = 300.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Settlements,
    Tiles,
    Problems,
    Missing,
    Lines,
}

/// A case: the settlement and the owner (their places in the table), the main building's level.
type Case = (usize, usize, u32);

/// A tile, and the cases fought on it.
type TileCases = (String, Vec<Case>);

/// A tile picker: what it is for, the tiles to choose from ([`told`]) and its filter.
#[derive(Default)]
struct Picker {
    of: String,
    tiles: Vec<String>,
    filter: String,
}

/// What is asked for in the detail pane.
enum Ask {
    GoTo([i32; 4]),
    Try(Case),
}

struct Shown {
    battles: Arc<Battles>,
    placed: Arc<PlacedMap>,

    /// The highest level a main building of these settlements has.
    top: u32,
    upgrades: Upgrades,
    table: Table,
    problems: Vec<Problem>,

    /// What no line is about, and the layouts chosen for them (none: it is left as it is), by [`gap_key`].
    gaps: Vec<Gap>,
    sizes: Sizes,
    chosen: BTreeMap<(usize, String), Option<String>>,

    /// The peoples whose gaps are shown (none: all), and the gap.
    lacking: Option<Vec<usize>>,
    gap: Option<(usize, String)>,

    /// The file as it is edited, or why it can't be; as it was before each edit; as it was saved last.
    file: Result<UpgradesFile, String>,
    was: Vec<UpgradesFile>,
    saved: Vec<u8>,
    changed: bool,

    /// The projects' own file as it was read; what it lacks of what is on the disk was written by others.
    own: Option<Vec<u8>>,

    /// The table before any edit, and where this one differs.
    before: Table,
    edited: BTreeSet<Case>,

    /// Whom a case is changed for, once chosen: until then, whom its line is for.
    whom: Option<Whom>,
    picker: Picker,

    copy_filter: String,

    /// The tiles looked at in the game, in the projects' folder; only those not seen yet are listed.
    seen: BTreeSet<String>,
    seen_path: PathBuf,
    unseen: bool,

    /// The pickers of the problems' targets, by the source.
    pickers: BTreeMap<String, Picker>,

    /// What the last edit did, or why it wasn't.
    said: Result<String, String>,

    /// Whose the file is, and where.
    whose: &'static str,
    path: String,

    /// By owner, by settlement.
    doubts: Vec<Vec<Vec<Doubt>>>,

    /// The peoples without a settlement at the start too, and the tiles of those shown.
    all: bool,
    tiles: Vec<TileCases>,
    view: View,
    lines: lines::Lines,

    /// The colours of the map's culture map, and their cells (none: it has no such map).
    cultures: Option<BTreeMap<[u8; 3], usize>>,
    owner: usize,
    filter: String,

    /// Only the settlements with this doubt; the first choice is all of them, the second any doubt, the last the edited ones.
    only: i32,
    case: Option<Case>,
    tile: Option<String>,

    /// The picture asked for, and whether the packs have it.
    picture: Option<(String, bool)>,
}

#[derive(Default)]
pub struct UpgradesWindow {
    shown: Option<Shown>,
    opens: bool,

    /// A case's battle is being set up: the window comes back after it.
    back: bool,
}

/// A tile in a cell: its size, then its layout.
fn short(tile: &str) -> String {
    let (folder, size) = split(tile);
    format!("{size}  {}", folder.rsplit('\\').next().unwrap_or_default())
}

/// A tile in a cell `width` wide: its layout's end tells it from its set's others, so it is the start that goes.
fn fitted(tile: &str, width: f32) -> String {
    let whole = short(tile);
    let Some((size, layout)) = whole.split_once("  ").filter(|_| gui::calc_text_size(&whole).x > width) else { return whole };
    let starts = layout.char_indices().skip(1).map(|(i, _)| i);
    let cut = |i: usize| format!("{size}  ...{}", &layout[i..]);
    starts.map(cut).find(|t| gui::calc_text_size(t).x <= width).unwrap_or(whole)
}

fn plural(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// A gap whatever else is edited: its (first) people and its layout.
fn gap_key(g: &Gap) -> (usize, String) {
    (g.owners[0], g.layout.clone())
}

/// Settlements, peoples and cases, told.
fn told_cases(cases: &[Case]) -> String {
    let count = |of: BTreeSet<usize>| of.len();
    let (towns, owners) = (count(cases.iter().map(|c| c.0).collect()), count(cases.iter().map(|c| c.1).collect()));
    let (towns, owners) = (plural(towns, "settlement", "settlements"), plural(owners, "people", "peoples"));
    format!("{towns}, {owners}, {}", plural(cases.len(), "case", "cases"))
}

impl Shown {
    /// The table and the rest, of the file as it is now; the cases that changed.
    fn read(&mut self, file: UpgradesFile) -> Vec<Case> {
        self.upgrades = self.upgrades.with(&file.text());
        let old = std::mem::replace(&mut self.table, self.upgrades.table(&self.battles, &self.placed));
        self.problems = self.upgrades.problems(&self.battles);
        self.gaps = self.upgrades.gaps(&self.table);
        self.sizes = self.upgrades.sizes();
        self.doubts = doubts(&self.table);
        self.edited = self.table.changes(&self.before).into_iter().collect();
        self.tiles = self.table.tiles(self.all);
        self.changed = file.save() != self.saved;
        self.file = Ok(file);
        self.picker = Picker::default();
        self.pickers.clear();
        self.lines.changed(&self.upgrades.groups);
        if self.tile.as_ref().is_some_and(|t| self.tiles.iter().all(|x| x.0 != *t)) {
            self.tile = None;
        }

        self.table.changes(&old)
    }

    /// An edit: one step of the window's own undo; what it changed is told.
    fn edit(&mut self, how: impl FnOnce(&Upgrades, &UpgradesFile) -> Result<UpgradesFile, String>) -> Result<String, String> {
        let done = match &self.file {
            Ok(f) => how(&self.upgrades, f).map(|new| (f.clone(), new)),
            Err(e) => Err(e.clone()),
        };
        self.said = done.map(|(old, new)| {
            if new.save() == old.save() {
                return "Nothing to change: the file says so already".to_owned();
            }

            self.was.push(old);
            let cases = self.read(new);
            if cases.is_empty() {
                "Done: no settlement's tile changes by it".to_owned()
            } else {
                format!("Changed: {}", told_cases(&cases))
            }
        });
        self.said.clone()
    }

    /// The layout a gap is filled with: the chosen one, else the offered one.
    fn filling<'a>(&'a self, g: &'a Gap) -> Option<&'a str> {
        let offered = || g.offer.as_ref().map(|o| o.layout.as_str());
        self.chosen.get(&gap_key(g)).map_or_else(offered, |c| c.as_deref())
    }

    /// The gaps of the owners shown, in the table or of the peoples chosen (`lacking`).
    fn gaps_of(&self, owners: Option<&[usize]>) -> Vec<&Gap> {
        let shown = |g: &&Gap| g.owners.iter().any(|&o| self.all || self.table.peoples[o].starts);
        self.gaps.iter().filter(shown).filter(|g| owners.is_none_or(|o| g.owners == o)).collect()
    }

    /// Writes the lines of the gaps shown that have a layout.
    fn fill(&mut self) -> Result<String, String> {
        let of = self.gaps_of(self.lacking.as_deref());
        let of: Vec<(Gap, String)> = of.into_iter().filter_map(|g| Some((g.clone(), self.filling(g)?.to_owned()))).collect();
        if of.is_empty() {
            return Err("no layout is chosen for any of them".to_owned());
        }

        let lines: usize = of.iter().map(|(g, _)| g.missing.len()).sum();
        let of: Vec<(&Gap, &str)> = of.iter().map(|(g, l)| (g, l.as_str())).collect();
        let made = self.file.as_ref().map_err(Clone::clone).and_then(|f| self.upgrades.filled(f, &self.table, &of));
        let said = self.edit(|_, _| made)?;
        self.said = Ok(format!("{} added. {said}", plural(lines, "line", "lines")));
        self.said.clone()
    }

    /// The gaps shown without a layout take what theirs is for another people; how many.
    fn copy_from(&mut self, people: usize) -> usize {
        let from = &self.table.peoples[people].people;
        let of = self.gaps_of(self.lacking.as_deref());
        let found: Vec<_> = of
            .into_iter()
            .filter(|g| self.filling(g).is_none())
            .filter_map(|g| Some((gap_key(g), self.upgrades.becomes(from, &g.layout)?)))
            .collect();
        let n = found.len();
        self.chosen.extend(found.into_iter().map(|(k, l)| (k, Some(l))));
        n
    }

    fn undo(&mut self) -> bool {
        let Some(f) = self.was.pop() else { return false };
        self.read(f);
        self.said = Ok("Undone".to_owned());
        true
    }

    /// Ticks a tile off, or not.
    fn set_seen(&mut self, tile: &str, seen: bool) -> Result<(), String> {
        let tile = told(tile).to_owned();
        if seen {
            self.seen.insert(tile)
        } else {
            self.seen.remove(&tile)
        };
        let text: String = self.seen.iter().map(|t| format!("{t}\n")).collect();
        let write = || {
            std::fs::create_dir_all(self.seen_path.parent().unwrap_or(&self.seen_path))?;
            std::fs::write(&self.seen_path, text)
        };
        write().map_err(|e| format!("{}: {e}", self.seen_path.display()))
    }

    fn is_seen(&self, tile: &str) -> bool {
        self.seen.contains(told(tile))
    }

    /// The case to try a tile in: with one target, by who has the settlement at the start.
    fn case_of(&self, tile: &str) -> Option<Case> {
        let cases = &self.tiles.iter().find(|t| t.0 == tile)?.1;
        let odd = |c: &Case| {
            let theirs = self.table.towns[c.0].settlement.people == self.table.peoples[c.1].people.key;
            (self.outcome(*c).is_none_or(|o| o.hits.len() > 1), !theirs)
        };
        cases.iter().copied().min_by_key(odd)
    }

    /// The battle of a case, as the campaign would make it.
    fn battle_of(&self, c: Case) -> Result<crate::launch::Case, String> {
        let f = self.fought(c).ok_or("no such case")?;
        let tile = self.outcome(c).ok_or("no such level")?.tile().to_owned();
        Ok(crate::launch::Case {
            rect: self.table.towns[c.0].rect,
            groups: self.upgrades.asked_of(f.people, f.level, f.capital),
            told: format!("{}, built by {}, level {}: {}", self.name(c.0), f.people.name, f.level, short(&tile)),
            tile,
        })
    }

    /// A case, as an edit is told it.
    fn fought(&self, c: Case) -> Option<Fought<'_>> {
        let town = self.table.towns.get(c.0)?;
        let people = &self.table.peoples.get(c.1)?.people;
        Some(Fought { painted: &town.painted, people, level: c.2, capital: town.settlement.capital, top: self.top })
    }

    /// Whom a case is changed for: those chosen, else those its line is for.
    fn whom(&self, c: Case) -> Whom {
        let by = || {
            let group = &self.upgrades.group(self.outcome(c)?.hits.first()?.by?).name;
            let culture = &self.fought(c)?.people.culture;
            (group.strip_suffix(culture.as_str())?.is_empty() || group.ends_with(&format!("_{culture}"))).then_some(Whom::Culture)
        };
        self.whom.unwrap_or_else(|| by().unwrap_or_default())
    }

    fn case_named(&self, region: &str, people: &str, level: &str) -> Result<Case, String> {
        let t = self.table.towns.iter().position(|t| t.settlement.region.eq_ignore_ascii_case(region)).ok_or("no such settlement")?;
        let o = self.table.peoples.iter().position(|p| p.people.key.eq_ignore_ascii_case(people)).ok_or("no such subculture")?;
        let c = (t, o, level.parse().map_err(|_| "a level is a number")?);
        self.outcome(c).map(|_| c).ok_or_else(|| "no such level".to_owned())
    }

    fn edit_case(
        &mut self,
        c: Case,
        how: impl FnOnce(&Upgrades, &UpgradesFile, Fought) -> Result<UpgradesFile, String>,
    ) -> Result<String, String> {
        let f = self.fought(c).ok_or("no such case")?;
        let (painted, people, level, capital, top) = (&f.painted.to_owned(), &f.people.clone(), f.level, f.capital, f.top);
        self.edit(|u, file| how(u, file, Fought { painted, people, level, capital, top }))
    }

    fn change(&mut self, c: Case, whom: Whom, tile: &str) -> Result<String, String> {
        self.edit_case(c, |u, f, case| u.changed(f, case, whom, tile))
    }

    fn take_away(&mut self, c: Case) -> Result<String, String> {
        self.edit_case(c, |u, f, case| u.undecided(f, case))
    }

    /// Writes the file as the projects' own.
    fn save(&mut self, path: PathBuf) -> Result<String, String> {
        let bytes = self.file.as_ref().map_err(Clone::clone)?.save();
        if std::fs::read(&path).ok() != self.own {
            return Err(format!("Not saved: something else changed the file. Close the window and open it again ({})", path.display()));
        }

        let write = || {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            let part = path.with_extension("xml.part");
            std::fs::write(&part, &bytes)?;
            std::fs::rename(&part, &path)
        };
        write().map_err(|e| format!("{}: {e}", path.display()))?;
        self.own = Some(bytes.clone());
        self.saved = bytes;
        self.changed = false;
        self.whose = OWN;
        self.path = path.display().to_string();
        self.said = Ok("Saved: it goes into the pack with the battle map's next export".to_owned());
        Ok(format!("settlement battle tiles saved: {}", self.path))
    }

    fn set_all(&mut self, all: bool) {
        self.all = all;
        self.tiles = self.table.tiles(all);
        if !all && !self.table.peoples[self.owner].starts {
            self.owner = 0;
        }
    }

    /// The settlements with a doubt, for the owners shown.
    fn doubtful(&self, d: Doubt) -> Vec<Case> {
        let towns = 0..self.table.towns.len();
        self.table
            .owners(self.all)
            .flat_map(|o| towns.clone().map(move |t| (t, o, 1)))
            .filter(|c| self.doubts[c.1][c.0].contains(&d))
            .collect()
    }

    fn name(&self, town: usize) -> &str {
        let s = &self.table.towns[town].settlement;
        if s.name.is_empty() { &s.region } else { &s.name }
    }

    fn outcome(&self, c: Case) -> Option<&Outcome> {
        self.table.towns.get(c.0)?.cells.get(c.1)?.get(c.2.checked_sub(1)? as usize)
    }

    fn names(&self, owners: &[usize]) -> String {
        owners.iter().map(|&o| self.table.peoples[o].people.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// The lines a case goes by, told.
    fn why(&self, c: Case) -> Vec<String> {
        let Some(o) = self.outcome(c) else { return vec![] };
        let line = |at| {
            let g = self.upgrades.group(at);
            (g.name.clone(), &g.upgrades[at.upgrade])
        };
        let mut out: Vec<String> = o
            .passed
            .iter()
            .map(|&at| {
                let (group, u) = line(at);
                format!("Line {} ({group}) is passed over: {} is no tile", u.line, told(&u.dst))
            })
            .collect();
        for h in &o.hits {
            out.push(match h.by.map(line) {
                Some((group, u)) => format!("Line {}, group {group}", u.line),
                None => "No line is about it: it stays as painted".to_owned(),
            });
        }

        out
    }

    fn summary(&self) -> String {
        let owners = self.table.owners(self.all).count();
        let cases: usize = self.tiles.iter().map(|t| t.1.len()).sum();
        let errors = self.problems.iter().filter(|p| p.kind.is_error()).count();
        let doubts: Vec<String> = Doubt::ALL
            .into_iter()
            .map(|d| (d, self.doubtful(d).len()))
            .filter(|d| d.1 > 0)
            .map(|(d, n)| format!("{} {n}", d.told().0.to_lowercase()))
            .collect();
        format!(
            "{}: {} settlements, {owners} peoples, {cases} cases on {} tiles; {}, {}; [{}]",
            self.whose,
            self.table.towns.len(),
            self.tiles.len(),
            plural(errors, "error", "errors"),
            plural(self.problems.len() - errors, "warning", "warnings"),
            doubts.join(", ")
        )
    }
}

const OWN: &str = "The project's own file";

/// The tiles ticked off, a line each, of all the maps of the game.
fn seen_path(e: &Editor) -> PathBuf {
    e.projects_dir().join("launch").join(e.game().key).join("seen_tiles.txt")
}

fn read_seen(path: &std::path::Path) -> BTreeSet<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

fn own_path(e: &Editor) -> PathBuf {
    e.settings_ref().kit_projects_dir().join("raw_data").join(FILE)
}

/// The projects' own `tile_upgrades.xml`, of all their battle maps.
pub(crate) fn own_file(e: &Editor) -> Option<Vec<u8>> {
    std::fs::read(own_path(e)).ok()
}

/// By owner, by settlement.
fn doubts(table: &Table) -> Vec<Vec<Vec<Doubt>>> {
    (0..table.peoples.len()).map(|o| table.towns.iter().map(|t| t.doubts(o)).collect()).collect()
}

/// The file the project's battles go by: the projects' own, else the game's; whose it is and where.
fn read_file(e: &Editor) -> Result<(Vec<u8>, &'static str, String), String> {
    let own = own_file(e).map(|b| (b, OWN, own_path(e).display().to_string()));
    own.map_or_else(|| game_file(e), Ok)
}

/// The packs' file, else a kit's.
fn game_file(e: &Editor) -> Result<(Vec<u8>, &'static str, String), String> {
    let of = |p: PathBuf, whose| std::fs::read(&p).ok().map(|b| (b, whose, p.display().to_string()));
    let packs = || {
        let files = e.files()?;
        let source = files.source(FILE).map(|s| s.1).unwrap_or_default();
        Some((files.read(FILE).ok()?, "The packs' file", source))
    };
    let kits = || e.settings_ref().assembly_kit_raw_dirs().iter().find_map(|r| of(r.join(FILE), "The Assembly Kit's file"));
    packs().or_else(kits).ok_or_else(|| format!("no project, pack or kit has {FILE}"))
}

/// The colours of a map's culture map, and their cells.
fn culture_colours(d: &MapDocument) -> Option<BTreeMap<[u8; 3], usize>> {
    let layer = d.model()?.layers.iter().find(|l| l.0 == LayerRole::Culture)?.1.get();
    let mut out = BTreeMap::new();
    for (i, n) in layer.histogram() {
        let c = layer.palette()[usize::from(i)];
        *out.entry([c[0], c[1], c[2]]).or_default() += n;
    }
    Some(out)
}

/// The custom battles' colours in the projects' file (or the packs'), by their groups' names.
pub(crate) fn custom_colours(e: &Editor) -> Vec<(String, [u8; 3])> {
    let Ok((bytes, ..)) = read_file(e) else { return vec![] };
    let groups = wce_game_lists::tile_upgrades::read(&String::from_utf8_lossy(&bytes));
    groups.into_iter().filter(|g| g.id.is_some()).filter_map(|g| Some((g.name, g.colour?))).collect()
}

impl TerrainTool {
    fn read_upgrades(&mut self, e: &Editor) -> Result<Shown, String> {
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no battle map shown")?;
        let battles = self.battle_towns.battles().ok_or("the campaign's settlements are not read (yet)")?.clone();
        if battles.campaign_map.is_empty() {
            return Err("no campaign of the game or its mods is fought on this battle map".to_owned());
        }

        let (bytes, whose, path) = read_file(e)?;
        let upgrades = Upgrades::new(&String::from_utf8_lossy(&bytes), &d.db);
        let table = upgrades.table(&battles, &d.placed);
        if table.peoples.is_empty() {
            return Err("the game's peoples can't be read (cultures_subcultures)".to_owned());
        }

        let file = UpgradesFile::parse(bytes.clone());
        let mut out = Shown {
            problems: upgrades.problems(&battles),
            gaps: upgrades.gaps(&table),
            sizes: upgrades.sizes(),
            chosen: BTreeMap::new(),
            lacking: None,
            gap: None,
            before: upgrades.table(&battles, &d.placed),
            doubts: doubts(&table),
            said: file.as_ref().map(|_| String::new()).map_err(|e| format!("It can't be edited: {e}")),
            file,
            was: vec![],
            own: (whose == OWN).then(|| bytes.clone()),
            saved: bytes,
            changed: false,
            edited: BTreeSet::new(),
            whom: None,
            picker: Picker::default(),
            copy_filter: String::new(),
            seen: read_seen(&seen_path(e)),
            seen_path: seen_path(e),
            unseen: false,
            pickers: BTreeMap::new(),
            top: battles.settlements.iter().map(|s| s.top).max().unwrap_or(1),
            battles,
            placed: d.placed.clone(),
            upgrades,
            table,
            whose,
            path,
            all: false,
            tiles: vec![],
            view: View::default(),
            lines: lines::Lines::default(),
            cultures: culture_colours(d),
            owner: 0,
            filter: String::new(),
            only: 0,
            case: None,
            tile: None,
            picture: None,
        };
        // (A campaign all of whose settlements nobody owns has them all.)
        let none = out.table.owners(false).next().is_none();
        out.set_all(none);
        Ok(out)
    }

    pub(crate) fn open_upgrades(&mut self, e: &Editor) -> Result<String, String> {
        let shown = self.read_upgrades(e)?;
        let said = shown.summary();
        self.upgrades = UpgradesWindow { shown: Some(shown), opens: true, back: false };
        Ok(said)
    }

    /// The Settlements section's button to the window.
    pub(super) fn draw_upgrades_button(&mut self, e: &mut Editor) {
        let tip = "Which tile each settlement is fought on, by who built it and its level (tile_upgrades.xml), to look at and to change, and \
                   what is wrong with the file";
        if styled::wide_button("Battle tiles by owner and level...", gui::content_region_avail().x, true, tip) {
            let said = self.open_upgrades(e);
            if said.is_err() {
                crate::armies::Armies::say(e, said);
            }
        }
    }

    pub(super) fn draw_upgrades_window(&mut self, e: &mut Editor) {
        if self.upgrades.back && !self.launch_asks() {
            (self.upgrades.back, self.upgrades.opens) = (false, true);
        }
        if std::mem::take(&mut self.upgrades.opens) {
            gui::open_popup(TITLE);
        }

        let Some(s) = &mut self.upgrades.shown else { return };
        gui::set_next_window_size(gui::v2(1240.0, 720.0), gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(TITLE, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS) {
            return;
        }

        draw_top(s);
        let mut ask = None;
        let height = -(gui::frame_height_with_spacing() + gui::item_spacing().y * 2.0);
        if s.view == View::Problems {
            if gui::begin_child("##upgrades_problems", gui::v2(0.0, height), gui::CHILD_BORDERS, 0) {
                draw_problems(s);
            }
            gui::end_child();
        } else if s.view == View::Lines {
            lines::draw(e, s, height);
        } else {
            let middle = gui::content_region_avail().x - DETAIL - gui::item_spacing().x;
            if s.view == View::Settlements {
                if gui::begin_child("##upgrades_owners", gui::v2(OWNERS, height), gui::CHILD_BORDERS, 0) {
                    draw_owners(s);
                }
                gui::end_child();
                gui::same_line();
                if gui::begin_child("##upgrades_towns", gui::v2(middle - OWNERS - gui::item_spacing().x, height), 0, 0) {
                    draw_towns(s);
                }
            } else if s.view == View::Missing {
                if gui::begin_child("##upgrades_gaps", gui::v2(middle, height), 0, 0) {
                    draw_missing(s);
                }
            } else if gui::begin_child("##upgrades_tiles", gui::v2(middle, height), 0, 0) {
                draw_tiles(s);
            }
            gui::end_child();
            gui::same_line();
            if gui::begin_child("##upgrades_detail", gui::v2(0.0, height), gui::CHILD_BORDERS, 0) {
                ask = draw_detail(e, s);
            }
            gui::end_child();
        }

        gui::separator();
        let changed = s.changed;
        self.draw_upgrades_footer(e);
        let Some(s) = &mut self.upgrades.shown else { return gui::end_popup() };
        let escape = gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active() && !changed;
        let tip = if changed { "Closes the window; what was edited since the last save is lost" } else { "Closes the window" };
        if styled::wide_button("Close", 0.0, true, tip) || escape || !open || matches!(ask, Some(Ask::GoTo(_))) {
            if let Some((key, _)) = s.picture.take() {
                e.images.forget(&key);
            }
            self.upgrades.shown = None;
            gui::close_current_popup();
        }

        // The battle's setup takes the window's place, until it is launched or closed.
        let battle = match &ask {
            Some(Ask::Try(c)) => self.upgrades.shown.as_ref().map(|s| s.battle_of(*c)),
            _ => None,
        };
        if let Some(battle) = battle {
            match battle.and_then(|b| self.open_launch_case(e, b)) {
                Ok(_) => {
                    self.upgrades.back = true;
                    gui::close_current_popup();
                }
                Err(err) => {
                    if let Some(s) = &mut self.upgrades.shown {
                        s.said = Err(err);
                    }
                }
            }
        }

        gui::end_popup();
        if let Some(Ask::GoTo(rect)) = ask {
            self.look_at_cells(e, rect.map(i64::from));
        }
    }

    /// The window's undo, the game's file again, what was said, and *Save*; the place of *Close* is after them.
    fn draw_upgrades_footer(&mut self, e: &mut Editor) {
        let Some(s) = &mut self.upgrades.shown else { return };
        if styled::wide_button(&format!("{}  Undo", icons::UNDO_2), 0.0, !s.was.is_empty(), "Undoes the last edit of this file") {
            s.undo();
        }

        gui::same_line();
        let tip = "Puts the packs' file (the game's, or the mod's) in the place of the project's own (Undo brings it back)";
        if styled::wide_button("Use the packs' file", 0.0, s.whose == OWN && s.file.is_ok(), tip) {
            let of = game_file(e).and_then(|f| UpgradesFile::parse(f.0));
            let _ = s.edit(|_, _| of);
        }

        gui::same_line();
        let save = format!("{}  Save", icons::SAVE);
        let end = gui::window_width()
            - gui::button_width("Close")
            - gui::button_width(&save)
            - gui::item_spacing().x
            - gui::style_frame_padding().x * 2.0;
        gui::align_text_to_frame_padding();
        let room = end - gui::cursor_pos_x() - gui::item_spacing().x;
        let (text, colour) = match &s.said {
            Ok(t) => (t, theme::dim()),
            Err(t) => (t, theme::error()),
        };
        let whole = gui::calc_text_size(text).x <= room;
        // (Cut where it no longer fits: the tooltip has it all.)
        let fits = |t: &str| gui::calc_text_size(t).x <= room;
        let cut = || {
            let mut t = text.clone();
            while !t.is_empty() && !fits(&format!("{t}...")) {
                t.pop();
            }
            format!("{t}...")
        };
        gui::text_colored(colour, &if whole { text.clone() } else { cut() });
        if !whole && gui::is_item_hovered() {
            gui::set_tooltip(text);
        }

        gui::same_line_at(end);
        let path = own_path(e);
        let tip = format!("Writes the projects' own file, for every battle map edited in them:\n{}", path.display());
        if styled::primary_button(&save, 0.0, s.changed && s.file.is_ok(), &tip) {
            let said = s.save(path);
            if let Err(err) = &said {
                s.said = Err(err.clone());
            }
            self.cells.forget_palette();
            crate::armies::Armies::say(e, said);
        }
        gui::same_line();
    }

    /// The window from a script.
    pub(crate) fn upgrades_command(&mut self, e: &mut Editor, a: &[String]) -> Result<String, String> {
        const USAGE: &str = "usage: terrain_upgrades [show [all] | window [settlements|tiles|problems|missing|lines] | town <region> [<subculture>] | problems | \
             missing | choose <layout> <subculture> <layout|none> | copy <subculture> | fill | \
             change <region> <subculture> <level> <people|culture> <tile> | drop <region> <subculture> <level> | \
             fix [<line>] | target <line> <tile> | undo | game | save | try <region> <subculture> <level> | seen [<tile> [off]] | close]";
        let words: Vec<&str> = a.iter().map(String::as_str).collect();
        if words == ["close"] {
            self.upgrades.shown = None;
            return Ok("closed".to_owned());
        }

        if self.upgrades.shown.is_none() {
            // (Waits for the settlements.)
            self.battle_towns_told(e, &[], false)?;
            self.upgrades.shown = Some(self.read_upgrades(e)?);
        }
        let s = self.upgrades.shown.as_mut().ok_or("nothing read")?;
        if let Some(done) = lines::command(s, &words) {
            return done;
        }
        match words[..] {
            [] | ["show"] => Ok(s.summary()),
            ["show", "all"] => {
                s.set_all(true);
                Ok(s.summary())
            }
            ["window"] | ["window", _] => {
                s.view = match words.get(1) {
                    None | Some(&"settlements") => View::Settlements,
                    Some(&"tiles") => View::Tiles,
                    Some(&"problems") => View::Problems,
                    Some(&"missing") => View::Missing,
                    Some(&"lines") => View::Lines,
                    _ => return Err(USAGE.to_owned()),
                };
                self.upgrades.opens = true;
                Ok("the settlements' battle tiles' window".to_owned())
            }
            ["town", region] | ["town", region, _] => {
                let t = s.table.towns.iter().position(|t| t.settlement.region.eq_ignore_ascii_case(region)).ok_or("no such settlement")?;
                let key = words.get(2).copied().unwrap_or(&s.table.towns[t].settlement.people).to_owned();
                let o = s.table.peoples.iter().position(|p| p.people.key.eq_ignore_ascii_case(&key)).ok_or("no such subculture")?;
                (s.owner, s.case) = (o, Some((t, o, 1)));
                let of =
                    |l: u32| format!("{l}: {} ({})", told(s.outcome((t, o, l)).map_or("", Outcome::tile)), s.why((t, o, l)).join("; "));
                Ok((1..=s.table.towns[t].cells[o].len() as u32).map(of).collect::<Vec<_>>().join("\n"))
            }
            ["change", region, people, level, whom, tile] => {
                let whom = match whom {
                    "people" => Whom::People,
                    "culture" => Whom::Culture,
                    _ => return Err(USAGE.to_owned()),
                };
                let c = s.case_named(region, people, level)?;
                s.case = Some(c);
                s.change(c, whom, tile)
            }
            ["drop", region, people, level] => {
                let c = s.case_named(region, people, level)?;
                s.take_away(c)
            }
            ["fix"] | ["fix", _] => {
                let line = words.get(1).map(|l| l.parse::<usize>().map_err(|_| USAGE)).transpose()?;
                let of: Vec<Problem> = s.problems.iter().filter(|p| line.map_or(p.kind.is_fixable(), |l| p.line == l)).cloned().collect();
                if of.is_empty() {
                    return Err("no such problem".to_owned());
                }
                s.edit(|u, f| u.fixed(f, &of))
            }
            ["target", line, tile] => {
                let line: usize = line.parse().map_err(|_| USAGE)?;
                let p = s.problems.iter().find(|p| p.line == line && p.kind.wants_target()).ok_or("no such problem")?;
                let at = p.at.clone();
                s.edit(|u, f| u.retargeted(f, &at, tile))
            }
            ["missing"] => {
                let of = s.gaps_of(None).into_iter().map(|g| {
                    let to = s.filling(g).map_or("to be chosen".to_owned(), |l| told(l).to_owned());
                    format!("{} for {}: {to}", told(&g.layout), s.names(&g.owners))
                });
                let of: Vec<String> = of.collect();
                Ok(if of.is_empty() { "nothing is missing".to_owned() } else { of.join("\n") })
            }
            ["choose", layout, people, to] => {
                let layout = s.upgrades.whole_layout(layout);
                let of = |g: &&Gap| g.layout == layout && g.owners.iter().any(|&o| s.table.peoples[o].people.key == people);
                let key = gap_key(s.gaps.iter().find(of).ok_or("nothing is missing for them")?);
                let to = (to != "none").then(|| s.upgrades.whole_layout(to));
                s.chosen.insert(key, to);
                Ok("chosen".to_owned())
            }
            ["copy", people] => {
                let o = s.table.peoples.iter().position(|p| p.people.key == people).ok_or("no such subculture")?;
                Ok(format!("{} chosen", s.copy_from(o)))
            }
            ["fill"] => s.fill(),
            ["try", region, people, level] => {
                let c = s.case_named(region, people, level)?;
                if s.changed {
                    return Err("save first: the game reads the saved file".to_owned());
                }
                let battle = s.battle_of(c)?;
                self.open_launch_case(e, battle)
            }
            ["seen"] => Ok(format!("{} of {} seen", s.tiles.iter().filter(|t| s.is_seen(&t.0)).count(), s.tiles.len())),
            ["seen", tile] | ["seen", tile, "off"] => {
                let tile = s.upgrades.exact(tile).ok_or("no such tile")?.to_lowercase();
                s.set_seen(&tile, words.len() == 2).map(|()| "ticked".to_owned())
            }
            ["undo"] => s.undo().then(|| "undone".to_owned()).ok_or_else(|| "nothing to undo".to_owned()),
            ["game"] => {
                let of = game_file(e).and_then(|f| UpgradesFile::parse(f.0));
                s.edit(|_, _| of)
            }
            ["save"] => {
                self.cells.forget_palette();
                s.save(own_path(e))
            }
            ["problems"] => Ok(s.problems.iter().map(|p| format!("line {}: {}", p.line, p.text)).collect::<Vec<_>>().join("\n")),
            _ => Err(format!("{USAGE}\n{}", lines::USAGE)),
        }
    }
}

fn draw_top(s: &mut Shown) {
    gui::text(&format!("{}{}.", s.whose, if s.changed { ", edited" } else { "" }));
    gui::same_line();
    gui::text_disabled(&s.path);
    let doubts: usize =
        Doubt::ALL.into_iter().map(|d| s.doubtful(d).into_iter().map(|c| c.0).collect::<std::collections::BTreeSet<_>>().len()).sum();
    let views = [
        (View::Settlements, format!("Settlements ({})", s.table.towns.len()), "Each settlement's tile, by its owner and level"),
        (View::Tiles, format!("Tiles ({})", s.tiles.len()), "The tiles they are all fought on: each needs to be looked at once"),
        (
            View::Problems,
            format!("Problems ({})", s.problems.len() + doubts),
            "What is wrong with the file, and the settlements to look at",
        ),
        (
            View::Missing,
            format!("Missing ({})", s.gaps_of(None).len()),
            "The painted tiles no line is about for a people: the lines a new tile or a new people needs",
        ),
        (
            View::Lines,
            format!("Lines ({})", s.upgrades.groups.iter().map(|g| g.upgrades.len()).sum::<usize>()),
            "The whole file, group by group: encampments, farms, roads and custom battles too, and new groups",
        ),
    ];
    let labels: Vec<&str> = views.iter().map(|v| v.1.as_str()).collect();
    let tips: Vec<&str> = views.iter().map(|v| v.2).collect();
    let at = views.iter().position(|v| v.0 == s.view);
    let width = gui::content_region_avail().x;
    let all = "All peoples";
    let chip = gui::button_width(all) + gui::frame_height();
    if let Some(i) = styled::segmented_tips("upgrades_view", &labels, &tips, at, width - chip - gui::item_spacing().x) {
        s.view = views[i].0;
    }

    gui::same_line();
    if styled::toggle_chip("upgrades_all", all, s.all, chip, "Those with no settlement at the campaign's start too") {
        s.set_all(!s.all);
    }
    gui::spacing();
}

fn draw_owners(s: &mut Shown) {
    let owners: Vec<usize> = s.table.owners(s.all).collect();
    for o in owners {
        let p = &s.table.peoples[o];
        let n = s.doubts[o].iter().filter(|d| !d.is_empty()).count();
        gui::push_id_int(o as i32);
        gui::push_style_color(gui::COL_TEXT, theme::v4(if p.starts { theme::text() } else { theme::dim() }));
        let clicked = gui::selectable(&p.people.name, s.owner == o, 0);
        gui::pop_style_color(1);
        if gui::is_item_hovered() {
            let starts = s.table.towns.iter().filter(|t| t.settlement.people == p.people.key).count();
            let more = if n > 0 { format!("\n{} to look at", plural(n, "settlement", "settlements")) } else { String::new() };
            gui::set_tooltip(&format!(
                "{}, culture {}\n{} at the start{more}",
                p.people.key,
                p.people.culture,
                plural(starts, "settlement", "settlements")
            ));
        }

        if n > 0 {
            let count = n.to_string();
            gui::same_line_at(gui::window_width() - gui::calc_text_size(&count).x - gui::style_frame_padding().x * 3.0);
            gui::text_colored(theme::warning(), &count);
        }

        gui::pop_id();
        if clicked {
            s.owner = o;
            s.case = s.case.map(|c| (c.0, o, c.2));
            s.whom = None;
        }
    }
}

fn draw_towns(s: &mut Shown) {
    let mut options = vec!["All settlements".to_owned(), "All to look at".to_owned()];
    options.extend(Doubt::ALL.map(|d| {
        let n = s.doubts[s.owner].iter().filter(|x| x.contains(&d)).count();
        format!("{} ({n})", d.told().0)
    }));
    let edited: BTreeSet<usize> = s.edited.iter().filter(|c| c.1 == s.owner).map(|c| c.0).collect();
    options.push(format!("Edited ({})", edited.len()));
    let labels: Vec<&str> = options.iter().map(String::as_str).collect();
    let width = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
    gui::set_next_item_width(width);
    gui::input_text("##upgrades_filter", Some(&format!("{}  a settlement or a tile", icons::SEARCH)), &mut s.filter, 128, 0);
    gui::same_line();
    gui::set_next_item_width(width);
    gui::combo("##upgrades_only", &mut s.only, &labels);

    let words = s.filter.to_lowercase();
    let owner = s.owner;
    let rows: Vec<usize> = (0..s.table.towns.len())
        .filter(|&t| {
            let doubts = &s.doubts[owner][t];
            match s.only {
                0 => true,
                1 => !doubts.is_empty(),
                n => Doubt::ALL.get(n as usize - 2).map_or_else(|| edited.contains(&t), |d| doubts.contains(d)),
            }
        })
        .filter(|&t| {
            let town = &s.table.towns[t];
            let tiles = town.cells[owner].iter().map(|c| c.tile()).collect::<Vec<_>>().join(" ");
            let text = format!("{} {} {} {tiles}", s.name(t), town.settlement.region, town.painted).to_lowercase();
            words.split_whitespace().all(|w| text.contains(w))
        })
        .collect();
    if rows.is_empty() {
        gui::text_disabled("None.");
        return;
    }

    let levels = rows.iter().map(|&t| s.table.towns[t].cells[owner].len()).max().unwrap_or(0);
    let flags = gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V | gui::TABLE_SCROLL_Y | gui::TABLE_RESIZABLE;
    if !gui::begin_table("upgrades_table", levels as i32 + 1, flags, gui::v2(0.0, 0.0)) {
        return;
    }

    gui::table_setup_scroll_freeze(1, 1);
    gui::table_setup_column("Settlement", gui::COLUMN_WIDTH_STRETCH, 0.9);
    for l in 1..=levels {
        gui::table_setup_column(&format!("Level {l}"), gui::COLUMN_WIDTH_STRETCH, 1.0);
    }
    gui::table_headers_row();
    let mut picked = None;
    gui::clipped(rows.len(), |i| {
        let t = rows[i];
        let town = &s.table.towns[t];
        gui::table_next_row();
        gui::table_next_column();
        gui::push_id_int(t as i32);
        let doubts = &s.doubts[owner][t];
        let own = town.settlement.people == s.table.peoples[owner].people.key;
        let colour = if doubts.is_empty() { theme::text() } else { theme::warning() };
        gui::text_colored(colour, &format!("{}{}", s.name(t), if own { "  *" } else { "" }));
        if gui::is_item_hovered() {
            let place = if town.settlement.capital { "its province's capital" } else { "not a province's capital" };
            let mut tip = format!("{}, {place}\nPainted: {}", town.settlement.region, told(&town.painted));
            if own {
                tip += "\n* Theirs at the campaign's start";
            }
            for d in doubts {
                tip += &format!("\n{}: {}", d.told().0, d.told().1);
            }
            gui::set_tooltip(&tip);
        }

        for (l, cell) in town.cells[owner].iter().enumerate() {
            gui::table_next_column();
            let case = (t, owner, l as u32 + 1);
            let before = l.checked_sub(1).map(|b| split(town.cells[owner][b].tile()).0);
            let odd = !cell.passed.is_empty() || cell.stays() || cell.hits.len() > 1 || before.is_some_and(|b| b != split(cell.tile()).0);
            let same = l > 0 && !odd && town.cells[owner][l - 1].tile() == cell.tile();
            let edited = s.edited.contains(&case);
            let colour = match (edited, odd, same) {
                (true, ..) => theme::modified(),
                (_, true, _) => theme::warning(),
                (_, _, true) => theme::dim(),
                _ => theme::text(),
            };
            gui::push_id_int(l as i32);
            gui::push_style_color(gui::COL_TEXT, theme::v4(colour));
            let mark = if edited { format!("{} ", icons::PENCIL) } else { String::new() };
            let room = gui::content_region_avail().x - gui::calc_text_size(&mark).x;
            if gui::selectable(&format!("{mark}{}", fitted(cell.tile(), room)), s.case == Some(case), 0) {
                picked = Some(case);
            }

            gui::pop_style_color(1);
            if gui::is_item_hovered() {
                let was =
                    if edited { format!("\nEdited: it was {}", told(s.before.towns[t].cells[owner][l].tile())) } else { String::new() };
                gui::set_tooltip(&format!("{}\n{}{was}", told(cell.tile()), s.why(case).join("\n")));
            }
            gui::pop_id();
        }

        gui::pop_id();
    });
    gui::end_table();
    if picked.is_some() && s.case != picked {
        (s.case, s.whom) = (picked, None);
    }
}

/// The tile of a case changed, for these people or all of their culture, or its line taken away.
fn draw_change(s: &mut Shown, case: Case) {
    if s.file.is_err() {
        return;
    }

    let Some(fought) = s.fought(case) else { return };
    let painted = fought.painted.to_owned();
    let whom = s.whom(case);
    let (own, culture) = (fought.people.name.clone(), fought.people.culture.clone());
    let group = s.upgrades.place(fought, whom);
    let peers: Vec<&str> = s.table.peoples.iter().filter(|p| p.people.culture == culture).map(|p| p.people.name.as_str()).collect();
    let peers = peers.join(", ");
    let towns: Vec<&str> = (0..s.table.towns.len()).filter(|&t| s.table.towns[t].painted == painted).map(|t| s.name(t)).collect();
    let towns = (towns.len(), towns.chunks(6).map(|c| c.join(", ")).collect::<Vec<_>>().join(",\n"));
    let now = s.outcome(case).map(|o| o.tile().to_owned()).unwrap_or_default();
    let of = format!("{painted} {now}");
    if s.picker.of != of {
        s.picker = Picker { tiles: s.upgrades.fitting(&painted, &now), of, filter: String::new() };
    }

    gui::separator();
    gui::text("Change it to");
    gui::set_next_item_width(-1.0);
    let tip = "The tiles of the painted one's size: the sizes of the town it is now, that town's set, the painted town, then the others";
    let picked = pickers::search_combo("##upgrades_change", tip, &mut s.picker.filter, "Choose a tile...", &s.picker.tiles);
    let tips = [format!("For {own} alone"), format!("For all the peoples of their culture: {peers}")];
    let at = usize::from(whom == Whom::Culture);
    let width = gui::content_region_avail().x;
    let tips = tips.each_ref().map(String::as_str);
    if let Some(i) = styled::segmented_tips("upgrades_whom", &["This people", "Its culture"], &tips, Some(at), width) {
        s.whom = Some(if i == 1 { Whom::Culture } else { Whom::People });
    }

    let line = s.upgrades.lines_of(&group, s.upgrades.exact(&painted).unwrap_or(&painted)).first().map(|&at| s.upgrades.line(at));
    let what = line.map_or_else(|| format!("Adds a line to group {group}"), |l| format!("Changes line {l}, group {group}"));
    gui::text_wrapped(&format!("{what}, for all that are painted {}: {}", short(&painted), plural(towns.0, "settlement", "settlements")));
    if gui::is_item_hovered() {
        gui::set_tooltip(&towns.1);
    }

    let has = s.outcome(case).is_some_and(|o| o.hits.iter().any(|h| h.by.is_some()));
    let tip = "Takes the line that decides it out of the file: the next group with a line decides, or the painted tile stays";
    let away = styled::wide_button(&format!("{}  Take its line away", icons::TRASH_2), gui::content_region_avail().x, has, tip);
    if let Some(tile) = picked {
        s.whom = Some(whom);
        let _ = s.change(case, whom, &tile);
    } else if away {
        let _ = s.take_away(case);
    }
}

/// The painted layouts no line is about: for whom, what they are to become, and why that.
fn draw_missing(s: &mut Shown) {
    // The peoples that lack any, those of a culture together.
    let mut lists: Vec<(Vec<usize>, usize)> = vec![];
    for g in s.gaps_of(None) {
        match lists.iter_mut().find(|l| l.0 == g.owners) {
            Some(l) => l.1 += 1,
            None => lists.push((g.owners.clone(), 1)),
        }
    }
    if s.lacking.as_ref().is_some_and(|o| lists.iter().all(|l| l.0 != *o)) {
        s.lacking = None;
    }

    if lists.is_empty() {
        gui::text_wrapped("Nothing is missing: every settlement's painted tile has its lines for these peoples.");
        gui::text_wrapped("Paint a new tile on the map, or add a people to the campaign, and what it needs is listed here.");
        if !s.all && !s.gaps.is_empty() {
            gui::text_wrapped("Peoples with no settlement at the campaign's start lack some: All peoples shows them.");
        }
        return;
    }

    let every = format!("All of them ({})", lists.iter().map(|l| l.1).sum::<usize>());
    let labels: Vec<String> = std::iter::once(every).chain(lists.iter().map(|(o, n)| format!("{} ({n})", s.names(o)))).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut at = s.lacking.as_ref().and_then(|o| lists.iter().position(|l| l.0 == *o)).map_or(0, |i| i as i32 + 1);
    let width = (gui::content_region_avail().x - gui::item_spacing().x * 2.0) / 3.0;
    gui::set_next_item_width(width);
    if gui::combo("##upgrades_lacking", &mut at, &labels) {
        s.lacking = (at as usize).checked_sub(1).map(|i| lists[i].0.clone());
    }

    gui::same_line();
    gui::set_next_item_width(width);
    let peoples: Vec<usize> = (0..s.table.peoples.len()).filter(|&o| s.all || s.table.peoples[o].starts).collect();
    let names: Vec<String> = peoples.iter().map(|&o| s.table.peoples[o].people.name.clone()).collect();
    let tip = "Those still to be chosen become what they are for another people";
    let copied = pickers::search_combo("##upgrades_copy", tip, &mut s.copy_filter, "Choose as for...", &names);

    let (shown, ready, lines, any) = {
        let of = s.gaps_of(s.lacking.as_deref());
        let ready: Vec<&&Gap> = of.iter().filter(|g| s.filling(g).is_some()).collect();
        (of.len(), ready.len(), ready.iter().map(|g| g.missing.len()).sum::<usize>(), s.file.is_ok())
    };
    gui::same_line();
    let tip = "Adds the lines of those below that have a layout; the others stay as they are. Nothing is saved yet: Undo takes them back";
    let text = format!("Add {}", plural(lines, "line", "lines"));
    let add = styled::primary_button(&text, gui::content_region_avail().x, ready > 0 && any, tip);
    gui::text_disabled(&format!("{ready} of {shown} have a layout; {} to be chosen", shown - ready));

    let mut picked = None;
    let flags = gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V | gui::TABLE_SCROLL_Y | gui::TABLE_RESIZABLE;
    if gui::begin_table("upgrades_gaps_table", 4, flags, gui::v2(0.0, 0.0)) {
        gui::table_setup_scroll_freeze(0, 1);
        for (name, weight) in [("Painted", 1.0), ("Built by", 0.9), ("Becomes", 1.0), ("Because", 1.0)] {
            gui::table_setup_column(name, gui::COLUMN_WIDTH_STRETCH, weight);
        }
        gui::table_headers_row();
        let rows = s.gaps_of(s.lacking.as_deref());
        let name = |l: &str| split(l).1.to_owned();
        gui::clipped(rows.len(), |i| {
            let g = rows[i];
            let key = gap_key(g);
            gui::table_next_row();
            gui::table_next_column();
            gui::push_id_int(i as i32);
            if gui::selectable(&name(&g.layout), s.gap.as_ref() == Some(&key), gui::SELECTABLE_SPAN_ALL_COLUMNS) {
                picked = Some(key.clone());
            }
            if gui::is_item_hovered() {
                let towns: Vec<&str> = g.towns.iter().map(|&t| s.name(t)).collect();
                let towns = towns.chunks(6).map(|c| c.join(", ")).collect::<Vec<_>>().join(",\n");
                let why = g.offer.as_ref().map_or(String::new(), |o| format!("\n{}: {}", split(&o.layout).1, o.why.told().1));
                gui::set_tooltip(&format!("{}\nBuilt by {}\n{towns}{why}", told(&g.layout), s.names(&g.owners)));
            }
            gui::table_next_column();
            gui::text(&s.names(&g.owners));
            gui::table_next_column();
            let to = s.filling(g);
            match (to, s.chosen.get(&key)) {
                (Some(l), _) if *l == g.layout => gui::text("itself"),
                (Some(l), _) => gui::text(&name(l)),
                (None, Some(None)) => gui::text_disabled("left as it is"),
                (None, _) => gui::text_colored(theme::warning(), "to be chosen"),
            }
            gui::table_next_column();
            let why = if s.chosen.contains_key(&key) { "chosen" } else { g.offer.as_ref().map_or("", |o| o.why.told().0) };
            gui::text_disabled(why);
            gui::pop_id();
        });
        gui::end_table();
    }

    if picked.is_some() {
        s.gap = picked;
    }
    if let Some(o) = copied.and_then(|n| names.iter().position(|x| *x == n)).map(|i| peoples[i]) {
        let n = s.copy_from(o);
        s.said = Ok(format!("{} chosen as for {}", plural(n, "layout", "layouts"), s.table.peoples[o].people.name));
    } else if add && let Err(e) = s.fill() {
        s.said = Err(e);
    }
}

/// The gap chosen: what each painted size becomes at each level, and its layout to choose.
fn draw_gap(e: &mut Editor, s: &mut Shown) {
    let found = s.gap.as_ref().and_then(|k| s.gaps_of(None).into_iter().find(|g| gap_key(g) == *k)).cloned();
    let Some(g) = found else {
        gui::text_wrapped("Choose a line of the list to see what it becomes, and to choose another layout for it.");
        return;
    };
    let key = gap_key(&g);
    let to = s.filling(&g).map(str::to_owned);
    let layout = to.clone().unwrap_or_else(|| g.layout.clone());
    let tile = |s: &Shown, (painted, n): &(String, u32)| s.upgrades.sized(&s.sizes, &layout, painted, *n);
    let shown = if to.is_some() { g.missing.last().and_then(|m| tile(s, m)) } else { g.missing.first().map(|m| m.0.clone()) };
    if let Some(t) = shown {
        draw_picture(e, s, &t);
    }
    if to.is_none() {
        gui::text_disabled("As it is painted, and as it stays without a line.");
    }

    gui::separator();
    gui::text_wrapped(&format!("{}, built by {}", split(&g.layout).1, s.names(&g.owners)));
    gui::text_disabled(&plural(g.towns.len(), "settlement", "settlements"));
    if to.is_some() {
        for m in &g.missing {
            let made = tile(s, m).map_or("no tile of a size for it".to_owned(), |t| split(&t).1.to_owned());
            gui::text(&format!("Painted {}, groups' level {}: {made}", split(&m.0).1, m.1));
        }
    }

    if s.picker.of != g.layout {
        s.picker = Picker {
            tiles: s.upgrades.layouts(&g).iter().map(|l| told(l).to_owned()).collect(),
            of: g.layout.clone(),
            filter: String::new(),
        };
    }

    gui::separator();
    gui::text("It becomes");
    gui::set_next_item_width(-1.0);
    let tip = "The layouts of the painted one's size: each painted size and level gets its own of the layout's";
    let picked = pickers::search_combo("##upgrades_layout", tip, &mut s.picker.filter, "Choose a layout...", &s.picker.tiles);
    let width = gui::content_region_avail().x;
    if let Some(l) = picked {
        s.chosen.insert(key, Some(s.upgrades.whole_layout(&l)));
    } else if styled::wide_button("Keep its own tile", width, true, "It stays itself, growing with its level, for these peoples") {
        s.chosen.insert(key, Some(g.layout.clone()));
    } else if styled::wide_button(
        "Its own tile, whoever has it",
        width,
        true,
        "The same for every people that lacks it: a town with a name",
    ) {
        let of: Vec<_> = s.gaps.iter().filter(|x| x.layout == g.layout).map(gap_key).collect();
        s.chosen.extend(of.into_iter().map(|k| (k, Some(g.layout.clone()))));
    } else if styled::wide_button("Leave it as it is", width, to.is_some(), "No line is added for it") {
        s.chosen.insert(key, None);
    }
}

fn draw_tiles(s: &mut Shown) {
    let seen = s.tiles.iter().filter(|t| s.is_seen(&t.0)).count();
    let only = format!("Not seen yet ({})", s.tiles.len() - seen);
    let chip = gui::button_width(&only) + gui::frame_height();
    gui::set_next_item_width(gui::content_region_avail().x - chip - gui::item_spacing().x);
    gui::input_text("##upgrades_tiles_filter", Some(&format!("{}  a tile", icons::SEARCH)), &mut s.filter, 128, 0);
    gui::same_line();
    let tip = format!("{seen} of {} have been looked at in the game: Try it and Seen, on the right", s.tiles.len());
    if styled::toggle_chip("upgrades_unseen", &only, s.unseen, chip, &tip) {
        s.unseen = !s.unseen;
    }

    let words = s.filter.to_lowercase();
    let listed = |t: &&TileCases| words.split_whitespace().all(|w| t.0.contains(w)) && !(s.unseen && s.is_seen(&t.0));
    let rows: Vec<&TileCases> = s.tiles.iter().filter(listed).collect();
    let mut picked = None;
    if gui::begin_child("##upgrades_tile_rows", gui::v2(0.0, 0.0), gui::CHILD_BORDERS, 0) {
        gui::clipped(rows.len(), |i| {
            let (tile, cases) = rows[i];
            let mark = if s.is_seen(tile) { format!("{}  ", icons::CHECK) } else { String::new() };
            if gui::selectable(&format!("{mark}{}###{tile}", told(tile)), s.tile.as_ref() == Some(tile), 0) {
                picked = Some(tile.clone());
            }

            let count = plural(cases.len(), "case", "cases");
            gui::same_line_at(gui::window_width() - gui::calc_text_size(&count).x - gui::style_frame_padding().x * 5.0);
            gui::text_disabled(&count);
        });
    }

    gui::end_child();
    if picked.is_some() {
        s.tile = picked;
    }
}

/// The picture of a tile, north up as the tile was made, and its name.
fn draw_picture(e: &mut Editor, s: &mut Shown, tile: &str) {
    let path = format!("{}/loading_screen_radar.jpg", tile.replace('\\', "/"));
    let key = format!("{PICTURE}{path}");
    if s.picture.as_ref().is_none_or(|p| p.0 != key) {
        if let Some((old, _)) = s.picture.take() {
            e.images.forget(&old);
        }

        let read = e.files().and_then(|f| f.read(&path).ok());
        let img = read.and_then(|b| image::load_from_memory_with_format(&b, image::ImageFormat::Jpeg).ok()).map(|i| i.to_rgba8());
        s.picture = Some((key.clone(), img.is_some()));
        if let Some(img) = img {
            e.images.submit(&key, img.width(), img.height(), img.into_raw());
        }
    }

    let side = gui::content_region_avail().x;
    if s.picture.as_ref().is_some_and(|p| !p.1) {
        gui::text_disabled("No picture in the packs.");
    } else if let Some(img) = e.images.get(&key) {
        gui::image(img.id, gui::v2(side, side * img.h as f32 / img.w.max(1) as f32));
    } else {
        gui::dummy(gui::v2(side, side));
    }
    gui::text_wrapped(told(tile));
}

/// The case shown tried in the game, and its tile ticked off.
fn draw_try(s: &mut Shown, case: Case, tile: &str) -> Option<Ask> {
    let width = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
    let tip = if s.changed {
        "Save first: the game reads the saved file".to_owned()
    } else {
        format!(
            "A battle in the game at {}, with the groups the campaign asks for when {} built it to level {}. The battle's setup opens; this \
             window comes back after it",
            s.name(case.0),
            s.table.peoples[case.1].people.name,
            case.2
        )
    };
    let clicked = styled::wide_button(&format!("{}  Try it...", icons::PLAY), width, !s.changed, &tip);
    gui::same_line();
    let seen = s.is_seen(tile);
    if styled::toggle_chip("upgrades_seen", "Seen", seen, width, "Ticks this tile off: looked at in the game, and as it should be")
        && let Err(e) = s.set_seen(tile, !seen)
    {
        s.said = Err(e);
    }
    clicked.then_some(Ask::Try(case))
}

/// The case or the tile chosen; what is asked for there.
fn draw_detail(e: &mut Editor, s: &mut Shown) -> Option<Ask> {
    if s.view == View::Missing {
        draw_gap(e, s);
        return None;
    }

    if s.view == View::Tiles {
        let Some(tile) = s.tile.clone() else {
            gui::text_wrapped("Choose a tile to see it, and who is fought on it.");
            return None;
        };
        draw_picture(e, s, &tile);
        let ask = s.case_of(&tile).and_then(|c| draw_try(s, c, &tile));
        gui::separator();
        let cases = s.tiles.iter().find(|t| t.0 == tile).map(|t| t.1.clone()).unwrap_or_default();
        // Settlement and owner -> the levels.
        let mut of: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
        cases.iter().for_each(|c| of.entry((c.0, c.1)).or_default().push(c.2.to_string()));
        let of: Vec<_> = of.into_iter().collect();
        if gui::begin_child("##upgrades_cases", gui::v2(0.0, 0.0), 0, 0) {
            gui::clipped(of.len(), |i| {
                let ((t, o), levels) = &of[i];
                gui::push_id_int(i as i32);
                let text = format!("{}, {}, level {}", s.name(*t), s.table.peoples[*o].people.name, levels.join(", "));
                let clicked = gui::selectable(&text, false, 0);
                if gui::is_item_hovered() {
                    gui::set_tooltip(&format!("{text}\nClick to see it among the settlements"));
                }
                gui::pop_id();
                if clicked {
                    s.whom = None;
                    s.case = Some((*t, *o, levels[0].parse().unwrap_or(1)));
                    (s.view, s.owner, s.only) = (View::Settlements, *o, 0);
                    s.filter = s.name(*t).to_owned();
                }
            });
        }

        gui::end_child();
        return ask;
    }

    let Some((case, o)) = s.case.and_then(|c| Some((c, s.outcome(c)?.clone()))) else {
        gui::text_wrapped("Choose a settlement's tile at a level to see it, and the line of the file that says so.");
        return None;
    };
    draw_picture(e, s, o.tile());
    let ask = draw_try(s, case, o.tile());
    gui::separator();
    let town = &s.table.towns[case.0];
    let people = &s.table.peoples[case.1].people;
    let level = group_level(case.2, town.settlement.capital);
    gui::text_wrapped(&format!(
        "{}, built by {}, main building of level {} (groups level{level}_...)",
        s.name(case.0),
        people.name,
        case.2
    ));
    for h in o.hits.iter().skip(1) {
        gui::text_wrapped(&format!("Or {}, by the place of the battle", told(&h.tile)));
    }
    for line in s.why(case) {
        gui::text_wrapped(&line);
    }
    gui::text_disabled(&format!("Painted: {}", short(&town.painted)));
    for d in &s.doubts[case.1][case.0] {
        gui::push_style_color(gui::COL_TEXT, theme::v4(theme::warning()));
        gui::text_wrapped(&format!("{}  {}: {}", icons::TRIANGLE_ALERT, d.told().0, d.told().1));
        gui::pop_style_color(1);
    }

    let rect = town.rect;
    draw_change(s, case);
    let (free, tip) = if s.changed {
        (false, "Save first (or undo): it closes the window")
    } else {
        (true, "Closes the window, and the camera goes to the settlement")
    };
    let go = styled::wide_button(&format!("{}  Go there", icons::MAP_PIN), gui::content_region_avail().x, free, tip);
    if go { Some(Ask::GoTo(rect)) } else { ask }
}

/// What puts a problem right, chosen in the list.
enum Fix {
    These(Vec<Problem>),
    Target(Vec<At>, String),
}

/// A problem's button: what can only be one way, or the tile to choose.
fn draw_fix(s: &mut Shown, p: &Problem) -> Option<Fix> {
    if p.kind.is_fixable() {
        let (text, tip) = match p.kind {
            Kind::Spelling => ("Correct", "Writes it as the tile database has it"),
            Kind::Again => ("Remove", "Takes the group out of the file: the game never looks in it"),
            _ => ("Remove", "Takes the lines out of the file: they do nothing"),
        };
        let clicked = gui::small_button(text);
        if gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }
        return clicked.then(|| Fix::These(vec![p.clone()]));
    }

    if p.kind == Kind::Unasked {
        let clicked = gui::small_button("Remove");
        if gui::is_item_hovered() {
            gui::set_tooltip("Takes the group out of the file, with its lines (Undo brings it back)");
        }
        return clicked.then(|| Fix::These(vec![p.clone()]));
    }

    if !p.kind.wants_target() || p.at.is_empty() {
        return None;
    }

    let src = s.upgrades.group(p.at[0]).upgrades[p.at[0].upgrade].src.clone();
    let tip = "Choose another target for these lines, of their source's size";
    let tiles = || s.upgrades.fitting(&src, &src);
    let picker = s.pickers.entry(src.clone()).or_insert_with(|| Picker { tiles: tiles(), of: src.clone(), filter: String::new() });
    let picked = pickers::pick_button("target", tip, &mut picker.filter, "", &picker.tiles);
    picked.map(|t| Fix::Target(p.at.clone(), t))
}

fn draw_problems(s: &mut Shown) {
    let (mut fix, mut show) = (None, None);
    for kind in Kind::ALL {
        let of: Vec<Problem> = s.problems.iter().filter(|p| p.kind == kind).cloned().collect();
        if of.is_empty() {
            continue;
        }

        let colour = if kind.is_error() { theme::error() } else { theme::warning() };
        gui::text_colored(colour, &format!("{} ({})", kind.told(), of.len()));
        gui::push_id_int(kind as i32);
        if kind.is_fixable() && of.len() > 1 && s.file.is_ok() {
            gui::same_line();
            if gui::small_button(if kind == Kind::Spelling { "Correct all" } else { "Remove all" }) {
                fix = Some(Fix::These(of.clone()));
            }
        }

        for (i, p) in of.iter().enumerate() {
            gui::push_id_int(i as i32);
            if s.file.is_ok()
                && let Some(f) = draw_fix(s, p)
            {
                fix = Some(f);
            }
            if s.file.is_ok() && (kind.is_fixable() || kind.wants_target() || kind == Kind::Unasked) {
                gui::same_line();
            }
            if gui::small_button("Show") {
                show = s.place_of(p);
            }
            if gui::is_item_hovered() {
                gui::set_tooltip("Goes to it in Lines");
            }
            gui::same_line();
            let more = if p.lines > 1 { format!(" ({} lines)", p.lines) } else { String::new() };
            gui::text_wrapped(&format!("Line {}{more}: {}", p.line, p.text));
            gui::pop_id();
        }
        gui::pop_id();
        gui::spacing();
    }

    if let Some((group, line)) = show {
        s.go_to(group, line);
        return;
    }
    match fix {
        Some(Fix::These(of)) => {
            let _ = s.edit(|u, f| u.fixed(f, &of));
            return;
        }
        Some(Fix::Target(at, tile)) => {
            let _ = s.edit(|u, f| u.retargeted(f, &at, &tile));
            return;
        }
        None => {}
    }

    let mut go = None;
    for d in Doubt::ALL {
        let cases = s.doubtful(d);
        let Some(&first) = cases.first() else { continue };
        let mut towns: Vec<usize> = cases.iter().map(|c| c.0).collect();
        towns.sort_unstable();
        towns.dedup();
        gui::text_colored(theme::warning(), &format!("{} ({})", d.told().0, plural(towns.len(), "settlement", "settlements")));
        gui::text_wrapped(&format!("{}.", d.told().1));
        for o in s.table.owners(s.all) {
            let n = cases.iter().filter(|c| c.1 == o).count();
            if n > 0 {
                gui::push_id_int((d as i32) << 16 | o as i32);
                let text = format!("{}: {}", s.table.peoples[o].people.name, plural(n, "settlement", "settlements"));
                if gui::selectable(&text, false, 0) {
                    go = Some((d, o, cases.iter().find(|c| c.1 == o).copied().unwrap_or(first)));
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip("Click to see them");
                }
                gui::pop_id();
            }
        }
        gui::spacing();
    }

    if s.problems.is_empty() && Doubt::ALL.into_iter().all(|d| s.doubtful(d).is_empty()) {
        gui::text_disabled("Nothing found.");
    }

    if let Some((d, o, case)) = go {
        // At its highest level: what is odd shows there.
        let top = s.table.towns[case.0].cells[o].len() as u32;
        (s.view, s.owner, s.case) = (View::Settlements, o, Some((case.0, o, top)));
        s.only = Doubt::ALL.iter().position(|x| *x == d).map_or(1, |i| i as i32 + 2);
        s.filter.clear();
    }
}
