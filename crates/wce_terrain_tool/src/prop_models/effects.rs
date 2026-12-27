//! A campaign map's placed effects in the view, by entity, each on its own: one that is moved takes its particles along, the others play on.

use std::collections::{BTreeMap, HashMap};

use wce_formats::markers::Value;
use wce_foundation::id_hash::IdMap;
use wce_scene::render_scene::{LayerId, Payload, RenderScene, VfxEmitter};
use wce_terrain::terry::{TerryEntity, TerryProject};
use wce_vfs::files::Files;

use super::{Seen, Stand, Standing, View, group_key, snow_zone};
use crate::squares::Squares;

/// The placed effects within this many campaign world units of the camera's target are handed to the renderer, which plays those in
/// view within 80 units of the eye (`wce_render::particles::CAMPAIGN_EFFECT_REACH`): the eye is up to some 50 units from the target at
/// the campaign's zooms.
const EFFECT_RADIUS: f64 = 130.0;

/// A campaign map's placed effect (`particle_emitter_marker.markers`: the packs', or what BOB makes of the `.terry`'s `ECVFX`): its
/// effect (`vfx/<effect>.xml`), position and transform in the `.terry`'s frame, scale, seasons (spring 1, summer 2, autumn 4, winter 8).
struct PlacedEffect {
    at: [f64; 3],
    effect: String,
    matrix: [f32; 16],
    scale: f32,
    seasons: u32,

    /// `visible_inside_snow_zone`, `visible_outside_snow_zone`.
    snow: [bool; 2],

    /// `visible_outside_destruction_zone`: the map at its start has no destruction zone, so without it the effect does not play
    /// (`CAMPAIGN_TERRAIN_VFX::update_visible_vfx`).
    outside_destruction: bool,
}

impl PlacedEffect {
    /// From what its record says.
    fn read(effect: String, fields: &[(&str, Value)]) -> Option<Self> {
        let get = |name: &str| fields.iter().find(|(n, _)| *n == name).map(|(_, v)| v);
        let Some(Value::Matrix(matrix)) = get("transform") else { return None };
        let scale = match get("scale") {
            Some(Value::F32(s)) => *s,
            _ => 1.0,
        };
        let seasons = match get("seasons") {
            Some(Value::U32(s)) => *s,
            _ => 15,
        };
        let flag = |name: &str| !matches!(get(name), Some(Value::U8(0)));
        let snow = [flag("visible_inside_snow_zone"), flag("visible_outside_snow_zone")];
        let at = [f64::from(matrix[12]), f64::from(matrix[13]), f64::from(matrix[14])];
        let outside_destruction = flag("visible_outside_destruction_zone");
        (!effect.is_empty()).then_some(Self { at, effect, matrix: *matrix, scale, seasons, snow, outside_destruction })
    }

    /// An entity's: what its record will say (`campaign::particle_fields`).
    fn of_entity(p: &TerryProject, x: &TerryEntity) -> Option<Self> {
        let (effect, fields) = wce_terrain_io::attila::campaign::particle_fields(p, x)?;
        Self::read(effect, &fields)
    }
}

/// The effects of a `particle_emitter_marker.markers` (their group's key the effect).
fn marker_effects(bytes: &[u8]) -> Vec<(u64, PlacedEffect)> {
    use wce_formats::markers::MarkersFile;
    let Ok(f) = MarkersFile::parse(bytes) else { return vec![] };
    let mut effect_of = vec![String::new(); f.records.len()];
    for g in f.groups.iter().flatten() {
        let key = group_key(&g.key);
        for &i in &g.indices {
            if let Some(m) = effect_of.get_mut(i as usize) {
                m.clone_from(&key);
            }
        }
    }

    effect_of
        .into_iter()
        .enumerate()
        .filter(|(_, n)| !n.is_empty())
        .filter_map(|(i, effect)| {
            let fields = f.fields(i).ok()?;
            Some((i as u64, PlacedEffect::read(effect, &fields)?))
        })
        .collect()
}

struct Known {
    revision: u64,
    list: IdMap<u64, PlacedEffect>,
    near: Squares,
}

#[derive(Default)]
pub struct Effects {
    known: Option<Known>,
    pub standing: Standing,
    seen: Option<Seen>,

    /// Whether the packs have an effect. TDD names some they don't (`gaul_campaign_vfx_blossom_vfx_autumn_leaves`): the game finds
    /// nothing and shows nothing; so here, and the log says it once.
    found: HashMap<String, bool>,
}

