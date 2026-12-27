//! A campaign map's props in the view, by entity: each read once, read again when an edit changes it, and drawn (or not) on its own.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use wce_foundation::id_hash::IdMap;
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{LayerId, RenderScene};
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject};
use wce_vfs::files::Files;

use super::forest::TREE_REACH;
use super::{Seen, Stand, Standing, View, group_key, mesh};
use crate::squares::Squares;

/// How far from the camera's target the large props are gathered (world units): the game draws a large one at any distance
/// (`CAMPAIGN_PROP_DISPLAY::update_props_from_list`), to the far plane 120 ahead of the eye (`CampaignTrees::prop_drawn`), the eye some
/// 50 units from the target; the trees' reach.
const LARGE_PROP_REACH: f64 = TREE_REACH as f64;

/// A prop is large when its model's bounds' half-diagonal times its transform's largest axis scale is over this (world units;
/// `campaign_prop_large_size_threshold`, 1.0): drawn at any distance (flag 0x80, `CAMPAIGN_PROP_DISPLAY::update_props_from_list`).
const PROP_LARGE_SIZE_THRESHOLD: f32 = 1.0;

/// The half-diagonal of the rigid model at `path`'s bounds (the union of its meshes' boxes); none: unread.
fn model_half_diagonal(files: &dyn wce_vfs::files::Files, path: &str) -> Option<f32> {
    let bytes = files.read(path).ok()?;
    let model = wce_formats::rigid_model::decode(&bytes).ok()?;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for block in model.lods().iter().flat_map(|l| l.mesh_blocks()) {
        let (a, b) = (block.mesh().min_bb(), block.mesh().max_bb());
        for i in 0..3 {
            lo[i] = lo[i].min(a[i]);
            hi[i] = hi[i].max(b[i]);
        }
    }

    (lo[0] <= hi[0]).then(|| 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt())
}

/// A prop: its key (a `.terry` entity's id, else MARKER_KEY | its record), `.terry` position, model and transform (`campaign::matrix`'s
/// layout), and the item a click selects (u64::MAX: none).
struct Prop {
    key: u64,
    at: [f64; 3],
    model: String,
    matrix: [f32; 16],
    item: u64,

    /// The seasons it shows in (`ECSeasonMask`, the markers' `seasons`: spring 1, summer 2, autumn 4, winter 8): main_attila_map's
    /// fallen leaves are autumn's alone, many of its animals spring's (the game's spring frame draws no leaves).
    seasons: u32,
}

/// The key of a prop of the packs' markers.
const MARKER_KEY: u64 = 1 << 59;

/// The props of a campaign map's `prop_marker.markers` in the packs (records with a `transform`, their group's key the model).
fn marker_props(bytes: &[u8]) -> Vec<Prop> {
    use wce_formats::markers::{MarkersFile, Value};
    let Ok(f) = MarkersFile::parse(bytes) else { return vec![] };
    let mut model_of = vec![String::new(); f.records.len()];
    for g in f.groups.iter().flatten() {
        let key = group_key(&g.key);
        for &i in &g.indices {
            if let Some(m) = model_of.get_mut(i as usize) {
                m.clone_from(&key);
            }
        }
    }

    model_of
        .into_iter()
        .enumerate()
        .filter(|(_, m)| !m.is_empty())
        .filter_map(|(i, model)| {
            let fields = f.fields(i).ok()?;
            let Some(Value::Matrix(matrix)) = fields.iter().find(|(n, _)| *n == "transform").map(|(_, v)| v.clone()) else { return None };
            let at = [f64::from(matrix[12]), f64::from(matrix[13]), f64::from(matrix[14])];
            let seasons = fields
                .iter()
                .find(|(n, _)| *n == "seasons")
                .and_then(|(_, v)| match v {
                    Value::U32(s) => Some(*s),
                    Value::U8(s) => Some(u32::from(*s)),
                    _ => None,
                })
                .unwrap_or(15);
            Some(Prop { key: MARKER_KEY | i as u64, at, model: model.to_lowercase().replace('\\', "/"), matrix, item: u64::MAX, seasons })
        })
        .collect()
}

impl Prop {
    fn of_entity(p: &TerryProject, x: &TerryEntity) -> Option<Self> {
        match p.kind(x) {
            EntityKind::Prop(model) if !model.is_empty() => Some(Self {
                key: x.id,
                at: p.world_position(x.id),
                model: model.to_lowercase().replace('\\', "/"),
                matrix: wce_terrain_io::attila::campaign::matrix(p, x),
                item: x.id,
                seasons: wce_terrain_io::attila::campaign::seasons(p, x),
            }),
            _ => None,
        }
    }

