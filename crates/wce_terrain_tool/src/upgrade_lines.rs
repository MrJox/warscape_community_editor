//! The *Lines* view of the battle `tile_upgrades.xml`'s window: every group of the file by what it is for, with its lines, to add,
//! change, move, copy and take out; new groups; and a culture's whole set of groups made from another's. The rules are
//! `wce_terrain_io::attila::upgrades_lines`'.

use std::collections::{BTreeMap, BTreeSet};

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, pickers, styled, theme};
use wce_game_lists::tile_upgrades::Group;
use wce_terrain_io::attila::town_upgrades::{At, Kind, Problem, group_level, told};
use wce_terrain_io::attila::upgrades_file::UpgradesFile;
use wce_terrain_io::attila::upgrades_lines::{CUSTOM, Copied, FARMS, Purpose, Source, Swaps, level_of, purpose, purpose_of, source};

use super::{DETAIL, Picker, Shown, View, draw_picture, plural};

const GROUPS: f32 = 270.0;

/// An edit of the view.
#[derive(Clone, Debug)]
pub(super) enum Act {
    Add { group: usize, after: Option<usize>, src: String, dst: String },
    Set { at: At, src: String, dst: String },
    Drop(At),
    Move(At, bool),
    NewGroup(String),
    CopyGroup(usize, String),
    Rename(usize, String),
    DropGroup(usize),
    MoveGroup(usize, bool),
    NewCustom(String, [u8; 3]),
    Colour(usize, [u8; 3]),
    Culture(Copied),
}

/// A line as it is being written: one of the group's, or a new one.
struct Form {
    group: usize,
    line: Option<usize>,
    set: bool,
    src: String,
    dst: String,
    sources: Picker,
    targets: Picker,
}

/// A group as it is being made or changed.
#[derive(Default)]
struct GroupForm {
    of: Option<usize>,
    name: String,
    colour: [f32; 3],
}

/// A culture's groups made from another's.
#[derive(Default)]
struct Culture {
    from: String,
    to: String,
    swaps: Swaps,

    /// None: to be put together.
    made: Option<Copied>,
    filters: BTreeMap<String, String>,
    layouts: BTreeMap<String, Vec<String>>,
}

/// What the side pane is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Side {
    /// The group chosen, or its line.
    #[default]
    Chosen,

    /// A line more, after the one chosen.
    NewLine,
    NewGroup(Purpose),
    Culture,
}

#[derive(Default)]
pub(super) struct Lines {
    filter: String,
    line_filter: String,

    /// The group (its place in the file, its name) and the line of it.
    group: Option<(usize, String)>,
    line: Option<usize>,
    side: Side,
    form: Option<Form>,
    named: GroupForm,
    culture: Culture,
    names: String,

    /// The lists go to what is chosen.
    scroll: (bool, bool),
}

impl Lines {
    /// The file changed: what was put together of it is out of date.
    pub(super) fn changed(&mut self, groups: &[Group]) {
        (self.form, self.named, self.culture.made) = (None, GroupForm::default(), None);
        self.culture.layouts.clear();
        if let Some((at, name)) = self.group.take() {
            let still = groups.get(at).is_some_and(|g| g.name == name);
            let at = if still { Some(at) } else { groups.iter().position(|g| g.name == name) };
            self.group = at.map(|g| (g, name));
        }
        let lines = self.group.as_ref().map_or(0, |g| groups[g.0].upgrades.len());
        self.line = self.line.filter(|&l| l < lines);
        if self.side == Side::NewLine && self.group.is_none() {
            self.side = Side::Chosen;
        }
    }

    fn choose(&mut self, group: usize, name: &str, line: Option<usize>) {
        (self.group, self.line, self.side) = (Some((group, name.to_owned())), line, Side::Chosen);
        (self.form, self.named) = (None, GroupForm::default());
    }
}

fn colour_of(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

fn bytes_of(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| (v * 255.0).round() as u8)
}

/// A path in a cell `width` wide: its start goes first, its end tells it from the others.
fn cut(path: &str, width: f32) -> String {
    let fits = |t: &str| gui::calc_text_size(t).x <= width;
    if fits(path) {
        return path.to_owned();
    }
    let starts: Vec<usize> = path.char_indices().skip(1).map(|(i, _)| i).collect();
    let at = starts.partition_point(|&i| !fits(&format!("...{}", &path[i..])));
    starts.get(at).map_or_else(|| path.to_owned(), |&i| format!("...{}", &path[i..]))
}

/// A source in a cell.
fn told_source(src: &str, width: f32) -> String {
    match source(src) {
        Source::Middle => "the battle's middle".to_owned(),
        Source::Set => format!("all of {src}"),
        Source::Tile => cut(told(src), width),
    }
}

/// Text in the theme's colour for what is to be looked at.
fn warn(text: &str) {
    gui::push_style_color(gui::COL_TEXT, theme::v4(theme::warning()));
    gui::text_wrapped(&format!("{}  {text}", icons::TRIANGLE_ALERT));
    gui::pop_style_color(1);
}

impl Shown {
    /// The view at a group, or at a line of it.
    pub(super) fn go_to(&mut self, group: usize, line: Option<usize>) {
        let name = self.upgrades.groups[group].name.clone();
        self.lines.choose(group, &name, line);
        self.lines.filter.clear();
        self.lines.line_filter.clear();
        self.lines.scroll = (true, true);
        self.view = View::Lines;
    }

    /// Where a problem is.
    pub(super) fn place_of(&self, p: &Problem) -> Option<(usize, Option<usize>)> {
        if let Some(at) = p.at.first() {
            let whole = matches!(p.kind, Kind::Again | Kind::Unasked | Kind::Custom);
            return Some((at.group, (!whole).then_some(at.upgrade)));
        }
        let groups = self.upgrades.groups.iter().enumerate();
        groups
            .clone()
            .find(|(_, g)| g.line == p.line)
            .map(|(i, _)| (i, None))
            .or_else(|| groups.into_iter().find_map(|(i, g)| Some((i, Some(g.upgrades.iter().position(|u| u.line == p.line)?)))))
    }

    /// A group by its name, or by its line in the file (`#120`: one whose name is taken).
    pub(super) fn group_named(&self, name: &str) -> Result<usize, String> {
        let line = name.strip_prefix('#').and_then(|l| l.parse().ok());
        let is = |g: &Group| line.map_or(g.name == name, |l: usize| g.line == l);
        self.upgrades.groups.iter().position(is).ok_or_else(|| format!("no group {name}"))
    }

