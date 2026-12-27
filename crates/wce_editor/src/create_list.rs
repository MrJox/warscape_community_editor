//! The Create panel's list and its Space popup, shared by the tools: everything a tool can make, searched by words, in the categories of a
//! rail and their folders, as a list or a grid of pictures, with the favourites and the recent ones first. A tool gives its entries
//! ([`Item`]) and starts what comes back ([`Asked`]); what it makes and how is its own.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::images::ImageRef;
use crate::{gui, icons, styled, theme};

/// An entry of the list.
pub trait Item {
    /// Its place in the rail.
    fn category(&self) -> usize;
    fn label(&self) -> &str;

    /// What the favourites and the recent ones know it by.
    fn id(&self) -> String;
    fn icon(&self) -> &'static str;

    /// Its folder in the category (`/` separated; empty: none). The entries come in [`folder_order`].
    fn folder(&self) -> &str;

    /// Lower case words searched.
    fn search(&self) -> &str;

    /// It stands out among the others (its name in the success colour).
    fn marked(&self) -> bool {
        false
    }

    /// Whether there is something to picture.
    fn pictured(&self) -> bool;
}

/// A category of the rail.
#[derive(Clone, Copy)]
pub struct Category {
    pub name: &'static str,
    pub icon: &'static str,

    /// Said when it has none, and the tooltip of that (none: it is left out).
    pub empty: Option<(&'static str, &'static str)>,
}

/// The entries' ids starred, and the ones last made.
#[derive(Clone, Copy)]
pub struct Marks<'a> {
    pub favourites: &'a [String],
    pub recent: &'a [String],
}

/// The pictures being made, for the row over the list.
#[derive(Clone, Copy)]
pub struct Making {
    pub made: usize,
    pub asked: usize,
}

/// What is being placed or drawn, for the footer.
pub struct Footer {
    pub label: String,
    pub drawing: bool,
    pub hint: String,
}

/// What was asked of the list.
#[derive(Default)]
pub struct Asked {
    /// An entry to make, and whether it was taken with Enter in the search.
    pub start: Option<usize>,
    pub entered: bool,

    /// One to star or unstar, and the one under the mouse.
    pub star: Option<usize>,
    pub hovered: Option<usize>,

    /// The cells in view, whose pictures are wanted.
    pub seen: Vec<usize>,

    /// The list became a grid, or a list again.
    pub grid: Option<bool>,

    /// Every entry of these to be pictured; that to stop.
    pub picture: Vec<usize>,
    pub cancel: bool,

    /// Placing or drawing to stop.
    pub stop: bool,
}

/// The side of a picture in the grid view (pixels; the thumbnails are 128).
const GRID_PICTURE: f32 = 96.0;

const RAIL_WIDTH: f32 = 40.0;

/// A colour of the style, as the draw list takes it.
pub fn style_u32(idx: i32) -> u32 {
    let c = gui::style_color(idx);
    theme::u32([c.x, c.y, c.z, c.w])
}

/// The order of an entry in its category: its folder's parts, each before the entries (folders first), then the entry.
pub fn folder_order(folder: &str) -> Vec<(u8, String)> {
    folder.split('/').filter(|p| !p.is_empty()).map(|p| (0, p.to_lowercase())).chain([(1, String::new())]).collect()
}

/// The rows of a category shown by folder: each run of rows in the same folder, and how many rows each folder holds (its sub-folders' too).
#[derive(Clone, Debug, Default)]
pub struct FolderRows {
    runs: Vec<(String, Vec<usize>)>,
    counts: std::collections::HashMap<String, usize>,
}

impl FolderRows {
    /// The rows (an index and its folder each, in `folder_order`), by folder.
    pub fn of<'a>(rows: impl IntoIterator<Item = (usize, &'a str)>) -> Self {
        let mut f = Self::default();
        for (i, folder) in rows {
            match f.runs.last_mut() {
                Some((last, run)) if last == folder => run.push(i),
                _ => f.runs.push((folder.to_owned(), vec![i])),
            }

            let parts = folder.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>();
            for n in 1..=parts.len() {
                *f.counts.entry(parts[..n].join("/")).or_default() += 1;
            }
        }

        f
    }
}

