//! The trees being made: what the left button does to a campaign map's forests once a tree is chosen in the Create panel (planting one, the
//! brush that paints, thins out and clears them) and the settings of that. The trees themselves are the document's
//! (`wce_terrain_editor::forest`).

use std::collections::{BTreeSet, HashMap, HashSet};

use wce_editor::editor::Editor;
use wce_editor::tool::{ViewportEvent, ViewportEventKind};
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain::forest::{EVERY_SEASON, Forest, TURNS, Tree, TreeId, model_key};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{model_name, tree_item};
use wce_tile_editor::tile_document::context::Frame;

use crate::prop_models::CampaignTrees;
use crate::rows;

/// Where the game keeps the models of its campaign trees, as its tree lists write it.
pub const VEGETATION: &str = "RigidModels/campaign/vegetation/";

/// The spacing that plants as many trees as the game's own dense woods have: a fifth of one a cell, half of
/// them within 1.6 cells of another (Attila's map and TDD's).
const SPACING: f32 = 1.7;

/// How many places a dab tries for each tree it has room for.
const TRIES: f32 = 4.0;

/// The most places one dab tries.
const MOST_TRIES: usize = 20_000;

/// Numbers by chance: the same ones each time the editor is started.
pub struct Chance(u64);

impl Default for Chance {
    fn default() -> Self {
        Self(0x9e37_79b9_7f4a_7c15)
    }
}

impl Chance {
    /// 0 .. 1, without 1 (splitmix64).
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ z >> 31) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

/// What the left button does to the trees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Act {
    #[default]
    Select,
    Plant,
    Paint,
    Thin,
    Clear,
}

/// The brush's.
const BRUSHES: [(Act, &str, &str); 3] = [
    (Act::Paint, "Paint", "The brush plants a forest of the kinds chosen, at the spacing set, between the trees that are there"),
    (Act::Thin, "Thin out", "The brush takes away a share of the trees it goes over: again over the same place, a share of those left"),
    (Act::Clear, "Clear", "The brush takes away every tree"),
];

/// A stroke of the brush.
struct Stroke {
    key: u64,

    act: Act,

    /// Thinning: the trees it went over already, and what of the next one is to go (each adds the share; at 1 it goes).
    judged: HashSet<TreeId>,
    owed: f32,

    /// The last dab, in cells.
    last: Option<(f64, f64)>,

    /// The trees it planted, by square of the spacing: the view's own index knows them a frame later.
    planted: HashMap<(i32, i32), Vec<(f32, f32)>>,
}

pub struct Trees {
    pub act: Act,

    /// Trees are painted, not planted one by one.
    pub by_brush: bool,

    /// The brush's radius and the trees' spacing, in cells.
    pub radius: f32,
    pub spacing: f32,

    /// How many trees of a hundred thinning takes away.
    pub share: f32,

    /// The models planted, one of them by chance each time (as the game's files are looked for).
    pub models: BTreeSet<String>,
    pub removable: bool,
    pub seasons: u8,

    /// The brush thins out and clears the chosen models alone.
    pub chosen_only: bool,

    stroke: Option<Stroke>,
    strokes: u64,
    pub(crate) chance: Chance,

    /// The tree a click plants next.
    next: Option<(String, u8)>,

    /// The game's tree models, by the packs they were listed from.
    game: Option<(u64, Vec<String>)>,
}

impl Default for Trees {
    fn default() -> Self {
        Self {
            act: Act::Select,
            by_brush: false,
            radius: 8.0,
            spacing: SPACING,
            share: 30.0,
            models: BTreeSet::new(),
            removable: false,
            seasons: EVERY_SEASON,
            chosen_only: false,
            stroke: None,
            strokes: 0,
            chance: Chance::default(),
            next: None,
            game: None,
        }
    }
}

/// Where the brush works: the map's frame, the view's trees and its ground.
pub struct Land<'a> {
    pub frame: &'a Frame,
    pub trees: &'a CampaignTrees,
    pub ground: &'a dyn Fn(f64, f64) -> f32,
}

