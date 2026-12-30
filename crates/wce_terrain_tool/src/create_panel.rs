//! The Create panel of a map: the tools' shared list (`wce_editor::create_list`) over what can be put on it. A campaign map takes the game's
//! vegetation, models and effects and the lightings it already has; a battle map its battle catchment areas and deployment zones. A click
//! on an entry starts placing it: it follows the mouse, each click on the map puts one down, Esc stops, and the Inspector has its settings.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_editor::create_list::{self, Category, CreateList, Footer, Item, Making, Marks, folder_order};
use wce_editor::editor::Editor;
use wce_editor::thumbnails::{Thumbnails, cache_dir};
use wce_editor::{gui, icons, styled, theme};
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, Payload, SourceRef, VfxEmitter};
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{item_tree, model_name};
use wce_tool_ui::placing::{AltChange, AltPlacing, PlaceChip, alt_status, placement_pill};
use wce_tool_ui::settings::{BrushCurve, BrushTable, ImageBrush, SavedBrush};

use crate::outline::{EFFECTS, LIGHTING, MODELS, folder_of};
use crate::prop_models::{mesh, move_to};
use crate::rows;
use crate::terry_view::Mode;
use crate::tool::TURN_STEP;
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

    /// Trees are painted by the brush; its radius and the trees' spacing (cells), and how many of a hundred *Thin out* takes away.
    pub tree_brush: bool,
    pub tree_radius: f32,
    pub tree_spacing: f32,
    pub tree_share: f32,

    /// The placement chips: new things stand on whatever is under the mouse, and are tilted to it.
    pub place_on_things: bool,
    pub place_tilted: bool,

    /// The sculpt brushes' (`wce_tool_ui::settings::BrushTable`).
    pub brush_curve: BrushCurve,
    pub brush_image: ImageBrush,
    pub brushes: std::collections::BTreeMap<String, SavedBrush>,
}

impl BrushTable for TerrainSettings {
    const ID: &'static str = TERRAIN_TOOL_ID;

    fn curve(&mut self) -> &mut BrushCurve {
        &mut self.brush_curve
    }

    fn image(&mut self) -> &mut ImageBrush {
        &mut self.brush_image
    }

    fn brushes(&mut self) -> &mut std::collections::BTreeMap<String, SavedBrush> {
        &mut self.brushes
    }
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
            tree_share: trees.share,
            place_on_things: false,
            place_tilted: false,
            brush_curve: BrushCurve::default(),
            brush_image: ImageBrush::default(),
            brushes: Default::default(),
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
    /// Of a type.
    BattleArea(String),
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
            Make::BattleArea(_) | Make::DeploymentZone => BATTLE[category].name,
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
            Make::BattleArea(kind) => format!("battle area|{kind}"),
            Make::DeploymentZone => "deployment zone".to_owned(),
        }
    }

    fn icon(&self) -> &'static str {
        match &self.make {
            Make::Forest(..) => icons::TREES,
            Make::DeploymentZone => icons::FLAG,
            Make::BattleArea(_) => icons::SWORDS,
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
    let battle = entries.first().is_some_and(|en| matches!(en.make, Make::BattleArea(_) | Make::DeploymentZone));
    if battle { &BATTLE } else { &CAMPAIGN }
}

fn key(model: &str) -> String {
    model.to_lowercase().replace('\\', "/")
}

/// The panel's, between frames.
#[derive(Default)]
pub struct CreateUi {
    /// What is placed held by Alt; the thing under a pixel of the viewport (Entity: Above); the placement chips' width.
    alt: Option<AltHeld>,
    surface: Option<((i32, i32), Option<Spot>)>,
    chips_width: f32,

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

/// A place something is put at (the view's units), and the way up there.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    pub at: Float3,
    normal: Float3,
}

/// What is placed held by Alt: where, and what the mouse does to it from which size.
#[derive(Clone, Copy, Debug)]
struct AltHeld {
    spot: Spot,
    by: AltPlacing,
    size: f32,
}

