//! The Terrain panel's battle areas: the battle catchment areas (BCAs) the generator would make of a battle map's tiles
//! (`wce_terrain::bca`, on a worker), shown against those the map has before anything is done (`wce_terrain::bca::plan`). The spec and
//! the tiles' deployment masks are looked for in the projects' kit layout, then the Assembly Kits.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled, theme};
use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::DocumentId;
use wce_terrain::bca::Spec;
use wce_terrain::bca::one::{Rules, placement};
use wce_terrain::bca::plan::{Fate, Made, Plan, Row, Scope};
use wce_terrain_editor::MapDocument;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;

use super::{TerrainTool, kit_roots};

/// Which BCAs are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    All,
    Selected,

    /// Those the view draws, around the camera.
    Near,
}

/// What the generator is making, or made, a map's tiles into: `placed` tells whether they are still its tiles.
struct Of<T> {
    doc: DocumentId,
    placed: Arc<PlacedMap>,
    it: T,
}

struct Preview {
    doc: DocumentId,
    scope: Scope,
    plan: Plan,

    /// The scene's revision it is of.
    revision: u64,

    /// Those it would change or take away that were edited by hand.
    by_hand: Vec<u64>,
    listed: Fate,
}

#[derive(Default)]
pub struct Areas {
    job: Option<Of<(Scope, Worker<Result<Made, String>>)>>,
    made: Option<Of<Arc<Made>>>,
    preview: Option<Preview>,

    /// The generator's rules, of the kits they were read from (none: no kit has them).
    rules: Option<(Vec<PathBuf>, Option<Arc<Rules>>)>,
}

const FATES: [(Fate, &str, &str); 6] = [
    (Fate::New, "New", "Made by the map's tiles, and not there yet"),
    (Fate::Changed, "Changed", "There, but the generator makes them another way: replaced"),
    (Fate::Gone, "Removed", "Made by Generate before, and by no tile now"),
    (Fate::LeftOut, "Left out", "Made with errors: the spec has those left out"),
    (Fate::Protected, "Protected", "Not the generator's: left as they are"),
    (Fate::Same, "Unchanged", "As the generator makes them: left as they are"),
];

fn spec_path(roots: &[PathBuf]) -> Result<PathBuf, String> {
    roots
        .iter()
        .filter_map(|r| r.parent())
        .map(|k| k.join("editor_working_data/Terry/bca_generation_spec.xml"))
        .find(|p| p.is_file())
        .ok_or_else(|| "no editor_working_data/Terry/bca_generation_spec.xml in the projects' kit layout or an Assembly Kit".to_owned())
}

fn read_spec(path: &Path) -> Result<Spec, String> {
    Ok(Spec::parse(&std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?))
}

/// The battle field of a placed map as the generator takes it: its placements as tile database indices (in the map's order: the battle
/// field's); the ones the database doesn't know are left out.
fn battle_field(
    db: &wce_tile::battle_map::tile_db::TileDatabase,
    placed: &wce_tile::battle_map::context::PlacedMap,
) -> Vec<wce_tile::battle_map::fill::Placement> {
    let mut by_name = HashMap::new();
    for (t, tile) in db.tiles.iter().enumerate() {
        for v in 0..tile.variations.len() {
            by_name.insert(db.tile_location_of(t, v).replace('/', "\\").to_lowercase(), (t, v));
        }
    }

    placed
        .placements
        .iter()
        .filter_map(|p| {
            let key = format!("{}\\{}", p.location.replace('/', "\\").trim_matches('\\'), p.variation).to_lowercase();
            let &(tile, variation) = by_name.get(&key)?;
            Some(placement(p, tile, variation))
        })
        .collect()
}