impl Land<'_> {
    /// The tree at a cell of the map, on the ground drawn there; none in the water or off the map.
    fn tree(&self, d: &MapDocument, forest: &Forest, cell: (f32, f32), new: &Tree) -> Option<Tree> {
        let (x, z) = self.frame.from_map.apply(f64::from(cell.0), f64::from(cell.1));
        let y = (self.ground)(x, z);
        let (e, s) = d.view_to_trees(forest, x, z);
        if y <= self.frame.sea_y() || !forest.inside(e, s) {
            return None;
        }
        let mut t = Tree { at: [e, 0.0, s], ..*new };
        t.at[1] = (f64::from(y) * d.terry_frame.unit - d.lift_at(forest, t.at)) as f32;
        Some(t)
    }
}

/// A model's path as a tree list writes it: its folder's own separator last.
fn listed(model: &str) -> String {
    let rest = model.strip_prefix(&VEGETATION.to_lowercase()).unwrap_or(model);
    if rest.len() == model.len() {
        return model.to_owned();
    }
    match rest.rsplit_once('/') {
        Some((folder, name)) => format!("{VEGETATION}{folder}\\{name}"),
        None => format!("{VEGETATION}{rest}"),
    }
}

/// The models directly in a folder, of the ones known (both as the game's files are looked for), as a tree list writes them.
pub fn models_in(known: &[String], folder: &str) -> Vec<String> {
    known.iter().filter(|m| m.rsplit_once('/').is_some_and(|(f, _)| f == folder)).map(|m| listed(m)).collect()
}

impl Trees {
    pub fn brush(&self) -> bool {
        matches!(self.act, Act::Paint | Act::Thin | Act::Clear)
    }

    pub fn claims(&self) -> bool {
        self.act != Act::Select
    }

    pub fn painting(&self) -> bool {
        self.stroke.is_some()
    }

    /// The left button over the map, at `at` in the view: whether it was the trees', and what to say.
    pub fn input(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        ev: &ViewportEvent,
        at: Option<(f64, f64)>,
        land: Option<Land>,
    ) -> (bool, Option<Result<String, String>>) {
        use ViewportEventKind as K;
        if ev.button != 0 {
            return (false, None);
        }
        let cell = at.zip(land.as_ref()).map(|(p, l)| l.frame.cell_of(p.0, p.1));
        match ev.kind {
            K::Press => {
                let Some((cell, land)) = cell.zip(land) else { return (true, None) };
                if self.act == Act::Plant {
                    return (true, Some(self.plant(e, doc, &land, cell).map(|id| format!("planted a {}", describe(e, doc, id)))));
                }
                self.begin(if ev.ctrl { Act::Clear } else { self.act });
                (true, self.dab_to(e, doc, &land, cell).err().map(Err))
            }
            K::Drag => {
                let Some((cell, land)) = cell.zip(land).filter(|_| self.painting()) else { return (true, None) };
                (true, self.dab_to(e, doc, &land, cell).err().map(Err))
            }
            K::Release => {
                self.end(e, doc);
                (true, None)
            }
            _ => (matches!(ev.kind, K::Click), None),
        }
    }

    /// A stroke of the brush that does `act`.
    pub fn begin(&mut self, act: Act) {
        self.strokes += 1;
        // (The first tree a stroke goes over goes, so that no stroke over trees does nothing.)
        let (judged, owed) = (HashSet::new(), 1.0);
        self.stroke = Some(Stroke { key: 0x7ee5 << 40 | self.strokes, act, judged, owed, last: None, planted: HashMap::new() });
    }

    pub fn end(&mut self, e: &mut Editor, doc: DocumentId) {
        if self.stroke.take().is_some()
            && let Some(d) = e.docs.find_as_mut::<MapDocument>(doc)
        {
            d.end_forest_stroke();
        }
    }