/// The least and most size of a prop or an effect.
const SIZES: (f32, f32) = (0.01, 10.0);

fn turn_row(turn: &mut f64) {
    let mut deg = *turn as f32;
    if rows::float("Turn", "About its upright (R / Shift+R, Alt + mouse)", &mut deg, 0.0, 360.0, "%.0f°") {
        *turn = f64::from(deg.round());
    }
}

/// The `ECTransform` rotation (degrees) of how a thing stands; one that is only turned keeps its turn as it is.
fn rotation_of(m: &Float4x4, turn: f64) -> [f64; 3] {
    if m.m[1][1] > 0.999_999 {
        return [0.0, turn, 0.0];
    }
    let mut columns = [0.0; 16];
    for c in 0..3 {
        (0..3).for_each(|r| columns[c * 4 + r] = m.m[r][c]);
    }
    wce_terrain_io::built::turn_and_scale(&columns).0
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
        let mut types = d.area_types();
        if types.is_empty() {
            types.push("land_normal".to_owned());
        }
        let areas = types.into_iter().map(|t| Entry::new(0, &t.clone(), "Battle catchment areas", Make::BattleArea(t), false));
        return std::iter::once(Entry::new(0, "Deployment zone", "", Make::DeploymentZone, false)).chain(areas).collect();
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
        let stamp = (self.shown, mount, self.outline.values_version + d.area_types().len() as u64);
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
            self.trees.share = s.tree_share.clamp(1.0, 100.0);
            self.create.list.grid = s.create_grid;
            // With nothing used yet, the list of every type is empty.
            self.create.list.category = (s.create_recent.is_empty() && s.create_favourites.is_empty()).then_some(0);
            self.create.settings = Some(s);
        }
        self.create.settings.get_or_insert_default()
    }

    pub(super) fn keep_settings(&mut self, e: &mut Editor) {
        let trees = (self.trees.by_brush, self.trees.radius, self.trees.spacing, self.trees.share);
        let s = self.settings(e);
        (s.tree_brush, s.tree_radius, s.tree_spacing, s.tree_share) = trees;
        let s = s.clone();
        e.update_tool_settings(TERRAIN_TOOL_ID, |kept: &mut TerrainSettings| {
            // The brushes keep theirs themselves.
            let was = std::mem::take(kept);
            *kept = TerrainSettings { brush_curve: was.brush_curve, brush_image: was.brush_image, brushes: was.brushes, ..s };
        });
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
        (self.create.alt, self.create.surface) = (None, None);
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
                Make::BattleArea(kind) => {
                    self.terry.area.clone_from(kind);
                    self.terry.mode = Mode::NewBca;
                }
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
        } else if let Some((turn, _)) = self.terry.turn_and_size() {
            *turn = (*turn + f64::from(steps) * f64::from(TURN_STEP)).rem_euclid(360.0);
        }
    }

    /// Whether what is placed can stand on other things: a prop or an effect.
    fn places_on_things(&self) -> bool {
        matches!(self.terry.mode, Mode::NewProp | Mode::NewVfx) && !self.trees.claims()
    }

    /// With Entity: Above: the surface under the mouse, found again when it moved.
    pub(super) fn hover_surface(&mut self, e: &mut Editor, ev: &wce_editor::tool::ViewportEvent) {
        if !self.places_on_things() || !self.settings(e).place_on_things {
            self.create.surface = None;
            return;
        }
        if self.create.surface.is_none_or(|s| s.0 != (ev.x, ev.y)) {
            let hit = wce_editor::viewport::surface_under(e, ev.x, ev.y, &|_| false).map(|h| Spot { at: h.point, normal: h.normal });
            self.create.surface = Some(((ev.x, ev.y), hit));
        }
    }

    /// Where a click puts what is placed: where Alt holds it, on the thing under the mouse (Entity: Above), or on the ground.
    pub(super) fn spot(&self) -> Option<Spot> {
        if let Some(a) = &self.create.alt {
            return Some(a.spot);
        }
        if let Some((_, Some(hit))) = self.create.surface {
            return Some(hit);
        }
        let (x, z) = self.cursor.map(|c| (f64::from(c.0.x), f64::from(c.0.z)))?;
        let h = |x: f64, z: f64| self.view.ground_at(x, z);
        const R: f64 = 16.0;
        let normal = Float3::new(h(x - R, z) - h(x + R, z), 2.0 * R as f32, h(x, z - R) - h(x, z + R));
        Some(Spot { at: Float3::new(x as f32, h(x, z), z as f32), normal })
    }

    /// How what is placed stands at a spot: turned, and tilted to it when it is to be. Without its size and place.
    fn standing(&self, turn: f64, spot: &Spot) -> Float4x4 {
        use wce_foundation::math::{Double3, Double3x3};
        let mut r = Double3x3::rotation_y(turn.to_radians());
        if self.terry.mode == Mode::NewProp && self.create.settings.as_ref().is_some_and(|s| s.place_tilted) {
            let n = spot.normal;
            r = wce_tile_editor::tile_document::tilt_to(Double3::new(f64::from(n.x), f64::from(n.y), f64::from(n.z))) * r;
        }
        let mut m = Float4x4::IDENTITY;
        for (to, from) in m.m.iter_mut().zip(&r.m) {
            to.iter_mut().zip(from).for_each(|(to, &from)| *to = from as f32);
        }
        m
    }

    /// The `ECTransform` rotation of what is placed at a spot.
    pub(super) fn standing_rotation(&mut self, spot: &Spot) -> [f64; 3] {
        let Some(turn) = self.terry.turn_and_size().map(|t| *t.0) else { return [0.0; 3] };
        rotation_of(&self.standing(turn, spot), turn)
    }

    /// Per frame while placing: Alt held keeps what is placed where it was when Alt went down and turns it with the mouse, with Ctrl too
    /// sizes it, as the Tile tool does (`wce_tool_ui::placing`). A click places it there.
    pub(super) fn alt_making(&mut self, e: &Editor) {
        let io = gui::io();
        let held = io.KeyAlt && (e.viewport.hovered || self.create.alt.is_some());
        let tree = self.trees.claims() && !self.trees.brush();
        let now = if tree {
            self.trees.next_turn().map(|t| (t, 1.0))
        } else if self.trees.claims() {
            None
        } else {
            self.terry.turn_and_size().map(|(t, s)| (*t as f32, *s))
        };
        let Some((turn, size)) = now.filter(|_| held) else {
            self.create.alt = None;
            return;
        };

        // Alt with the mouse is not a trip to the menu bar.
        gui::cancel_alt_menu_toggle();
        let x = io.MousePos.x;
        if self.create.alt.as_ref().is_none_or(|a| a.by.scaling != io.KeyCtrl) {
            // Ctrl pressed or let go while Alt is held: the other change starts from here.
            let Some(spot) = self.spot() else { return };
            self.create.alt = Some(AltHeld { spot, by: AltPlacing::new(x, turn, io.KeyCtrl), size });
        }
        let Some(a) = self.create.alt else { return };
        if tree && a.by.scaling {
            self.said = Some("the game's trees have no size of their own".to_owned());
            return;
        }

        let steps = (if tree { 60.0 } else { TURN_STEP }, e.viewport.snap_scale);
        let change = a.by.change(x, io.DisplayFramebufferScale.x, io.KeyShift || tree, steps.0, steps.1);
        match change {
            AltChange::Turn(deg) if tree => self.trees.set_next_turn(deg),
            AltChange::Turn(deg) => {
                if let Some((turn, _)) = self.terry.turn_and_size() {
                    *turn = f64::from(deg.round()).rem_euclid(360.0);
                }
            }
            AltChange::Scale(f) => {
                if let Some((_, size)) = self.terry.turn_and_size() {
                    *size = (a.size * f).clamp(SIZES.0, SIZES.1);
                }
            }
        }
        self.said = Some(alt_status(change, steps.0, steps.1));
    }

    /// The chips at the top right of the viewport while something is placed.
    pub(super) fn draw_placement_chips(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        let (things, trees) = (self.places_on_things(), self.trees.claims());
        if !things && !trees {
            return;
        }
        let s = self.settings(e).clone();
        let mut groups = vec![];
        if things {
            groups.push(vec![
                PlaceChip {
                    on: !s.place_on_things,
                    icon: icons::MOUNTAIN,
                    id: "surfaceLandscape",
                    tip: "Landscape: Above: stands on the ground",
                },
                PlaceChip {
                    on: s.place_on_things,
                    icon: icons::BOXES,
                    id: "surfaceEntity",
                    tip: "Entity: Above: on whatever is under the mouse (a building, a rock; the ground where nothing is)",
                },
            ]);
        }
        if self.terry.mode == Mode::NewProp && !trees {
            groups.push(vec![
                PlaceChip {
                    on: !s.place_tilted,
                    icon: icons::ARROW_BIG_UP,
                    id: "rotationNone",
                    tip: "Free: as you turn it (R / Shift+R, Alt + mouse); not tilted",
                },
                PlaceChip {
                    on: s.place_tilted,
                    icon: icons::ROTATE_3D,
                    id: "rotationSurface",
                    tip: "Follow surface: tilted to the surface under it (its turn kept)",
                },
            ]);
        }
        if trees {
            let brush = self.trees.brush();
            groups.push(vec![
                PlaceChip { on: !brush, icon: icons::TREE_PINE, id: "vegsingle", tip: "One tree per click" },
                PlaceChip {
                    on: brush,
                    icon: icons::BRUSH,
                    id: "vegbrush",
                    tip: "Brush: paint trees (Ctrl + drag takes them away); its settings are in the Inspector",
                },
            ]);
        }

        e.viewport.tool_chips_width += 4.0 + self.create.chips_width;
        let top = e.viewport.chips_top;
        let size = gui::v2(size.x - e.viewport.chips_width - 4.0, size.y);
        let picked = placement_pill(origin, size, top, &mut self.create.chips_width, &groups);
        let s = self.settings(e);
        match picked {
            Some("surfaceLandscape") => s.place_on_things = false,
            Some("surfaceEntity") => s.place_on_things = true,
            Some("rotationNone") => s.place_tilted = false,
            Some("rotationSurface") => s.place_tilted = true,
            Some(way) => self.trees.set_brush(way == "vegbrush"),
            None => return,
        }
        self.create.surface = None;
        self.keep_settings(e);
    }

    fn making_hint(&self) -> String {
        match self.terry.mode {
            _ if self.trees.brush() => "Drag over the map; Ctrl + drag takes trees away".to_owned(),
            Mode::NewDeploymentZone => format!("{} points: click the first one again to finish", self.terry.points.len()),
            Mode::NewBca => match self.terry.area_tile() {
                Some(tile) => format!("On {tile}"),
                None => "Click the map to place".to_owned(),
            },
            Mode::NewEnvironmentVolume => "Click the map to place".to_owned(),
            _ if self.trees.claims() => "Click to place; Alt turns".to_owned(),
            _ => "Click to place; Alt turns, Ctrl + Alt sizes".to_owned(),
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
                rows::float("Size", "Times the model's own (Ctrl + Alt + mouse)", &mut new.scale, SIZES.0, SIZES.1, "%.2f");
                turn_row(&mut new.turn);
                rows::switch("The next one turned by chance", "Off: turned as this one", &mut new.any_turn);
            }
            Mode::NewVfx => {
                rows::float("Size", "Times the effect's own (Ctrl + Alt + mouse)", &mut new.vfx_scale, SIZES.0, SIZES.1, "%.2f");
                turn_row(&mut new.vfx_turn);
            }
            Mode::NewEnvironmentVolume => {
                rows::float("Whole within", "Where the lighting is all its own", &mut new.radii[0], 0.0, 400.0, "%.0f");
                rows::float("Fades until", "Where it has gone (0: it is the whole map's)", &mut new.radii[1], 0.0, 400.0, "%.0f");
            }
            Mode::NewBca => {
                gui::text_wrapped(
                    "Over a tile of its type it goes to the tile's centre. It is made with the deployment zones the generator gives it \
                     there, and is protected from Generate.",
                );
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
        self.alt_making(e);
        let spot = self.spot().filter(|_| e.viewport.hovered && self.making().is_some());
        let at = spot.map(|s| s.at);
        let Some(tf) = e.docs.find_as::<MapDocument>(self.shown).map(|d| d.terry_frame) else {
            return self.create.preview.show(e, 0, None);
        };
        self.terry.hover = at.map(|p| tf.from_frame(f64::from(p.x), f64::from(p.z)).into());
        if let Some(d) = e.docs.find_as::<MapDocument>(self.shown) {
            self.terry.follow_area(d);
        }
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
                let k = k * self.terry.new.vfx_scale;
                let vfx = VfxEmitter { effect: self.terry.new.vfx.clone(), scale: k, mesh: None, started: false };
                Some((Payload::VfxEmitter(vfx), self.terry.new.vfx_turn, k))
            }
            _ => None,
        };
        let what = spot.zip(what).map(|(s, (payload, turn, size))| {
            let mut world = self.standing(turn, &s);
            for (row, p) in world.m.iter_mut().zip([s.at.x, s.at.y, s.at.z]) {
                row[..3].iter_mut().for_each(|v| *v *= size);
                row[3] = p;
            }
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

#[cfg(test)]
mod placing_tests {
    use super::*;

    #[test]
    fn a_tilted_prop_is_saved_as_it_is_shown() {
        let mut t = TerrainTool::default();
        t.terry.mode = Mode::NewProp;
        let slope = Spot { at: Float3::default(), normal: Float3::new(-0.4, 1.0, 0.7) };
        t.terry.new.turn = 125.0;
        // Upright: the turn alone, to the letter.
        assert_eq!(t.standing_rotation(&slope), [0.0, 125.0, 0.0]);

        t.create.settings = Some(TerrainSettings { place_tilted: true, ..Default::default() });
        for turn in [0.0, 40.0, 125.0, 250.0, 359.0] {
            t.terry.new.turn = turn;
            let shown = t.standing(turn, &slope);
            let up = Float3::new(shown.m[0][1], shown.m[1][1], shown.m[2][1]);
            let n = (0.4f32 * 0.4 + 1.0 + 0.7 * 0.7).sqrt();
            assert!((up.x + 0.4 / n).abs() < 1e-5 && (up.y - 1.0 / n).abs() < 1e-5 && (up.z - 0.7 / n).abs() < 1e-5, "{up:?}");

            // As the export makes its matrix.
            let r = t.standing_rotation(&slope).map(|v| v.to_string()).join(" ");
            let xml = format!(
                "<project version=\"3\"><scene version=\"10\"><entity id=\"1\" name=\"p\"><components><ECTransform rotation=\"{r}\" scale=\"1 1 1\" active=\"true\" position=\"0 0 0\"/></components><children/></entity></scene></project>"
            );
            let p = TerryProject::parse(xml.into_bytes()).unwrap();
            let m = wce_terrain_io::attila::campaign::matrix(&p, p.entity(1).unwrap());
            for c in 0..3 {
                for k in 0..3 {
                    assert!((m[c * 4 + k] - shown.m[k][c]).abs() < 1e-4, "turn {turn}: {m:?} {shown:?}");
                }
            }
        }
    }
}
