//! The Entities page's trees: what the left button does to a campaign map's forests (picking single trees, planting, the brush that
//! paints, thins out and clears them) and the page's panel. The trees themselves are the document's (`wce_terrain_editor::forest`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wce_editor::editor::Editor;
use wce_editor::pickers::matches;
use wce_editor::tool::{ViewportEvent, ViewportEventKind};
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain::forest::{EVERY_SEASON, Forest, TURNS, Tree, TreeId, model_key};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{item_tree, model_name, tree_item};
use wce_tile_editor::tile_document::context::Frame;

use crate::prop_models::CampaignTrees;
use crate::rows;

/// Where the game keeps the models of its campaign trees, as its tree lists write it.
const VEGETATION: &str = "RigidModels/campaign/vegetation/";

/// The spacing that plants as many trees as the game's own dense woods have: a fifth of one a cell, half of
/// them within 1.6 cells of another (Attila's map and TDD's).
const SPACING: f32 = 1.7;

/// How many places a dab tries for each tree it has room for.
const TRIES: f32 = 4.0;

/// The most places one dab tries.
const MOST_TRIES: usize = 20_000;

/// The list's height, pixels.
const LIST_HEIGHT: f32 = 240.0;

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

const ACTS: [(Act, &str, &str); 5] = [
    (Act::Select, "Select", "A click picks a tree, the gizmo moves and turns the picked ones"),
    (Act::Plant, "Plant", "A click plants one tree of the kinds chosen"),
    (Act::Paint, "Paint", "The brush plants a forest of the kinds chosen, at the spacing set, between the trees that are there"),
    (Act::Thin, "Thin out", "The brush takes away the trees nearer to another than the spacing"),
    (Act::Clear, "Clear", "The brush takes away every tree"),
];

/// A stroke of the brush.
struct Stroke {
    key: u64,

    /// The last dab, in cells.
    last: Option<(f64, f64)>,

    /// The trees it planted, by square of the spacing: the view's own index knows them a frame later.
    planted: HashMap<(i32, i32), Vec<(f32, f32)>>,
}

pub struct Trees {
    /// The Entities page shows the trees, not the props.
    pub on: bool,
    pub act: Act,

    /// The brush's radius and the trees' spacing, in cells.
    pub radius: f32,
    pub spacing: f32,

    /// The models planted, one of them by chance each time (as the game's files are looked for).
    pub models: BTreeSet<String>,
    pub removable: bool,
    pub seasons: u8,

    /// The brush thins out and clears the chosen models alone.
    pub chosen_only: bool,

    stroke: Option<Stroke>,
    strokes: u64,
    chance: Chance,
    filter: String,

    /// The game's tree models, by the packs they were listed from.
    game: Option<(u64, Vec<String>)>,

    /// Trees of the selection to be put on the ground.
    pub put_down: bool,
}