    /// Dabs from the last one to a cell, half the radius apart, as one edit.
    ///
    /// # Errors
    ///
    /// The map has no trees to edit, or no kind is chosen to paint with.
    pub fn dab_to(&mut self, e: &mut Editor, doc: DocumentId, land: &Land, cell: (f64, f64)) -> Result<(), String> {
        let Some(mut stroke) = self.stroke.take() else { return Ok(()) };
        let step = f64::from(self.radius).max(0.5) / 2.0;
        let dabs: Vec<(f64, f64)> = match stroke.last {
            None => vec![cell],
            Some(from) => {
                let (dx, dy) = (cell.0 - from.0, cell.1 - from.1);
                let n = (dx.hypot(dy) / step) as usize;
                (1..=n).map(|i| i as f64 * step / dx.hypot(dy)).map(|t| (from.0 + dx * t, from.1 + dy * t)).collect()
            }
        };
        stroke.last = dabs.last().copied().or(stroke.last);
        let done = self.dabs(e, doc, land, &dabs, &mut stroke);
        self.stroke = done.is_ok().then_some(stroke);
        done
    }

    fn dabs(&mut self, e: &mut Editor, doc: DocumentId, land: &Land, dabs: &[(f64, f64)], stroke: &mut Stroke) -> Result<(), String> {
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let forest = d.forest().ok_or("this map has no trees that can be edited")?.clone();
        let r = self.radius;
        if stroke.act == Act::Paint {
            let models = self.planted_models()?;
            let mut new = vec![];
            for c in dabs {
                let (cx, cy) = (c.0 as f32, c.1 as f32);
                let tries = (std::f32::consts::PI * r * r / (self.spacing * self.spacing) * TRIES).ceil() as usize;
                for _ in 0..tries.clamp(1, MOST_TRIES) {
                    let (a, q) = (self.chance.next() as f32 * std::f32::consts::TAU, (self.chance.next() as f32).sqrt() * r);
                    let at = (cx + a.cos() * q, cy + a.sin() * q);
                    if !self.room(land.trees, &forest, stroke, at) {
                        continue;
                    }
                    let Some(t) = land.tree(d, &forest, at, &self.new_tree()) else { continue };
                    stroke.planted.entry(self.square(at)).or_default().push(at);
                    new.push((models[self.chance.below(models.len())].clone(), t));
                }
            }
            return d.edit_forest("paint trees", stroke.key, |f| new.into_iter().try_for_each(|(m, t)| f.add(&m, t).map(|_| ())));
        }

        let chosen: Vec<bool> = forest.kinds.iter().map(|k| !self.chosen_only || self.models.contains(&k.model())).collect();
        let mut gone = BTreeSet::new();
        for c in dabs {
            let (cx, cy) = (c.0 as f32, c.1 as f32);
            let ids = land.trees.near(cx, cy, r).filter(|id| chosen.get(id.kind as usize) == Some(&true));
            // Those another stroke of this frame took away already are not in the forest any more.
            let ids: Vec<TreeId> = ids.filter(|id| forest.tree(*id).is_some()).collect();
            if stroke.act == Act::Clear {
                gone.extend(ids);
                continue;
            }
            for id in ids {
                if !stroke.judged.insert(id) {
                    continue;
                }
                if stroke.owed >= 1.0 {
                    stroke.owed -= 1.0;
                    gone.insert(id);
                }
                stroke.owed += self.share / 100.0;
            }
        }
        let name = if stroke.act == Act::Clear { "clear trees" } else { "thin out trees" };
        d.edit_forest(name, stroke.key, |f| {
            gone.iter().for_each(|id| {
                f.delete(*id);
            });
            Ok(())
        })
    }

    fn square(&self, at: (f32, f32)) -> (i32, i32) {
        ((at.0 / self.spacing).floor() as i32, (at.1 / self.spacing).floor() as i32)
    }