    /// Whether it is large (`PROP_LARGE_SIZE_THRESHOLD`) with its model's half-diagonal.
    fn large(&self, half_diagonal: f32) -> bool {
        let m = &self.matrix;
        let scale = (0..3).map(|c| (m[c * 4].powi(2) + m[c * 4 + 1].powi(2) + m[c * 4 + 2].powi(2)).sqrt()).fold(0.0f32, f32::max);
        half_diagonal * scale > PROP_LARGE_SIZE_THRESHOLD
    }
}

/// Models' half-diagonals read on a thread (none: not readable).
type Sizes = Arc<OnceLock<Vec<(String, Option<f32>)>>>;

/// What the props' models are, each looked at once.
#[derive(Default)]
struct Models {
    /// Half-diagonals, and the props waiting for one that is not known yet.
    sizes: HashMap<String, Option<f32>>,
    waiting: HashMap<String, Vec<u64>>,
    asked: Option<Sizes>,

    /// Whether a model has a clip of its own: the prop moves.
    moves: HashMap<String, bool>,
}

struct Known {
    revision: u64,
    list: IdMap<u64, Prop>,

    /// By their places (the `.terry`'s units), and the large ones again.
    near: Squares,
    large: Squares,
}

impl Known {
    fn put(&mut self, prop: Prop, models: &mut Models, files: Option<&dyn Files>) {
        let at = [prop.at[0], prop.at[2]];
        self.near.put(prop.key, at);
        match models.sizes.get(&prop.model) {
            Some(size) if size.is_some_and(|h| prop.large(h)) => self.large.put(prop.key, at),
            Some(_) => self.large.take(prop.key),
            None => {
                self.large.take(prop.key);
                models.waiting.entry(prop.model.clone()).or_default().push(prop.key);
            }
        }
        if !models.moves.contains_key(&prop.model) {
            let moves = wce_render::animated_prop::clip_path(&prop.model).is_some_and(|c| files.is_some_and(|f| f.exists(&c)));
            models.moves.insert(prop.model.clone(), moves);
        }
        self.list.insert(prop.key, prop);
    }

    fn take(&mut self, key: u64) {
        self.list.remove(&key);
        self.near.take(key);
        self.large.take(key);
    }
}

#[derive(Default)]
pub struct Props {
    known: Option<Known>,
    models: Models,
    pub standing: Standing,
    seen: Option<Seen>,

    /// Those near the camera that move (a model with its own clip: the fauna, `wce_render::animated_prop`): posed every frame
    /// (`PropModels::pose_animated`), not drawn as models.
    pub animated: BTreeMap<u64, (Float4x4, String)>,
}

impl Props {
    /// Takes in what was done to the scene: the props it touched. A map without a `.terry` has its packs' markers.
    fn follow(&mut self, v: &View, files: Option<&dyn Files>) -> Vec<u64> {
        let revision = v.d.terry_revision.now();
        if self.known.as_ref().is_some_and(|k| k.revision == revision) {
            return vec![];
        }
        wce_foundation::wce_prof!("props.index");
        let project = v.d.project();
        if let Some(k) = &mut self.known
            && let Some(changes) = v.d.scene_since(k.revision)
        {
            k.revision = revision;
            let Some(p) = project else { return vec![] };
            for id in changes.all() {
                match p.entity(id).and_then(|x| Prop::of_entity(p, x)) {
                    Some(prop) => k.put(prop, &mut self.models, files),
                    None => k.take(id),
                }
            }
            return changes.all().collect();
        }

        let list = match project {
            Some(p) => p.entities.iter().filter_map(|x| Prop::of_entity(p, x)).collect(),
            None => {
                let (_, name) = crate::tool::map_kind(&v.d.name);
                let bytes = files.and_then(|f| f.read(&format!("terrain/campaigns/{name}/prop_marker.markers")).ok());
                bytes.map_or_else(Vec::new, |b| marker_props(&b))
            }
        };
        let side = 16.0 * v.tf.cell;
        let mut k = Known { revision, list: IdMap::default(), near: Squares::new(side), large: Squares::new(side * 4.0) };
        list.into_iter().for_each(|prop| k.put(prop, &mut self.models, files));
        let was = self.known.replace(k).map(|k| k.list.into_keys().collect::<Vec<_>>()).unwrap_or_default();
        was.into_iter().chain(self.known.iter().flat_map(|k| k.list.keys().copied())).collect()
    }