fn make(roots: &[PathBuf], db: &TileDatabase, placed: &PlacedMap) -> Result<Made, String> {
    let spec = read_spec(&spec_path(roots)?)?;
    let (w, h) = (placed.width, placed.height);
    let instances = battle_field(db, placed);
    let masks = wce_terrain::bca::load_masks(db, &instances, roots);
    let bcas = wce_terrain::bca::generate(&spec, db, w, h, &instances, &masks);
    Ok(Made { cells: wce_terrain::bca::cell_instances(db, w, h, &instances), spec, w, h, bcas })
}

/// Protects BCAs from the generator, or gives them to it.
pub fn protect(e: &mut Editor, doc: DocumentId, ids: &[u64], on: bool) -> Result<String, String> {
    let n = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?.protect_areas(ids, on)?;
    Ok(format!("{n} battle catchment areas {}", if on { "protected" } else { "given to the generator" }))
}

/// Makes the deployment zones of BCAs again.
pub fn zones(e: &mut Editor, doc: DocumentId, ids: &[u64]) -> Result<String, String> {
    e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?.remake_zones(ids)
}

fn summary(plan: &Plan) -> String {
    FATES.map(|(f, name, _)| format!("{} {}", plan.count(f), name.to_lowercase())).join(", ")
}

impl Areas {
    /// The shown map's, or nothing.
    fn made_of(&self, doc: DocumentId, d: &MapDocument) -> Option<Arc<Made>> {
        self.made.as_ref().filter(|m| m.doc == doc && Arc::ptr_eq(&m.placed, &d.placed)).map(|m| m.it.clone())
    }

    fn show(&mut self, doc: DocumentId, d: &MapDocument, made: &Made, scope: Scope) {
        let Some(p) = d.project() else { return };
        let plan = Plan::new(p, made, &scope);
        let first = FATES.iter().map(|f| f.0).find(|&f| plan.count(f) > 0).unwrap_or(Fate::Same);
        let was = self.preview.as_ref().filter(|v| v.doc == doc).map(|v| v.listed);
        let listed = was.filter(|&f| plan.count(f) > 0).unwrap_or(first);
        let by_hand = d.areas_by_hand(&plan);
        self.preview = Some(Preview { doc, scope, plan, revision: d.terry_revision.now(), by_hand, listed });
    }

    fn rules(&mut self, e: &Editor) -> Option<Arc<Rules>> {
        let roots = kit_roots(e);
        if self.rules.as_ref().is_none_or(|r| r.0 != roots) {
            let read = spec_path(&roots).and_then(|p| read_spec(&p));
            let rules = read.map(|spec| Arc::new(Rules { spec, roots: roots.clone() }));
            let rules = rules.map_err(|err| wce_foundation::log::warn(format!("battle catchment areas: {err}"))).ok();
            self.rules = Some((roots, rules));
        }

        self.rules.as_ref().and_then(|r| r.1.clone())
    }

    /// The empty border the spec leaves, in cells.
    pub(crate) fn border(&mut self, e: &Editor) -> Option<i32> {
        self.rules(e).map(|r| r.spec.map_border_for_outfield).filter(|&b| b >= 0)
    }
}

impl TerrainTool {
    fn areas_scope(&self, e: &Editor, d: &MapDocument, ask: Ask) -> Result<Scope, String> {
        match ask {
            Ask::All => Ok(Scope::All),
            Ask::Selected => {
                let picked = e.selection.items().iter().filter(|s| s.doc == self.shown).map(|s| s.item);
                let ids: HashSet<u64> = picked.filter(|&id| d.is_battle_area(id)).collect();
                if ids.is_empty() { Err("select battle catchment areas first".to_owned()) } else { Ok(Scope::These(ids)) }
            }
            Ask::Near => Ok(Scope::Cells(vec![self.cells_near(e, d)])),
        }
    }

    /// The cells around the camera whose entities the view draws (x0, y0, x1, y1).
    pub(crate) fn cells_near(&self, e: &Editor, d: &MapDocument) -> [f64; 4] {
        let t = e.viewport.camera().target;
        let (x, z) = d.terry_frame.from_frame(f64::from(t.x), f64::from(t.z));
        let (cx, cy) = d.terry_frame.cell_of(x, z, d.placed.width, d.placed.height);
        let r = f64::from(self.terry.radius_m) / d.terry_frame.cell;
        [cx - r, cy - r, cx + r, cy + r]
    }