    /// Whether no tree stands within the spacing of a cell.
    fn room(&self, trees: &CampaignTrees, forest: &Forest, stroke: &Stroke, at: (f32, f32)) -> bool {
        let (sx, sy) = self.square(at);
        let near = |p: &(f32, f32)| (p.0 - at.0).hypot(p.1 - at.1) < self.spacing;
        let mut squares = (-1..=1).flat_map(|y| (-1..=1).map(move |x| (sx + x, sy + y)));
        !squares.any(|s| stroke.planted.get(&s).is_some_and(|l| l.iter().any(near)))
            && !trees.near(at.0, at.1, self.spacing).any(|id| forest.tree(id).is_some())
    }

    fn new_tree(&mut self) -> Tree {
        let turn = self.chance.below(usize::from(TURNS)) as u8;
        Tree { at: [0.0; 3], removable: u8::from(self.removable), turn, seasons: self.seasons, gone: false }
    }

    fn planted_models(&self) -> Result<Vec<String>, String> {
        if self.seasons & EVERY_SEASON == 0 {
            return Err("choose a season the trees stand in".to_owned());
        }
        let models: Vec<String> = self.models.iter().map(|m| listed(m)).collect();
        if models.is_empty() { Err("choose the kinds of tree to plant in the Create panel".to_owned()) } else { Ok(models) }
    }

    /// Plants one tree at a cell.
    ///
    /// # Errors
    ///
    /// No kind chosen, a place no tree can stand at, or a map with no trees to edit.
    pub fn plant(&mut self, e: &mut Editor, doc: DocumentId, land: &Land, cell: (f64, f64)) -> Result<TreeId, String> {
        self.planted_models()?;
        let (model, turn) = self.next().ok_or("choose the kinds of tree to plant in the Create panel")?;
        let (model, new) = (listed(&model), Tree { turn, ..self.new_tree() });
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let forest = d.forest().ok_or("this map has no trees that can be edited")?.clone();
        let t =
            land.tree(d, &forest, (cell.0 as f32, cell.1 as f32), &new).ok_or("no tree can stand there: it is water, or off the map")?;
        let planted = d.edit_forest("plant a tree", 0, |f| f.add(&model, t))?;
        self.next = None;
        Ok(planted)
    }

    /// The game's tree models and the forest's own.
    pub fn known_models(&mut self, e: &Editor, forest: &Forest) -> Vec<String> {
        if let Some(files) = e.files()
            && self.game.as_ref().is_none_or(|(id, _)| *id != files.mount_id())
        {
            let list = files.list(&VEGETATION.to_lowercase(), "rigid_model_v2").iter().map(|m| model_key(m)).collect();
            self.game = Some((files.mount_id(), list));
        }
        let mut all: BTreeSet<String> = self.game.iter().flat_map(|(_, l)| l.iter().cloned()).collect();
        all.extend(forest.kinds.iter().map(|k| k.model()));
        all.into_iter().collect()
    }

    /// Whether trees are planted one by one, or by the brush.
    pub fn set_brush(&mut self, on: bool) {
        self.by_brush = on;
        if self.claims() {
            self.act = if on { Act::Paint } else { Act::Plant };
        }
    }

    /// Plants trees of these models from now on.
    pub fn start(&mut self, models: impl IntoIterator<Item = String>) {
        self.models = models.into_iter().collect();
        self.act = if self.by_brush { Act::Paint } else { Act::Plant };
    }

    /// The tree a click plants next: its model and turn, by chance.
    pub fn next(&mut self) -> Option<(String, u8)> {
        if self.next.as_ref().is_none_or(|(m, _)| !self.models.contains(m)) {
            let k = self.chance.below(self.models.len());
            let turn = self.chance.below(usize::from(TURNS)) as u8;
            self.next = self.models.iter().nth(k).map(|m| (m.clone(), turn));
        }
        self.next.clone()
    }