/// Rows in their folders: a tree node per folder (`id`: what their ids start with; open while a filter is typed), `rows` drawing each run of
/// rows.
pub fn folder_tree(id: &str, folders: &FolderRows, filtering: bool, mut rows: impl FnMut(&[usize])) {
    // The folders open now (their nodes pushed), and the folder whose node is closed (what is below it is not drawn).
    let mut open: Vec<&str> = vec![];
    let mut closed: Option<Vec<&str>> = None;
    for (folder, run) in &folders.runs {
        let parts = folder.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>();
        if let Some(shut) = &closed {
            if parts.starts_with(shut) {
                continue;
            }

            closed = None;
        }

        let common = open.iter().zip(&parts).take_while(|(a, b)| a == b).count();
        while open.len() > common {
            gui::tree_pop();
            open.pop();
        }

        while open.len() < parts.len() {
            let path = parts[..=open.len()].join("/");
            if filtering {
                gui::set_next_item_open(true, gui::COND_ALWAYS);
            }

            let count = folders.counts.get(&path).copied().unwrap_or_default();
            let label = format!("{}  {} ({count})", icons::FOLDER, parts[open.len()]);
            if !gui::tree_node_ex_id(&format!("{id}/{path}"), gui::TREE_SPAN_AVAIL_WIDTH, &label) {
                closed = Some(parts[..=open.len()].to_vec());
                break;
            }

            open.push(parts[open.len()]);
        }

        if closed.is_none() {
            rows(run);
        }
    }

    for _ in open {
        gui::tree_pop();
    }
}

/// What the panel keeps between frames.
#[derive(Default)]
pub struct CreateList {
    pub filter: String,

    /// The category listed (none: only the favourites and the recent ones).
    pub category: Option<usize>,
    pub grid: bool,

    /// The pictures of the grid's cells, by the entries' ids.
    pub pictures: HashMap<String, ImageRef>,

    /// The search (the panel's, the popup's) gets the keyboard back on the next frame.
    pub refocus: bool,
    pub quick_refocus: bool,

    /// The entries let through, by category, their folders, and what they were found for.
    shown: Vec<Vec<usize>>,
    folders: Vec<FolderRows>,
    shown_for: Option<(String, u64)>,

    /// The entries' indices by their ids, made with them (a favourite looked for through all of them, each id formatted again, cost 15 ms
    /// a frame with a mod's thousands of buildings).
    ids: HashMap<String, usize>,
    ids_for: Option<u64>,
    seen: RefCell<Vec<usize>>,

    /// The popup: its search, whether it opens on the next frame, its highlighted row (Up / Down move it while typing; Enter takes it).
    quick_filter: String,
    quick_open: bool,
    quick_row: usize,
}