    /// Has the preview made of the shown map's BCAs: at once when its tiles are those the generator last read, else on a worker.
    pub(crate) fn plan_areas(&mut self, e: &Editor, ask: Ask) -> Result<String, String> {
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        self.plan_areas_of(e, self.areas_scope(e, d, ask)?)
    }

    pub(crate) fn plan_areas_of(&mut self, e: &Editor, scope: Scope) -> Result<String, String> {
        let doc = self.shown;
        let d = e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?;
        if d.project().is_none() || d.terry_frame.y_from_lf {
            return Err("battle catchment areas are a battle map's".to_owned());
        }

        if self.refill.busy() || self.refill_wanted {
            return Err("the map's tiles are being chosen again: wait for them".to_owned());
        }

        if let Some(made) = self.areas.made_of(doc, d) {
            self.areas.show(doc, d, &made, scope);
            return Ok(self.areas.preview.as_ref().map(|p| summary(&p.plan)).unwrap_or_default());
        }

        let (roots, db, placed) = (kit_roots(e), d.db.clone(), d.placed.clone());
        self.areas.preview = None;
        self.areas.job =
            Some(Of { doc, placed: placed.clone(), it: (scope, Worker::spawn("battle areas", move || make(&roots, &db, &placed))) });
        Ok("making the battle catchment areas of the map's tiles...".to_owned())
    }

    /// Gives the shown battle map the generator's rules, for the areas made by hand.
    pub(crate) fn give_rules(&mut self, e: &mut Editor) {
        let wants = |d: &MapDocument| d.area_rules.is_none() && d.project().is_some() && !d.terry_frame.y_from_lf;
        if !e.docs.find_as::<MapDocument>(self.shown).is_some_and(wants) {
            return;
        }

        let rules = self.areas.rules(e);
        if let Some(d) = e.docs.find_as_mut::<MapDocument>(self.shown) {
            d.area_rules = rules;
        }
    }

    /// The generator's result, when it is done; the preview kept to the scene as it is edited.
    pub(crate) fn follow_areas(&mut self, e: &mut Editor) {
        self.give_rules(e);
        if let Some(job) = &self.areas.job {
            match job.it.1.poll() {
                Poll::Running => {}
                done => self.areas_done(e, done),
            }
        }

        let Some(v) = &self.areas.preview else { return };
        let Some(d) = e.docs.find_as::<MapDocument>(v.doc).filter(|_| v.doc == self.shown) else {
            self.areas.preview = None;
            return;
        };
        // Not while something is dragged: it takes about 0.1 s on the largest map.
        if v.revision != d.terry_revision.now()
            && !gui::is_mouse_down(0)
            && let Some(made) = self.areas.made_of(self.shown, d)
        {
            let scope = v.scope.clone();
            self.areas.show(self.shown, d, &made, scope);
        }
    }

    fn areas_done(&mut self, e: &mut Editor, done: Poll<Result<Made, String>>) {
        let Some(job) = self.areas.job.take() else { return };
        let made = match done {
            Poll::Done(Ok(made)) => Arc::new(made),
            Poll::Done(Err(err)) => return e.status(&format!("battle catchment areas: {err}"), true),
            Poll::Failed | Poll::Running => return e.status("battle catchment areas: the generator stopped (see the log)", true),
        };
        self.areas.made = Some(Of { doc: job.doc, placed: job.placed, it: made.clone() });
        if let Some(d) = e.docs.find_as::<MapDocument>(job.doc).filter(|_| job.doc == self.shown)
            && self.areas.made_of(job.doc, d).is_some()
        {
            self.areas.show(job.doc, d, &made, job.it.0);
            let said = self.areas.preview.as_ref().map(|p| summary(&p.plan)).unwrap_or_default();
            e.status(&format!("battle catchment areas: {said}"), false);
        }
    }

