//! The Create panel of a map: the tools' shared list (`wce_editor::create_list`) over what can be put on it. A campaign map takes the game's
//! vegetation, models and effects and the lightings it already has; a battle map its battle catchment areas and deployment zones. A click
//! on an entry starts placing it: it follows the mouse, each click on the map puts one down, Esc stops, and the Inspector has its settings.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_editor::create_list::{self, Category, CreateList, Footer, Item, Making, Marks, folder_order};
use wce_editor::editor::Editor;
use wce_editor::thumbnails::{Thumbnails, cache_dir};
use wce_editor::{gui, icons, styled, theme};
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, Payload, SourceRef, VfxEmitter};
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{item_tree, model_name};

use crate::outline::{EFFECTS, LIGHTING, MODELS, folder_of};
use crate::prop_models::{mesh, move_to};
use crate::rows;
use crate::terry_view::Mode;
use crate::tool::{TERRAIN_TOOL_ID, TerrainTool};

/// The fields of the settings kept per game: the entries are one game's.
pub const GAME_FIELDS: &[&str] = &["create_favourites", "create_recent"];

/// The Terrain tool's settings: the `[tools.terrain]` table.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainSettings {
    pub create_favourites: Vec<String>,
    pub create_recent: Vec<String>,
    pub create_grid: bool,

    /// Trees are painted by the brush; its radius and the trees' spacing (cells).
    pub tree_brush: bool,
    pub tree_radius: f32,
    pub tree_spacing: f32,
}

impl Default for TerrainSettings {
    fn default() -> Self {
        let trees = crate::trees::Trees::default();
        Self {
            create_favourites: vec![],
            create_recent: vec![],
            create_grid: false,
            tree_brush: trees.by_brush,
            tree_radius: trees.radius,
            tree_spacing: trees.spacing,
        }
    }
}

const RECENT_KEPT: usize = 12;

/// A campaign map's categories.
const CAMPAIGN: [Category; 4] = [
    Category { name: "Vegetation", icon: icons::TREE_PINE, empty: None },
    Category { name: "Models", icon: icons::BOX, empty: None },
    Category { name: "Effects", icon: icons::SPARKLES, empty: None },
    Category { name: "Lighting", icon: icons::SUN, empty: None },
];

/// A battle map's.
const BATTLE: [Category; 1] = [Category { name: "Gameplay", icon: icons::SWORDS, empty: None }];

/// Where the game keeps its campaign maps' models, and its effects.
const GAME_MODELS: &str = "rigidmodels/campaign/";
const GAME_EFFECTS: &str = "vfx/";

/// What an entry makes: of a model, an effect, a lighting; a tree, or every tree of a forest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Make {
    Prop(String),
    Effect(String),
    Lighting(String),
    Tree(String),
    Forest(String, Vec<String>),
    BattleArea,
    DeploymentZone,
}

#[derive(Clone, Debug)]
pub struct Entry {
    category: usize,
    label: String,
    folder: String,
    search: String,
    pub make: Make,

    /// The map has one already.
    there: bool,
}

impl Entry {
    fn new(category: usize, label: &str, folder: &str, make: Make, there: bool) -> Self {
        let what = match make {
            Make::BattleArea | Make::DeploymentZone => BATTLE[category].name,
            _ => CAMPAIGN[category].name,
        };
        let search = format!("{label} {folder} {what}").to_lowercase();
        Self { category, label: label.to_owned(), folder: folder.to_owned(), search, make, there }
    }

    /// The tree models it adds to those planted.
    fn trees(&self) -> Option<Vec<String>> {
        match &self.make {
            Make::Tree(m) => Some(vec![m.clone()]),
            Make::Forest(_, models) => Some(models.clone()),
            _ => None,
        }
    }
}