    /// Turns the next tree by sixths.
    pub fn turn_next(&mut self, by: i32) {
        if let Some((_, turn)) = &mut self.next {
            *turn = (i32::from(*turn) + by).rem_euclid(i32::from(TURNS)) as u8;
        }
    }

    /// The next tree's turn (degrees), of the sixths of a circle a tree has.
    pub fn next_turn(&mut self) -> Option<f32> {
        self.next().map(|(_, t)| f32::from(t) * 360.0 / f32::from(TURNS))
    }

    pub fn set_next_turn(&mut self, deg: f32) {
        if let Some((_, turn)) = &mut self.next {
            *turn = (deg * f32::from(TURNS) / 360.0).round().rem_euclid(f32::from(TURNS)) as u8;
        }
    }

    /// What is planted and how, in the Inspector while it is. Whether a setting that is kept changed.
    pub fn draw_settings(&mut self) -> bool {
        let width = gui::content_region_avail().x;
        let was = (self.by_brush, self.radius, self.spacing, self.share);
        let ways = ["One by one", "Brush"];
        let tips = ["A click plants one tree", "A drag plants a wood of them; Ctrl + drag takes trees away"];
        if let Some(i) = styled::segmented_tips("tree_ways", &ways, &tips, Some(usize::from(self.by_brush)), width) {
            self.set_brush(i == 1);
        }
        if self.brush() {
            let (names, tips): (Vec<&str>, Vec<&str>) = BRUSHES.iter().map(|a| (a.1, a.2)).unzip();
            let at = BRUSHES.iter().position(|a| a.0 == self.act);
            if let Some(i) = styled::segmented_tips("tree_acts", &names, &tips, at, width) {
                self.act = BRUSHES[i].0;
            }
            rows::float("Radius", "The brush's, in map cells", &mut self.radius, 0.5, 64.0, "%.1f cells");
        }
        if self.act == Act::Thin {
            rows::float("Take away", "The share of the trees a stroke takes away", &mut self.share, 1.0, 100.0, "%.0f%%");
        }
        if self.act == Act::Paint {
            let tip = "The least distance between two trees, in map cells (1.7 is as dense as the game's woods)";
            rows::float("Spacing", tip, &mut self.spacing, 0.4, 16.0, "%.1f cells");
        }
        if matches!(self.act, Act::Thin | Act::Clear) {
            rows::switch("The chosen kinds only", "Off: whatever its kind", &mut self.chosen_only);
        }

        if matches!(self.act, Act::Plant | Act::Paint) {
            let tip = "They go where a region's farmland spreads, as the game's light woods do";
            rows::switch("Farmland clears them", tip, &mut self.removable);
            let half = (width - gui::item_spacing().x) / 2.0;
            for (k, name) in crate::terry_view::SEASONS.iter().enumerate() {
                if k % 2 == 1 {
                    gui::same_line();
                }
                if styled::toggle_chip(&format!("tree_{name}"), name, self.seasons & 1 << k != 0, half, "Whether they stand in it") {
                    self.seasons ^= 1 << k;
                }
            }
        }

        gui::separator_text("Kinds");
        let mut gone = None;
        for m in &self.models {
            if gui::small_button(&format!("{}##{m}", icons::X)) {
                gone = Some(m.clone());
            }
            if gui::is_item_hovered() {
                gui::set_tooltip("No longer this kind");
            }
            gui::same_line();
            gui::text(&model_name(m));
        }
        if let Some(m) = gone.filter(|_| self.models.len() > 1) {
            self.models.remove(&m);
        }
        gui::text_wrapped("Ctrl + click a tree in the Create panel to add its kind, or take it off.");
        was != (self.by_brush, self.radius, self.spacing, self.share)
    }
}

fn describe(e: &Editor, doc: DocumentId, id: TreeId) -> String {
    let item = SourceRef { doc, item: tree_item(id) };
    e.docs.find(doc).map(|d| d.describe(item)).unwrap_or_default()
}