    /// The preview, waited for (scripts).
    pub(crate) fn plan_areas_now(&mut self, e: &mut Editor, ask: Ask) -> Result<String, String> {
        self.plan_areas(e, ask)?;
        if let Some(job) = &self.areas.job {
            let done = job.it.1.wait();
            if let Poll::Done(Err(err)) = &done {
                let err = err.clone();
                self.areas.job = None;
                return Err(err);
            }
            self.areas_done(e, done);
        }

        let v = self.areas.preview.as_ref().ok_or("no battle catchment areas made")?;
        let by_hand = if v.by_hand.is_empty() { String::new() } else { format!("; {} of them edited by hand", v.by_hand.len()) };
        Ok(format!("{}{by_hand}", summary(&v.plan)))
    }

    /// Generates all of them at once (scripts).
    pub(crate) fn generate_areas_now(&mut self, e: &mut Editor) -> Result<String, String> {
        self.plan_areas_now(e, Ask::All)?;
        self.apply_areas(e)
    }

    /// The areas of these cells (x0, y0, x1, y1) generated, once their preview is made: none while it is being made. Areas edited by hand
    /// are not touched: the preview is left to be looked at.
    pub(crate) fn areas_of_cells(&mut self, e: &mut Editor, scope: &Scope) -> Option<Result<String, String>> {
        if self.areas.job.is_some() {
            return None;
        }

        let Some(v) = self.areas.preview.as_ref().filter(|v| v.doc == self.shown && v.scope == *scope) else {
            return Some(Err("its battle areas could not be made".to_owned()));
        };
        if !v.by_hand.is_empty() {
            return Some(Ok(format!(
                "{} battle areas edited by hand are there: look at the Battle areas list below, then Apply",
                v.by_hand.len()
            )));
        }

        Some(self.apply_areas(e))
    }

    /// Does what the preview shows: one step on the history.
    fn apply_areas(&mut self, e: &mut Editor) -> Result<String, String> {
        let doc = self.shown;
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let made = self.areas.made_of(doc, d).ok_or("the map's tiles changed: generate again")?;
        let scope = self.areas.preview.take().filter(|v| v.doc == doc).ok_or("nothing was generated")?.scope;
        // Of the scene as it is now.
        let plan = Plan::new(d.project().ok_or("this map has no .terry project")?, &made, &scope);
        d.generate_areas(&plan, &made)?;
        Ok(format!("battle catchment areas: {}", summary(&plan)))
    }

    /// The Export page's battle areas.
    pub(crate) fn draw_battle_areas(&mut self, e: &mut Editor) {
        let battle = |d: &&MapDocument| d.project().is_some() && !d.terry_frame.y_from_lf;
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown).filter(battle) else { return };
        let size = d.placed.width.min(d.placed.height) as i32;
        let fresh = self.areas.made_of(self.shown, d).is_some();
        gui::separator_text("Battle areas");
        let small = self.areas.border(e).filter(|&b| size <= 2 * b);
        let busy = self.areas.job.is_some();
        let width = gui::content_region_avail().x;
        let mut ask = None;
        let tip = match small {
            Some(b) => format!("The generator leaves {b} cells free along each edge, and this map has {size}: it can make none here."),
            None => "Makes the battle catchment areas of the map's tiles, with their deployment zones, and shows what would change before \
                     anything does. Protected ones stay as they are."
                .to_owned(),
        };
        let can = small.is_none() && !busy;
        if styled::wide_button("Generate battle catchment areas...", width, can, &tip) {
            ask = Some(Ask::All);
        }

        if let Some(b) = small {
            gui::text_wrapped(&format!("This map is too small for the generator, which leaves {b} cells free along each edge."));
            return;
        }

