//! The scene in the 3D viewport (docs/plans/cinematic.md, step 4): a flat battle ground, every unit's men in formation posed by the
//! game's animations in the slot the evaluation gives (`wce_render::unit_animation`, drawn through the game's skinned shaders),
//! the camera following the keys, the weather blended between the keyed environments. Everything is a function of the evaluated
//! frame, so the viewport and the movie export show the same scene for the same time.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use rayon::prelude::*;
use rpfm_lib::schema::Schema;
use wce_cinematic::eval::{SceneFrame, UnitState};
use wce_cinematic::scene::{CommandKind, Project, SceneUnit};
use wce_editor::editor::Editor;
use wce_foundation::math::{Float3, Float4x4, rotation_y, translation};
use wce_foundation::wce_prof;
use wce_render::unit_animation::SequenceClip;
use wce_render::unit_animation::{UnitInstance, UnitModel, Who};
use wce_render::unit_catalog::{CommandGroup, UnitCatalog, formation, ranks_for_width};
use wce_render::unit_gore::{FigureEffect, Harm, hit_at};
use wce_scene::camera::Camera;
use wce_scene::environment::{EnvironmentParams, blend_environments, read_environment};
use wce_scene::render_scene::DocumentId;
use wce_scene::render_scene::{EntityId, LayerId, Payload, SourceRef, Terrain, VfxEmitter};

/// The least blend between two keys of a run (seconds): the keys' animations go into each other, never at once.
const RUN_BLEND: f32 = 0.15;

/// A run of sections as a model's key (the slot's place): its clips' slots, lengths, places, loops, offsets and rates.
fn encode_run(run: &[wce_cinematic::eval::RunClip]) -> String {
    let mut s = String::from(RUN_KEY);
    for c in run {
        let [x, z, turn] = c.place.unwrap_or([0.0; 3]);
        s.push_str(&format!(
            "\u{1f}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}",
            c.slot,
            c.length,
            x,
            z,
            turn,
            u8::from(c.looped),
            c.offset,
            c.rate,
            u8::from(c.locked)
        ));
    }
    s
}

/// The clips of a run's key; None for a slot.
fn decode_run(key: &str) -> Option<Vec<wce_cinematic::eval::RunClip>> {
    let rest = key.strip_prefix(RUN_KEY)?;
    Some(
        rest.split('\u{1f}')
            .filter(|c| !c.is_empty())
            .filter_map(|c| {
                let f: Vec<&str> = c.split('\u{1e}').collect();
                let n = |i: usize| f.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                let place = [n(2), n(3), n(4)];
                Some(wce_cinematic::eval::RunClip {
                    slot: f.first()?.to_string(),
                    length: f.get(1)?.parse().ok()?,
                    place: (place != [0.0; 3]).then_some(place),
                    looped: n(5) != 0.0,
                    offset: n(6),
                    rate: if n(7) > 0.0 { n(7) } else { 1.0 },
                    locked: n(8) != 0.0,
                })
            })
            .collect(),
    )
}

const RUN_KEY: &str = "RUN";

/// Added to a unit's slots key for its mount's slots (the mounts' lane's choices).
pub const MOUNT_SLOTS: &str = "#mount";

/// Between the parts of a model key's slot: the men's slot or run, the weapon, the mounts' run.
const KEY_PART: char = '\u{1d}';

/// A model key's slot: the men's slot or run, the weapon in hand (empty: the default), the mounts' own run (empty: they follow).
fn compose_key(slot: &str, weapon: &str, mount_run: &[wce_cinematic::eval::RunClip]) -> String {
    let mount = if mount_run.is_empty() { String::new() } else { encode_run(mount_run) };
    format!("{slot}{KEY_PART}{weapon}{KEY_PART}{mount}")
}

/// [`compose_key`]'s parts.
fn split_key(key: &str) -> (&str, &str, &str) {
    let mut parts = key.splitn(3, KEY_PART);
    (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""))
}

/// Soldiers made per unit, slot: each man is one of them, by his place.
const VARIATIONS: u64 = 12;
/// Men of a command group or characters made per key: one man each.
const CHARACTER_VARIATIONS: u64 = 1;
/// Time offsets among the men of one soldier, so that they don't move as one (seconds): a loop's are spread over its clips, a run's
/// a short delay.
const LOOP_OFFSETS: [f32; 4] = [0.0, 0.37, 0.71, 1.13];
const RUN_OFFSETS: [f32; 4] = [0.0, 0.06, 0.12, 0.18];
/// Metres between the men of a command group, side by side, and from the formation's front or back.
const COMMAND_SPACING: f32 = 1.6;
const COMMAND_GAP: f32 = 2.0;
/// The ground: grass, as the weather tool's sample map has it.
const GROUND: &str = "terrain/textures/battle/default/grass/0_su_diffuse.dds";

/// (unit, faction, slot or run, who: empty for the soldiers, else a character's [`wce_cinematic::scene::SceneUnit::character`],
/// dismounted: the mounts gone).
type ModelKey = (String, String, String, String, bool);

/// Who a model key's figure is.
fn who_of(character: &str) -> Who {
    use wce_cinematic::scene::{CHARACTER_PERSONALITY, CHARACTER_UNIFORM};
    if let Some(k) = character.strip_prefix(CHARACTER_PERSONALITY) {
        Who::Personality(k.to_owned())
    } else if let Some(v) = character.strip_prefix(CHARACTER_UNIFORM) {
        Who::Uniform(v.to_owned())
    } else {
        Who::Soldier
    }
}

