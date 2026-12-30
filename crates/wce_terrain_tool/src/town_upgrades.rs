//! The window of the battle `tile_upgrades.xml` (`wce_terrain_io::attila::town_upgrades`): which tile each settlement of the campaign is
//! fought on, by who built it and its main building's level, with the line of the file that says so; the tiles they are all fought on;
//! and what is wrong with the file. Only shown: nothing is written.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled, theme};
use wce_game_lists::tile_upgrades::FILE;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::town_upgrades::{Doubt, Kind, Outcome, Problem, Table, Upgrades, group_level, split, told};

use super::TerrainTool;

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
}

/// A case: the settlement and the owner (their places in the table), the main building's level.
type Case = (usize, usize, u32);

/// A tile, and the cases fought on it.
type TileCases = (String, Vec<Case>);

struct Shown {
    upgrades: Upgrades,
    table: Table,
    problems: Vec<Problem>,

    /// Whose the file is, and where.
    whose: &'static str,
    path: String,

    /// By owner, by settlement.
    doubts: Vec<Vec<Vec<Doubt>>>,

    /// The peoples without a settlement at the start too, and the tiles of those shown.
    all: bool,
    tiles: Vec<TileCases>,
    view: View,
    owner: usize,
    filter: String,

    /// Only the settlements with this doubt; the first choice is all of them, the second any doubt.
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

impl Shown {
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

/// The file the project's battles go by: the projects' own, else the packs', else a kit's; whose it is and where.
fn read_file(e: &Editor) -> Result<(Vec<u8>, &'static str, String), String> {
    let of = |p: PathBuf, whose| std::fs::read(&p).ok().map(|b| (b, whose, p.display().to_string()));
    let own = || of(e.settings_ref().kit_projects_dir().join("raw_data").join(FILE), "The project's own file");
    let packs = || {
        let files = e.files()?;
        let source = files.source(FILE).map(|s| s.1).unwrap_or_default();
        Some((files.read(FILE).ok()?, "The packs' file", source))
    };
    let kits = || e.settings_ref().assembly_kit_raw_dirs().iter().find_map(|r| of(r.join(FILE), "The Assembly Kit's file"));
    own().or_else(packs).or_else(kits).ok_or_else(|| format!("no project, pack or kit has {FILE}"))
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

        let doubts = (0..table.peoples.len()).map(|o| table.towns.iter().map(|t| t.doubts(o)).collect()).collect();
        let mut out = Shown {
            problems: upgrades.problems(&battles),
            upgrades,
            table,
            whose,
            path,
            doubts,
            all: false,
            tiles: vec![],
            view: View::default(),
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
        self.upgrades = UpgradesWindow { shown: Some(shown), opens: true };
        Ok(said)
    }

    /// The Settlements section's button to the window.
    pub(super) fn draw_upgrades_button(&mut self, e: &mut Editor) {
        let tip = "Which tile each settlement is fought on, by who built it and its level (tile_upgrades.xml), and what is wrong with the \
                   file";
        if styled::wide_button("Battle tiles by owner and level...", gui::content_region_avail().x, true, tip) {
            let said = self.open_upgrades(e);
            if said.is_err() {
                crate::armies::Armies::say(e, said);
            }
        }
    }

    pub(super) fn draw_upgrades_window(&mut self, e: &mut Editor) {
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
        let mut go = None;
        let height = -(gui::frame_height_with_spacing() + gui::item_spacing().y * 2.0);
        if s.view == View::Problems {
            if gui::begin_child("##upgrades_problems", gui::v2(0.0, height), gui::CHILD_BORDERS, 0) {
                draw_problems(s);
            }
            gui::end_child();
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
            } else if gui::begin_child("##upgrades_tiles", gui::v2(middle, height), 0, 0) {
                draw_tiles(s);
            }
            gui::end_child();
            gui::same_line();
            if gui::begin_child("##upgrades_detail", gui::v2(0.0, height), gui::CHILD_BORDERS, 0) {
                go = draw_detail(e, s);
            }
            gui::end_child();
        }

        gui::separator();
        gui::align_text_to_frame_padding();
        gui::text_disabled("Only shown: the file isn't changed here.");
        gui::same_line_at(gui::window_width() - gui::button_width("Close") - gui::style_frame_padding().x * 2.0);
        let escape = gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active();
        if styled::wide_button("Close", 0.0, true, "Closes the window") || escape || !open || go.is_some() {
            if let Some((key, _)) = s.picture.take() {
                e.images.forget(&key);
            }
            self.upgrades.shown = None;
            gui::close_current_popup();
        }

        gui::end_popup();
        if let Some(rect) = go {
            self.look_at_cells(e, rect.map(i64::from));
        }
    }