impl Item for Entry {
    fn category(&self) -> usize {
        self.category
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn id(&self) -> String {
        match &self.make {
            Make::Prop(m) => format!("prop|{}", key(m)),
            Make::Effect(v) => format!("effect|{v}"),
            Make::Lighting(l) => format!("lighting|{l}"),
            Make::Tree(m) => format!("tree|{m}"),
            Make::Forest(name, _) => format!("forest|{name}"),
            Make::BattleArea => "battle area".to_owned(),
            Make::DeploymentZone => "deployment zone".to_owned(),
        }
    }

    fn icon(&self) -> &'static str {
        match &self.make {
            Make::Forest(..) => icons::TREES,
            Make::DeploymentZone => icons::FLAG,
            Make::BattleArea => icons::SWORDS,
            _ => CAMPAIGN[self.category].icon,
        }
    }

    fn folder(&self) -> &str {
        &self.folder
    }

    fn search(&self) -> &str {
        &self.search
    }

    fn marked(&self) -> bool {
        self.there
    }

    fn pictured(&self) -> bool {
        matches!(self.make, Make::Prop(_) | Make::Tree(_))
    }
}

/// The first number of an entity's attribute.
fn number(p: &TerryProject, x: &TerryEntity, component: &str, attr: &str) -> Option<f32> {
    p.component(x, component).and_then(|c| p.doc.get(c, attr))?.split_whitespace().next()?.parse().ok()
}

fn categories(entries: &[Entry]) -> &'static [Category] {
    let battle = entries.first().is_some_and(|en| matches!(en.make, Make::BattleArea | Make::DeploymentZone));
    if battle { &BATTLE } else { &CAMPAIGN }
}

fn key(model: &str) -> String {
    model.to_lowercase().replace('\\', "/")
}

/// The panel's, between frames.
#[derive(Default)]
pub struct CreateUi {
    pub list: CreateList,

    /// The entries, and what they were made of: the document, the game's files, what the map has.
    entries: Option<((DocumentId, u64, u64), Arc<Vec<Entry>>)>,
    version: u64,

    /// The game's campaign models and effects, by the packs they were listed from.
    game: Option<(u64, Vec<String>, Vec<String>)>,
    settings: Option<TerrainSettings>,
    thumbs: Thumbnails,

    /// What is placed, by its entry's name.
    making: Option<String>,
    preview: Preview,
}

/// What follows the mouse.
#[derive(Default)]
struct Preview {
    layer: LayerId,
    entity: EntityId,
}

impl Preview {
    fn show(&mut self, e: &mut Editor, doc: DocumentId, what: Option<(Float4x4, Payload)>) {
        let Some((world, payload)) = what else {
            if self.layer != 0 {
                e.scene.remove_layer(self.layer);
                *self = Self::default();
            }
            return;
        };
        if self.layer == 0 || e.scene.layer(self.layer).is_none() {
            self.layer = e.scene.add_layer(doc, "terrain preview");
            self.entity = 0;
            if let Some(l) = e.scene.layer_mut(self.layer) {
                l.locked = true;
            }
        }
        match e.scene.find(self.entity).map(|x| (x.world == world, x.payload == payload)) {
            Some((true, true)) => {}
            Some((false, true)) => move_to(&mut e.scene, self.entity, world),
            there => {
                if there.is_some() {
                    e.scene.remove(self.entity);
                }
                self.entity = e.scene.add(self.layer, world, payload, SourceRef { doc, item: u64::MAX });
            }
        }
    }
}