fn words(filter: &str) -> Vec<String> {
    filter.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

fn passes(e: &impl Item, words: &[String]) -> bool {
    words.iter().all(|w| e.search().contains(w))
}

type Hits = (bool, bool, bool);

impl CreateList {
    /// The entry of an id (`version` moves with the entries).
    pub fn find<T: Item>(&mut self, entries: &[T], version: u64, id: &str) -> Option<usize> {
        self.index(entries, version);
        self.ids.get(id).copied()
    }

    fn index<T: Item>(&mut self, entries: &[T], version: u64) {
        if self.ids_for != Some(version) {
            self.ids = entries.iter().enumerate().map(|(i, en)| (en.id(), i)).collect();
            self.ids_for = Some(version);
        }
    }

    /// The rows of the entries that pass the filter, per category (made again when the filter or the entries change).
    fn filter_entries<T: Item>(&mut self, entries: &[T], version: u64, categories: usize) {
        if self.shown_for.as_ref().is_some_and(|(f, v)| *f == self.filter && *v == version) {
            return;
        }
        let words = words(&self.filter);
        self.shown = vec![vec![]; categories];
        for (i, en) in entries.iter().enumerate().filter(|(_, en)| passes(*en, &words)) {
            self.shown[en.category()].push(i);
        }
        self.folders = self.shown.iter().map(|rows| FolderRows::of(rows.iter().map(|&i| (i, entries[i].folder())))).collect();
        self.shown_for = Some((self.filter.clone(), version));
    }

    /// A cell of the grid: the entry's picture (its icon until there is one) over its name, lit while it is made, starred in a corner. A right
    /// click stars or unstars it. Returns (clicked, star clicked, hovered).
    fn cell(&self, i: usize, en: &impl Item, on: bool, favourite: bool, uid: &str) -> Hits {
        let (side, line) = (GRID_PICTURE, gui::text_line_height_with_spacing());
        let at = gui::cursor_screen_pos();
        let clicked = gui::selectable_sized(&format!("##cell{uid}"), on, 0, gui::v2(side, side + line));

        let hovered = gui::is_item_hovered();
        let star = hovered && gui::is_item_clicked_with(1);
        self.seen.borrow_mut().push(i);
        let dl = gui::window_draw_list();
        let (pmin, pmax) = (gui::v2(at.x + 2.0, at.y + 2.0), gui::v2(at.x + side - 2.0, at.y + side - 2.0));
        match self.pictures.get(&en.id()) {
            Some(img) => dl.image(img.id, pmin, pmax, gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), 0xFFFF_FFFF),
            // No model to picture (a line, a polygon, a marker): its icon over its name, wrapped in the picture.
            None if !en.pictured() => {
                dl.rect_filled(pmin, pmax, style_u32(gui::COL_FRAME_BG), 4.0);
                let lines = wrap_name(en.label(), side - 12.0, 4);
                let (icon, lh) = (gui::calc_text_size(en.icon()), gui::text_line_height());
                let block = icon.y + 4.0 + lh * lines.len() as f32;
                let mut y = at.y + (side - block) * 0.5;
                dl.text(gui::v2(at.x + (side - icon.x) * 0.5, y), style_u32(gui::COL_TEXT_DISABLED), en.icon());
                y += icon.y + 4.0;
                for l in &lines {
                    let w = gui::calc_text_size(l).x;
                    dl.text(gui::v2(at.x + (side - w) * 0.5, y), style_u32(gui::COL_TEXT), l);
                    y += lh;
                }
            }

            None => {
                dl.rect_filled(pmin, pmax, style_u32(gui::COL_FRAME_BG), 4.0);
                let size = gui::calc_text_size(en.icon());
                dl.text(gui::v2(at.x + (side - size.x) * 0.5, at.y + (side - size.y) * 0.5), style_u32(gui::COL_TEXT_DISABLED), en.icon());
            }
        }

        // The name, cut to the cell.
        let mut name = en.label().to_owned();
        while name.chars().count() > 3 && gui::calc_text_size(&name).x > side - 4.0 {
            name.pop();
            name.pop();
            name.push('…');
        }

        let colour = if en.marked() { theme::palette().success } else { theme::text() };
        dl.text(gui::v2(at.x + 2.0, at.y + side), theme::u32(colour), &name);
        if favourite {
            let h = theme::palette().highlight;
            // On a dark disc: over the pictures' pale skies it did not show.
            let size = gui::calc_text_size(icons::STAR);
            let c = gui::v2(at.x + side - 4.0 - size.x * 0.5, at.y + 4.0 + size.y * 0.5);
            let disc = theme::pill_background();
            dl.circle_filled(c, size.x.max(size.y) * 0.5 + 3.0, theme::u32([disc[0], disc[1], disc[2], 0.85]));
            dl.text(gui::v2(c.x - size.x * 0.5, c.y - size.y * 0.5), theme::u32(h), icons::STAR);
        }

        (clicked, star, hovered)
    }

    /// Rows as cells, as many to a line as the panel fits.
    fn cells<T: Item>(&self, rows: &[usize], entries: &[T], lit: &Lit, uid: &str, mut take: impl FnMut(usize, Hits)) {
        let spacing = gui::item_spacing().x;
        let across = (((gui::content_region_avail().x + spacing) / (GRID_PICTURE + spacing)) as usize).max(1);
        let lines = rows.len().div_ceil(across);
        gui::clipped(lines, |l| {
            for (k, &i) in rows[l * across..((l + 1) * across).min(rows.len())].iter().enumerate() {
                if k > 0 {
                    gui::same_line();
                }

                let en = &entries[i];
                take(i, self.cell(i, en, lit.making(en), lit.starred(en), &format!("{uid}{i}")));
            }
        });
    }

    /// A row of the list: the entry, lit while it is made, its star at the right. Returns (clicked, star clicked, hovered).
    fn row(en: &impl Item, on: bool, favourite: bool, uid: &str) -> Hits {
        let width = (gui::content_region_avail().x - gui::frame_height_with_spacing()).max(10.0);
        if en.marked() {
            let c = theme::palette().success;
            gui::push_style_color(gui::COL_TEXT, gui::v4(c[0], c[1], c[2], c[3]));
        }

        let clicked = gui::selectable_sized(&format!("{}  {}##{uid}", en.icon(), en.label()), on, 0, gui::v2(width, 0.0));
        if en.marked() {
            gui::pop_style_color(1);
        }

        let hovered = gui::is_item_hovered();
        gui::same_line();
        gui::push_style_color(gui::COL_BUTTON, gui::v4(0.0, 0.0, 0.0, 0.0));
        let colour = if favourite {
            let h = theme::palette().highlight;
            gui::v4(h[0], h[1], h[2], h[3])
        } else {
            gui::style_color(gui::COL_TEXT_DISABLED)
        };
        gui::push_style_color(gui::COL_TEXT, colour);
        let star = gui::small_button(&format!("{}##star{uid}", icons::STAR));
        if gui::is_item_hovered() {
            gui::set_tooltip(if favourite { "Takes it out of the favourites." } else { "Adds it to the favourites." });
        }

        gui::pop_style_color(2);
        (clicked, star, hovered)
    }

    /// The rail: an icon per type of item (its name and count in the tooltip). One chooses what the list shows, again goes back to none.
    fn rail(&mut self, categories: &[Category], filtering: bool) {
        for (c, category) in categories.iter().enumerate() {
            let title = category.name;
            let on = self.category == Some(c);
            let found = self.shown.get(c).map_or(0, Vec::len);
            let dim = filtering && found == 0 && !on;
            if dim {
                gui::push_style_color(gui::COL_TEXT, gui::style_color(gui::COL_TEXT_DISABLED));
            }

            if on {
                gui::push_style_color(gui::COL_BUTTON, gui::style_color(gui::COL_BUTTON_ACTIVE));
            }

            if gui::button_sized(&format!("{}##createtype{c}", category.icon), gui::v2(-1.0, 0.0)) {
                self.category = (!on).then_some(c);
            }

            if on {
                gui::pop_style_color(1);
            }

            if dim {
                gui::pop_style_color(1);
            }

            if gui::is_item_hovered() {
                let what = if filtering { "found" } else { "in all" };
                let then = match (on, filtering) {
                    (true, _) => "\nClick: every type again",
                    (false, true) => "\nClick: the search in this type only",
                    (false, false) => "",
                };
                gui::set_tooltip(&format!("{title} ({found} {what}){then}"));
            }
        }
    }

    /// The panel, in its window: the search, the view and the pictures, the rail and the list, and what is being made under it.
    /// `making`: the label of the entry being made, `pictures`: those being made now.
    #[allow(clippy::too_many_arguments, reason = "a frame's whole input, given once by each tool")]
    pub fn draw<T: Item>(
        &mut self,
        entries: &[T],
        version: u64,
        categories: &[Category],
        marks: Marks,
        making: Option<&str>,
        footer: Option<Footer>,
        pictures: Option<Making>,
        tips: (&str, &str),
    ) -> Asked {
        let mut asked = Asked::default();
        gui::set_next_item_width(-1.0);
        if std::mem::take(&mut self.refocus) {
            gui::set_keyboard_focus_here(0);
        }
        let hint = format!("{}  Search…", icons::SEARCH);
        let enter = gui::input_text("##createfilter", Some(&hint), &mut self.filter, 128, gui::INPUT_ENTER_RETURNS_TRUE);
        if gui::is_item_hovered() {
            gui::set_tooltip(tips.0);
        }
        self.index(entries, version);
        self.filter_entries(entries, version, categories.len());

        // Enter takes the first entry found. The rail's type narrows a search too.
        let only = self.category;
        if enter && !self.filter.trim().is_empty() {
            let mut found = self.shown.iter().enumerate().filter(|(c, _)| only.is_none_or(|o| o == *c));
            asked.start = found.find_map(|(_, rows)| rows.first().copied());
            asked.entered = asked.start.is_some();
        }

        // The view (a list, or a grid of pictures) and the thumbnails, on one row of frame-high controls.
        let grid = self.grid;
        if let Some(i) = styled::segmented_tips(
            "createview",
            &[icons::LIST_TREE, icons::LAYOUT_GRID],
            &["A list", "Pictures: each entry with its thumbnail, made as it comes into view"],
            Some(usize::from(grid)),
            2.0 * gui::frame_height() + 3.0,
        ) && (i == 1) != grid
        {
            self.grid = i == 1;
            asked.grid = Some(self.grid);
        }
        gui::same_line();
        self.pictures_row(entries, pictures, tips.1, &mut asked);

        // A search looks through everything; otherwise the list is the chosen type's.
        let words = words(&self.filter);
        let filtering = !words.is_empty();

        // What is being made goes under the list, which gives up the room at its end: what was clicked stays under the mouse.
        let under = 2.0 * gui::text_line_height_with_spacing() + gui::frame_height_with_spacing() + 8.0;
        let under = if footer.is_some() { under } else { 0.0 };
        if gui::begin_child("createrail", gui::v2(RAIL_WIDTH, -under), 0, gui::WINDOW_NO_SCROLLBAR) {
            self.rail(categories, filtering);
        }
        gui::end_child();
        gui::same_line_touching();
        if gui::begin_child("createlist", gui::v2(0.0, -under), 0, 0) {
            wce_foundation::wce_prof!("panel.create.list");
            let lit = Lit { making, favourites: marks.favourites };
            let mut take = |i: usize, (click, star, hover): Hits| {
                asked.start = if click { Some(i) } else { asked.start };
                asked.star = if star { Some(i) } else { asked.star };
                asked.hovered = if hover { Some(i) } else { asked.hovered };
            };
            // Favourites and recent entries (filtered alike), then the categories (open while a filter is typed).
            for (title, icon, ids) in [("Favourites", icons::STAR, marks.favourites), ("Recent", icons::HISTORY, marks.recent)] {
                let known = ids.iter().filter_map(|id| self.ids.get(id).copied());
                let rows: Vec<usize> =
                    known.filter(|&i| passes(&entries[i], &words) && only.is_none_or(|c| entries[i].category() == c)).collect();
                let flags = gui::TREE_DEFAULT_OPEN | gui::TREE_SPAN_AVAIL_WIDTH;
                let label = format!("{icon}  {title} ({})", rows.len());
                if rows.is_empty() || !gui::tree_node_ex_id(&format!("create_{title}"), flags, &label) {
                    continue;
                }
                if grid {
                    self.cells(&rows, entries, &lit, title, &mut take);
                } else {
                    for i in rows {
                        let en = &entries[i];
                        take(i, Self::row(en, lit.making(en), lit.starred(en), &format!("{title}{i}")));
                    }
                }
                gui::tree_pop();
            }

            if !filtering && only.is_none() && marks.favourites.is_empty() && marks.recent.is_empty() {
                gui::text_disabled("Choose a type of item on the left, or search.");
            }

            for (c, category) in categories.iter().enumerate() {
                if only.is_some_and(|o| o != c) || (!filtering && only.is_none()) {
                    continue;
                }
                let none = self.shown.get(c).is_none_or(Vec::is_empty);
                if none && (filtering || category.empty.is_none()) {
                    continue;
                }

                // Only a search has several types to tell apart.
                if filtering {
                    gui::set_next_item_open(true, gui::COND_ALWAYS);
                    let label = format!("{} ({})", category.name, self.shown[c].len());
                    if !gui::tree_node_ex_id(&format!("create_cat{c}"), gui::TREE_SPAN_AVAIL_WIDTH, &label) {
                        continue;
                    }
                }
                if let Some((text, tip)) = category.empty.filter(|_| none) {
                    gui::text_disabled(text);
                    if gui::is_item_hovered() {
                        gui::set_tooltip(tip);
                    }
                }

                folder_tree(&format!("create_cat{c}"), &self.folders[c], filtering, |rows| {
                    if grid {
                        return self.cells(rows, entries, &lit, "", &mut take);
                    }
                    gui::clipped(rows.len(), |r| {
                        let (i, en) = (rows[r], &entries[rows[r]]);
                        take(i, Self::row(en, lit.making(en), lit.starred(en), &i.to_string()));
                    });
                });
                if filtering {
                    gui::tree_pop();
                }
            }
        }

        // In the list's window: a tooltip has its scale.
        if let Some(i) = asked.hovered.filter(|_| grid)
            && gui::begin_tooltip()
        {
            gui::text(entries[i].label());
            gui::text_disabled(if marks.favourites.contains(&entries[i].id()) { "Right click: unstar" } else { "Right click: star" });
            gui::end_tooltip();
        }
        gui::end_child();
        asked.seen = self.seen.take();
        asked.seen.retain(|&i| entries[i].pictured() && !self.pictures.contains_key(&entries[i].id()));

        if let Some(f) = footer {
            let icon = if f.drawing { icons::SQUARE_PEN } else { icons::MOUSE_POINTER_2 };
            gui::text_colored(theme::palette().highlight, &format!("{icon}  {}", f.label));
            gui::text_disabled(&f.hint);
            let tip = if f.drawing { "Stops drawing; points not finished are dropped." } else { "Stops placing; what was placed stays." };
            asked.stop = styled::wide_button(&format!("{}  Stop (Esc)", icons::SQUARE), gui::content_region_avail().x, true, tip);
        }
        asked
    }

    /// Thumbnails of the list (made in the background, kept in the cache folder): how far they are, or the button that makes them.
    fn pictures_row<T: Item>(&self, entries: &[T], pictures: Option<Making>, tip: &str, asked: &mut Asked) {
        let (row_x, rest) = (gui::cursor_pos_x(), gui::content_region_avail().x);
        if let Some(p) = pictures {
            let cancel = gui::button_width(&format!("{} Cancel", icons::X));
            gui::align_text_to_frame_padding();
            gui::text_disabled(&format!("{}  Thumbnails: {} of {}", icons::IMAGE, p.made, p.asked));
            gui::same_line();
            gui::same_line_at(gui::cursor_pos_x().max(row_x + rest - cancel));
            let tip = "Stops making the thumbnails; the ones made are kept.";
            asked.cancel = styled::wide_button(&format!("{} Cancel##thumbs", icons::X), cancel, true, tip);
        } else if styled::wide_button(&format!("{}  Make thumbnails##thumbs", icons::IMAGE), rest, true, tip) {
            let of = |i: &usize| entries[*i].pictured() && self.category.is_none_or(|c| entries[*i].category() == c);
            asked.picture = self.shown.iter().flatten().copied().filter(of).collect();
        }
    }

    /// Asks for the Space popup (it opens on the next frame, at the mouse).
    pub fn request_quick_add(&mut self) {
        self.quick_open = true;
        self.quick_filter.clear();
        self.quick_row = 0;
    }

    pub fn quick_shown(&self) -> bool {
        self.quick_open || gui::is_popup_open("quick_add")
    }

    /// The Space popup: the same search, the first rows; Enter takes the highlighted one. `stays`: whether the entry taken leaves it open.
    /// The entry taken, and whether it stays.
    pub fn draw_quick_add<T: Item>(
        &mut self,
        entries: &[T],
        version: u64,
        categories: &[Category],
        recent: &[String],
        stays: impl FnOnce(&T) -> bool,
    ) -> Option<(usize, bool)> {
        if std::mem::take(&mut self.quick_open) {
            gui::open_popup("quick_add");
        }

        // No keyboard navigation in it: Up / Down are the list's, and the search keeps the keyboard.
        if !gui::begin_popup_flags("quick_add", gui::WINDOW_NO_NAV_INPUTS) {
            return None;
        }
        self.index(entries, version);
        if gui::is_window_appearing() || std::mem::take(&mut self.quick_refocus) {
            gui::set_keyboard_focus_here(0);
        }

        gui::set_next_item_width(380.0);
        let before = self.quick_filter.clone();
        let hint = format!("{}  Add… (all words must match)", icons::SEARCH);
        let enter = gui::input_text("##quickfilter", Some(&hint), &mut self.quick_filter, 128, gui::INPUT_ENTER_RETURNS_TRUE);
        if gui::is_item_hovered() {
            gui::set_tooltip("Up / Down choose an entry; Enter starts making it.");
        }
        if self.quick_filter != before {
            self.quick_row = 0;
        }

        // With no words: the recent entries; else every match.
        let words = words(&self.quick_filter);
        let rows: Vec<usize> = if words.is_empty() {
            recent.iter().filter_map(|id| self.ids.get(id).copied()).collect()
        } else {
            entries.iter().enumerate().filter(|(_, en)| passes(*en, &words)).map(|(i, _)| i).collect()
        };
        gui::text_disabled(&if words.is_empty() { "recent".to_owned() } else { format!("{} found", rows.len()) });
        let (down, up) = (gui::is_key_pressed(gui::KEY_DOWN_ARROW, true), gui::is_key_pressed(gui::KEY_UP_ARROW, true));
        if down {
            self.quick_row = (self.quick_row + 1).min(rows.len().saturating_sub(1));
        } else if up {
            self.quick_row = self.quick_row.saturating_sub(1);
        }

        let row = self.quick_row.min(rows.len().saturating_sub(1));
        let mut start = enter.then(|| rows.get(row).copied()).flatten();
        if gui::begin_child("quickrows", gui::v2(380.0, 300.0), 0, gui::WINDOW_NO_NAV) {
            // The highlighted row in view (the list draws only the rows on screen, so it is scrolled to by its height).
            if down || up {
                let line = gui::text_line_height_with_spacing();
                let (top, height) = (row as f32 * line, gui::window_height());
                if top < gui::scroll_y() {
                    gui::set_scroll_y(top);
                } else if top + line > gui::scroll_y() + height {
                    gui::set_scroll_y(top + line - height);
                }
            }

            gui::clipped(rows.len(), |r| {
                let en = &entries[rows[r]];
                let label = format!("{}  {}   ##q{}", en.icon(), en.label(), rows[r]);
                if gui::selectable(&label, r == row, gui::SELECTABLE_NO_AUTO_CLOSE) {
                    start = Some(rows[r]);
                }
                gui::same_line();
                let category = categories[en.category()].name;
                if en.folder().is_empty() {
                    gui::text_disabled(category);
                } else {
                    gui::text_disabled(&format!("{category} / {}", en.folder()));
                }
            });
        }
        gui::end_child();

        let stay = start.is_some_and(|i| stays(&entries[i]));
        self.quick_refocus = stay && enter;
        if (start.is_some() && !stay) || gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            gui::close_current_popup();
        }
        gui::end_popup();
        start.map(|i| (i, stay))
    }
}