        let half = (width - gui::item_spacing().x) / 2.0;
        if styled::wide_button("Selected only...", half, can, "The same, for the selected battle catchment areas alone") {
            ask = Some(Ask::Selected);
        }

        gui::same_line();
        if styled::wide_button("Near the camera...", half, can, "The same, for those around the camera: the ones the view draws") {
            ask = Some(Ask::Near);
        }

        if busy {
            gui::spinner(gui::text_line_height() * 0.4, 2.0, theme::dim());
            gui::same_line();
            gui::text_disabled("Reading the map's tiles...");
        }

        if let Some(ask) = ask {
            let said = self.plan_areas(e, ask);
            crate::armies::Armies::say(e, said);
        }

        self.draw_areas_preview(e, fresh);
    }

    fn draw_areas_preview(&mut self, e: &mut Editor, fresh: bool) {
        let Some(v) = self.areas.preview.as_mut() else { return };
        for (fate, name, tip) in FATES {
            let n = v.plan.count(fate);
            gui::begin_disabled(n == 0);
            if gui::selectable(name, v.listed == fate, 0) {
                v.listed = fate;
            }

            gui::end_disabled();
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(tip);
            }

            gui::same_line_at(gui::text_line_height() * 7.0);
            gui::text_disabled(&n.to_string());
        }

        let rows = v.plan.of(v.listed);
        let line = gui::text_line_height_with_spacing();
        let mut go = None;
        if gui::begin_child("areas_rows", gui::v2(0.0, line * (rows.len().clamp(1, 10) as f32 + 0.8)), gui::CHILD_BORDERS, 0) {
            gui::clipped(rows.len(), |i| {
                let r = &rows[i];
                gui::push_id_int(i as i32);
                if gui::selectable(&format!("{} ({})", r.name, r.kind), false, 0) {
                    go = Some(r.clone());
                }

                if gui::is_item_hovered() {
                    let why = if r.note.is_empty() { String::new() } else { format!("\n{}", r.note) };
                    gui::set_tooltip(&format!(
                        "{} ({}) at cell {:.0}, {:.0}{why}\nClick: the camera goes there",
                        r.name, r.kind, r.at.0, r.at.1
                    ));
                }

                gui::pop_id();
            });
        }

        gui::end_child();
        let mut protect = false;
        if !v.by_hand.is_empty() {
            let c = theme::warning();
            gui::push_style_color(gui::COL_TEXT, gui::v4(c[0], c[1], c[2], c[3]));
            gui::text_wrapped(&format!(
                "{}  Edited by hand since the map was opened, and changed or removed here: {}. What was done to them would be lost.",
                icons::TRIANGLE_ALERT,
                v.by_hand.len()
            ));
            gui::pop_style_color(1);
            protect = styled::wide_button(
                &format!("{}  Protect them", icons::SHIELD),
                gui::content_region_avail().x,
                true,
                "Keeps them as they are, now and the next time",
            );
        }

        let by_hand = if protect { v.by_hand.clone() } else { vec![] };
        let changes = v.plan.changes();
        let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
        let tip = match (fresh, changes) {
            (false, _) => "The map's tiles changed since: generate again",
            (_, false) => "Nothing would change",
            _ => "Does it, as one step to undo",
        };
        let apply = styled::primary_button("Apply", half, fresh && changes, tip);
        gui::same_line();
        let cancel = styled::wide_button("Close", half, true, "Leaves the map as it is");

        if let Some(Row { id, at, .. }) = go {
            match id {
                Some(id) => {
                    crate::picked::select(e, self.shown, &[id]);
                    self.look_at = Some(id);
                }
                None => self.look_at_cell(e, (at.0 as i32, at.1 as i32)),
            }
        }

        if protect {
            let said = self::protect(e, self.shown, &by_hand, true);
            crate::armies::Armies::say(e, said);
        } else if apply {
            let said = self.apply_areas(e);
            crate::armies::Armies::say(e, said);
        } else if cancel {
            self.areas.preview = None;
        }
    }
}