    /// An edit of the view, and what is chosen after it.
    pub(super) fn act(&mut self, act: Act) -> Result<String, String> {
        let battles = self.battles.clone();
        let peoples = &battles.peoples;
        let beside = match act {
            Act::MoveGroup(g, down) => self.upgrades.beside(g, down, peoples),
            _ => None,
        };
        let of = act.clone();
        let said = self.edit(|u, f: &UpgradesFile| match &of {
            Act::Add { group, after, src, dst } => u.line_added(f, *group, *after, src, dst),
            Act::Set { at, src, dst } => u.line_set(f, *at, src, dst),
            Act::Drop(at) => u.lines_removed(f, &[*at]),
            Act::Move(at, down) => u.line_moved(f, *at, *down),
            Act::NewGroup(name) => u.group_added(f, name, peoples),
            Act::CopyGroup(g, name) => u.group_copied(f, *g, name),
            Act::Rename(g, name) => u.group_renamed(f, *g, name),
            Act::DropGroup(g) => u.group_removed(f, *g),
            Act::MoveGroup(g, down) => u.group_moved(f, *g, *down, peoples),
            Act::NewCustom(name, colour) => u.custom_added(f, name, *colour),
            Act::Colour(g, colour) => u.custom_coloured(f, *g, *colour),
            Act::Culture(copied) => u.with_copied(f, copied),
        })?;

        let named = |s: &Self, n: &str| s.upgrades.groups.iter().position(|g| g.name == n);
        let (group, line) = match act {
            Act::Add { group, after, .. } => {
                (Some(group), Some(after.map_or(self.upgrades.groups[group].upgrades.len().saturating_sub(1), |a| a + 1)))
            }
            Act::Set { at, .. } => (Some(at.group), Some(at.upgrade)),
            Act::Drop(at) => (Some(at.group), None),
            Act::Move(at, down) => (Some(at.group), Some(if down { at.upgrade + 1 } else { at.upgrade.saturating_sub(1) })),
            Act::NewGroup(n) | Act::CopyGroup(_, n) | Act::Rename(_, n) | Act::NewCustom(n, _) => (named(self, &n), None),
            Act::DropGroup(_) => (None, None),
            Act::MoveGroup(..) => (beside, None),
            Act::Colour(g, _) => (Some(g), None),
            Act::Culture(c) => (c.lines.iter().find(|l| l.dst.is_some()).and_then(|l| named(self, &l.group)), None),
        };
        if let Some(g) = group {
            let name = self.upgrades.groups[g].name.clone();
            self.lines.choose(g, &name, line);
            self.lines.scroll = (true, line.is_some());
        } else {
            (self.lines.group, self.lines.line, self.lines.side) = (None, None, Side::Chosen);
        }
        Ok(said)
    }

    /// Whom a key is: a people's name, or a culture's peoples'.
    fn who(&self, key: &str) -> Option<String> {
        let peoples = &self.battles.peoples;
        if let Some(p) = peoples.iter().find(|p| p.key == key) {
            return Some(p.name.clone());
        }
        let of: Vec<&str> = peoples.iter().filter(|p| p.culture == key).map(|p| p.name.as_str()).collect();
        (!of.is_empty()).then(|| format!("culture of {}", of.join(", ")))
    }