    /// The window from a script.
    pub(crate) fn upgrades_command(&mut self, e: &mut Editor, a: &[String]) -> Result<String, String> {
        const USAGE: &str =
            "usage: terrain_upgrades [show [all] | window [settlements|tiles|problems] | town <region> [<subculture>] | problems | close]";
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
            ["problems"] => Ok(s.problems.iter().map(|p| format!("line {}: {}", p.line, p.text)).collect::<Vec<_>>().join("\n")),
            _ => Err(USAGE.to_owned()),
        }
    }
}

fn draw_top(s: &mut Shown) {
    gui::text(&format!("{}.", s.whose));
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
        }
    }
}

fn draw_towns(s: &mut Shown) {
    let mut options = vec!["All settlements".to_owned(), "All to look at".to_owned()];
    options.extend(Doubt::ALL.map(|d| {
        let n = s.doubts[s.owner].iter().filter(|x| x.contains(&d)).count();
        format!("{} ({n})", d.told().0)
    }));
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
                n => doubts.contains(&Doubt::ALL[n as usize - 2]),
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
            let colour = match (odd, same) {
                (true, _) => theme::warning(),
                (_, true) => theme::dim(),
                _ => theme::text(),
            };
            gui::push_id_int(l as i32);
            gui::push_style_color(gui::COL_TEXT, theme::v4(colour));
            if gui::selectable(&fitted(cell.tile(), gui::content_region_avail().x), s.case == Some(case), 0) {
                picked = Some(case);
            }

            gui::pop_style_color(1);
            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("{}\n{}", told(cell.tile()), s.why(case).join("\n")));
            }
            gui::pop_id();
        }

        gui::pop_id();
    });
    gui::end_table();
    if picked.is_some() {
        s.case = picked;
    }
}

fn draw_tiles(s: &mut Shown) {
    gui::set_next_item_width(-1.0);
    gui::input_text("##upgrades_tiles_filter", Some(&format!("{}  a tile", icons::SEARCH)), &mut s.filter, 128, 0);
    let words = s.filter.to_lowercase();
    let rows: Vec<&TileCases> = s.tiles.iter().filter(|t| words.split_whitespace().all(|w| t.0.contains(w))).collect();
    let mut picked = None;
    if gui::begin_child("##upgrades_tile_rows", gui::v2(0.0, 0.0), gui::CHILD_BORDERS, 0) {
        gui::clipped(rows.len(), |i| {
            let (tile, cases) = rows[i];
            if gui::selectable(told(tile), s.tile.as_ref() == Some(tile), 0) {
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

/// The case or the tile chosen; where to go.
fn draw_detail(e: &mut Editor, s: &mut Shown) -> Option<[i32; 4]> {
    if s.view == View::Tiles {
        let Some(tile) = s.tile.clone() else {
            gui::text_wrapped("Choose a tile to see it, and who is fought on it.");
            return None;
        };
        draw_picture(e, s, &tile);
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
                    s.case = Some((*t, *o, levels[0].parse().unwrap_or(1)));
                    (s.view, s.owner, s.only) = (View::Settlements, *o, 0);
                    s.filter = s.name(*t).to_owned();
                }
            });
        }

        gui::end_child();
        return None;
    }

    let Some((case, o)) = s.case.and_then(|c| Some((c, s.outcome(c)?.clone()))) else {
        gui::text_wrapped("Choose a settlement's tile at a level to see it, and the line of the file that says so.");
        return None;
    };
    draw_picture(e, s, o.tile());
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

    let go = styled::wide_button(
        &format!("{}  Go there", icons::MAP_PIN),
        gui::content_region_avail().x,
        true,
        "Closes the window, and the camera goes to the settlement",
    );
    go.then_some(town.rect)
}

fn draw_problems(s: &mut Shown) {
    for kind in Kind::ALL {
        let of: Vec<&Problem> = s.problems.iter().filter(|p| p.kind == kind).collect();
        if of.is_empty() {
            continue;
        }

        let colour = if kind.is_error() { theme::error() } else { theme::warning() };
        gui::text_colored(colour, &format!("{} ({})", kind.told(), of.len()));
        for p in of {
            let more = if p.lines > 1 { format!(" ({} lines)", p.lines) } else { String::new() };
            gui::text_wrapped(&format!("Line {}{more}: {}", p.line, p.text));
        }
        gui::spacing();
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