impl Effects {
    /// Takes in what was done to the scene: the effects it touched. A map without a `.terry` has its packs' markers.
    fn follow(&mut self, v: &View, files: Option<&dyn Files>) -> Vec<u64> {
        let revision = v.d.terry_revision.now();
        if self.known.as_ref().is_some_and(|k| k.revision == revision) {
            return vec![];
        }
        let project = v.d.project();
        let mut missing = vec![];
        let mut put = |k: &mut Known, key: u64, fx: PlacedEffect| {
            if !self.found.contains_key(&fx.effect) {
                let found = files.is_none_or(|f| f.exists(&format!("vfx/{}.xml", fx.effect)));
                self.found.insert(fx.effect.clone(), found);
                if !found {
                    missing.push(fx.effect.clone());
                }
            }
            k.near.put(key, [fx.at[0], fx.at[2]]);
            k.list.insert(key, fx);
        };
        let touched = if let Some(k) = &mut self.known
            && let Some(changes) = v.d.scene_since(k.revision)
        {
            k.revision = revision;
            for id in project.iter().flat_map(|_| changes.all()) {
                match project.and_then(|p| PlacedEffect::of_entity(p, p.entity(id)?)) {
                    Some(fx) => put(k, id, fx),
                    None => {
                        k.list.remove(&id);
                        k.near.take(id);
                    }
                }
            }
            changes.all().collect()
        } else {
            let mut k = Known { revision, list: IdMap::default(), near: Squares::new(16.0 * v.tf.cell) };
            let (_, name) = crate::tool::map_kind(&v.d.name);
            let list: Vec<(u64, PlacedEffect)> = match project {
                Some(p) => p.entities.iter().filter_map(|x| Some((x.id, PlacedEffect::of_entity(p, x)?))).collect(),
                None => {
                    let bytes = files.and_then(|f| f.read(&format!("terrain/campaigns/{name}/particle_emitter_marker.markers")).ok());
                    bytes.map_or_else(Vec::new, |b| marker_effects(&b))
                }
            };
            list.into_iter().for_each(|(key, fx)| put(&mut k, key, fx));
            let was = self.known.replace(k).map(|k| k.list.into_keys().collect::<Vec<_>>()).unwrap_or_default();
            was.into_iter().chain(self.known.iter().flat_map(|k| k.list.keys().copied())).collect()
        };
        if !missing.is_empty() {
            wce_foundation::log::info(format!(
                "terrain {}: placed effects naming no effect in the packs, not drawn (as in the game): {}",
                crate::tool::map_kind(&v.d.name).1,
                missing.join(", ")
            ));
        }
        touched
    }

    /// The placed effects of the season near the camera, in the props' frame; their scale in the shaders' units (the renderer's `scale *
    /// units`) is the marker's, as the game's instances (RenderDoc: the instance's scale the marker's).
    pub fn update(&mut self, v: &View, files: Option<&dyn Files>, scene: &mut RenderScene, layer: LayerId) {
        wce_foundation::wce_prof!("props.effects");
        let mut ids = self.follow(v, files);
        let Some(k) = &self.known else { return };
        let at = [v.at.0, v.at.1];
        let seen = v.seen();
        if self.seen.as_ref() != Some(&seen) {
            ids.extend(k.near.near(at, EFFECT_RADIUS));
            ids.extend(self.standing.keys());
            self.seen = Some(seen);
        }
        ids.extend(&v.outline.touched);
        if ids.is_empty() {
            return;
        }
        let items = v.d.project().is_some();
        let across = f64::from(v.frame.map.width) * v.tf.cell;
        self.standing.follow(scene, layer, v.doc, ids, |key| {
            let near = k.near.is_near(key, at, EFFECT_RADIUS) && v.outline.shows(key);
            let fx = k.list.get(&key).filter(|_| near)?;
            // The snow zone: the season's mask at the marker (flag bits 2 / 4; no mask: outside).
            let inside = v.snow.is_some_and(|g| snow_zone(g.at(fx.at[0], fx.at[2], across)));
            let plays = fx.seasons & v.filters.season != 0 && fx.outside_destruction && fx.snow[usize::from(!inside)];
            if !plays || !self.found.get(&fx.effect).copied().unwrap_or(false) {
                return None;
            }
            let vfx = VfxEmitter { effect: fx.effect.clone(), scale: fx.scale * (1.0 / v.tf.unit) as f32, mesh: None, started: false };
            Some(Stand {
                world: v.world(fx.at, &fx.matrix),
                payload: Payload::VfxEmitter(vfx),
                item: if items { key } else { u64::MAX },
                locked: v.outline.locks(key),
            })
        });
    }

    pub fn clear(&mut self) {
        self.standing.clear();
        self.seen = None;
    }

    /// How many of each effect are drawn, and the one nearest a place with where it is in the view.
    pub fn drawn(&self, v: &View) -> (BTreeMap<String, usize>, Option<(String, [f32; 3])>) {
        let mut names = BTreeMap::new();
        let mut nearest: Option<(f64, &PlacedEffect)> = None;
        for fx in self.standing.keys().filter_map(|key| self.known.as_ref()?.list.get(&key)) {
            *names.entry(fx.effect.clone()).or_default() += 1;
            let far = (fx.at[0] - v.at.0).hypot(fx.at[2] - v.at.1);
            if nearest.is_none_or(|n| far < n.0) {
                nearest = Some((far, fx));
            }
        }
        let place = |fx: &PlacedEffect| {
            let m = v.world(fx.at, &fx.matrix).m;
            (fx.effect.clone(), [m[0][3], m[1][3], m[2][3]])
        };
        (names, nearest.map(|n| place(n.1)))
    }
}