    /// A group told: whom it is for.
    fn group_told(&self, g: &Group) -> String {
        match purpose(g, &self.battles.peoples) {
            Purpose::Settlement => {
                let (level, who) = level_of(&g.name);
                let level = level.map_or("any level without a line of its own".to_owned(), |l| format!("groups' level {l}"));
                format!("{}, {level}", self.who(who).unwrap_or_default())
            }
            Purpose::Level => format!("groups' level {}", g.name.trim_start_matches("level")),
            Purpose::Encampment => self.who(g.name.trim_start_matches("encampment_")).unwrap_or_default(),
            Purpose::Farm => FARMS.iter().find(|f| f.0 == g.name).map(|f| f.2.to_owned()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// The names the game asks for that no group of the file has, with whom each is for.
    pub(super) fn offered(&self, of: Purpose) -> Vec<(String, String)> {
        let peoples = &self.battles.peoples;
        let cultures: BTreeSet<&str> = peoples.iter().map(|p| p.culture.as_str()).filter(|c| !c.is_empty()).collect();
        let used = self.upgrades.groups.iter().filter_map(|g| level_of(&g.name).0);
        let top = used.filter(|&l| l <= 9).chain([group_level(self.top, true)]).max().unwrap_or(1);
        let names: Vec<String> = match of {
            Purpose::Settlement => {
                let whom = cultures.iter().copied().chain(peoples.iter().map(|p| p.key.as_str()));
                whom.flat_map(|w| (1..=top).map(move |l| format!("level{l}_{w}")).chain([w.to_owned()])).collect()
            }
            Purpose::Level => (1..=4).map(|l| format!("level{l}")).collect(),
            Purpose::Encampment => cultures.iter().map(|c| format!("encampment_{c}")).collect(),
            Purpose::Farm => FARMS.iter().map(|f| f.0.to_owned()).collect(),
            Purpose::Road => vec!["road".to_owned()],
            Purpose::Naval => vec!["naval_normal".to_owned()],
            Purpose::Custom | Purpose::Unasked => vec![],
        };
        let group = |name: String| Group { name, line: 0, id: None, colour: None, upgrades: vec![] };
        let free = names.into_iter().filter(|n| self.upgrades.groups.iter().all(|g| g.name != *n));
        free.map(|n| (n.clone(), self.group_told(&group(n)))).collect()
    }

    /// The cultures and peoples groups can be of: the key, and how it is listed.
    fn whom_list(&self) -> Vec<(String, String)> {
        let peoples = &self.battles.peoples;
        let cultures: BTreeSet<&str> = peoples.iter().map(|p| p.culture.as_str()).filter(|c| !c.is_empty()).collect();
        let keys = cultures.into_iter().chain(peoples.iter().map(|p| p.key.as_str()));
        keys.map(|k| (k.to_owned(), format!("{k}  ({})", self.who(k).unwrap_or_default()))).collect()
    }

    /// The problems by place, worst first: of a group (its line none) and of its lines.
    fn wrongs(&self) -> BTreeMap<(usize, Option<usize>), (bool, String)> {
        let mut out: BTreeMap<_, (bool, String)> = BTreeMap::new();
        for p in &self.problems {
            let mut put = |at| {
                let place = out.entry(at).or_insert_with(|| (p.kind.is_error(), p.text.clone()));
                if p.kind.is_error() && !place.0 {
                    *place = (true, p.text.clone());
                }
            };
            let first = self.place_of(p);
            first.into_iter().for_each(&mut put);
            if first.is_some_and(|f| f.1.is_some()) {
                p.at.iter().skip(1).for_each(|a| put((a.group, Some(a.upgrade))));
            }
        }
        out
    }

    /// What the culture chosen would get.
    fn made(&mut self) -> &Copied {
        let c = &mut self.lines.culture;
        if c.made.is_none() {
            c.made = Some(self.upgrades.copied(&c.from, &c.to, &c.swaps));
        }
        c.made.get_or_insert_default()
    }
}

/// The view, and the edit asked for in it.
pub(super) fn draw(e: &mut Editor, s: &mut Shown, height: f32) {
    let mut act = None;
    let gap = gui::item_spacing().x;
    let wrongs = s.wrongs();
    let middle = gui::content_region_avail().x - GROUPS - DETAIL - gap * 2.0;
    if gui::begin_child("##upgrades_groups", gui::v2(GROUPS, height), gui::CHILD_BORDERS, 0) {
        draw_groups(s, &wrongs);
    }
    gui::end_child();
    gui::same_line();
    if gui::begin_child("##upgrades_lines", gui::v2(middle, height), 0, 0) {
        if s.lines.side == Side::Culture {
            draw_copied(s);
        } else {
            draw_lines(s, &wrongs);
        }
    }
    gui::end_child();
    gui::same_line();
    if gui::begin_child("##upgrades_line", gui::v2(0.0, height), gui::CHILD_BORDERS, 0) {
        act = match s.lines.side {
            Side::Culture => draw_culture(s),
            Side::NewGroup(of) => draw_new_group(s, of),
            Side::NewLine => draw_line(e, s, None, &wrongs),
            Side::Chosen if s.lines.line.is_some() => draw_line(e, s, s.lines.line, &wrongs),
            Side::Chosen => draw_group(s, &wrongs),
        };
    }
    gui::end_child();
    // (Why it can't be is said below, as of any edit.)
    if let Some(act) = act {
        let _ = s.act(act);
    }
}

type Wrongs = BTreeMap<(usize, Option<usize>), (bool, String)>;

/// The groups by what they are for.
fn draw_groups(s: &mut Shown, wrongs: &Wrongs) {
    let width = gui::content_region_avail().x;
    let half = (width - gui::item_spacing().x) / 2.0;
    let can = s.file.is_ok();
    if styled::wide_button(&format!("{}  Group...", icons::PLUS), half, can, "A new group: for a people, an encampment, a custom battle...")
    {
        (s.lines.side, s.lines.line, s.lines.named) = (Side::NewGroup(Purpose::Settlement), None, GroupForm::default());
    }
    gui::same_line();
    let tip = "All the groups of a culture (or a people) made from another's, with other tile sets: seen first, then added";
    if styled::wide_button(&format!("{}  Culture...", icons::COPY), half, can, tip) {
        (s.lines.side, s.lines.line) = (Side::Culture, None);
    }
    gui::set_next_item_width(width);
    gui::input_text("##upgrades_group_filter", Some(&format!("{}  a group", icons::SEARCH)), &mut s.lines.filter, 128, 0);

    let words = s.lines.filter.to_lowercase();
    let scroll = std::mem::take(&mut s.lines.scroll.0);
    let mut picked = None;
    if gui::begin_child("##upgrades_group_rows", gui::v2(0.0, 0.0), 0, 0) {
        for is in Purpose::ALL {
            let of: Vec<(usize, &Group)> = (s.upgrades.groups.iter().enumerate())
                .filter(|(_, g)| purpose(g, &s.battles.peoples) == is)
                .filter(|(_, g)| {
                    let text = format!("{} {}", g.name, s.group_told(g)).to_lowercase();
                    words.split_whitespace().all(|w| text.contains(w))
                })
                .collect();
            if of.is_empty() {
                continue;
            }
            gui::text_disabled(&format!("{} ({})", is.told().0, of.len()));
            if gui::is_item_hovered() {
                gui::set_tooltip(is.told().1);
            }
            for (i, g) in of {
                let bad = wrongs.range((i, None)..(i + 1, None)).map(|w| w.1).max_by_key(|w| w.0);
                let colour = bad.map_or_else(theme::text, |w| if w.0 { theme::error() } else { theme::warning() });
                let on = s.lines.group.as_ref().is_some_and(|x| x.0 == i);
                gui::push_id_int(i as i32);
                gui::push_style_color(gui::COL_TEXT, theme::v4(colour));
                if gui::selectable(&g.name, on, 0) {
                    picked = Some(i);
                }
                gui::pop_style_color(1);
                if on && scroll {
                    gui::set_scroll_here_y(0.5);
                }
                if gui::is_item_hovered() {
                    let whom = s.group_told(g);
                    let whom = if whom.is_empty() { is.told().1.to_owned() } else { whom };
                    let bad = bad.map_or(String::new(), |w| format!("\n{}", w.1));
                    gui::set_tooltip(&format!("{}\n{whom}\nLine {}, {}{bad}", g.name, g.line, plural(g.upgrades.len(), "line", "lines")));
                }
                gui::pop_id();
            }
            gui::spacing();
        }
    }
    gui::end_child();
    if let Some(i) = picked {
        let name = s.upgrades.groups[i].name.clone();
        s.lines.choose(i, &name, None);
        s.lines.scroll = (false, true);
    }
}

/// The lines of the group chosen.
fn draw_lines(s: &mut Shown, wrongs: &Wrongs) {
    let Some(at) = s.lines.group.as_ref().map(|g| g.0) else {
        gui::text_wrapped("Choose a group to see its lines: what is painted there, and what it becomes.");
        gui::text_wrapped(
            "The game asks for the groups by their names; the first with a line about the tile decides. All of the file is here; the \
             settlements' tiles are easier to change in Settlements.",
        );
        return;
    };
    let g = s.upgrades.groups[at].clone();
    let camp = purpose_of(&g.name, &s.battles.peoples) == Purpose::Encampment;
    let add = format!("{}  Line", icons::PLUS);
    let button = gui::button_width(&add) + gui::frame_height();
    gui::set_next_item_width(gui::content_region_avail().x - button - gui::item_spacing().x);
    let hint = format!("{}  a tile of {}", icons::SEARCH, g.name);
    gui::input_text("##upgrades_line_filter", Some(&hint), &mut s.lines.line_filter, 128, 0);
    gui::same_line();
    let (can, tip) = if camp && !g.upgrades.is_empty() {
        (false, "An encampment has one line, its camp")
    } else {
        (s.file.is_ok(), "A new line, after the one chosen")
    };
    if styled::wide_button(&add, button, can, tip) {
        (s.lines.side, s.lines.form) = (Side::NewLine, None);
    }

    let words = s.lines.line_filter.to_lowercase();
    let rows: Vec<usize> = (0..g.upgrades.len())
        .filter(|&k| {
            let text = format!("{} {}", g.upgrades[k].src, g.upgrades[k].dst).to_lowercase();
            words.split_whitespace().all(|w| text.contains(w))
        })
        .collect();
    if rows.is_empty() {
        gui::text_disabled(if g.upgrades.is_empty() { "No lines: the game finds nothing here." } else { "None." });
        return;
    }

    let scroll = std::mem::take(&mut s.lines.scroll.1);
    let flags = gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V | gui::TABLE_SCROLL_Y | gui::TABLE_RESIZABLE;
    if !gui::begin_table("upgrades_lines_table", 2, flags, gui::v2(0.0, 0.0)) {
        return;
    }
    gui::table_setup_scroll_freeze(0, 1);
    gui::table_setup_column("Painted", gui::COLUMN_WIDTH_STRETCH, 1.0);
    gui::table_setup_column("Becomes", gui::COLUMN_WIDTH_STRETCH, 1.0);
    gui::table_headers_row();
    if scroll {
        let row = s.lines.line.and_then(|l| rows.iter().position(|&k| k == l)).unwrap_or(0);
        gui::set_scroll_y((row as f32 - 6.0).max(0.0) * gui::text_line_height_with_spacing());
    }
    let mut picked = None;
    gui::clipped(rows.len(), |i| {
        let k = rows[i];
        let u = &g.upgrades[k];
        let bad = wrongs.get(&(at, Some(k)));
        let colour = bad.map_or_else(theme::text, |w| if w.0 { theme::error() } else { theme::warning() });
        gui::table_next_row();
        gui::table_next_column();
        gui::push_id_int(k as i32);
        gui::push_style_color(gui::COL_TEXT, theme::v4(colour));
        let text = told_source(&u.src, gui::content_region_avail().x);
        if gui::selectable(&text, s.lines.line == Some(k), gui::SELECTABLE_SPAN_ALL_COLUMNS) {
            picked = Some(k);
        }
        if gui::is_item_hovered() {
            let same = g.upgrades.iter().filter(|x| x.src == u.src).count();
            let same = if same > 1 { format!("\nOne of its {same} targets, by the place of the battle") } else { String::new() };
            let bad = bad.map_or(String::new(), |w| format!("\n{}", w.1));
            let from = if u.src.is_empty() { "the battle's middle" } else { told(&u.src) };
            gui::set_tooltip(&format!("Line {}\n{from}\nbecomes {}{same}{bad}", u.line, told(&u.dst)));
        }
        gui::table_next_column();
        gui::text(&cut(told(&u.dst), gui::content_region_avail().x));
        gui::pop_style_color(1);
        gui::pop_id();
    });
    gui::end_table();
    if picked.is_some() {
        s.lines.choose(at, &g.name, picked);
    }
}

/// Another name for the group chosen, or a copy under it; its place; its colour, for a custom battle's.
fn draw_group(s: &mut Shown, wrongs: &Wrongs) -> Option<Act> {
    let Some(at) = s.lines.group.as_ref().map(|g| g.0) else {
        gui::text_wrapped("Choose a group, or make one.");
        return None;
    };
    let g = s.upgrades.groups[at].clone();
    let is = purpose(&g, &s.battles.peoples);
    gui::text_wrapped(&g.name);
    let whom = s.group_told(&g);
    if !whom.is_empty() {
        gui::text_wrapped(&whom);
    }
    gui::text_disabled(&format!("Line {}, {}", g.line, plural(g.upgrades.len(), "line", "lines")));
    gui::separator();
    gui::text_wrapped(&format!("{}: {}.", is.told().0, is.told().1));
    // (Said above of those never used.)
    if let Some(w) = wrongs.get(&(at, None)).filter(|_| is != Purpose::Unasked) {
        warn(&w.1);
    }
    if s.file.is_err() {
        return None;
    }

    let mut act = None;
    let width = gui::content_region_avail().x;
    if s.lines.named.of != Some(at) {
        s.lines.named = GroupForm { of: Some(at), name: g.name.clone(), colour: colour_of(g.colour.unwrap_or_default()) };
    }
    if is == Purpose::Custom {
        act = draw_colour(s, at, &g);
    }

    gui::separator_text("Name");
    gui::set_next_item_width(width);
    gui::input_text("##upgrades_name", None, &mut s.lines.named.name, 128, 0);
    let name = s.lines.named.name.trim().to_owned();
    let other = !name.is_empty() && name != g.name;
    let asked = g.id.is_some() || purpose_of(&name, &s.battles.peoples) != Purpose::Unasked;
    if other && !asked {
        warn("Nothing in the game asks for a group of this name.");
    }
    let half = (width - gui::item_spacing().x) / 2.0;
    if styled::wide_button(&format!("{}  Rename", icons::PENCIL), half, other, "Gives this group the name above") {
        act = Some(Act::Rename(at, name.clone()));
    }
    gui::same_line();
    // (A custom battle's copy would have its colour.)
    let copies = other && g.id.is_none();
    if styled::wide_button(&format!("{}  Copy as it", icons::COPY), half, copies, "Another group with these lines, under the name above") {
        act = Some(Act::CopyGroup(at, name));
    }

    gui::separator_text("Place");
    for (down, icon, text) in [(false, icons::ARROW_BIG_UP, "Up"), (true, icons::ARROW_BIG_DOWN, "Down")] {
        if down {
            gui::same_line();
        }
        let can = s.upgrades.beside(at, down, &s.battles.peoples).is_some();
        let tip = "Among those for the same: the game doesn't mind, but for a custom battle's, which are numbered by it";
        if styled::wide_button(&format!("{icon}  {text}"), half, can, tip) {
            act = Some(Act::MoveGroup(at, down));
        }
    }
    gui::spacing();
    let tip = "Takes the group out of the file, with its lines (Undo brings it back)";
    if styled::wide_button(&format!("{}  Remove the group", icons::TRASH_2), width, true, tip) {
        act = Some(Act::DropGroup(at));
    }
    act
}

/// How much of the map a custom battle's colour is painted on.
fn draw_painted(s: &Shown, colour: [u8; 3]) {
    match s.cultures.as_ref().map(|c| c.get(&colour).copied().unwrap_or(0)) {
        None => warn("This battle map has no culture map (culture_map.png): the game never asks for it there."),
        Some(0) => warn(
            "This colour is nowhere on the map's culture map. Paint it there: the Cultures chip, on the viewport's left. It is in its list \
             once the file is saved.",
        ),
        Some(n) => gui::text_wrapped(&format!("On {} of the culture map.", plural(n, "cell", "cells"))),
    }
}

fn draw_colour(s: &mut Shown, at: usize, g: &Group) -> Option<Act> {
    gui::separator_text("Its place on the map");
    gui::set_next_item_width(gui::content_region_avail().x);
    gui::color_edit3("##upgrades_colour", &mut s.lines.named.colour, 0);
    let new = bytes_of(s.lines.named.colour);
    draw_painted(s, new);
    gui::text_disabled(&format!("id {} (numbered by its place)", g.id.unwrap_or_default()));
    let tip = "Its battles are those fought where this colour is painted";
    let set = styled::wide_button("Use this colour", gui::content_region_avail().x, g.colour != Some(new), tip);
    set.then_some(Act::Colour(at, new))
}

/// A group more: what for, then which of those not there yet.
fn draw_new_group(s: &mut Shown, of: Purpose) -> Option<Act> {
    let width = gui::content_region_avail().x;
    gui::text("A new group for");
    let labels = Purpose::ALL.map(|p| if p == Purpose::Unasked { "Another name" } else { p.told().0 });
    let mut at = Purpose::ALL.iter().position(|p| *p == of).unwrap_or(0) as i32;
    gui::set_next_item_width(width);
    if gui::combo("##upgrades_new_for", &mut at, &labels) {
        (s.lines.side, s.lines.names) = (Side::NewGroup(Purpose::ALL[at as usize]), String::new());
        return None;
    }
    if of != Purpose::Unasked {
        gui::text_wrapped(&format!("{}.", of.told().1));
    }

    let mut act = None;
    let full = of == Purpose::Custom && s.upgrades.customs().len() >= CUSTOM;
    if full {
        warn(&format!("The file has {CUSTOM}, the most the game tells apart. Rename and change one of those, or remove one first."));
    } else if matches!(of, Purpose::Custom | Purpose::Unasked) {
        gui::separator_text("Name");
        gui::set_next_item_width(width);
        gui::input_text("##upgrades_new_name", None, &mut s.lines.named.name, 128, 0);
        let name = s.lines.named.name.trim().to_owned();
        if of == Purpose::Custom {
            gui::separator_text("Its place on the map");
            gui::set_next_item_width(width);
            gui::color_edit3("##upgrades_new_colour", &mut s.lines.named.colour, 0);
            let colour = bytes_of(s.lines.named.colour);
            draw_painted(s, colour);
            if styled::primary_button("Add the group", width, !name.is_empty(), "An empty group: its lines come next") {
                act = Some(Act::NewCustom(name, colour));
            }
        } else {
            if !name.is_empty() && purpose_of(&name, &s.battles.peoples) == Purpose::Unasked {
                warn("Nothing in the game asks for a group of this name.");
            }
            if styled::primary_button("Add the group", width, !name.is_empty(), "An empty group: its lines come next") {
                act = Some(Act::NewGroup(name));
            }
        }
    } else {
        let names = s.offered(of);
        if names.is_empty() {
            gui::text_disabled("All of them are in the file.");
        } else {
            let items: Vec<String> = names.iter().map(|(n, w)| if w.is_empty() { n.clone() } else { format!("{n}  ({w})") }).collect();
            gui::set_next_item_width(width);
            let tip = "The groups the game asks for that the file doesn't have";
            let picked = pickers::search_combo("##upgrades_new_group", tip, &mut s.lines.names, "Choose a group...", &items);
            if let Some(i) = picked.and_then(|p| items.iter().position(|x| *x == p)) {
                act = Some(Act::NewGroup(names[i].0.clone()));
            }
        }
    }
    gui::spacing();
    if styled::wide_button("Cancel", width, true, "") {
        s.lines.side = Side::Chosen;
    }
    act
}

/// The form of a line (none: a new one), as it is or as it was left.
fn form(s: &mut Shown, group: usize, line: Option<usize>) {
    if s.lines.form.as_ref().is_some_and(|f| (f.group, f.line) == (group, line)) {
        return;
    }
    let g = &s.upgrades.groups[group];
    // (A new one starts from the source of the one chosen: another target for it, or another size.)
    let of = line.and_then(|l| g.upgrades.get(l));
    let (src, dst) = of.map(|u| (told(&u.src).to_owned(), told(&u.dst).to_owned())).unwrap_or_default();
    let set = of.is_some_and(|u| source(&u.src) == Source::Set);
    s.lines.form = Some(Form { group, line, set, src, dst, sources: Picker::default(), targets: Picker::default() });
}

/// The tiles a group's lines can be about: those painted for a settlement and those of the like groups' lines, then the others.
fn sources(s: &Shown, group: usize) -> Vec<String> {
    let peoples = &s.battles.peoples;
    let is = purpose(&s.upgrades.groups[group], peoples);
    let like = s.upgrades.groups.iter().filter(|g| purpose(g, peoples) == is).flat_map(|g| &g.upgrades).map(|u| u.src.as_str());
    let painted = s.table.towns.iter().map(|t| t.painted.as_str()).filter(|_| matches!(is, Purpose::Settlement | Purpose::Level));
    let first: BTreeSet<&str> = like.chain(painted).filter_map(|t| s.upgrades.exact(t)).map(told).collect();
    let rest: Vec<String> = s.upgrades.tiles().into_iter().filter(|t| !first.contains(t.as_str())).collect();
    first.into_iter().map(str::to_owned).chain(rest).collect()
}

/// A line's source and target, to choose; its place.
fn draw_line(e: &mut Editor, s: &mut Shown, line: Option<usize>, wrongs: &Wrongs) -> Option<Act> {
    let Some(at) = s.lines.group.as_ref().map(|g| g.0) else {
        s.lines.side = Side::Chosen;
        return None;
    };
    form(s, at, line);
    let camp = s.upgrades.groups[at].name.starts_with("encampment_");
    let dst = s.lines.form.as_ref().and_then(|f| s.upgrades.exact(&f.dst)).map(str::to_owned);
    if let Some(dst) = dst {
        draw_picture(e, s, &dst);
        gui::separator();
    }

    let g = &s.upgrades.groups[at];
    let was = line.and_then(|l| g.upgrades.get(l)).cloned();
    let (count, name) = (g.upgrades.len(), g.name.clone());
    match &was {
        Some(u) => gui::text_wrapped(&format!("Line {}, group {name}", u.line)),
        None => gui::text_wrapped(&format!("A new line of {name}")),
    }
    if let Some(w) = line.and_then(|l| wrongs.get(&(at, Some(l)))) {
        warn(&w.1);
    }
    if s.file.is_err() {
        return None;
    }

    let width = gui::content_region_avail().x;
    let mut f = s.lines.form.take()?;
    if camp {
        gui::text_wrapped("The camp, put in the middle of the battle:");
    } else {
        let tips = ["One tile, as it is painted", "Every tile of a tile set that the other set has too, by the same name and size"];
        if let Some(i) = styled::segmented_tips("upgrades_source", &["A tile", "A whole set"], &tips, Some(usize::from(f.set)), width)
            && f.set != (i == 1)
        {
            (f.set, f.src, f.dst) = (i == 1, String::new(), String::new());
        }
        let of = format!("{}", f.set);
        if f.sources.of != of {
            f.sources = Picker { tiles: if f.set { s.upgrades.sets() } else { sources(s, at) }, of, filter: String::new() };
        }
        gui::text("Painted");
        gui::set_next_item_width(width);
        let tip = "The tile the map has there. First those of the settlements and of the like groups, then all the others";
        let shown = if f.src.is_empty() { "Choose..." } else { &f.src };
        if let Some(src) =
            pickers::search_combo("##upgrades_src", if f.set { "" } else { tip }, &mut f.sources.filter, shown, &f.sources.tiles)
        {
            // (A target of another size is none.)
            let keeps = !f.set
                && s.upgrades.exact(&src).and_then(|t| s.upgrades.size(t)) == s.upgrades.exact(&f.dst).and_then(|t| s.upgrades.size(t));
            if !keeps {
                f.dst.clear();
            }
            f.src = src;
        }
        gui::text("Becomes");
    }

    let of = format!("{}|{}", f.set, f.src);
    if (camp || !f.src.is_empty()) && f.targets.of != of {
        let exact = |t: &str| s.upgrades.exact(t).unwrap_or(t).to_owned();
        let tiles = match (camp, f.set) {
            (true, _) => s.upgrades.camps(),
            (_, true) => s.upgrades.set_targets(&f.src),
            _ => s.upgrades.fitting(&exact(&f.src), &exact(if f.dst.is_empty() { &f.src } else { &f.dst })),
        };
        f.targets = Picker { tiles, of, filter: String::new() };
    }
    gui::begin_disabled(!camp && f.src.is_empty());
    gui::set_next_item_width(width);
    let tip = if f.set { "The sets with tiles of the same names and sizes" } else { "The tiles of the painted one's size" };
    let shown = if f.dst.is_empty() { "Choose..." } else { &f.dst };
    if let Some(t) = pickers::search_combo("##upgrades_dst", if camp { "" } else { tip }, &mut f.targets.filter, shown, &f.targets.tiles) {
        f.dst = t;
    }
    gui::end_disabled();
    if f.set && !f.src.is_empty() && !f.dst.is_empty() {
        let (has, all) = s.upgrades.counterparts(&f.src, &f.dst);
        gui::text_wrapped(&format!("{has} of the set's {all} tiles have one there; the others stay."));
    }

    let mut act = None;
    let full = (camp || !f.src.is_empty()) && !f.dst.is_empty();
    let half = (width - gui::item_spacing().x) / 2.0;
    if let (Some(l), Some(u)) = (line, &was) {
        let place = At { group: at, upgrade: l };
        let new = f.src != told(&u.src) || f.dst != told(&u.dst);
        if styled::primary_button("Change the line", width, full && new, "Writes what is chosen above") {
            act = Some(Act::Set { at: place, src: f.src.clone(), dst: f.dst.clone() });
        }
        gui::separator();
        for (down, icon, text) in [(false, icons::ARROW_BIG_UP, "Up"), (true, icons::ARROW_BIG_DOWN, "Down")] {
            if down {
                gui::same_line();
            }
            let can = if down { l + 1 < count } else { l > 0 };
            let tip = "Its place in the group: of a tile's targets, the place of the battle takes the first, the second...";
            if styled::wide_button(&format!("{icon}  {text}"), half, can, tip) {
                act = Some(Act::Move(place, down));
            }
        }
        let tip = "A second target for the same tile: the place of the battle tells which";
        let another = styled::wide_button(&format!("{}  Another target", icons::PLUS), width, !camp, tip);
        if styled::wide_button(
            &format!("{}  Remove the line", icons::TRASH_2),
            width,
            true,
            "Takes it out of the file (Undo brings it back)",
        ) {
            act = Some(Act::Drop(place));
        }
        if styled::wide_button("The group", width, true, "Back to the group: its name, its place, its colour") {
            s.lines.line = None;
        }
        if another {
            s.lines.side = Side::NewLine;
            f = Form { line: None, dst: String::new(), ..f };
        }
    } else {
        if styled::primary_button("Add the line", width, full, "Writes what is chosen above, after the line chosen in the list") {
            act = Some(Act::Add { group: at, after: s.lines.line, src: f.src.clone(), dst: f.dst.clone() });
        }
        if styled::wide_button("Cancel", width, true, "") {
            s.lines.side = Side::Chosen;
        }
    }
    s.lines.form = Some(f);
    act
}

/// The culture to copy, the one that gets it, and which tile set takes the place of which.
fn draw_culture(s: &mut Shown) -> Option<Act> {
    let width = gui::content_region_avail().x;
    let whom = s.whom_list();
    let label = |k: &str| whom.iter().find(|w| w.0 == k).map_or("Choose...", |w| w.1.as_str());
    let mut changed = false;
    for to in [false, true] {
        let items: Vec<&str> = whom.iter().filter(|w| to || !s.upgrades.groups_for(&w.0).is_empty()).map(|w| w.1.as_str()).collect();
        let c = &mut s.lines.culture;
        let id = if to { "to" } else { "from" };
        gui::text(if to { "Its groups made for" } else { "All the groups of" });
        gui::set_next_item_width(width);
        let tip = if to { "A culture, or one people. What it has already stays" } else { "Its levels' groups and its encampment" };
        let value = if to { c.to.clone() } else { c.from.clone() };
        let filter = c.filters.entry(id.to_owned()).or_default();
        if let Some(p) = pickers::search_combo(&format!("##upgrades_{id}"), tip, filter, label(&value), &items)
            && let Some(w) = whom.iter().find(|w| w.1 == p)
        {
            if to {
                c.to = w.0.clone();
            } else {
                (c.from, c.swaps) = (w.0.clone(), Swaps::default());
            }
            changed = true;
        }
    }

    let (from, to) = (s.lines.culture.from.clone(), s.lines.culture.to.clone());
    if !from.is_empty() {
        gui::separator_text("Tile sets");
        let folders = s.upgrades.folders();
        for set in s.upgrades.folders_for(&from) {
            let c = &mut s.lines.culture;
            let now = c.swaps.sets.get(&set).cloned();
            gui::text_disabled(&set);
            gui::set_next_item_width(width);
            let tip = "The set that takes its place: a layout becomes the one of the same letter there. A town with a name stays";
            let filter = c.filters.entry(format!("set {set}")).or_default();
            let shown = now.as_deref().unwrap_or("stays the same");
            if let Some(p) = pickers::search_combo(&format!("##upgrades_set_{set}"), tip, filter, shown, &folders) {
                if p == set {
                    c.swaps.sets.remove(&set);
                } else {
                    c.swaps.sets.insert(set, p);
                }
                changed = true;
            }
        }
    }
    if changed {
        s.lines.culture.made = None;
    }

    let mut act = None;
    gui::separator();
    if from.is_empty() || to.is_empty() {
        gui::text_wrapped("Choose both to see every line it would get.");
    } else if from == to {
        gui::text_wrapped("They are the same.");
    } else {
        let made = s.made();
        let (ready, all, kept) = (made.ready(), made.lines.len(), made.kept);
        gui::text_wrapped(&format!("{ready} of {} have a target.", plural(all, "line", "lines")));
        if kept > 0 {
            gui::text_wrapped(&format!("{} left out: it has its own about the same tiles.", plural(kept, "line", "lines")));
        }
        let tip = "Adds those with a target; the others are left out. Nothing is saved yet: Undo takes them back";
        if styled::primary_button(&format!("Add {}", plural(ready, "line", "lines")), width, ready > 0, tip) {
            act = s.lines.culture.made.clone().map(Act::Culture);
        }
    }
    if styled::wide_button("Cancel", width, true, "") {
        s.lines.side = Side::Chosen;
    }
    act
}

/// The layouts a culture copied leads to, to choose, and every line it gets.
fn draw_copied(s: &mut Shown) {
    let c = &s.lines.culture;
    if c.from.is_empty() || c.to.is_empty() || c.from == c.to {
        gui::text_wrapped(
            "A culture's groups made from another's: choose which on the right. Every line is listed here before any is added.",
        );
        return;
    }

    let made = s.made().clone();
    let name = |l: &str| told(l).to_owned();
    let flags = gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V | gui::TABLE_SCROLL_Y | gui::TABLE_RESIZABLE;
    let open = made.layouts.iter().filter(|l| l.1.is_none()).count();
    gui::text(&format!("{}, {open} to be chosen", plural(made.layouts.len(), "layout", "layouts")));
    let mut chosen = None;
    if gui::begin_table("upgrades_layouts_table", 3, flags, gui::v2(0.0, gui::content_region_avail().y * 0.45)) {
        gui::table_setup_scroll_freeze(0, 1);
        for (title, weight) in [("Theirs", 1.0), ("Becomes", 1.2), ("Lines", 0.2)] {
            gui::table_setup_column(title, gui::COLUMN_WIDTH_STRETCH, weight);
        }
        gui::table_headers_row();
        for (i, (layout, to, n)) in made.layouts.iter().enumerate() {
            gui::table_next_row();
            gui::table_next_column();
            gui::push_id_int(i as i32);
            gui::align_text_to_frame_padding();
            gui::text(&cut(told(layout), gui::content_region_avail().x));
            if gui::is_item_hovered() {
                gui::set_tooltip(told(layout));
            }
            gui::table_next_column();
            let c = &mut s.lines.culture;
            let items = c.layouts.entry(layout.clone()).or_insert_with(|| s.upgrades.layouts_like(layout));
            let filter = c.filters.entry(layout.clone()).or_default();
            gui::set_next_item_width(-1.0);
            let shown = to.as_deref().map_or("to be chosen".to_owned(), name);
            let colour = if to.is_some() { theme::text() } else { theme::warning() };
            gui::push_style_color(gui::COL_TEXT, theme::v4(colour));
            let picked = pickers::search_combo("##upgrades_becomes", "The layouts of its size", filter, &shown, items);
            gui::pop_style_color(1);
            if let Some(p) = picked {
                chosen = Some((layout.clone(), s.upgrades.whole_layout(&p)));
            }
            gui::table_next_column();
            gui::text_disabled(&n.to_string());
            gui::pop_id();
        }
        gui::end_table();
    }

    gui::text(&plural(made.lines.len(), "line", "lines"));
    if gui::begin_table("upgrades_copied_table", 3, flags, gui::v2(0.0, 0.0)) {
        gui::table_setup_scroll_freeze(0, 1);
        for title in ["Group", "Painted", "Becomes"] {
            gui::table_setup_column(title, gui::COLUMN_WIDTH_STRETCH, 1.0);
        }
        gui::table_headers_row();
        gui::clipped(made.lines.len(), |i| {
            let l = &made.lines[i];
            gui::table_next_row();
            gui::table_next_column();
            gui::text(&l.group);
            gui::table_next_column();
            gui::text(&told_source(&l.src, gui::content_region_avail().x));
            gui::table_next_column();
            match &l.dst {
                Some(d) => gui::text(&cut(told(d), gui::content_region_avail().x)),
                None => gui::text_colored(theme::warning(), "left out: no tile"),
            }
            if gui::is_item_hovered() {
                let to = l.dst.as_deref().map_or("none of that size, or no layout chosen", told);
                gui::set_tooltip(&format!("{}\nbecomes {to}\ntheirs: {}", told(&l.src), told(&l.of)));
            }
        });
        gui::end_table();
    }
    if let Some((layout, to)) = chosen {
        s.lines.culture.swaps.layouts.insert(layout, to);
        s.lines.culture.made = None;
    }
}

pub(super) const USAGE: &str = "usage: terrain_upgrades groups | group <name> [add | drop | up | down | rename <name> | copy <name> | colour \
     <r> <g> <b>] | custom <name> <r> <g> <b> | offered <settlement|level|encampment|farm|road|naval> | line <group> [add <src|-> <dst> | \
     <n> drop | <n> up | <n> down | <n> set <src|-> <dst>] | culture <from> <to> [<set or layout>=<another>]... [add]";

/// The view's commands of the script (`terrain_upgrades`); none: not one of these.
pub(super) fn command(s: &mut Shown, words: &[&str]) -> Option<Result<String, String>> {
    matches!(words.first(), Some(&("groups" | "group" | "custom" | "offered" | "line" | "culture"))).then(|| run(s, words))
}

fn run(s: &mut Shown, words: &[&str]) -> Result<String, String> {
    let bad = || USAGE.to_owned();
    let colour = |of: [&str; 3]| -> Result<[u8; 3], String> {
        let of: Vec<u8> = of.iter().filter_map(|v| v.parse().ok()).collect();
        of.try_into().map_err(|_| bad())
    };
    let blank = |t: &str| if t == "-" { String::new() } else { t.to_owned() };
    match *words {
        ["groups"] => {
            let of = s.upgrades.groups.iter().map(|g| {
                let is = purpose(g, &s.battles.peoples).told().0;
                format!("line {}: {} [{is}; {}] {}", g.line, g.name, s.group_told(g), plural(g.upgrades.len(), "line", "lines"))
            });
            Ok(of.collect::<Vec<_>>().join("\n"))
        }
        ["group", name, "add"] => s.act(Act::NewGroup(name.to_owned())),
        ["custom", name, r, g, b] => s.act(Act::NewCustom(name.to_owned(), colour([r, g, b])?)),
        ["group", name, ref rest @ ..] => {
            let g = s.group_named(name)?;
            match *rest {
                [] => {
                    s.go_to(g, None);
                    Ok(format!("group {name}"))
                }
                ["drop"] => s.act(Act::DropGroup(g)),
                ["up"] => s.act(Act::MoveGroup(g, false)),
                ["down"] => s.act(Act::MoveGroup(g, true)),
                ["rename", to] => s.act(Act::Rename(g, to.to_owned())),
                ["copy", to] => s.act(Act::CopyGroup(g, to.to_owned())),
                ["colour", r, gr, b] => s.act(Act::Colour(g, colour([r, gr, b])?)),
                _ => Err(bad()),
            }
        }
        ["offered", of] => {
            let is = match of {
                "settlement" => Purpose::Settlement,
                "level" => Purpose::Level,
                "encampment" => Purpose::Encampment,
                "farm" => Purpose::Farm,
                "road" => Purpose::Road,
                "naval" => Purpose::Naval,
                _ => return Err(bad()),
            };
            let of: Vec<String> = s.offered(is).into_iter().map(|(n, w)| format!("{n} ({w})")).collect();
            s.lines.side = Side::NewGroup(is);
            Ok(if of.is_empty() { "all are in the file".to_owned() } else { of.join("\n") })
        }
        ["line", name] => {
            let g = &s.upgrades.groups[s.group_named(name)?];
            let of = g.upgrades.iter().enumerate();
            let of = of.map(|(k, u)| format!("{}: {} -> {}", k + 1, if u.src.is_empty() { "-" } else { told(&u.src) }, told(&u.dst)));
            Ok(of.collect::<Vec<_>>().join("\n"))
        }
        ["line", name, "add", src, dst] => {
            let group = s.group_named(name)?;
            s.act(Act::Add { group, after: None, src: blank(src), dst: dst.to_owned() })
        }
        ["line", name, n, ref rest @ ..] => {
            let group = s.group_named(name)?;
            let count = s.upgrades.groups[group].upgrades.len();
            let upgrade = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|&k| k < count).ok_or("no such line")?;
            let at = At { group, upgrade };
            match *rest {
                [] => {
                    s.go_to(group, Some(upgrade));
                    Ok(format!("line {}", s.upgrades.groups[group].upgrades[upgrade].line))
                }
                ["drop"] => s.act(Act::Drop(at)),
                ["up"] => s.act(Act::Move(at, false)),
                ["down"] => s.act(Act::Move(at, true)),
                ["set", src, dst] => s.act(Act::Set { at, src: blank(src), dst: dst.to_owned() }),
                _ => Err(bad()),
            }
        }
        ["culture", from, to, ref rest @ ..] => {
            for who in [from, to] {
                s.who(who).ok_or_else(|| format!("{who}: no such culture or people"))?;
            }
            let mut swaps = Swaps::default();
            for swap in rest.iter().filter(|r| **r != "add") {
                let (of, by) = swap.split_once('=').ok_or_else(bad)?;
                if of.contains('\\') {
                    swaps.layouts.insert(s.upgrades.whole_layout(of), s.upgrades.whole_layout(by));
                } else {
                    swaps.sets.insert(of.to_owned(), by.to_owned());
                }
            }
            s.lines.culture = Culture { from: from.to_owned(), to: to.to_owned(), swaps, ..Culture::default() };
            (s.lines.side, s.lines.line, s.view) = (Side::Culture, None, View::Lines);
            let made = s.made().clone();
            let of = made.layouts.iter().map(|(l, by, n)| format!("{} -> {} ({n})", told(l), by.as_deref().map_or("?", told)));
            let said = format!("{} of {} lines ready, {} kept", made.ready(), made.lines.len(), made.kept);
            if rest.contains(&"add") {
                return s.act(Act::Culture(made)).map(|done| format!("{said}. {done}"));
            }
            Ok(std::iter::once(said).chain(of).collect::<Vec<_>>().join("\n"))
        }
        _ => Err(bad()),
    }
}