/// What can be made on a map. `models`, `effects`: the game's; `trees`: its tree models and the map's.
fn entries_of(d: &MapDocument, outline: &crate::outline::Outline, models: &[String], effects: &[String], trees: Vec<String>) -> Vec<Entry> {
    use std::collections::{BTreeMap, HashSet};
    if d.project().is_some() && !d.terry_frame.y_from_lf {
        return vec![
            Entry::new(0, "Battle catchment area", "", Make::BattleArea, false),
            Entry::new(0, "Deployment zone", "", Make::DeploymentZone, false),
        ];
    }
    let mut out = vec![];
    if let Some(forest) = d.forest() {
        let there: HashSet<String> = forest.kinds.iter().filter(|k| k.standing() > 0).map(|k| k.model()).collect();
        let mut forests: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for m in trees {
            let name = model_name(&m);
            let (folder, own) = name.split_once(" / ").unwrap_or(("", &name));
            forests.entry(folder.to_owned()).or_default().push(m.clone());
            let on = there.contains(&m);
            out.push(Entry::new(0, own, folder, Make::Tree(m), on));
        }
        for (name, models) in forests.into_iter().filter(|f| f.1.len() > 1) {
            let on = models.iter().any(|m| there.contains(m));
            out.push(Entry::new(0, &format!("forest: {name}"), "Forests", Make::Forest(name.clone(), models), on));
        }
    }
    if d.project().is_some() {
        // As the map writes them, the game's others as its files are named.
        let own: Vec<&str> = outline.values(MODELS).collect();
        let known: HashSet<String> = own.iter().map(|m| key(m)).collect();
        let others = models.iter().filter(|m| !known.contains(&key(m)));
        for (m, on) in own.into_iter().map(|m| (m, true)).chain(others.map(|m| (m.as_str(), false))) {
            let (folder, name) = folder_of(m);
            out.push(Entry::new(1, &name, &folder, Make::Prop(m.to_owned()), on));
        }
        let own: HashSet<&str> = outline.values(EFFECTS).collect();
        let others = effects.iter().map(String::as_str).filter(|v| !own.contains(v));
        for (v, on) in own.iter().map(|v| (*v, true)).chain(others.map(|v| (v, false))) {
            out.push(Entry::new(2, v, if on { "On the map" } else { "The game's" }, Make::Effect(v.to_owned()), on));
        }
        for l in outline.values(LIGHTING) {
            let name = l.rsplit(['/', '\\']).next().unwrap_or(l);
            out.push(Entry::new(3, name, "", Make::Lighting(l.to_owned()), true));
        }
    }
    out.sort_by_cached_key(|en| (en.category, folder_order(&en.folder), en.label.to_lowercase()));
    out
}

