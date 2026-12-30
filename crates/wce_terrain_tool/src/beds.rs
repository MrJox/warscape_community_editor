//! The Terrain panel's ground under the tiles: what a battle map's heights are off by under its settlements, ports, shores, fords, lakes
//! and swamps (`wce_terrain_io::attila::bedding`, on a worker), listed before anything is done; *Apply* puts right the kinds switched on.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, styled, theme};
use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::DocumentId;
use wce_terrain::LfRole;
use wce_terrain::bca::plan::centre;
use wce_terrain::lf_edit::LfStroke;
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::lf::LfStrokeCommand;
use wce_terrain_io::attila::bedding::{Bed, Beds, Kind};
use wce_tile::battle_map::context::PlacedMap;

use super::areas::Ask;
use super::{TerrainTool, kit_roots};

/// A kind's name in the list, what the check says of one and of more, and its rule.
pub(crate) fn words(kind: Kind) -> (&'static str, [&'static str; 2], &'static str) {
    match kind {
        Kind::Settlement => (
            "Settlements",
            ["settlement isn't on level ground", "settlements aren't on level ground"],
            "Level to the tile's edge, at the middle height of its ground. The land goes back to what it was in two cells",
        ),
        Kind::Port => (
            "Ports",
            ["port isn't at the ports' height", "ports aren't at the ports' height"],
            "At 0.14 m, but for the last cell inland. The land goes back to what it was in two cells",
        ),
        Kind::Beach => (
            "Beaches",
            ["coast tile isn't at the beaches' height", "coast tiles aren't at the beaches' height"],
            "At 1.88 m beside the sea, under the coast and landing tiles, and back to the land inside the tile",
        ),
        Kind::Mouth => (
            "River mouths",
            ["river mouth isn't at the beaches' height", "river mouths aren't at the beaches' height"],
            "At 1.88 m beside the sea, as the beaches",
        ),
        Kind::Ford => {
            ("Fords", ["ford isn't level", "fords aren't level"], "Level about the middle of the tile, and back to the land at its edge")
        }
        Kind::Crossing => ("Bridges", ["bridge isn't on level ground", "bridges aren't on level ground"], "Level under the whole tile"),
        Kind::Lake => ("Lakes", ["lake's bed isn't level", "lakes' beds aren't level"], "Level under the tile's own water"),
        Kind::Swamp => (
            "Swamps",
            ["swamp isn't level", "swamps aren't level"],
            "Level, all of the cells that touch together. One that goes up a hill is left as it is: sculpt it",
        ),
        Kind::River => (
            "Climbing rivers",
            ["stretch of river climbs on its way down", "stretches of river climb on their way down"],
            "By more than 5 m. Only told of: sculpt the bed down. The game's own map has many",
        ),
    }
}

/// What a row calls a place: the panel is too narrow for a set's name with its tile's.
fn row_name(b: &Bed) -> String {
    match b.kind {
        Kind::Settlement | Kind::Port => b.name.rsplit(", ").next().unwrap_or_default().to_owned(),
        Kind::Swamp => b.name.clone(),
        _ => format!("at {}, {}", b.centre().0, b.centre().1),
    }
}

/// The heights and the tiles a list is of.
struct Of {
    doc: DocumentId,
    placed: Arc<PlacedMap>,
    revision: u64,

    /// The rectangles of cells asked for; none: the whole map.
    cells: Option<Vec<[f64; 4]>>,
}

impl Of {
    fn still(&self, doc: DocumentId, d: &MapDocument) -> bool {
        self.doc == doc
            && Arc::ptr_eq(&self.placed, &d.placed)
            && d.lf_field(LfRole::Land).is_some_and(|f| f.grid().revision() == self.revision)
    }
}

pub struct BedsPanel {
    job: Option<(Of, Worker<Beds>)>,
    preview: Option<(Of, Beds)>,

    /// The kinds not put right, and the one listed.
    off: Vec<Kind>,
    listed: Kind,
}