impl Default for Trees {
    fn default() -> Self {
        Self {
            on: false,
            act: Act::Select,
            radius: 8.0,
            spacing: SPACING,
            models: BTreeSet::new(),
            removable: false,
            seasons: EVERY_SEASON,
            chosen_only: false,
            stroke: None,
            strokes: 0,
            chance: Chance::default(),
            filter: String::new(),
            game: None,
            put_down: false,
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

impl Trees {
    pub fn brush(&self) -> bool {
        self.on && matches!(self.act, Act::Paint | Act::Thin | Act::Clear)
    }

    pub fn claims(&self) -> bool {
        self.on && self.act != Act::Select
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
                self.begin();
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

    pub fn begin(&mut self) {
        self.strokes += 1;
        self.stroke = Some(Stroke { key: 0x7ee5 << 40 | self.strokes, last: None, planted: HashMap::new() });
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
        if self.act == Act::Paint {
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
            if self.act == Act::Clear {
                gone.extend(ids);
                continue;
            }
            for id in ids {
                let Some(t) = forest.tree(id).filter(|_| !gone.contains(&id)) else { continue };
                let (x, y) = land.trees.cell(t.at);
                let close = |o: TreeId| o != id && !gone.contains(&o) && forest.tree(o).is_some();
                if land.trees.near(x, y, self.spacing).any(close) {
                    gone.insert(id);
                }
            }
        }
        let name = if self.act == Act::Clear { "clear trees" } else { "thin out trees" };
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
        if models.is_empty() { Err("choose the kinds of tree to plant in the Terrain panel".to_owned()) } else { Ok(models) }
    }

    /// Plants one tree at a cell.
    ///
    /// # Errors
    ///
    /// No kind chosen, a place no tree can stand at, or a map with no trees to edit.
    pub fn plant(&mut self, e: &mut Editor, doc: DocumentId, land: &Land, cell: (f64, f64)) -> Result<TreeId, String> {
        let models = self.planted_models()?;
        let model = models[self.chance.below(models.len())].clone();
        let new = self.new_tree();
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let forest = d.forest().ok_or("this map has no trees that can be edited")?.clone();
        let t =
            land.tree(d, &forest, (cell.0 as f32, cell.1 as f32), &new).ok_or("no tree can stand there: it is water, or off the map")?;
        d.edit_forest("plant a tree", 0, |f| f.add(&model, t))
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

    /// The page. `selected`: the trees picked.
    pub fn draw_section(&mut self, e: &mut Editor, doc: DocumentId) {
        let Some(forest) = e.docs.find_as::<MapDocument>(doc).and_then(|d| d.forest()).cloned() else {
            gui::text_wrapped("This map has no trees that can be edited.");
            self.act = Act::Select;
            return;
        };
        let width = gui::content_region_avail().x;
        // Two rows: five names are too many for one.
        for (row, acts) in [&ACTS[..2], &ACTS[2..]].into_iter().enumerate() {
            let (names, tips): (Vec<&str>, Vec<&str>) = acts.iter().map(|a| (a.1, a.2)).unzip();
            let at = acts.iter().position(|a| a.0 == self.act);
            if let Some(i) = styled::segmented_tips(&format!("tree_acts{row}"), &names, &tips, at, width) {
                self.act = acts[i].0;
            }
        }
        let plants = matches!(self.act, Act::Plant | Act::Paint);
        if self.brush() {
            rows::float("Radius", "The brush's, in map cells", &mut self.radius, 0.5, 64.0, "%.1f cells");
        }
        if matches!(self.act, Act::Paint | Act::Thin) {
            rows::float(
                "Spacing",
                "The least distance between two trees, in map cells (1.7 is as dense as the game's woods)",
                &mut self.spacing,
                0.4,
                16.0,
                "%.1f cells",
            );
        }
        if matches!(self.act, Act::Thin | Act::Clear) {
            rows::switch("The chosen kinds only", "Off: whatever its kind", &mut self.chosen_only);
        }

        let selected = selected_trees(e, doc);
        if self.act == Act::Select {
            self.draw_selected(e, doc, &forest, &selected);
        }

        gui::separator_text(if plants { "Kinds planted" } else { "Kinds" });
        self.draw_kinds(e, &forest);
        if plants {
            rows::switch(
                "Farmland clears them",
                "They go where a region's farmland spreads, as the game's light woods do",
                &mut self.removable,
            );
            let quarter = (width - 3.0 * gui::item_spacing().x) / 4.0;
            for (k, name) in crate::terry_view::SEASONS.iter().enumerate() {
                if k > 0 {
                    gui::same_line();
                }
                if styled::toggle_chip(&format!("tree_{name}"), name, self.seasons & 1 << k != 0, quarter, "Whether they stand in it") {
                    self.seasons ^= 1 << k;
                }
            }
        }
        gui::text_disabled(&format!("{} trees on the map", forest.standing()));
    }

    fn draw_selected(&mut self, e: &mut Editor, doc: DocumentId, forest: &Forest, selected: &[TreeId]) {
        let any = selected.iter().any(|id| forest.tree(*id).is_some());
        if !any {
            gui::text_wrapped("Click a tree on the map to select it, Shift+click for more. The Inspector has what it is.");
            return;
        }
        gui::text_disabled(&match selected.len() {
            1 => "1 tree selected".to_owned(),
            n => format!("{n} trees selected"),
        });
        let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
        self.put_down |= styled::wide_button(
            &format!("{}  To the ground", icons::ARROW_DOWN_TO_LINE),
            half,
            true,
            "Stands them on the ground under them",
        );
        gui::same_line();
        let one = self.models.iter().next().filter(|_| self.models.len() == 1).cloned();
        let tip = "Makes them of the kind chosen in the list below (one)";
        if styled::wide_button("Make them that kind", half, one.is_some(), tip)
            && let Some(m) = one
            && let Some(d) = e.docs.find_as_mut::<MapDocument>(doc)
            && let Err(err) = d.set_tree_models(selected, &listed(&m))
        {
            e.status(&err, true);
        }
        if styled::wide_button(&format!("{}  Duplicate", icons::COPY), half, true, "Copies of them, a cell to the east") {
            let said = crate::terry_ui::duplicate_selected(e, doc);
            crate::armies::Armies::say(e, said);
        }
        gui::same_line();
        if styled::wide_button(&format!("{}  Delete", icons::TRASH_2), half, true, "Takes them away") {
            let said = crate::terry_ui::delete_selected(e, doc);
            crate::armies::Armies::say(e, said);
        }
    }

    /// The models by their folder, which is a forest's kind: a click on it chooses or leaves them all.
    fn draw_kinds(&mut self, e: &Editor, forest: &Forest) {
        gui::set_next_item_width(-1.0);
        gui::input_text("##tree_filter", Some("type to search"), &mut self.filter, 128, 0);
        let words: Vec<String> = self.filter.split_whitespace().map(str::to_lowercase).collect();
        let mut standing: HashMap<String, usize> = HashMap::new();
        for k in &forest.kinds {
            *standing.entry(k.model()).or_default() += k.trees.len();
        }
        let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for m in self.known_models(e, forest) {
            if matches(&model_name(&m), &words) {
                let name = model_name(&m);
                let folder = name.split_once(" / ").map_or(name.as_str(), |n| n.0).to_owned();
                folders.entry(folder).or_default().push(m);
            }
        }
        if gui::begin_child("tree_kinds", gui::v2(0.0, LIST_HEIGHT), 1, 0) {
            if folders.is_empty() {
                gui::text_disabled("Nothing matches");
            }
            for (folder, models) in &folders {
                let all = models.iter().all(|m| self.models.contains(m));
                if gui::selectable(&format!("{}  {folder}##folder", icons::TREES), all, 0) {
                    for m in models {
                        if all {
                            self.models.remove(m)
                        } else {
                            self.models.insert(m.clone())
                        };
                    }
                }
                for m in models {
                    let on = self.models.contains(m);
                    let name = model_name(m);
                    let name = name.split_once(" / ").map_or(name.as_str(), |n| n.1);
                    let used = if standing.contains_key(m) { "" } else { "  (none on the map)" };
                    if gui::selectable(&format!("        {name}{used}##{m}"), on, 0) {
                        if on {
                            self.models.remove(m)
                        } else {
                            self.models.insert(m.clone())
                        };
                    }
                }
            }
        }
        gui::end_child();
    }
}

/// The trees picked in a document.
pub fn selected_trees(e: &Editor, doc: DocumentId) -> Vec<TreeId> {
    e.selection.items().iter().filter(|s| s.doc == doc).filter_map(|s| item_tree(s.item)).collect()
}

fn describe(e: &Editor, doc: DocumentId, id: TreeId) -> String {
    let item = SourceRef { doc, item: tree_item(id) };
    e.docs.find(doc).map(|d| d.describe(item)).unwrap_or_default()
}