/// splitmix64 of a man's unit seed and place: which soldier he is, which time offset.
fn man_hash(seed: u32, k: usize) -> u64 {
    let mut z = ((u64::from(seed) << 32) | k as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A command group's men with their kinds, in [`CommandGroup::men`]'s order.
///
/// [`CommandGroup::men`]: wce_render::unit_catalog::CommandGroup::men
pub fn command_men(g: &CommandGroup) -> impl Iterator<Item = (CommandKind, &String)> {
    let of = |kind: CommandKind, men: &'_ Vec<String>| std::iter::repeat_n(kind, men.len());
    let kinds = of(CommandKind::Officer, &g.officers)
        .chain(of(CommandKind::StandardBearer, &g.standard_bearers))
        .chain(of(CommandKind::Musician, &g.musicians));
    kinds.zip(g.men())
}

/// The men of a unit playing one model.
struct Group {
    /// Empty for its soldiers, else a character ([`SceneUnit::character`]).
    who: String,
    /// The model key's slot or run ([`compose_key`]), and when it started.
    slot: String,
    start: f64,
    is_run: bool,
    /// What the sections before did to them ([`Harm::hits`]).
    hits: f32,
    places: Vec<[f32; 2]>,
}

/// A pose some of a unit's men are in at once: the soldier, his times and what was done to him.
struct PoseOf {
    models: Arc<Vec<UnitModel>>,
    variation: usize,
    t: f32,
    mount_t: Option<f32>,
    harm: Harm,
}

/// All the men's places and poses come from ([`Preview::show_men`]).
#[derive(PartialEq)]
struct MenShown {
    doc: DocumentId,

    /// The document's (the units themselves, their armies).
    version: u64,
    t: f64,

    /// Gore, burning, the units' tables and the packs there.
    switches: [bool; 4],
    units: Vec<UnitState>,
    game_units: f32,

    /// The ground under each unit, with a ground.
    heights: Option<Vec<f32>>,
    tiles: usize,
    models: usize,
}

/// A man in one of the frame's poses.
struct Man {
    /// Into the poses.
    pose: usize,
    world: Float4x4,

    /// Whose effects his are ([`ManEffect`]): the unit, his place in it, when what he plays started.
    unit: u32,
    place: [u32; 2],
    start: f64,
}

/// Where a command group's men stand about the unit's middle (metres, front towards +z): side by side, the first in the middle,
/// before the front rank or behind the last.
fn command_places(count: usize, ranks: u32, rank_spacing: f32, front: bool) -> Vec<[f32; 2]> {
    let half_depth = ranks.saturating_sub(1) as f32 * 0.5 * rank_spacing.max(0.5);
    let z = if front { half_depth + COMMAND_GAP } else { -half_depth - COMMAND_GAP };
    (0..count)
        .map(|i| {
            let side = if i % 2 == 1 { 1.0 } else { -1.0 };
            [i.div_ceil(2) as f32 * COMMAND_SPACING * side, z]
        })
        .collect()
}

/// How long units' animations are: a man of each unit (its kind and character) kept once loaded, each animation asked for read once.
#[derive(Default)]
pub struct Durations {
    models: HashMap<(String, String), UnitModel>,
    known: HashMap<(String, String), Option<f32>>,
    motions: HashMap<(String, String), Option<wce_cinematic::path_motion::Motion>>,
    /// When an animation draws blood, and how long it is.
    blood: HashMap<(String, String), Option<(Vec<f32>, f32)>>,
    vfs: Option<Arc<wce_vfs::Vfs>>,
    /// Each unit's rows' middles (metres along its facing from its middle, front row first), as the preview last stood them.
    rows: HashMap<u32, Vec<f32>>,
}

/// How a loaded man holds himself: riding (unless `on_foot`) and his default weapon's kind.
fn stance_of(m: &UnitModel, on_foot: bool) -> wce_cinematic::scene::Stance {
    wce_cinematic::scene::Stance { mounted: m.mount.is_some() && !on_foot, missile: m.man.set.missile() }
}

/// Shared by the preview (which loads the men) and the Timeline (which asks).
pub type SharedDurations = Arc<std::sync::Mutex<Durations>>;

impl Durations {
    /// Where a unit's row stands: its middle, metres along the unit's facing from the unit's middle. None before the preview showed
    /// the unit, or past its last row.
    pub fn row_offset(&self, unit: u32, row: usize) -> Option<f32> {
        self.rows.get(&unit)?.get(row).copied()
    }

    /// A unit's rows (their middles), as many as it has.
    pub fn rows_of(&self, unit: u32) -> usize {
        self.rows.get(&unit).map_or(0, Vec::len)
    }

    /// How long a unit's animation is (a slot, its family's first variant, or a `file:` clip), seconds. None while its men load, or
    /// when it hasn't it.
    pub fn get(&mut self, unit: &wce_cinematic::scene::SceneUnit, slot: &str) -> Option<f32> {
        let key = (unit.slots_key().into_owned(), slot.to_owned());
        if let Some(d) = self.known.get(&key) {
            return *d;
        }
        let vfs = self.vfs.clone()?;
        let m = self.models.get_mut(&(unit.unit.clone(), unit.character.clone()))?;
        let read = |p: &str| vfs.read(p).ok();
        let own: Vec<String> = m.slots().into_iter().map(str::to_owned).collect();
        let played = if slot.starts_with(wce_cinematic::scene::FILE_SLOT) {
            Some(slot.to_owned())
        } else {
            wce_cinematic::scene::resolve_slot(slot, &own, stance_of(m, false)).first().map(|s| (*s).to_owned())
        };
        let d = played.and_then(|s| m.slot_duration(&read, &s));
        self.known.insert(key, d);
        d
    }

    /// How long an animation of a unit's lane is: the mounts' (`mount_actions`: a slot of the mount's own table), else the men's.
    pub fn get_in(&mut self, unit: &wce_cinematic::scene::SceneUnit, lane: &str, slot: &str) -> Option<f32> {
        if lane != "mount_actions" {
            return self.get(unit, slot);
        }
        let key = (format!("{}{MOUNT_SLOTS}", unit.slots_key()), slot.to_owned());
        if let Some(d) = self.known.get(&key) {
            return *d;
        }
        let vfs = self.vfs.clone()?;
        let m = self.models.get_mut(&(unit.unit.clone(), unit.character.clone()))?;
        let read = |p: &str| vfs.read(p).ok();
        let d = m.mount_slot_duration(&read, slot);
        self.known.insert(key, d);
        d
    }

    /// The hits a unit's sections over by now gave its men ([`Harm::hits`]), at scene time `t`.
    fn hits(&mut self, unit: &wce_cinematic::scene::SceneUnit, past: &[(f64, wce_cinematic::eval::RunClip)], t: f64) -> f32 {
        past.iter().map(|(start, c)| self.blood_of(unit, &c.slot).map_or(0.0, |b| section_hits(&b, c, (t - start) as f32))).sum()
    }

    fn blood_of(&mut self, unit: &wce_cinematic::scene::SceneUnit, slot: &str) -> Option<(Vec<f32>, f32)> {
        let key = (unit.slots_key().into_owned(), slot.to_owned());
        if let Some(b) = self.blood.get(&key) {
            return b.clone();
        }
        let vfs = self.vfs.clone()?;
        let m = self.models.get_mut(&(unit.unit.clone(), unit.character.clone()))?;
        let read = |p: &str| vfs.read(p).ok();
        let own: Vec<String> = m.slots().into_iter().map(str::to_owned).collect();
        let played = if slot.starts_with(wce_cinematic::scene::FILE_SLOT) {
            Some(slot.to_owned())
        } else {
            wce_cinematic::scene::resolve_slot(slot, &own, stance_of(m, false)).first().map(|s| (*s).to_owned())
        };
        let b = played.and_then(|s| m.slot_blood(&read, &s));
        self.blood.insert(key, b.clone());
        b
    }

    /// Where a unit's animation has its man's root at clip time `t`, as made ([`UnitModel::slot_root`]): None while its men load, or
    /// when it hasn't the animation.
    pub fn root(&mut self, unit: &wce_cinematic::scene::SceneUnit, slot: &str, t: f32) -> Option<[f32; 3]> {
        let vfs = self.vfs.clone()?;
        let m = self.models.get_mut(&(unit.unit.clone(), unit.character.clone()))?;
        let read = |p: &str| vfs.read(p).ok();
        let own: Vec<String> = m.slots().into_iter().map(str::to_owned).collect();
        let played = if slot.starts_with(wce_cinematic::scene::FILE_SLOT) {
            Some(slot.to_owned())
        } else {
            wce_cinematic::scene::resolve_slot(slot, &own, stance_of(m, false)).first().map(|s| (*s).to_owned())
        };
        m.slot_root(&read, &played?, t)
    }

    /// Who a unit's men are, for the matched pairs they can play: riders (mounted), animals (on an animal's skeleton: the game's
    /// animal pairs are its war dogs') or men on foot. None while its men load.
    pub fn fighter(&self, unit: &wce_cinematic::scene::SceneUnit) -> Option<wce_cinematic::matched::Fighter> {
        use wce_cinematic::matched::Fighter;
        let m = self.models.get(&(unit.unit.clone(), unit.character.clone()))?;
        Some(if m.mount.is_some() {
            Fighter::Rider
        } else if ANIMAL_SKELETONS.iter().any(|a| m.man.set.skeleton.contains(a)) {
            Fighter::Animal
        } else {
            Fighter::Man
        })
    }

    /// How a unit's animation moves its man over the ground (a path's transitions follow it), riding or `on_foot` (dismounted): None
    /// while its men load, or when it hasn't the animation.
    pub fn motion(
        &mut self,
        unit: &wce_cinematic::scene::SceneUnit,
        slot: &str,
        on_foot: bool,
    ) -> Option<wce_cinematic::path_motion::Motion> {
        let kind =
            if on_foot { format!("{}{}", unit.slots_key(), wce_cinematic::scene::DISMOUNTED) } else { unit.slots_key().into_owned() };
        let key = (kind, slot.to_owned());
        if let Some(m) = self.motions.get(&key) {
            return m.clone();
        }
        let vfs = self.vfs.clone()?;
        let m = self.models.get_mut(&(unit.unit.clone(), unit.character.clone()))?;
        let read = |p: &str| vfs.read(p).ok();
        let own: Vec<String> = m.slots().into_iter().map(str::to_owned).collect();
        let played = wce_cinematic::scene::resolve_slot(slot, &own, stance_of(m, on_foot)).first().map(|s| (*s).to_owned());
        let motion = played
            .and_then(|s| m.slot_motion(&read, &s, MOTION_SAMPLES))
            .map(|(duration, track, turn)| wce_cinematic::path_motion::Motion { duration, track, turn });
        self.motions.insert(key, motion.clone());
        motion
    }
}

/// The hits of a section's clip (when it draws blood, its length), `since` seconds after the section's start: those of its trimmed
/// front too, a loop's every round.
fn section_hits((at, duration): &(Vec<f32>, f32), c: &wce_cinematic::eval::RunClip, since: f32) -> f32 {
    let length = c.length as f32;
    let period = duration / c.rate.max(1e-3);
    let mut hits = 0.0;
    for a in at {
        let first = (a - c.offset) / c.rate.max(1e-3);
        if c.looped && period > 1e-3 {
            let first = first.rem_euclid(period);
            let rounds = if first <= length { ((length - first) / period) as usize + 1 } else { 0 };
            // The engine's clamp fills with four.
            hits += (0..rounds.min(4)).map(|r| hit_at(since - first - r as f32 * period)).sum::<f32>();
        } else if first <= length {
            hits += hit_at(since - first);
        }
    }

    hits
}

/// Skeletons of animals that fight on their own (Attila's: `bandogge_mastiff`, `wolf01_s13`, `boar`, `lion`).
const ANIMAL_SKELETONS: [&str; 5] = ["mastiff", "dog", "wolf", "boar", "lion"];

/// Points of an animation's root over its length, for a path to follow it.
const MOTION_SAMPLES: usize = 32;

/// Which effect of which man: the unit, his place in it, what he played it in (when that started; none: his keyed fire, which goes on
/// from one animation to the next), and the effect's own id.
type ManEffect = (u32, [u32; 2], Option<u64>, (usize, usize, usize));

#[derive(Default)]
pub struct Preview {
    catalog: Option<Arc<UnitCatalog>>,
    catalog_rx: Option<Receiver<Result<UnitCatalog, String>>>,
    pub catalog_error: Option<String>,
    models: HashMap<ModelKey, Arc<Vec<UnitModel>>>,
    loading: Option<(ModelKey, Receiver<Result<Vec<UnitModel>, String>>)>,
    failed: HashSet<ModelKey>,
    /// The animation slots each unit's men have (`main_units` key -> sorted slots), as its soldiers load: the action keys' choices.
    pub slots: HashMap<String, Arc<Vec<String>>>,
    /// The weapons each unit's men have (fragment, missile), as its soldiers load: the Weapon keys' choices.
    pub weapons: HashMap<String, Arc<Vec<(String, bool)>>>,
    /// How long a unit's animations are, read as they are asked for (the Timeline's sections, a new section's length).
    pub durations: SharedDurations,
    layer: Option<(DocumentId, LayerId)>,
    ground: Option<(EntityId, u32)>,
    men: Vec<EntityId>,
    /// What the men were last posed from, and the scene's revisions after (none: to pose again).
    men_shown: Option<(MenShown, (u64, u64))>,
    /// How many of the ground's tiles are in memory (the caller's): the men stand on them.
    pub ground_tiles: usize,
    /// The VFX instances shown: (effect, where, scale) and their emitters.
    vfx: Vec<((String, [i32; 4], u32), EntityId)>,
    /// The emitters of the men's own effects: their blood, their fires.
    men_vfx: HashMap<ManEffect, EntityId>,
    environments: HashMap<String, Option<EnvironmentParams>>,
    /// What lights the scene now: the two environments, the blend and the depth of field (rounded), to set it again only on change.
    lit: Option<(String, String, u32, [u32; 3])>,
    /// The viewport's camera is the user's (else it follows the camera keys).
    pub free_camera: bool,
    /// The keyed camera held within the battle camera's limits over the ground (`battle_cameras`, land), as the game does.
    pub game_limits: bool,
    /// The keyed view last given to the viewport (while it follows the keys).
    applied: Option<wce_cinematic::eval::CameraState>,
    /// The camera track that keyed view came from.
    applied_from: Option<u32>,
    /// The scene's lighting before the preview first lit it: what a battle without an environment (or with one that doesn't read) is
    /// lit by, so a keyed depth of field still has an environment to go in (it was dropped there: testers, 2026-12-09).
    unlit: Option<EnvironmentParams>,
    pub status: String,
}

impl Preview {
    /// Drops everything from the scene (another scene opened, the tool closes its document).
    pub fn clear(&mut self, e: &mut Editor) {
        e.viewport.view_held = false;
        if let Some((_, layer)) = self.layer.take() {
            e.scene.remove_layer(layer);
        }
        self.ground = None;
        self.men.clear();
        self.men_shown = None;
        self.vfx.clear();
        self.men_vfx.clear();
        self.lit = None;
    }

    pub fn game_changed(&mut self, e: &mut Editor) {
        self.clear(e);
        *self = Self { free_camera: self.free_camera, ..Self::default() };
    }

    fn load_catalog(&mut self, e: &Editor) {
        if self.catalog.is_some() || self.catalog_rx.is_some() || self.catalog_error.is_some() {
            return;
        }
        let Some(vfs) = e.vfs().cloned() else { return };
        let (tx, rx) = channel();
        self.catalog_rx = Some(rx);
        std::thread::spawn(move || {
            let r = wce_foundation::settings::rpfm_schema_path(vfs.profile())
                .ok_or_else(|| "no RPFM schema for the game".to_owned())
                .and_then(|p| Schema::load(&p, None).map_err(|e| e.to_string()))
                .and_then(|schema| UnitCatalog::load(&vfs, &schema));
            let _ = tx.send(r);
        });
    }

    fn poll(&mut self, scripted: bool) {
        if let Some(rx) = &self.catalog_rx {
            let got = if scripted { rx.recv().ok() } else { rx.try_recv().ok() };
            if let Some(r) = got {
                self.catalog_rx = None;
                match r {
                    Ok(c) => self.catalog = Some(Arc::new(c)),
                    Err(err) => self.catalog_error = Some(err),
                }
            }
        }
        if let Some((key, rx)) = &self.loading {
            let got = if scripted { rx.recv().ok() } else { rx.try_recv().ok() };
            if let Some(r) = got {
                let key = key.clone();
                self.loading = None;
                match r {
                    Ok(m) if !m.is_empty() => {
                        // A rider's: his own (`RIDER_`) slots alone. A character on animations of his own has his.
                        let mounted = m[0].mount.is_some();
                        let known = wce_cinematic::scene::slots_key(&key.0, &key.3).into_owned();
                        if let Ok(mut d) = self.durations.lock() {
                            // A rider's model kept over his dismounted one: it knows both.
                            let k = (key.0.clone(), key.3.clone());
                            if d.models.get(&k).is_none_or(|old| old.mount.is_none() && mounted) {
                                d.models.insert(k, m[0].clone());
                            }
                        }
                        // A rider's list: his riding slots (`RIDER_`, and his gestures and looks: `VO_RIDER_`, `WAVERING_RIDER_`).
                        self.slots.entry(known.clone()).or_insert_with(|| {
                            Arc::new(m[0].slots().into_iter().filter(|s| !mounted || s.contains("RIDER_")).map(str::to_owned).collect())
                        });
                        if mounted {
                            self.slots
                                .entry(format!("{known}{MOUNT_SLOTS}"))
                                .or_insert_with(|| Arc::new(m[0].mount_slots().into_iter().map(str::to_owned).collect()));
                        }
                        self.weapons
                            .entry(known)
                            .or_insert_with(|| Arc::new(m[0].weapons().map(|w| (w.fragment.clone(), w.missile)).collect()));
                        self.models.insert(key, Arc::new(m));
                    }
                    Ok(_) => {
                        self.failed.insert(key);
                    }
                    Err(err) => {
                        self.status = format!("{}: {err}", key.0);
                        self.failed.insert(key);
                    }
                }
            }
        }
    }

    fn load_models(&mut self, e: &Editor, key: ModelKey, seed: u64) {
        let (Some(vfs), Some(catalog)) = (e.vfs().cloned(), self.catalog.clone()) else { return };
        let (tx, rx) = channel();
        let k = key.clone();
        std::thread::spawn(move || {
            let read = |p: &str| vfs.read(p).ok();
            let who = who_of(&k.3);
            let count = if who == Who::Soldier { VARIATIONS } else { CHARACTER_VARIATIONS };
            let models: Result<Vec<UnitModel>, String> = (0..count)
                .map(|v| {
                    let v_index = v as usize;
                    let mut m = UnitModel::load_as(&read, &catalog, &k.0, &k.1, &who, seed.wrapping_add(v))?;
                    let (slot, weapon, mount_run) = split_key(&k.2);
                    if !weapon.is_empty() {
                        m.set_weapon(&read, Some(weapon));
                    }
                    if k.4 {
                        m.dismount(&read);
                    }
                    // The key's slot, or one of its family's variants a soldier (the men take the soldiers in turn: not in step); a slot
                    // the unit's animations don't have keeps its standing pose. A rider plays his own (`RIDER_`) slots; the horse follows.
                    let own: Vec<String> = m.slots().into_iter().map(str::to_owned).collect();
                    let stance = stance_of(&m, false);
                    let pick = |slot: &str| -> String {
                        if slot.starts_with(wce_cinematic::scene::FILE_SLOT) {
                            return slot.to_owned();
                        }
                        let variants = wce_cinematic::scene::resolve_slot(slot, &own, stance);
                        variants.get(v as usize % variants.len().max(1)).map_or_else(|| slot.to_owned(), |s| (*s).to_owned())
                    };
                    let sequence = |run: &[wce_cinematic::eval::RunClip], pick: &dyn Fn(&str) -> String| -> Vec<SequenceClip> {
                        run.iter()
                            .map(|c| SequenceClip {
                                slot: pick(&c.slot),
                                length: c.length as f32,
                                root: c.place.map_or([0.0; 3], |[x, z, turn]| [x, z, turn.to_radians()]),
                                travel: c.slot.starts_with(wce_cinematic::scene::FILE_SLOT),
                                blend_in: RUN_BLEND,
                                looped: c.looped,
                                offset: c.offset,
                                rate: c.rate,
                                locked: c.locked,
                            })
                            .collect()
                    };
                    if let Some(run) = decode_run(slot) {
                        // A run of keys: one sequence, each clip for its key's time, blending from the one before. A clip of the
                        // packs (a matched combat's) moves as it was made; a slot's stays on the spot.
                        let clips = sequence(&run, &pick);
                        let _ = m.play_sequence(&read, &clips);
                    } else if slot != "STAND" || !weapon.is_empty() || stance.missile {
                        // Standing too when the weapon is told or out (an archer's `SHOOT_STAND`).
                        let s = pick(slot);
                        let _ = m.play(&read, &s);
                    }
                    // The mounts' own lane: their slots as the mount's table has them.
                    if let Some(run) = decode_run(mount_run) {
                        let mount_own: Vec<String> = m.mount_slots().into_iter().map(str::to_owned).collect();
                        let mount_pick = |slot: &str| -> String {
                            let v = wce_cinematic::scene::slot_variants(slot, &mount_own);
                            v.get(v_index % v.len().max(1)).map_or_else(|| slot.to_owned(), |s| (*s).to_owned())
                        };
                        let _ = m.play_mount_sequence(&read, &sequence(&run, &mount_pick));
                    }
                    Ok(m)
                })
                .collect();
            let _ = tx.send(models);
        });
        self.loading = Some((key, rx));
    }

    fn environment(&mut self, e: &Editor, path: &str) -> Option<EnvironmentParams> {
        if path.is_empty() {
            return None;
        }
        self.environments
            .entry(path.to_owned())
            .or_insert_with(|| {
                let bytes = e.vfs()?.read(&path.replace('\\', "/").to_lowercase()).ok()?;
                wce_formats::xml_doc::XmlDoc::parse(bytes).ok().map(|d| read_environment(&d))
            })
            .clone()
    }

    /// The scene at `frame` in the viewport: units, ground, weather and (when following) the camera.
    /// `ground`: the real ground's height at a point (metres; none: the flat grass, at 0).
    pub fn update(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        project: &Project,
        frame: &SceneFrame,
        ground: Option<&dyn Fn(f32, f32) -> f32>,
    ) {
        let scripted = e.scripted_input();
        self.load_catalog(e);
        self.poll(scripted);
        if let Ok(mut d) = self.durations.lock()
            && d.vfs.is_none()
        {
            d.vfs = e.vfs().cloned();
        }

        let layer = match self.layer {
            Some((d, l)) if d == doc => l,
            _ => {
                self.clear(e);
                let l = e.scene.add_layer(doc, "cinematic preview");
                self.layer = Some((doc, l));
                l
            }
        };
        let units = e.scene.game_units.max(1e-3);

        // The ground: as wide as the playable area (at least 1 km).
        let half = (project.map.playable_area * 0.5).max(1000.0) as u32;
        if ground.is_some() {
            if let Some((id, _)) = self.ground.take() {
                e.scene.remove(id);
            }
        } else if self.ground.is_none_or(|(id, h)| h != half || e.scene.find(id).is_none()) {
            if let Some((id, _)) = self.ground.take() {
                e.scene.remove(id);
            }
            let ground = Terrain::flat(half as f32 / units, GROUND, 8.0 / units);
            let id = e.scene.add(layer, Float4x4::IDENTITY, Payload::Terrain(ground), SourceRef { doc, item: 0 });
            self.ground = Some((id, half));
        }

        // The weather: the keyed environments blended, else the battle's.
        let (from, to, blend) = match &frame.weather {
            Some(w) => (w.from.clone(), w.to.clone(), w.blend),
            None => (project.battle.environment.clone(), String::new(), 0.0),
        };
        let dof =
            frame.dof.as_ref().map_or([0; 3], |d| [d.focus_distance, d.focal_length, d.blur_size].map(|v| (v * 100.0).round() as u32));
        let lit = (from.clone(), to.clone(), (blend * 1000.0).round() as u32, dof);
        // Again too when another tool has lit the scene since (a tile's weather): the depth of field and the weather went with it.
        let key = format!("cinematic:{from}");
        if self.lit.as_ref() != Some(&lit) || e.weather_preview() != Some(key.as_str()) {
            let a = self
                .environment(e, &from)
                .or_else(|| Some(self.unlit.get_or_insert_with(|| e.scene.environment.active.clone().unwrap_or_default()).clone()));
            let b = if to.is_empty() || to == from { None } else { self.environment(e, &to) };
            if let Some(a) = a {
                let mut params = match b {
                    Some(b) if blend > 0.0 => blend_environments(&a, &b, blend),
                    _ => a,
                };
                // Keyed depth of field: the game's DOF constants are the battle camera's change_depth_of_field values
                // (focus distance, focal length, blur kernel scale; renderer/post.rs).
                if let Some(d) = &frame.dof {
                    params.use_dof = true;
                    params.dof_focus = [d.focus_distance, d.focal_length];
                    params.dof_blur_size = d.blur_size;
                }
                // At once (a movie renders many frames in one editor frame) and for the editor's own lighting update.
                if let Some(old) = &e.scene.environment.active {
                    (params.output_gamma, params.output_brightness) = (old.output_gamma, old.output_brightness);
                }
                e.scene.environment.active = Some(params.clone());
                e.scene.environment.blend = None;
                e.scene.environment.blend_t = 0.0;
                e.set_weather_params(&key, params);
            }
            self.lit = Some(lit);
        }

        self.show_men(e, doc, layer, project, frame, ground);

        // VFX instances alive at the playhead: an emitter each, made when one starts (particles live on from there; scrubbing back
        // does not rewind them), moved when only its place changes.
        let shown: Vec<&wce_cinematic::eval::VfxState> = frame.vfx.iter().filter(|v| !v.vfx.is_empty()).collect();
        let wanted_vfx: Vec<(String, [i32; 4], u32)> = shown
            .iter()
            .map(|v| {
                let at = [v.position[0], v.position[1], v.position[2], v.rotation_y].map(|x| (x * 100.0).round() as i32);
                (v.vfx.clone(), at, (v.scale * 1000.0).round() as u32)
            })
            .collect();
        if self.vfx.iter().map(|(k, _)| k).ne(wanted_vfx.iter()) || self.vfx.iter().any(|(_, id)| e.scene.find(*id).is_none()) {
            for (_, id) in self.vfx.drain(..) {
                e.scene.remove(id);
            }
            for (k, v) in wanted_vfx.into_iter().zip(&shown) {
                let lift = ground.map_or(0.0, |h| h(v.position[0], v.position[2]));
                let world = translation(Float3::new(v.position[0] / units, (v.position[1] + lift) / units, v.position[2] / units))
                    * rotation_y(v.rotation_y);
                let payload = Payload::VfxEmitter(VfxEmitter { effect: v.vfx.clone(), scale: v.scale / units, mesh: None, started: false });
                let id = e.scene.add(layer, world, payload, SourceRef { doc, item: 2 });
                self.vfx.push((k, id));
            }
        }

        // Following the keys, the viewport keeps the keyed view as given until the user flies it.
        e.viewport.view_held = !self.free_camera && frame.camera.is_some();
        if !self.free_camera
            && let Some(c) = &frame.camera
        {
            // Held over the ground by the game's limits: the camera moves up, its rotation stays (it no longer tilts to keep a point
            // in sight).
            let mut c = c.clone();
            if self.game_limits
                && let Some(h) = ground
            {
                let lift = limited_height(c.position, h) - c.position[1];
                c.position[1] += lift;
                c.target[1] += lift;
            }
            // Set when the keyed view changes (the playhead moved, a key was edited, another camera): in between the viewport is the
            // user's to fly, the piloted camera's view until it is keyed (K) or the playhead moves.
            if self.applied.as_ref() != Some(&c) {
                // A cut (another camera, or a jump no keyed move makes in a frame): the renderer drops what it carried over from the
                // last view (the exposure's adaptation, the shadows' depth range), which flickered for a few frames.
                let cut = self.applied.as_ref().is_some_and(|a| {
                    self.applied_from != frame.live_camera || {
                        let d = [0, 1, 2].map(|i| a.position[i] - c.position[i]);
                        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > CUT_DISTANCE
                    }
                });
                if cut && let Some(r) = e.renderer.as_mut() {
                    r.cut_view();
                }
                let cam = camera_of(&c, units);
                e.viewport.controller().set_camera(&cam);
                e.viewport.controller().lens_mut().fov_y = cam.fov_y;
                self.applied = Some(c);
                self.applied_from = frame.live_camera;
            }
        } else {
            self.applied = None;
        }
    }

    /// The units' men and what they bleed and burn, unless they are shown so already.
    fn show_men(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        layer: LayerId,
        project: &Project,
        frame: &SceneFrame,
        ground: Option<&dyn Fn(f32, f32) -> f32>,
    ) {
        let units = e.scene.game_units.max(1e-3);
        let version = e.docs.find(doc).map_or(0, |d| d.history().version());
        let shown = MenShown {
            doc,
            version,
            t: frame.t,
            switches: [frame.gore, frame.burning, self.catalog.is_some(), e.vfs().is_some()],
            units: frame.units.clone(),
            game_units: units,
            heights: ground.map(|h| frame.units.iter().map(|s| h(s.position[0], s.position[1])).collect()),
            tiles: self.ground_tiles,
            models: self.models.len() + self.failed.len(),
        };
        // A scripted run poses them every frame. The scene's revisions: the ground put on, a man removed.
        let scene = |e: &Editor| (e.scene.structure_revision(), e.scene.content_revision());
        if !e.clock.fixed_step() && self.loading.is_none() && self.men_shown.as_ref().is_some_and(|(s, at)| *s == shown && *at == scene(e))
        {
            return;
        }

        // The men: each unit's formation at its place and facing, each man a soldier of the unit's slot, posed at the slot's time, its
        // command group before or behind it; or one character in its place.
        let mut poses: Vec<PoseOf> = vec![];
        let mut men: Vec<Man> = vec![];
        let mut wanted: Option<(ModelKey, u64)> = None;
        let mut effects: Vec<(ManEffect, Float4x4, FigureEffect)> = vec![];
        if let Some(catalog) = self.catalog.clone() {
            for s in frame.units.iter().filter(|s| s.visible && s.men > 0) {
                let Some(u) = project.unit(s.unit) else { continue };
                let Some(land) = catalog.land_units.get(&u.unit) else { continue };
                let faction = project.armies.get(u.army).map_or(String::new(), |a| a.faction.clone());
                // A run of action keys: one model playing the run (its key the run's clips), timed from the run's first key. The
                // weapon in hand and the mounts' own run are in the key too.
                let armed = |slot: &str, weapon: &str| compose_key(slot, weapon, &s.mount_run);
                let keyed = |slot: String| armed(&slot, &s.weapon);
                let slot = keyed(if s.run.is_empty() { s.slot.clone() } else { encode_run(&s.run) });
                let mount_t = (!s.mount_run.is_empty()).then(|| (frame.t - s.mount_start).max(0.0) as f32);
                let mut groups: Vec<Group> = vec![];
                // What the sections before did to the men, those of a lane to its own men.
                let hits_of = |unit: &SceneUnit, past: &[(f64, wce_cinematic::eval::RunClip)]| -> f32 {
                    if past.is_empty() { 0.0 } else { self.durations.lock().map_or(0.0, |mut d| d.hits(unit, past, frame.t)) }
                };
                let own_group = |who: String, places: Vec<[f32; 2]>| Group {
                    who,
                    slot: slot.clone(),
                    start: s.slot_start,
                    is_run: !s.run.is_empty(),
                    hits: hits_of(u, &s.past),
                    places,
                };
                if u.character.is_empty() {
                    let ranks = ranks_for_width(s.men, u.width, land.spacing[0]);
                    let places = formation(s.men, ranks, land.spacing);
                    // The rows' middles (for matched combat by rows), front first.
                    let rows_z: Vec<f32> = (0..ranks.clamp(1, s.men.max(1)))
                        .map(|r| ((ranks.clamp(1, s.men.max(1)) - 1) as f32 * 0.5 - r as f32) * land.spacing[1])
                        .collect();
                    if let Ok(mut d) = self.durations.lock() {
                        d.rows.insert(u.id, rows_z);
                    }
                    // A row playing a lane of its own: its men apart, on its run.
                    let files = s.men.div_ceil(ranks.clamp(1, s.men.max(1))).max(1) as usize;
                    let mut own = own_group(String::new(), vec![]);
                    let mut by_row: Vec<Group> = vec![];
                    let row_hits: Vec<f32> = s.rows.iter().map(|r| hits_of(u, &r.past)).collect();
                    for (k, at) in places.into_iter().enumerate() {
                        let rank = (k / files) as u32;
                        match s.rows.iter().zip(&row_hits).find(|(r, _)| r.row == rank) {
                            Some((r, &hits)) => {
                                let slot = keyed(encode_run(&r.run));
                                match by_row.iter_mut().find(|g| g.slot == slot && g.start == r.slot_start && g.hits == hits) {
                                    Some(g) => g.places.push(at),
                                    None => {
                                        by_row.push(Group {
                                            who: String::new(),
                                            slot,
                                            start: r.slot_start,
                                            is_run: true,
                                            hits,
                                            places: vec![at],
                                        });
                                    }
                                }
                            }
                            None => own.places.push(at),
                        }
                    }
                    if !own.places.is_empty() {
                        groups.push(own);
                    }
                    groups.extend(by_row);
                    // A man alone has none: he is a character, not a unit.
                    if u.command
                        && s.men > 1
                        && let Some(g) = catalog.command_of(&u.unit)
                    {
                        // Without the men left out, the others closing up.
                        let men: Vec<(CommandKind, &String)> =
                            command_men(g).enumerate().filter(|(i, _)| !u.command_hidden.contains(&(*i as u32))).map(|(_, m)| m).collect();
                        let places = command_places(men.len(), ranks.clamp(1, s.men.max(1)), land.spacing[1], g.front);
                        for ((kind, key), at) in men.into_iter().zip(places) {
                            let who = format!("{}{key}", wce_cinematic::scene::CHARACTER_PERSONALITY);
                            let mut man = own_group(who, vec![at]);
                            // His kind's own lanes: their run, their weapon, each else the unit's.
                            if let Some(c) = s.command.iter().find(|c| c.kind == kind) {
                                let weapon = c.weapon.as_deref().unwrap_or(&s.weapon);
                                if c.run.is_empty() {
                                    man.slot = armed(split_key(&slot).0, weapon);
                                } else {
                                    let himself = SceneUnit { character: man.who.clone(), ..u.clone() };
                                    man.slot = armed(&encode_run(&c.run), weapon);
                                    (man.start, man.is_run, man.hits) = (c.slot_start, true, hits_of(&himself, &c.past));
                                }
                            }
                            match groups.iter_mut().find(|g| g.who == man.who && g.slot == man.slot && g.start == man.start) {
                                Some(g) => g.places.push(at),
                                None => groups.push(man),
                            }
                        }
                    }
                } else {
                    groups.push(own_group(u.character.clone(), vec![[0.0, 0.0]]));
                }

                let place = translation(Float3::new(s.position[0] / units, 0.0, s.position[1] / units)) * rotation_y(s.facing);
                for (g, Group { who, slot, start, is_run, hits, places: at }) in groups.into_iter().enumerate() {
                    let key: ModelKey = (u.unit.clone(), faction.clone(), slot.clone(), who.clone(), s.dismounted);
                    let stand: ModelKey = (u.unit.clone(), faction.clone(), armed("STAND", split_key(&slot).1), who, s.dismounted);
                    let models = match self.models.get(&key).or_else(|| self.models.get(&stand)) {
                        Some(m) => m.clone(),
                        None => {
                            if wanted.is_none() && !self.failed.contains(&stand) {
                                wanted = Some((stand, u.seed as u64));
                            }
                            continue;
                        }
                    };
                    if !self.models.contains_key(&key) && !self.failed.contains(&key) && wanted.is_none() {
                        wanted = Some((key.clone(), u.seed as u64));
                    }
                    let used = if self.models.contains_key(&key) { key } else { stand };
                    // A moving slot's clips play by the ground covered (their own travel over their length), so feet don't slide; other
                    // slots by the time since they started.
                    let anim_t = match natural_speed(&models[0]) {
                        Some(v) if !is_run && split_key(&used.2).0 == s.slot && s.speed > 0.05 => s.slot_distance / v,
                        _ => (frame.t - start).max(0.0) as f32,
                    };
                    let offsets = if is_run { &RUN_OFFSETS } else { &LOOP_OFFSETS };
                    let alone = at.len() == 1;
                    let harm = Harm { gore: frame.gore, blood: s.blood, hits, burn: s.burn, ..Harm::default() };
                    // The men in step share a pose.
                    let mut pose_of: HashMap<(usize, usize), usize> = HashMap::new();
                    for (k, [x, z]) in at.into_iter().enumerate() {
                        // Each man one of the soldiers and a little out of step, by his place (a man alone: the first, in time).
                        let h = man_hash(u.seed.wrapping_add(g as u32 * 7919), k);
                        let variation = (h % models.len() as u64) as usize;
                        let offset = if alone { 0 } else { ((h >> 32) % offsets.len() as u64) as usize };
                        let t = if is_run { (anim_t - offsets[offset]).max(0.0) } else { anim_t + offsets[offset] };
                        let mt = mount_t.map(|m| (m - RUN_OFFSETS[offset]).max(0.0));
                        let pose = *pose_of.entry((variation, offset)).or_insert_with(|| {
                            poses.push(PoseOf { models: models.clone(), variation, t, mount_t: mt, harm });
                            poses.len() - 1
                        });
                        let mut man = place * translation(Float3::new(x / units, 0.0, z / units)) * rotation_y(s.figure_turn);
                        if let Some(h) = ground {
                            man.m[1][3] = h(man.m[0][3] * units, man.m[2][3] * units) / units;
                        }
                        men.push(Man { pose, world: man, unit: u.id, place: [x.to_bits(), z.to_bits()], start });
                    }
                }
            }
        }

        // The poses on the pool: a few hundred with twenty cohorts.
        let posed: Vec<(Vec<UnitInstance>, Vec<FigureEffect>)> = {
            wce_prof!("cine.poses");
            poses
                .par_iter()
                .map(|p| {
                    let m = &p.models[p.variation];
                    let mut fx = if frame.gore || frame.burning { m.effects(p.t, p.mount_t, p.harm.burn > 0.0) } else { vec![] };
                    fx.retain(|f| if f.blood { frame.gore } else { frame.burning });
                    (m.instances_hurt(p.t, p.mount_t, true, &p.harm), fx)
                })
                .collect()
        };

        wce_prof!("cine.men");
        let mut figures: Vec<(Float4x4, &UnitInstance)> = Vec::with_capacity(men.len());
        for man in &men {
            let (pose, own_effects) = &posed[man.pose];
            for f in pose {
                let mut world = man.world;
                let scale = f.scale / units;
                for row in 0..3 {
                    for col in 0..3 {
                        world.m[row][col] *= scale;
                    }
                }
                figures.push((world * f.local, f));
            }
            for f in own_effects {
                let mut local = f.local;
                for row in local.m.iter_mut().take(3) {
                    row[3] /= units;
                }
                let started = f.fades.then_some(man.start.to_bits());
                effects.push(((man.unit, man.place, started, f.id), man.world * local, f.clone()));
            }
        }
        let waiting = wanted.is_some();
        if self.loading.is_none()
            && let Some((key, seed)) = wanted
        {
            self.status = format!("loading {} ({})...", key.0, key.2);
            self.load_models(e, key, seed);
        } else if self.loading.is_none() {
            self.status.clear();
        }

        if self.men.len() != figures.len() || self.men.iter().any(|&id| e.scene.find(id).is_none()) {
            for id in self.men.drain(..) {
                e.scene.remove(id);
            }
            self.men = figures
                .iter()
                .map(|_| e.scene.add(layer, Float4x4::IDENTITY, Payload::CameraRig(Default::default()), SourceRef { doc, item: 1 }))
                .collect();
        }
        for (&id, (world, f)) in self.men.iter().zip(figures) {
            e.scene.update_pose(id, world, f.instance.clone());
        }

        // The men's blood and fires: an emitter each while it plays, going with its bone.
        let now: HashSet<ManEffect> = effects.iter().map(|(k, ..)| *k).collect();
        self.men_vfx.retain(|k, id| {
            let kept = now.contains(k) && e.scene.find(*id).is_some();
            if !kept {
                e.scene.remove(*id);
            }
            kept
        });
        for (key, world, f) in effects {
            match self.men_vfx.get(&key) {
                Some(&id) => e.scene.update_emitter(id, world),
                None => {
                    let emitter = VfxEmitter { effect: f.effect, scale: f.scale / units, mesh: None, started: f.fades };
                    let id = e.scene.add(layer, world, Payload::VfxEmitter(emitter), SourceRef { doc, item: 1 });
                    self.men_vfx.insert(key, id);
                }
            }
        }

        // Not while more is to come: another model to ask for.
        self.men_shown = (self.loading.is_none() && !waiting).then(|| (shown, scene(e)));
    }

    /// The viewport no longer shows the keyed view it was given (flown since): a piloted camera's unkeyed change.
    pub fn view_changed(&self, e: &Editor) -> bool {
        let Some(c) = &self.applied else { return false };
        let units = e.scene.game_units.max(1e-3);
        let vc = e.viewport.camera();
        let eye = [vc.eye.x * units, vc.eye.y * units, vc.eye.z * units];
        let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0f32, f32::max);
        let f = |eye: [f32; 3], t: [f32; 3]| {
            let v = [t[0] - eye[0], t[1] - eye[1], t[2] - eye[2]];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
            v.map(|x| x / l)
        };
        let target = [vc.target.x * units, vc.target.y * units, vc.target.z * units];
        d(eye, c.position) > 0.01 || d(f(eye, target), f(c.position, c.target)) > 1e-3 || (vc.fov_y.to_degrees() - c.fov).abs() > 0.05
    }

    /// The keyed view is set again on the next update (Esc: drop the piloted camera's unkeyed change).
    pub fn reapply(&mut self) {
        self.applied = None;
    }

    /// The units' tables, once read.
    pub fn catalog(&self) -> Option<Arc<UnitCatalog>> {
        self.catalog.clone()
    }

    /// True while the units' models or tables are still loading (a movie waits for them).
    pub fn busy(&self) -> bool {
        self.catalog_rx.is_some() || self.loading.is_some()
    }
}

/// The battle camera's height range over the ground, metres (`battle_cameras`, land: `min_height` 2, `max_height_large` 90).
pub const GAME_CAMERA_HEIGHT: (f32, f32) = (2.0, 90.0);

/// A camera's height (metres) within the battle camera's range over the ground under it.
pub fn limited_height(p: [f32; 3], ground: &dyn Fn(f32, f32) -> f32) -> f32 {
    let g = ground(p[0], p[2]);
    p[1].clamp(g + GAME_CAMERA_HEIGHT.0, g + GAME_CAMERA_HEIGHT.1)
}

/// How fast a soldier's first clip covers the ground (metres a second at its size): a walk or run cycle's own speed. None for a clip
/// that stays on the spot.
fn natural_speed(m: &UnitModel) -> Option<f32> {
    let seg = m.man.segments.first()?;
    let length = seg.clip.anim.duration();
    let [x, z] = seg.clip.travel(length);
    let metres = (x * x + z * z).sqrt() * m.scale;
    (length > 0.0 && metres > 0.1).then_some(metres / length)
}

/// Metres the keyed camera moves between two shown frames beyond which the view counts as a cut.
const CUT_DISTANCE: f32 = 25.0;

/// The renderer's camera for a keyed camera (metres to the scene's units, the FOV from degrees).
pub fn camera_of(c: &wce_cinematic::eval::CameraState, units: f32) -> Camera {
    let up = c.up();
    Camera {
        eye: Float3::new(c.position[0] / units, c.position[1] / units, c.position[2] / units),
        target: Float3::new(c.target[0] / units, c.target[1] / units, c.target[2] / units),
        up: Float3::new(up[0], up[1], up[2]),
        fov_y: c.fov.to_radians().clamp(0.05, 3.0),
        znear: 1.0 / units,
        zfar: 13000.0 / units,
        ortho_height: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{COMMAND_GAP, CommandKind, command_men, command_places, man_hash};

    #[test]
    fn a_command_groups_men_have_their_kinds() {
        let names = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let g = wce_render::unit_catalog::CommandGroup {
            officers: names(&["a", "b"]),
            standard_bearers: names(&["c"]),
            musicians: names(&["d"]),
            front: true,
        };
        use CommandKind::{Musician, Officer, StandardBearer};
        let men: Vec<_> = command_men(&g).map(|(k, m)| (k, m.as_str())).collect();
        assert_eq!(men, [(Officer, "a"), (Officer, "b"), (StandardBearer, "c"), (Musician, "d")]);
    }

    #[test]
    fn the_command_group_stands_before_or_behind() {
        let front = command_places(3, 5, 1.4, true);
        assert_eq!(front.iter().map(|p| p[0]).collect::<Vec<_>>(), [0.0, 1.6, -1.6], "the first in the middle, then each side");
        assert!(front.iter().all(|p| (p[1] - (2.0 * 1.4 + COMMAND_GAP)).abs() < 1e-5), "before the front rank: {front:?}");
        assert!(command_places(1, 5, 1.4, false)[0][1] < -2.0 * 1.4, "behind the last rank");
    }

    #[test]
    fn a_section_over_leaves_its_hits() {
        let clip = |length: f64, looped: bool, offset: f32| wce_cinematic::eval::RunClip {
            slot: "HIT".into(),
            length,
            place: None,
            looped,
            offset,
            rate: 1.0,
            locked: false,
        };
        let blood = (vec![0.5, 1.5], 2.0);
        assert_eq!(super::section_hits(&blood, &clip(2.0, false, 0.0), 10.0), 2.0);
        // Cut short before its second.
        assert_eq!(super::section_hits(&blood, &clip(1.0, false, 0.0), 10.0), 1.0);
        // The last still coming out.
        assert!((super::section_hits(&blood, &clip(2.0, false, 0.0), 2.25) - 1.5).abs() < 1e-5);
        assert_eq!(super::section_hits(&(vec![0.5], 2.0), &clip(5.0, true, 0.0), 20.0), 3.0);
        assert_eq!(super::section_hits(&blood, &clip(0.4, false, 1.0), 20.0), 1.0);
    }

    #[test]
    fn the_men_are_mixed_not_striped() {
        // 120 men of 12 soldiers: each soldier among them, and no rank repeating the one before.
        let of = |k: usize| (man_hash(7, k) % 12) as usize;
        let mut seen = [0; 12];
        for k in 0..120 {
            seen[of(k)] += 1;
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
        let files = 20;
        let same = (files..120).filter(|&k| of(k) == of(k - files)).count();
        assert!(same < 20, "{same} men like the man before them in the file");
    }
}