/// What lights an entry up.
struct Lit<'a> {
    making: Option<&'a str>,
    favourites: &'a [String],
}

impl Lit<'_> {
    fn making(&self, en: &impl Item) -> bool {
        self.making == Some(en.label())
    }

    fn starred(&self, en: &impl Item) -> bool {
        self.favourites.contains(&en.id())
    }
}

/// An entry just made goes first among the recent ones, of which `keep` stay.
pub fn made(recent: &mut Vec<String>, id: String, keep: usize) {
    recent.retain(|r| *r != id);
    recent.insert(0, id);
    recent.truncate(keep);
}

/// Stars an entry, or no longer.
pub fn star(favourites: &mut Vec<String>, id: String) {
    match favourites.iter().position(|f| *f == id) {
        Some(k) => {
            favourites.remove(k);
        }
        None => favourites.push(id),
    }
}

/// A name broken into lines of at most `width` pixels at its spaces (a word longer than a line is cut), `max` lines at most, the last one
/// ending in `…` when the name goes on.
fn wrap_name(name: &str, width: f32, max: usize) -> Vec<String> {
    let fits = |t: &str| gui::calc_text_size(t).x <= width;
    let cut = |t: &str| {
        let mut t = t.to_owned();
        while t.chars().count() > 1 && !fits(&format!("{t}…")) {
            t.pop();
        }

        format!("{t}…")
    };

    let mut lines: Vec<String> = vec![];
    for w in name.split_whitespace() {
        let joined = lines.last().map(|l| format!("{l} {w}"));
        match joined {
            Some(j) if fits(&j) => *lines.last_mut().expect("a line") = j,
            _ if lines.len() == max => {
                let last = lines.pop().unwrap_or_default();
                lines.push(cut(&format!("{last} {w}")));
                return lines;
            }

            _ => lines.push(if fits(w) { w.to_owned() } else { cut(w) }),
        }
    }

    lines
}