    /// The sizes of the models not known yet, asked for on a thread; those that came: the props that turn out large.
    fn follow_sizes(&mut self, files: Option<Arc<dyn Files>>) -> Vec<u64> {
        let mut found = vec![];
        if let Some(sizes) = self.models.asked.as_ref().and_then(|a| a.get()).cloned() {
            self.models.asked = None;
            for (model, size) in sizes {
                for key in self.models.waiting.remove(&model).unwrap_or_default() {
                    if let Some(k) = &mut self.known
                        && let Some(prop) = k.list.get(&key).filter(|p| p.model == model)
                        && size.is_some_and(|h| prop.large(h))
                    {
                        k.large.put(key, [prop.at[0], prop.at[2]]);
                        found.push(key);
                    }
                }
                self.models.sizes.insert(model, size);
            }
        }
        if self.models.asked.is_none()
            && !self.models.waiting.is_empty()
            && let Some(files) = files
        {
            let models: Vec<String> = self.models.waiting.keys().cloned().collect();
            let cell = Sizes::default();
            let out = cell.clone();
            std::thread::spawn(move || {
                let sizes = models.into_iter().map(|m| (model_half_diagonal(files.as_ref(), &m), m)).map(|(h, m)| (m, h));
                let _ = out.set(sizes.collect());
            });
            self.models.asked = Some(cell);
        }
        found
    }

    pub fn update(&mut self, v: &View, files: Option<&Arc<dyn Files>>, scene: &mut RenderScene, layer: LayerId) {
        wce_foundation::wce_prof!("props.props");
        let mut ids = self.follow(v, files.map(AsRef::as_ref));
        ids.extend(self.follow_sizes(files.cloned()));
        let Some(k) = &self.known else { return };
        let (at, r) = ([v.at.0, v.at.1], v.filters.radius * v.tf.cell);
        let seen = v.seen();
        if self.seen.as_ref() != Some(&seen) {
            let mut near = k.near.near(at, r);
            near.extend(k.large.near(at, LARGE_PROP_REACH));
            let same = self.seen.as_ref().is_some_and(|s| s.filters == seen.filters);
            let drawn = |key: &u64| self.standing.has(*key) || self.animated.contains_key(key);
            // Those that stay drawn as the camera moves on are as they are.
            let gone = |key: &u64| !same || !(k.near.is_near(*key, at, r) || k.large.is_near(*key, at, LARGE_PROP_REACH));
            ids.extend(self.standing.keys().chain(self.animated.keys().copied()).filter(gone));
            ids.extend(near.into_iter().filter(|key| !same || !drawn(key)));
            self.seen = Some(seen);
        }
        ids.extend(&v.outline.touched);
        if ids.is_empty() {
            return;
        }

        // Past `r`, the large props alone (to `LARGE_PROP_REACH`). With the fog of war on, none where the faction has not explored (Rome
        // 2's L1: the palms of the props under the clouds, which the game draws nothing of).
        let wanted = |key: u64| {
            let near = k.near.is_near(key, at, r) || k.large.is_near(key, at, LARGE_PROP_REACH);
            let prop = k.list.get(&key).filter(|p| near && v.outline.shows(key) && p.seasons & v.filters.season != 0)?;
            v.explored(prop.at[0], prop.at[2]).then_some(prop)
        };
        let moves = |prop: &Prop| self.models.moves.get(&prop.model).copied().unwrap_or(false);
        // At the marker's own height: most stand on the LF (the ground less the marker's height, 25 / 50 / 75 %: 1 / 10 / 33 frame units
        // near Emyn Muil), but the rocks and cliff pieces are sunk into it (`cliff_med02` at 1.748, 480 units under the LF there; 10 % of
        // the props over 105): stood on the ground they floated over the hills.
        for &key in &ids {
            match wanted(key).filter(|p| moves(p)) {
                Some(p) => drop(self.animated.insert(key, (v.world(p.at, &p.matrix), p.model.clone()))),
                None => drop(self.animated.remove(&key)),
            }
        }
        self.standing.follow(scene, layer, v.doc, ids, |key| {
            let p = wanted(key).filter(|p| !moves(p))?;
            Some(Stand {
                world: v.world(p.at, &p.matrix),
                payload: mesh(p.model.clone(), None),
                item: p.item,
                locked: v.outline.locks(key),
            })
        });
    }

    pub fn clear(&mut self) {
        self.standing.clear();
        self.animated.clear();
        self.seen = None;
    }
}