impl Default for BedsPanel {
    fn default() -> Self {
        Self { job: None, preview: None, off: vec![], listed: Kind::Settlement }
    }
}

impl BedsPanel {
    fn applies(&self, b: &Bed) -> bool {
        b.left.is_empty() && !self.off.contains(&b.kind)
    }

    fn summary(&self) -> String {
        let Some((_, beds)) = &self.preview else { return String::new() };
        let count = |k: Kind| beds.list.iter().filter(|b| b.kind == k).count();
        let of: Vec<String> =
            Kind::ALL.iter().filter(|&&k| count(k) > 0).map(|&k| format!("{} {}", words(k).0.to_lowercase(), count(k))).collect();
        if of.is_empty() { "the ground suits its tiles".to_owned() } else { of.join(", ") }
    }
}

impl TerrainTool {
    fn beds_cells(&self, e: &Editor, d: &MapDocument, ask: Ask) -> Result<Option<Vec<[f64; 4]>>, String> {
        match ask {
            Ask::All => Ok(None),
            Ask::Selected => {
                let picked = e.selection.items().iter().filter(|s| s.doc == self.shown && d.is_battle_area(s.item));
                let p = d.project().ok_or("this map has no .terry project")?;
                let cells: Vec<[f64; 4]> = picked
                    .map(|s| centre(p, s.item, d.placed.width, d.placed.height))
                    .map(|(x, y)| [x - 1.0, y - 1.0, x + 1.0, y + 1.0])
                    .collect();
                if cells.is_empty() { Err("select battle catchment areas first".to_owned()) } else { Ok(Some(cells)) }
            }
            Ask::Near => Ok(Some(vec![self.cells_near(e, d)])),
        }
    }

    /// Has the shown map's ground looked at, on a worker.
    pub(crate) fn plan_beds(&mut self, e: &Editor, ask: Ask) -> Result<String, String> {
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let cells = self.beds_cells(e, d, ask)?;
        self.plan_beds_of(e, cells)
    }

    fn plan_beds_of(&mut self, e: &Editor, cells: Option<Vec<[f64; 4]>>) -> Result<String, String> {
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let field =
            d.lf_field(LfRole::Land).filter(|_| !d.terry_frame.y_from_lf).ok_or("the ground is put right on a battle map's project")?;
        if self.refill.busy() || self.refill_wanted {
            return Err("the map's tiles are being chosen again: wait for them".to_owned());
        }

        let of = Of { doc: self.shown, placed: d.placed.clone(), revision: field.grid().revision(), cells };
        let (roots, db, placed, field) = (kit_roots(e), d.db.clone(), d.placed.clone(), field.clone());
        self.beds.job = Some((of, Worker::spawn("ground under the tiles", move || Beds::find(&db, &placed, &field, &roots))));
        Ok("looking at the ground under the tiles...".to_owned())
    }