impl TerrainTool {
    fn create_entries(&mut self, e: &Editor) -> Arc<Vec<Entry>> {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return Arc::default() };
        let files = e.files();
        let mount = files.as_ref().map_or(0, |f| f.mount_id());
        let stamp = (self.shown, mount, self.outline.values_version);
        if let Some((s, entries)) = &self.create.entries
            && *s == stamp
        {
            return entries.clone();
        }
        wce_foundation::wce_prof!("terrain.create_entries");
        if let Some(files) = files.filter(|_| self.create.game.as_ref().is_none_or(|g| g.0 != mount)) {
            let effect = |v: &String| v.strip_prefix(GAME_EFFECTS)?.strip_suffix(".xml").map(str::to_owned);
            let effects = files.list(GAME_EFFECTS, "xml").iter().filter_map(effect).collect();
            // The trees are the forest's.
            let mut models = files.list(GAME_MODELS, "rigid_model_v2");
            models.retain(|m| !m.starts_with(&crate::trees::VEGETATION.to_lowercase()));
            self.create.game = Some((mount, models, effects));
        }
        let trees = d.forest().map(|f| self.trees.known_models(e, f)).unwrap_or_default();
        let none = vec![];
        let (models, effects) = self.create.game.as_ref().map_or((&none, &none), |g| (&g.1, &g.2));
        let entries = Arc::new(entries_of(d, &self.outline, models, effects, trees));
        self.create.entries = Some((stamp, entries.clone()));
        self.create.version += 1;
        entries
    }

    fn settings(&mut self, e: &Editor) -> &mut TerrainSettings {
        if self.create.settings.is_none() {
            let s = e.tool_settings::<TerrainSettings>(TERRAIN_TOOL_ID);
            (self.trees.by_brush, self.trees.radius, self.trees.spacing) = (s.tree_brush, s.tree_radius, s.tree_spacing);
            self.create.list.grid = s.create_grid;
            // With nothing used yet, the list of every type is empty.
            self.create.list.category = (s.create_recent.is_empty() && s.create_favourites.is_empty()).then_some(0);
            self.create.settings = Some(s);
        }
        self.create.settings.get_or_insert_default()
    }

    pub(super) fn keep_settings(&mut self, e: &mut Editor) {
        let trees = (self.trees.by_brush, self.trees.radius, self.trees.spacing);
        let s = self.settings(e);
        (s.tree_brush, s.tree_radius, s.tree_spacing) = trees;
        let s = s.clone();
        e.update_tool_settings(TERRAIN_TOOL_ID, |kept: &mut TerrainSettings| *kept = s);
    }

    /// What is being placed, by name.
    pub(crate) fn making(&self) -> Option<String> {
        if self.trees.claims() {
            let mut models = self.trees.models.iter();
            return match (models.next(), models.next()) {
                (Some(m), None) => Some(model_name(m).rsplit(" / ").next().unwrap_or_default().to_owned()),
                (None, _) => Some("trees".to_owned()),
                _ => self.create.making.clone().or_else(|| Some(format!("{} kinds of tree", self.trees.models.len()))),
            };
        }
        self.create.making.clone().filter(|_| self.terry.claims_left_button() && self.terry.mode != Mode::EditPoints)
    }

    /// Stops placing, painting trees or editing points.
    pub(crate) fn stop_making(&mut self, e: &mut Editor) {
        self.trees.end(e, self.shown);
        self.trees.act = crate::trees::Act::Select;
        self.terry.mode = Mode::Select;
        self.terry.points.clear();
        (self.terry.picked, self.terry.hover, self.create.making) = (None, None, None);
    }

    /// Places what an entry is of from now on. `keep_focus`: the keyboard stays where it is.
    fn start_making(&mut self, e: &mut Editor, en: &Entry, keep_focus: bool) {
        self.settings(e);
        // Ctrl: one kind of tree more, or less.
        if let Some(models) = en.trees().filter(|_| gui::io().KeyCtrl && self.trees.claims()) {
            if !models.iter().all(|m| self.trees.models.contains(m)) {
                self.trees.models.extend(models);
            } else if self.trees.models.len() > models.len() {
                // The last kind stays.
                self.trees.models.retain(|m| !models.contains(m));
            }
            let n = self.trees.models.len();
            self.create.making = Some(format!("{n} kinds of tree"));
        } else {
            self.stop_making(e);
            self.leave_brush(e);
            self.create.making = Some(en.label.clone());
            match &en.make {
                Make::Prop(m) => {
                    // As large as one the map has.
                    if let Some(p) = e.docs.find_as::<MapDocument>(self.shown).and_then(|d| d.project()).filter(|_| en.there)
                        && let Some(x) = p.entities.iter().find(|x| matches!(p.kind(x), EntityKind::Prop(own) if own == *m))
                        && let Some(size) = number(p, x, "ECTransform", "scale")
                    {
                        self.terry.new.scale = size;
                    }
                    self.terry.new.model.clone_from(m);
                    self.terry.mode = Mode::NewProp;
                    self.terry.any_turn();
                }
                Make::Effect(v) => {
                    self.terry.new.vfx.clone_from(v);
                    self.terry.mode = Mode::NewVfx;
                }
                Make::Lighting(l) => {
                    self.terry.new.lighting.clone_from(l);
                    self.terry.mode = Mode::NewEnvironmentVolume;
                }
                Make::Tree(_) | Make::Forest(..) => self.trees.start(en.trees().unwrap_or_default()),
                Make::BattleArea => self.terry.mode = Mode::NewBca,
                Make::DeploymentZone => self.terry.mode = Mode::NewDeploymentZone,
            }
        }
        create_list::made(&mut self.settings(e).create_recent, en.id(), RECENT_KEPT);
        self.keep_settings(e);
        if !keep_focus {
            e.pending_focus = Some("Inspector".to_owned());
        }
    }

    /// Starts placing the entry that has all of the words, by its name or path (a script).
    ///
    /// # Errors
    ///
    /// None has them, or several do and none is named so.
    pub(crate) fn make_by_name(&mut self, e: &mut Editor, words: &[String]) -> Result<String, String> {
        let entries = self.create_entries(e);
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let whole = words.join(" ");
        let found: Vec<&Entry> = entries.iter().filter(|en| words.iter().all(|w| en.search.contains(w) || en.id().contains(w))).collect();
        let en = match &found[..] {
            [] => return Err("nothing to make has these words".to_owned()),
            [one] => one,
            _ => found.iter().find(|en| en.label.to_lowercase() == whole).ok_or_else(|| {
                let some: Vec<String> = found.iter().take(12).map(|en| en.id()).collect();
                format!("{} entries have these words: {}", found.len(), some.join(", "))
            })?,
        };
        self.start_making(e, en, true);
        Ok(format!("placing {}", en.label))
    }

    /// Places more like the first one picked.
    pub(crate) fn place_more(&mut self, e: &mut Editor) {
        let doc = self.shown;
        let Some(item) = e.selection.items().iter().find(|s| s.doc == doc).map(|s| s.item) else { return };
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return };
        let (mut tree, mut size) = (None, None);
        let make = if let Some(id) = item_tree(item) {
            let Some((t, kind)) = d.forest().and_then(|f| Some((*f.tree(id)?, f.kinds.get(id.kind as usize)?))) else { return };
            tree = Some(t);
            Make::Tree(kind.model())
        } else {
            let Some((p, x)) = d.project().and_then(|p| Some((p, p.entity(item)?))) else { return };
            match p.kind(x) {
                EntityKind::Prop(m) => {
                    size = number(p, x, "ECTransform", "scale");
                    Make::Prop(m)
                }
                EntityKind::Vfx(v) => Make::Effect(v),
                EntityKind::EnvironmentVolume(l) => {
                    let r = |a: &str| number(p, x, "ECEnvironmentVolume", a).unwrap_or(0.0);
                    self.terry.new.radii = [r("inner_radius"), r("outer_radius")];
                    Make::Lighting(l)
                }
                _ => return,
            }
        };
        let label = match &make {
            Make::Tree(m) => model_name(m),
            Make::Prop(m) => folder_of(m).1,
            Make::Effect(v) => v.clone(),
            Make::Lighting(l) => l.rsplit(['/', '\\']).next().unwrap_or(l).to_owned(),
            _ => return,
        };
        self.start_making(e, &Entry::new(0, &label, "", make, true), false);
        if let Some(t) = tree {
            (self.trees.removable, self.trees.seasons) = (t.removable != 0, t.seasons);
        }
        if let Some(size) = size {
            self.terry.new.scale = size;
        }
    }

    /// Turns what is placed by steps.
    pub(crate) fn turn_making(&mut self, steps: i32) {
        if self.trees.claims() {
            self.trees.turn_next(steps);
        } else if self.terry.mode == Mode::NewProp {
            self.terry.new.turn = (self.terry.new.turn + f64::from(steps) * 15.0).rem_euclid(360.0);
        }
    }

    fn making_hint(&self) -> String {
        match self.terry.mode {
            _ if self.trees.brush() => "Drag over the map; Ctrl + drag takes trees away".to_owned(),
            Mode::NewDeploymentZone => format!("{} points: click the first one again to finish", self.terry.points.len()),
            Mode::NewVfx | Mode::NewEnvironmentVolume | Mode::NewBca => "Click the map to place".to_owned(),
            _ => "Click the map to place; R / Shift+R turn it".to_owned(),
        }
    }

    /// The settings of what is placed, in the Inspector. Whether something is.
    pub(crate) fn inspect_making(&mut self, e: &mut Editor) -> bool {
        let Some(name) = self.making() else { return false };
        gui::text(&format!("New: {name}"));
        gui::separator();
        let new = &mut self.terry.new;
        match self.terry.mode {
            _ if self.trees.claims() => {
                if self.trees.draw_settings() {
                    self.keep_settings(e);
                }
            }
            Mode::NewProp => {
                rows::float("Size", "Times the model's own", &mut new.scale, 0.01, 10.0, "%.2f");
                let mut turn = new.turn as f32;
                if rows::float("Turn", "About its upright (R / Shift+R)", &mut turn, 0.0, 360.0, "%.0f°") {
                    new.turn = f64::from(turn.round());
                }
                rows::switch("The next one turned by chance", "Off: turned as this one", &mut new.any_turn);
            }
            Mode::NewEnvironmentVolume => {
                rows::float("Whole within", "Where the lighting is all its own", &mut new.radii[0], 0.0, 400.0, "%.0f");
                rows::float("Fades until", "Where it has gone (0: it is the whole map's)", &mut new.radii[1], 0.0, 400.0, "%.0f");
            }
            Mode::NewDeploymentZone => {
                gui::text_wrapped("It belongs to the battle catchment area selected, or to the one its first point is in.");
                let can = self.terry.points.len() >= 3;
                if styled::wide_button("Finish the zone", gui::content_region_avail().x, can, "Joins the last point to the first") {
                    let said = self.terry.finish_zone(e, self.shown);
                    e.status(&said, false);
                }
            }
            _ => {}
        }
        gui::separator();
        gui::text_disabled(&self.making_hint());
        if styled::wide_button("Stop", gui::content_region_avail().x, true, "Goes back to selecting (Esc)") {
            self.stop_making(e);
        }
        true
    }

    /// What is placed, under the mouse, as a click would put it.
    pub(crate) fn follow_making(&mut self, e: &mut Editor) {
        let at = self.cursor.map(|c| c.0).filter(|_| e.viewport.hovered && self.making().is_some());
        let Some(tf) = e.docs.find_as::<MapDocument>(self.shown).map(|d| d.terry_frame) else {
            return self.create.preview.show(e, 0, None);
        };
        self.terry.hover = at.map(|p| tf.from_frame(f64::from(p.x), f64::from(p.z)).into());
        let k = (1.0 / tf.unit) as f32;
        // Its payload, turn (degrees) and size.
        let what = match self.terry.mode {
            _ if at.is_none() || self.trees.brush() => None,
            _ if self.trees.claims() => self.trees.next().map(|(model, turn)| {
                let turn = f64::from(turn) * 360.0 / f64::from(wce_terrain::forest::TURNS);
                (mesh(model, None), turn, tree_size(e))
            }),
            Mode::NewProp => Some((mesh(key(&self.terry.new.model), None), self.terry.new.turn, self.terry.new.scale * k)),
            Mode::NewVfx => {
                let vfx = VfxEmitter { effect: self.terry.new.vfx.clone(), scale: k, mesh: None, started: false };
                Some((Payload::VfxEmitter(vfx), 0.0, k))
            }
            _ => None,
        };
        let what = at.zip(what).map(|(p, (payload, turn, size))| {
            let (s, c) = (turn.to_radians().sin() as f32 * size, turn.to_radians().cos() as f32 * size);
            let mut world = Float4x4::IDENTITY;
            world.m[0] = [c, 0.0, s, p.x];
            world.m[1] = [0.0, size, 0.0, self.view.ground_at(f64::from(p.x), f64::from(p.z))];
            world.m[2] = [-s, 0.0, c, p.z];
            (world, payload)
        });
        self.create.preview.show(e, self.shown, what);
        self.create.thumbs.update(e);
    }

    fn thumbnail(&mut self, e: &mut Editor, en: &Entry, first: bool) -> Option<wce_editor::images::ImageRef> {
        let (Make::Prop(model) | Make::Tree(model)) = &en.make else { return None };
        let dir = cache_dir(e);
        let thumbs = &mut self.create.thumbs;
        if thumbs.dir != dir {
            *thumbs = Thumbnails::default();
            thumbs.dir = dir;
        }
        let id = picture_id(en);
        let img = thumbs.get(e, &id);
        if img.is_none() && !thumbs.known(&id) {
            // As large as the trees' shader draws it, whatever its matrix says: the camera goes by the matrix.
            let size = if matches!(en.make, Make::Tree(_)) { tree_size(e) } else { 1.0 };
            let mut world = Float4x4::IDENTITY;
            (0..3).for_each(|i| world.m[i][i] = size);
            thumbs.request(&id, vec![(world, mesh(key(model), None))], first);
        }
        img
    }

    fn thumbnail_tooltip(&mut self, e: &mut Editor, en: &Entry) {
        let img = self.thumbnail(e, en, true);
        if !(en.pictured() || en.there) || !gui::begin_tooltip() {
            return;
        }
        match img {
            _ if !en.pictured() => {}
            Some(img) => gui::image(img.id, gui::v2(img.w as f32, img.h as f32)),
            None if self.create.thumbs.failed(&picture_id(en)) => gui::text_disabled("no model to show"),
            None => gui::text_disabled("making the thumbnail..."),
        }
        if en.there {
            gui::text_colored(theme::palette().success, "The map has it already");
        }
        gui::end_tooltip();
    }

    pub(crate) fn draw_create_panel(&mut self, e: &mut Editor) {
        gui::set_next_window_size(gui::v2(360.0, 480.0), gui::COND_FIRST_USE_EVER);
        self.dock_left();
        if !gui::begin("Create", None, 0) {
            gui::end();
            return;
        }
        if self.shown == 0 {
            gui::text_disabled("Open a map first.");
            gui::end();
            return;
        }
        let entries = self.create_entries(e);
        if entries.is_empty() {
            gui::text_wrapped("Nothing can be put on this map: it has only its built files.");
            gui::end();
            return;
        }

        let s = self.settings(e).clone();
        let thumbs = &self.create.thumbs;
        let busy = thumbs.busy().then_some(Making { made: thumbs.made, asked: thumbs.asked });
        let making = self.making();
        let footer =
            making.clone().map(|label| Footer { label, drawing: self.terry.mode == Mode::NewDeploymentZone, hint: self.making_hint() });
        let tips = (
            "Searches every type: Enter places the first found (Space in the viewport opens a quick add).\n\
             Ctrl + click on a tree while trees are placed adds its kind to them.",
            "Renders a picture of every model and tree the list shows (filter it first: there are thousands), kept in the cache folder. \
             Hover an entry to see its picture; one hovered without a picture is made then.",
        );
        let marks = Marks { favourites: &s.create_favourites, recent: &s.create_recent };
        let version = self.create.version;
        // The other kind of map has other categories.
        let types = categories(&entries);
        if types.len() == 1 || self.create.list.category.is_some_and(|c| c >= types.len()) {
            self.create.list.category = Some(0);
        }
        let asked = self.create.list.draw(&entries, version, types, marks, making.as_deref(), footer, busy, tips);
        if let Some(i) = asked.hovered.filter(|_| !s.create_grid) {
            self.thumbnail_tooltip(e, &entries[i]);
        }
        gui::end();

        if let Some(on) = asked.grid {
            self.create.list.grid = on;
            self.settings(e).create_grid = on;
            self.keep_settings(e);
        }
        if asked.cancel {
            self.create.thumbs.cancel();
        }
        for i in asked.picture {
            self.thumbnail(e, &entries[i], false);
        }
        for i in asked.seen {
            if let Some(img) = self.thumbnail(e, &entries[i], false) {
                self.create.list.pictures.insert(entries[i].id(), img);
            }
        }
        if asked.stop {
            self.stop_making(e);
        }
        if let Some(i) = asked.star {
            create_list::star(&mut self.settings(e).create_favourites, entries[i].id());
            self.keep_settings(e);
        }
        if let Some(i) = asked.start {
            self.create.list.refocus = asked.entered && gui::io().KeyCtrl && entries[i].trees().is_some();
            self.start_making(e, &entries[i], self.create.list.refocus);
        }
    }

    pub(crate) fn draw_quick_add(&mut self, e: &mut Editor) {
        if !self.create.list.quick_shown() || self.shown == 0 {
            return;
        }
        let entries = self.create_entries(e);
        let recent = self.settings(e).create_recent.clone();
        let stays = |en: &Entry| gui::io().KeyCtrl && en.trees().is_some();
        let version = self.create.version;
        if let Some((i, stays)) = self.create.list.draw_quick_add(&entries, version, categories(&entries), &recent, stays) {
            self.start_making(e, &entries[i], stays);
        }
    }
}

/// The scene's units a unit of a tree's model.
fn tree_size(e: &Editor) -> f32 {
    crate::prop_models::TREE_SIZE / e.scene.game_units.max(1e-9)
}

/// The id an entry's thumbnail is kept by (`campaign|` before: trees out of the picture, white grounds).
fn picture_id(en: &Entry) -> String {
    format!("campaign_map|{}", en.id())
}