    /// The list when it is made; made again when the heights or the tiles have changed.
    pub(crate) fn follow_beds(&mut self, e: &mut Editor) {
        // (A poll takes the result: there is no second one to ask for.)
        let done = self.beds.job.as_ref().map(|j| j.1.poll()).filter(|p| !matches!(p, Poll::Running));
        if let Some(done) = done
            && let Some((of, _)) = self.beds.job.take()
        {
            self.beds_done(e, of, done);
        }

        let Some((of, _)) = &self.beds.preview else { return };
        if of.doc != self.shown {
            self.beds.preview = None;
            return;
        }

        let old = e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| !of.still(self.shown, d));
        if old && self.beds.job.is_none() && !gui::is_mouse_down(0) && !self.refill.busy() && !self.refill_wanted {
            let cells = of.cells.clone();
            if self.plan_beds_of(e, cells).is_err() {
                self.beds.preview = None;
            }
        }
    }

    fn beds_done(&mut self, e: &mut Editor, of: Of, done: Poll<Beds>) {
        let Poll::Done(mut beds) = done else { return e.status("the ground under the tiles: the search stopped (see the log)", true) };
        if of.doc != self.shown {
            return;
        }

        if let Some(cells) = &of.cells {
            beds.list.retain(|b| cells.iter().any(|&r| b.within(r)));
        }

        let count = |k: Kind| beds.list.iter().any(|b| b.kind == k);
        if !count(self.beds.listed) {
            self.beds.listed = Kind::ALL.into_iter().find(|&k| count(k)).unwrap_or(Kind::Settlement);
        }

        let again = self.beds.preview.is_some();
        self.beds.preview = Some((of, beds));
        if !again {
            e.status(&format!("the ground under the tiles: {}", self.beds.summary()), false);
        }
    }

    /// The list, waited for (scripts).
    pub(crate) fn plan_beds_now(&mut self, e: &mut Editor, ask: Ask) -> Result<String, String> {
        self.plan_beds(e, ask)?;
        let (of, worker) = self.beds.job.take().ok_or("nothing asked for")?;
        self.beds_done(e, of, worker.wait());
        Ok(self.beds.summary())
    }

    /// Puts right what is listed of the kinds switched on: one step on the history.
    pub(crate) fn apply_beds(&mut self, e: &mut Editor) -> Result<String, String> {
        let mirror = self.mirror.clone();
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?;
        let (_, beds) =
            self.beds.preview.as_ref().filter(|p| p.0.still(self.shown, d)).ok_or("the map changed: look at its ground again")?;
        let n = beds.list.iter().filter(|b| self.beds.applies(b)).count();
        let field = d.lf_field_mut(LfRole::Land).ok_or("this map's heights can't be edited")?;
        let mut stroke = LfStroke::default();
        beds.apply(|b| self.beds.applies(b), field, &mut stroke);
        let record = stroke.finish(field).ok_or("nothing to put right")?;
        if let Some(m) = &mirror {
            m.copy(field, record.rect);
        }

        d.push_stroke(LfStrokeCommand { role: LfRole::Land, record: Arc::new(record), mirror });
        self.beds.preview = None;
        Ok(format!("the ground put right under {n} place{}", if n == 1 { "" } else { "s" }))
    }

    /// The Export page's ground under the tiles.
    pub(crate) fn draw_beds(&mut self, e: &mut Editor) {
        let can = |d: &&MapDocument| !d.terry_frame.y_from_lf && d.lf_field(LfRole::Land).is_some();
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown).filter(can) else { return };
        let fresh = self.beds.preview.as_ref().is_some_and(|p| p.0.still(self.shown, d));
        gui::separator_text("Ground under the tiles");
        let busy = self.beds.job.is_some();
        let width = gui::content_region_avail().x;
        let mut ask = None;
        let tip = "Looks for ground that doesn't suit its tile: settlements, fords and swamps that aren't level, ports and beaches off the \
                   game's heights, rivers that climb. It is listed before anything changes.";
        if styled::wide_button("Bed the tiles...", width, !busy, tip) {
            ask = Some(Ask::All);
        }

        let half = (width - gui::item_spacing().x) / 2.0;
        if styled::wide_button("Selected only...##beds", half, !busy, "The same, for the tiles under the selected battle catchment areas") {
            ask = Some(Ask::Selected);
        }

        gui::same_line();
        if styled::wide_button("Near the camera...##beds", half, !busy, "The same, for the tiles around the camera") {
            ask = Some(Ask::Near);
        }

        if busy {
            gui::spinner(gui::text_line_height() * 0.4, 2.0, theme::dim());
            gui::same_line();
            gui::text_disabled("Looking at the ground...");
        }

        if let Some(ask) = ask {
            self.beds.preview = None;
            let said = self.plan_beds(e, ask);
            crate::armies::Armies::say(e, said);
        }

        self.draw_beds_list(e, fresh);
    }

    fn draw_beds_list(&mut self, e: &mut Editor, fresh: bool) {
        let BedsPanel { preview, off, listed, .. } = &mut self.beds;
        let Some((_, beds)) = preview else { return };
        if beds.list.is_empty() {
            gui::text_disabled("Nothing found: the ground suits its tiles.");
            return;
        }

        let left = gui::cursor_pos_x();
        for kind in Kind::ALL {
            let (name, _, tip) = words(kind);
            let n = beds.list.iter().filter(|b| b.kind == kind).count();
            gui::begin_disabled(n == 0);
            gui::push_id_int(kind as i32);
            if kind != Kind::River {
                let mut on = !off.contains(&kind);
                if gui::checkbox("##on", &mut on) {
                    off.retain(|&k| k != kind);
                    if !on {
                        off.push(kind);
                    }
                }

                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip("Put these right with Apply");
                }
                gui::same_line();
            }

            gui::set_cursor_pos_x(left + gui::frame_height() + gui::item_spacing().x);
            gui::align_text_to_frame_padding();
            if gui::selectable(name, *listed == kind, 0) {
                *listed = kind;
            }

            gui::pop_id();
            gui::end_disabled();
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(tip);
            }

            gui::same_line_at(gui::text_line_height() * 11.0);
            gui::text_disabled(&n.to_string());
        }

        let rows: Vec<&Bed> = beds.list.iter().filter(|b| b.kind == *listed).collect();
        let line = gui::text_line_height_with_spacing();
        let mut go = None;
        if gui::begin_child("beds_rows", gui::v2(0.0, line * (rows.len().clamp(1, 10) as f32 + 0.8)), gui::CHILD_BORDERS, 0) {
            gui::clipped(rows.len(), |i| {
                let b = rows[i];
                let (x, y) = b.centre();
                gui::push_id_int(i as i32);
                let colour = if b.left.is_empty() || b.kind == Kind::River { theme::text() } else { theme::dim() };
                gui::push_style_color(gui::COL_TEXT, theme::v4(colour));
                if gui::selectable(&format!("{:.1} m  {}", b.off, row_name(b)), false, 0) {
                    go = Some(b.cells);
                }

                gui::pop_style_color(1);
                if gui::is_item_hovered() {
                    let what = match b.kind {
                        Kind::River => format!("Climbs {:.1} m, to {:.1} m", b.off, b.to),
                        _ => format!("Off by up to {:.1} m; it goes to {:.1} m", b.off, b.to),
                    };
                    let why = if b.left.is_empty() { String::new() } else { format!("\nNot put right: {}", b.left) };
                    gui::set_tooltip(&format!("{}\nAt cell {x}, {y}\n{what}{why}\nClick: the camera goes there", b.name));
                }

                gui::pop_id();
            });
        }

        gui::end_child();
        let n = beds.list.iter().filter(|b| b.left.is_empty() && !off.contains(&b.kind)).count();
        let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
        let tip = match (fresh, n) {
            (false, _) => "The map changed since: it is being looked at again".to_owned(),
            (_, 0) => "None of the kinds switched on can be put right".to_owned(),
            _ => format!("Puts the ground right under the {n} of the kinds switched on, as one step to undo"),
        };
        let apply = styled::primary_button("Apply##beds", half, fresh && n > 0, &tip);
        gui::same_line();
        let close = styled::wide_button("Close##beds", half, true, "Leaves the map as it is");
        if let Some(c) = go {
            self.look_at_cells(e, c.map(i64::from));
        }

        if apply {
            let said = self.apply_beds(e);
            crate::armies::Armies::say(e, said);
        } else if close {
            self.beds.preview = None;
        }
    }

    /// Switches the kinds of a script's names on, and the others off (none: all on).
    pub(crate) fn beds_kinds(&mut self, names: &[String]) -> Result<(), String> {
        let find = |n: &String| Kind::ALL.into_iter().find(|k| format!("{k:?}").eq_ignore_ascii_case(n)).ok_or(format!("no kind {n}"));
        let on: Vec<Kind> = names.iter().map(find).collect::<Result<_, _>>()?;
        self.beds.off = if on.is_empty() { vec![] } else { Kind::ALL.into_iter().filter(|k| !on.contains(k)).collect() };
        Ok(())
    }
}
