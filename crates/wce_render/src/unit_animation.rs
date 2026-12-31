//! A unit on its feet: one call from a unit and a time to what the scene draws.
//!
//! [`UnitModel`] holds a soldier (and his mount): his parts, skeleton and a schedule of clips. [`UnitModel::instances`] is a pure function of the
//! time, so that a timeline can scrub it. Slots are looked up through the unit's animation table.
//!
//! - The schedule loops, built once from the seed, so soldiers don't move as one: a slot's lines are its variations, picked by `selection_weight`, and a
//!   standing slot mixes in its `<slot>_IDLE_n` slots. Each clip blends in from the one before over its `blend_in_time`. A mount's schedule follows
//!   its rider's slot by slot, at the rider's lengths. **ASSUMPTION**: the engine's choice isn't traced; see [`pick`] for `single_frame_variant`.
//! - A `.anim` moves the body; the fingers come from the clip's `RHAND_POSE` / `LHAND_POSE` entries, whose numbers are the `HAND_POSE_*` slots in the
//!   engine's order (`BATTLE_ENTITY_ANIMATION_TYPE`); a hand without one is relaxed (`HAND_POSE_RELAX`).
//! - `SPLICE` entries (`META_DATA_SPLICE`) lay another clip over parts of the body by the region weights ([`Rig::regions`]): as a pose, or added as
//!   the difference from its reference.
//! - `WEAPON_LHAND`, `WEAPON_RHAND` and `WEAPON_HIP` entries hold a weapon bone to the left hand, the right hand or the hips as the clip has it, or as
//!   the clip's splice marked `is_weapon_pose` has it ([`Rig::hold_weapons`]). The bow in an archer's hand is there only by this: he stands and walks
//!   on the unarmed clips, whose bow bone is on the back, under a splice of `arc_ready.anim`.
//! - A clip's `PROP` and `ANIMATED_PROP` entries hold another model on a bone from their start to their end (to the clip's when their end is their
//!   start): the bow that bends while shooting, with a skeleton and a clip of its own. That clip is in the figure's space, so a bow is placed at the
//!   figure's origin (checked: it comes to the left hand); the men on a howdah, flags and wheels are placed from their bone ([`Prop::on_bone`]). It takes the place of the weapon slot its bone shows, the rigid bow of the definition
//!   (below). **ASSUMPTION** (not traced): its clip runs from the entry's start.
//! - A soldier's weapon slots show by name, not by where they are attached ([`crate::unit_assembly::weapon_of_slot`]: `weapon_1`, `weapon_2`, `shield`,
//!   `weapon_3`, `weapon_4` on weapon bones 1 to 5), as the game's `ENTITY_MAN_TRACKER::display_weapon_bone` displays the bone: inside a
//!   `WEAPON_ON` window for it (start and end both 0: the whole clip); outside, when the clip has any for it, hidden; else hidden under an
//!   active prop on it; else as the fragment line's `weapon_bone_n = on` flags say (none on: hidden). The weapon numbers are the
//!   skeleton's indices of `bn_weapon_01..05` in the humanoid skeletons. A standard bearer's bone 1, his standard, always shows. Not modelled: the
//!   battle state the game checks first (a man's equipment visibility), and its torch bearer (bones 1 and 2 hidden). Three Kingdoms' slots
//!   are `weapon_1` to `weapon_6` on the bones of their numbers, and the slot's `EquipmentDisplay` takes the flags' place.
//!
//! - A clip travels (`bn_hips` from its first to its last frame: the battle moves the entity along) and a schedule stays where it is: that travel, on the
//!   ground plane, is taken out of the clip's root bones as it goes, so a walk loops on the spot. A timeline moving a unit would add it back: [`Clip::travel`].
//!
//! Not here yet: face poses, the `DOCK_EQPT_*` entries (no vanilla unit's clip has one).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use wce_formats::anim::{Animation, BoneLocal};
use wce_formats::anim_meta::{Meta, MetaEntry};
use wce_formats::anim_tables::{AnimationTable, FragmentEntry, parse_fragment};
use wce_foundation::math::{Float3, Float4x4, rotation_y, translation};
use wce_scene::render_scene::{KEPT_BONE, SKINNED_NO_OFFSET, SkinnedCut, SkinnedInstance, SkinnedPart, Wounds};

use crate::anim_pose::{inverse_binds, palette, world_pose};
use crate::unit_assembly::{AssembledPart, AssembledUnit, Attach, FIRST_WEAPON, Reader, Rng, assemble};
use crate::unit_catalog::{Mount, UnitCatalog, variant_path};
use crate::unit_gore::{self, FigureEffect, Harm, Limb};

/// The hand pose (an index into [`HAND_POSES`]) of a hand the clip gives none: `HAND_POSE_RELAX`, as the game does.
const HAND_RELAXED: usize = 0;

/// The `HAND_POSE_*` slots, by the number a clip's metadata gives.
pub(crate) const HAND_POSES: [&str; 9] = [
    "HAND_POSE_RELAX",
    "HAND_POSE_FLAX",
    "HAND_POSE_FLAT",
    "HAND_POSE_SHIELD",
    "HAND_POSE_SPEAR_CLENCH",
    "HAND_POSE_SWORD_ANGLED",
    "HAND_POSE_SWORD_STAND",
    "HAND_POSE_SWORD_STRAIGHT",
    "HAND_POSE_POINT",
];

/// The packs' path of a file the animation data names. Some of the game's metadata roots its paths (`/animations/...`: the splices of the
/// raised shield and the crouch), as some materials do their textures.
pub(crate) fn file_path(path: &str) -> String {
    wce_vfs::normalize(path).trim_start_matches('/').to_owned()
}

/// A fragment's slots.
type FragmentSlots = HashMap<String, Vec<FragmentEntry>>;

/// A weapon of a table: one of its fragments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Weapon {
    /// The fragment's name, as the table lists it.
    pub fragment: String,

    /// Held in the missile stance (the `SHOOT_` slots: a bow, a javelin, a sling, but a pike too), else a melee weapon's.
    pub missile: bool,

    /// It shoots (`FIRE`, a rider's `RIDER_FIRE_*`): a pike doesn't.
    pub shoots: bool,

    /// A rider's ([`rides`]). The table of a man on foot often lists them too.
    pub rider: bool,
}

/// What a fragment is, by the slots it holds (the names don't say: TDD's `dale_longbow_fragment`, `rom_horse_rider_galadhrim_bow`): a
/// weapon when it holds a rider's `RIDER_CARRY_WEAPON`, a missile slot or (after the table's first fragment, the unarmed one) `STAND`;
/// a missile weapon when it holds a missile slot and no first attack. None: the unarmed base, cinematics, matched combat.
fn weapon_class(first: bool, slots: &FragmentSlots) -> Option<bool> {
    let missile = shoots(slots) || slots.contains_key("SHOOT_STAND");
    let melee = slots.contains_key("ATTACK_1") || slots.contains_key("RIDER_ATTACK_1");
    let weapon = missile || slots.contains_key("RIDER_CARRY_WEAPON") || (!first && slots.contains_key("STAND"));
    weapon.then_some(missile && !melee)
}

/// A fragment's weapon is fired or thrown.
fn shoots(slots: &FragmentSlots) -> bool {
    slots.keys().any(|k| k == "FIRE" || k.starts_with("RIDER_FIRE_"))
}

/// A fragment is a rider's: it holds `RIDER_` slots and no `STAND` (some hold a few others, `VOMIT_SPLICE_1`).
fn rides(slots: &FragmentSlots) -> bool {
    !slots.contains_key("STAND") && slots.keys().any(|k| k.starts_with("RIDER_"))
}

/// A table's clips, by slot.
#[derive(Clone, Debug, Default)]
pub struct AnimationSet {
    pub skeleton: String,

    /// The table's slots for the weapon in hand: the later fragments override the earlier ones' slots, the weapon's own fragments last
    /// (**ASSUMPTION**: how the engine picks a weapon's fragment isn't traced; this is what the data supports).
    pub slots: HashMap<String, Vec<FragmentEntry>>,

    /// Each fragment's slots, in the table's order.
    pub(crate) fragments: Vec<(String, FragmentSlots)>,

    /// The table's weapons, in its order.
    pub weapons: Vec<Weapon>,

    /// The weapon in hand (an index into `weapons`).
    pub weapon: Option<usize>,

    /// Whether its man rides (the riders' fragments are his) and whether his unit shoots: what his default weapon goes by.
    pub rides: bool,
    pub shoots: bool,

    /// Three Kingdoms': a later fragment wins over an earlier one and `weapons` is empty, as a unit has a table for its weapons.
    pub three_kingdoms: bool,
}

impl AnimationSet {
    pub fn load(read: &Reader, table: &AnimationTable) -> Self {
        let mut fragments = vec![];
        for name in &table.fragments {
            // Attila's text fragments, else Three Kingdoms' JSON ones
            let fragment = match read(&format!("animations/animation_fragments/{name}.txt")) {
                Some(bytes) => parse_fragment(&String::from_utf8_lossy(&bytes)),
                None => read(&format!("animations/database/battle/fragments/{name}.txt"))
                    .and_then(|b| wce_formats::anim_tables::parse_fragment_three_kingdoms(&String::from_utf8_lossy(&b))),
            };
            let Some(fragment) = fragment else { continue };
            let mut own = FragmentSlots::new();
            for e in fragment.entries.into_iter().filter(|e| !e.filename.is_empty()) {
                own.entry(e.slot.clone()).or_default().push(e);
            }

            own.extend(fragment.disabled.into_iter().map(|slot| (slot, vec![])));
            fragments.push((name.clone(), own));
        }

        let weapons = fragments
            .iter()
            .enumerate()
            .filter(|_| !table.three_kingdoms)
            .filter_map(|(k, (name, slots))| {
                let missile = weapon_class(k == 0, slots)?;
                Some(Weapon { fragment: name.clone(), missile, shoots: shoots(slots), rider: rides(slots) })
            })
            .collect();
        let mut set =
            Self { skeleton: table.skeleton.clone(), fragments, weapons, three_kingdoms: table.three_kingdoms, ..Self::default() };
        set.set_weapon(None);
        set
    }

    /// The weapon a unit holds unless told: its missile weapon (the game's missile units stand with it out) or its pike, else its melee
    /// weapon; the last of the table's of that kind (the one that wins its slots). Not a weapon that shoots when the unit has nothing to
    /// shoot (many melee units share a table with javelins), nor a rider's on foot, unless there is no other.
    pub fn default_weapon(&self) -> Option<usize> {
        let last = |ok: &dyn Fn(&Weapon) -> bool| self.weapons.iter().rposition(ok);
        let his = |w: &Weapon| w.rider == self.rides && (self.shoots || !w.shoots);
        last(&|w| his(w) && w.missile)
            .or_else(|| last(&his))
            .or_else(|| last(&|w| w.rider == self.rides))
            .or_else(|| last(&|w| w.missile))
            .or_else(|| last(&|_| true))
    }

    /// Takes the weapon of `fragment` in hand (none, or one the table hasn't: the default one): the slots of the other fragments, then
    /// of the other kind's weapons, then of this kind's, this one's last.
    pub fn set_weapon(&mut self, fragment: Option<&str>) {
        self.weapon = fragment.and_then(|f| self.weapons.iter().position(|w| w.fragment == f)).or_else(|| self.default_weapon());
        let chosen = self.weapon.map(|w| self.weapons[w].clone());
        let rank = |name: &str| match (self.weapons.iter().find(|w| w.fragment == name), &chosen) {
            (None, _) => 0,
            (Some(_), None) => 1,
            (Some(w), Some(c)) if w.fragment == c.fragment => 4,
            (Some(w), Some(c)) if w.missile == c.missile => 3,
            (Some(_), Some(_)) => 2,
        };
        let mut order: Vec<&(String, FragmentSlots)> = self.fragments.iter().collect();
        order.sort_by_key(|(name, _)| rank(name));
        let mut slots = HashMap::new();
        for (_, own) in order {
            slots.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }

        slots.retain(|_, lines: &mut Vec<FragmentEntry>| !lines.is_empty());
        self.slots = slots;
    }

    /// The slots whose clips are of the whole body: no hand poses, no layers over another clip.
    pub fn actions(&self) -> impl Iterator<Item = (&str, &[FragmentEntry])> {
        let whole = |(slot, lines): &(&String, &Vec<FragmentEntry>)| !HAND_POSES.contains(&slot.as_str()) && !lines.iter().any(is_layer);
        self.slots.iter().filter(whole).map(|(slot, lines)| (slot.as_str(), lines.as_slice()))
    }

    /// The fragment a slot's clips are of, with the weapon in hand.
    pub fn fragment_of(&self, slot: &str) -> Option<&str> {
        let shown = self.slots.get(slot)?;
        self.fragments.iter().rev().find(|(_, own)| own.get(slot) == Some(shown)).map(|(name, _)| name.as_str())
    }

    /// The weapon in hand is a missile weapon; in Three Kingdoms, the unit shoots and its table has the slots for it.
    pub fn missile(&self) -> bool {
        self.weapon.is_some_and(|w| self.weapons[w].missile)
            || (self.three_kingdoms && self.shoots && self.slots.contains_key("SHOOT_STAND"))
    }
}

/// A clip laid over another one, as the difference from its reference: a rider's weapon pose (`RIDER_CARRY_WEAPON`, the lance's
/// `RIDER_CHARGE`). Measured: `lance_stand_pose.anim` is `horse_rider_stand.anim`'s first frame with the spine, arms and weapon bones
/// changed (hips and legs within 0.2 degrees), `lance_charge_pose.anim` the gallop's the same way. The game lays it over whatever the
/// rider's body plays (**ASSUMPTION**: the engine's layering isn't traced; the poses only make sense so).
#[derive(Clone, Debug, Default)]
pub struct Layer {
    pub anim: Animation,

    /// What it is the difference from: the first frame of `base`.
    pub reference: Vec<BoneLocal>,

    /// The slot whose clip it was made over: its lower body matches.
    pub base: String,
}

impl Layer {
    /// `locals` (a pose of the skeleton) with the layer at `t` added.
    fn apply(&self, t: f32, locals: &mut [BoneLocal]) {
        let over = self.anim.sample(t.rem_euclid(self.anim.duration().max(1e-3)));
        for ((l, base), over) in locals.iter_mut().zip(&self.reference).zip(&over) {
            *l = add_local(*l, *base, *over);
        }
    }
}

/// The base clips a rider's layer may be made over, and a man's on foot.
const RIDER_BASES: [&str; 5] = ["RIDER_STAND", "RIDER_WALK", "RIDER_TROT", "RIDER_CANTER", "RIDER_GALLOP"];
const FOOT_BASES: [&str; 3] = ["STAND", "WALK_1", "RUN_1"];

/// A slot a rider's weapon pose (`RIDER_CARRY_WEAPON`) lies over: his riding body (standing, the gaits, their transitions, turns and
/// steps). Not his weapon's actions, his deaths, his mounting.
fn carries(slot: &str) -> bool {
    slot.strip_prefix("RIDER_").is_some_and(|s| {
        ["STAND", "WALK", "TROT", "CANTER", "GALLOP", "TURN", "STEP"].iter().any(|p| s.starts_with(p)) && !s.contains("DEATH")
    })
}

/// How far apart two poses' lower bodies are (hips and legs): the sum of their rotations' angles, radians.
fn lower_body_distance(bones: &[String], a: &[BoneLocal], b: &[BoneLocal]) -> f32 {
    bones
        .iter()
        .enumerate()
        .filter(|(_, n)| lower_body(n))
        .filter_map(|(i, _)| Some((a.get(i)?.1, b.get(i)?.1)))
        .map(|(p, q)| 2.0 * p.iter().zip(&q).map(|(x, y)| x * y).sum::<f32>().abs().min(1.0).acos())
        .sum()
}

/// A model a clip holds on a bone.
#[derive(Clone, Debug, Default)]
pub struct Prop {
    pub model: String,

    /// When it appears in the clip.
    pub start: f32,

    /// When it goes; none after its start: it stays to the clip's end (a bow's end is its start).
    pub end: f32,

    /// The figure's bone that carries it.
    pub bone: u32,

    /// From that bone to the model ([`Prop::on_bone`]).
    pub offset: Float4x4,

    /// Its own skeleton and clip; `None` for a model that doesn't move.
    pub anim: Option<(Rig, Animation)>,

    /// Placed from its bone. Not a bow, a crossbow or a sling with a clip of its own: that clip has the weapon where the figure's
    /// hand is, in the figure's space, and the bone only says what it replaces.
    pub on_bone: bool,
}

impl Prop {
    /// Whether it is there `t` seconds into a clip of `duration`. One whose end is the clip's (to a frame) stays when the clip is
    /// held at its end.
    fn shown(&self, t: f32, duration: f32) -> bool {
        self.start <= t && (self.end <= self.start || t < self.end || self.end > duration - 0.05)
    }
}

/// Another clip laid over a clip.
#[derive(Clone, Debug, Default)]
pub struct Splice {
    pub anim: Animation,

    /// What an additive splice is the difference from: its first frame, on the skeleton.
    pub reference: Option<Vec<BoneLocal>>,

    /// Torso, left arm, right arm, legs.
    pub weights: [f32; 4],
    pub blend_in: f32,
    pub blend_out: f32,
    pub additive: bool,

    /// The clip's held weapons are held as this one holds them.
    pub weapon_pose: bool,

    /// It plays from its start to its end, else along the clip.
    pub stretch: bool,
    pub start: f32,
    pub end: f32,
}

/// How much an entry counts at `t` (the engine's `META_DATA` weight): all of it from its start to its end, or throughout when both are 0;
/// it comes in over `blend_in` before its start and goes out over `blend_out` after its end.
fn entry_weight(t: f32, start: f32, end: f32, blend_in: f32, blend_out: f32) -> f32 {
    if start == 0.0 && end == 0.0 {
        1.0
    } else if t < start {
        if blend_in > 0.0 { (1.0 - (start - t) / blend_in).max(0.0) } else { 0.0 }
    } else if t > end {
        if blend_out > 0.0 { (1.0 - (t - end) / blend_out).max(0.0) } else { 0.0 }
    } else {
        1.0
    }
}

/// A clip on its skeleton, its metadata and what its entries add.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    /// The clip's file, and those of its events, as the line of the fragment names them.
    pub files: Arc<[String; 3]>,
    pub anim: Animation,
    pub meta: Option<Meta>,
    pub props: Vec<Prop>,
    pub splices: Vec<Splice>,
}

/// One clip of a schedule.
#[derive(Clone, Debug, Default)]
pub struct Segment {
    pub clip: Arc<Clip>,
    pub slot: String,

    /// The slot whose clip moves the body: the slot, or a layer's base (a mount follows it).
    pub body: String,

    /// A clip of the slot laid over the body's ([`Layer`]); none: the figure's weapon pose where it carries one.
    pub layer: Option<Arc<Layer>>,

    /// How long it plays: the clip's duration, or the rider's segment's on a mount.
    pub length: f32,
    pub blend_in: f32,

    /// The weapon bones its fragment line shows ([`FragmentEntry::equipment_display`]); `None` for a clip named by file, which has no line:
    /// its weapon bones show unless a `WEAPON_ON` says otherwise.
    pub equipment: Option<u8>,

    /// Where its root goes in the figure's frame: x, z (scene units of the clip, metres) and a turn about y (radians), applied after the
    /// travel is taken out (or kept). A sequence's key places a clip so; a schedule's segments have none.
    pub root: [f32; 3],

    /// Its travel kept: the root moves as the clip has it (a matched combat's clips, authored in one space for both men). Else taken out.
    pub travel: bool,

    /// Its root held where it starts on the ground (its whole travel taken out, as made): the unit's place follows the clip instead
    /// (a path's start or stop, [`Clip::root_offset`]). Else its travel is taken out at an even speed.
    pub locked: bool,

    /// A sequence's clip played over and over for its length (else once, its last frame held), from `offset` seconds in, at `rate`
    /// times its speed (0: as made).
    pub looped: bool,
    pub offset: f32,
    pub rate: f32,
}

impl Segment {
    /// The travel taken out of its root at clip time `t`: none when kept, all of it when locked, else an even share.
    fn removed(&self, t: f32) -> [f32; 2] {
        if self.travel {
            [0.0; 2]
        } else if self.locked {
            self.clip.root_offset(t)
        } else {
            self.clip.travel(t)
        }
    }

    /// The time in the clip `inside` seconds into the segment: its offset and rate applied, wrapped when looped.
    pub fn clip_time(&self, inside: f32) -> f32 {
        let rate = if self.rate > 0.0 { self.rate } else { 1.0 };
        let t = self.offset + inside * rate;
        let d = self.clip.anim.duration();
        if self.looped && d > 1e-4 { t.rem_euclid(d) } else { t }
    }
}

/// One clip of a sequence ([`UnitModel::play_sequence`]): a slot (or `file:<path of a .anim>`), how long it plays, where its root goes,
/// whether it keeps its travel, the least blend from the clip before.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SequenceClip {
    pub slot: String,
    pub length: f32,
    pub root: [f32; 3],
    pub travel: bool,
    /// Its root held on the ground ([`Segment::locked`]).
    pub locked: bool,
    pub blend_in: f32,
    /// Played over and over for its length (else once, its last frame held), from `offset` seconds in, at `rate` times its speed.
    pub looped: bool,
    pub offset: f32,
    pub rate: f32,
}

/// The prefix of a slot naming an animation file of the packs instead of a slot of the table.
pub const FILE_SLOT: &str = "file:";

/// Between a rider's clip and his mount's in a `file:` slot (a matched combat's rider: `file:<rider's>|<mount's>`).
pub const MOUNT_SEPARATOR: char = '|';

/// The mount's slot for its rider's: the rider's own without `RIDER_` (or its first variant), the mount's clip of a rider's `file:`
/// slot, else standing.
fn mount_slot(set: &AnimationSet, slot: &str) -> String {
    if let Some(file) = slot.strip_prefix(FILE_SLOT) {
        return match file.split_once(MOUNT_SEPARATOR) {
            Some((_, mount)) => format!("{FILE_SLOT}{mount}"),
            None => "STAND".to_owned(),
        };
    }
    let own = slot.strip_prefix("RIDER_").unwrap_or(slot);
    [own.to_owned(), format!("{own}_1")].into_iter().find(|o| set.slots.contains_key(o)).unwrap_or_else(|| "STAND".to_owned())
}

/// What the scene draws of a unit at a moment.
#[derive(Clone, Debug)]
pub struct UnitInstance {
    /// The figure's scale.
    pub scale: f32,

    /// Between the unit's origin (scaled) and this instance: the identity but for a prop.
    pub local: Float4x4,
    pub instance: SkinnedInstance,

    /// Per part of the instance, the figure's part it shows (an index into its `parts.parts`), `None` for a prop a clip holds.
    pub sources: Arc<Vec<Option<usize>>>,

    /// The mount's (else the man's).
    pub mount: bool,
}

pub(crate) fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn normalised(q: [f32; 4]) -> [f32; 4] {
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    q.map(|v| v / len)
}

/// Between two local transforms: translations lerped, rotations nlerped along the shorter arc.
fn blend_local(a: BoneLocal, b: BoneLocal, w: f32) -> BoneLocal {
    let sign = if a.1.iter().zip(&b.1).map(|(x, y)| x * y).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
    (std::array::from_fn(|c| a.0[c] + (b.0[c] - a.0[c]) * w), normalised(std::array::from_fn(|c| a.1[c] + (sign * b.1[c] - a.1[c]) * w)))
}

/// `local` with the difference from `base` to `over` added.
fn add_local(local: BoneLocal, base: BoneLocal, over: BoneLocal) -> BoneLocal {
    let inverse = [-base.1[0], -base.1[1], -base.1[2], base.1[3]];
    (std::array::from_fn(|c| local.0[c] + over.0[c] - base.0[c]), normalised(qmul(local.1, qmul(inverse, over.1))))
}

fn conjugate(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

fn rotate(q: [f32; 4], [x, y, z]: [f32; 3]) -> [f32; 3] {
    let r = qmul(qmul(q, [x, y, z, 0.0]), conjugate(q));
    [r[0], r[1], r[2]]
}

/// `child` (given in `parent`'s space) in the space `parent` is given in.
fn compose(parent: BoneLocal, child: BoneLocal) -> BoneLocal {
    let at = rotate(parent.1, child.0);
    (std::array::from_fn(|c| parent.0[c] + at[c]), normalised(qmul(parent.1, child.1)))
}

/// `of` in `base`'s space, both given in one: [`compose`]'s inverse.
fn relative(base: BoneLocal, of: BoneLocal) -> BoneLocal {
    let inverse = conjugate(base.1);
    (rotate(inverse, std::array::from_fn(|c| of.0[c] - base.0[c])), normalised(qmul(inverse, of.1)))
}

/// Bone `i` of a pose in the figure's space.
fn bone_world(parents: &[i32], locals: &[BoneLocal], i: usize) -> Option<BoneLocal> {
    let mut world = *locals.get(i)?;
    let mut at = i;
    while let Ok(p) = usize::try_from(*parents.get(at)?) {
        world = compose(*locals.get(p)?, world);
        at = p;
    }
    Some(world)
}

/// The fingers: which bones a hand pose moves. The clips name them `bn_lefthandindex1`...
pub(crate) fn hand_side(bone: &str) -> Option<bool> {
    let finger = |b: &str| b.starts_with("index") || b.starts_with("ring") || b.starts_with("thumb");
    if bone.strip_prefix("bn_lefthand").is_some_and(finger) {
        Some(true)
    } else if bone.strip_prefix("bn_righthand").is_some_and(finger) {
        Some(false)
    } else {
        None
    }
}

/// A bone of the lower body: the hips and the legs.
fn lower_body(bone: &str) -> bool {
    let limb = bone.strip_prefix("bn_left").or_else(|| bone.strip_prefix("bn_right"));
    bone == "bn_hips" || limb.is_some_and(|r| ["upleg", "leg", "foot", "toe"].iter().any(|p| r.starts_with(p)))
}

/// The weapon bones, by number from 1.
const WEAPON_BONES: [&str; 5] = ["bn_weapon_01", "bn_weapon_02", "bn_weapon_03", "bn_weapon_04", "bn_weapon_05"];

/// The bones each of a splice's weights moves (torso, left arm, right arm, legs), as the engine's splice picks them, by depth in the
/// skeleton: the torso, from `bn_spine` down to the depth above `bn_head` (so the shoulders and upper arms at those depths too); an arm, from
/// its shoulder to its hand's depth; the legs, the hips alone, the weapon bones and all below the upper legs. A bone may be of several: the
/// later ones win.
fn splice_regions(skeleton: &Animation) -> [Vec<usize>; 4] {
    let bone = |name: &str| skeleton.bones.iter().position(|b| b == name);
    let depth = |top: usize, mut i: usize| {
        let mut d = 0;
        while i != top {
            i = usize::try_from(*skeleton.parents.get(i)?).ok()?;
            d += 1;
        }
        Some(d)
    };
    let below = |top: Option<usize>, levels: usize| {
        let bones = (0..skeleton.bones.len()).filter(move |i| top.and_then(|top| depth(top, *i)).is_some_and(|d| d < levels));
        bones.collect::<Vec<usize>>()
    };
    let levels = |from: &str, to: &str| bone(from).zip(bone(to)).and_then(|(a, b)| depth(a, b));
    let arm = |side: &str| {
        below(bone(&format!("bn_{side}shoulder")), levels(&format!("bn_{side}shoulder"), &format!("bn_{side}hand")).map_or(0, |d| d + 1))
    };
    let mut legs: Vec<usize> = bone("bn_hips").into_iter().chain(WEAPON_BONES.iter().filter_map(|w| bone(w))).collect();
    legs.extend(below(bone("bn_leftupleg"), usize::MAX));
    legs.extend(below(bone("bn_rightupleg"), usize::MAX));
    [below(bone("bn_spine"), levels("bn_spine", "bn_head").unwrap_or(0)), arm("left"), arm("right"), legs]
}

/// A skeleton with what it needs to pose: its bind and the hand poses of the set.
#[derive(Clone, Debug, Default)]
pub struct Rig {
    pub skeleton: Animation,
    binds: Vec<Float4x4>,

    /// By `HAND_POSES`' number: per bone its local transform, where the bone is a finger.
    hands: Vec<Option<Vec<BoneLocal>>>,

    /// The bones each of a splice's weights moves ([`splice_regions`]).
    regions: [Vec<usize>; 4],
}

impl Rig {
    pub fn load(read: &Reader, set: &AnimationSet) -> Option<Self> {
        Self::of_skeleton(read, set, &set.skeleton)
    }

    fn of_skeleton(read: &Reader, set: &AnimationSet, name: &str) -> Option<Self> {
        let stem = format!("animations/skeletons/{name}");
        let skeleton = Animation::decode(&read(&format!("{stem}.anim"))?, 1)?;
        let binds = inverse_binds(&read(&format!("{stem}.bone_inv_trans_mats"))?)?;
        let hands = HAND_POSES
            .iter()
            .map(|slot| {
                let path = &set.slots.get(*slot)?.first()?.filename;
                let mut clip = Animation::decode(&read(&file_path(path))?, 1)?;
                clip.on_skeleton(&skeleton);
                clip.frames.into_iter().next()
            })
            .collect();
        let regions = splice_regions(&skeleton);
        Some(Self { skeleton, binds, hands, regions })
    }

    /// Whether models and clips made for the skeleton `name` move with this one: it is this one, or this one begins with its bones
    /// (`rome_man`, the cinematics' and the campaign's, is the soldiers' `rome_man_game` and a face's bones after it).
    pub fn carries(&self, read: &Reader, name: &str) -> bool {
        let own = &self.skeleton.bones;
        name.eq_ignore_ascii_case(&self.skeleton.skeleton)
            || read(&format!("animations/skeletons/{name}.anim"))
                .and_then(|b| Animation::decode(&b, 1))
                .is_some_and(|other| own.starts_with(&other.bones))
    }

    /// A bone by name. Three Kingdoms' skeletons name theirs without Attila's `bn_`, and the weapon bones without the leading zero too:
    /// `weapon_1` is found as `bn_weapon_1` and as `bn_weapon_01`.
    pub fn bone(&self, name: &str) -> Option<u32> {
        let find = |n: &str| self.skeleton.bones.iter().position(|b| b == n).map(|i| i as u32);
        find(name).or_else(|| {
            let bare = name.strip_prefix("bn_")?;
            find(bare).or_else(|| find(&format!("weapon_{}", bare.strip_prefix("weapon_")?.trim_start_matches('0'))))
        })
    }

    pub fn clip(&self, read: &Reader, entry: &FragmentEntry) -> Option<Clip> {
        let mut anim = Animation::decode(&read(&file_path(&entry.filename))?, usize::MAX)?;
        anim.on_skeleton(&self.skeleton);
        let meta = (!entry.metadata.is_empty()).then(|| read(&file_path(&entry.metadata)).and_then(|b| Meta::decode(&b))).flatten();
        let files = [&entry.filename, &entry.metadata, &entry.metadata_sound].map(|p| file_path(p));
        let mut clip = Clip { files: Arc::new(files), anim, ..Clip::default() };
        self.put_events(read, &mut clip, meta);
        Some(clip)
    }

    /// Gives a clip these events: what is shown of them comes with them.
    fn put_events(&self, read: &Reader, clip: &mut Clip, meta: Option<Meta>) {
        let entries = || meta.iter().flat_map(|m| &m.entries);
        clip.props =
            entries().filter(|e| matches!(e.kind.as_str(), "PROP" | "ANIMATED_PROP")).filter_map(|e| Self::prop(read, e)).collect();
        clip.splices = entries().filter(|e| e.kind == "SPLICE").filter_map(|e| self.splice(read, e)).collect();
        clip.meta = meta;
    }

    /// A `SPLICE` entry. From version 3: clip, reference, the four weights, blend in and out, additive, weapon pose (and from 4, stretch); before: clip, the
    /// four weights, weapon pose.
    fn splice(&self, read: &Reader, e: &wce_formats::anim_meta::MetaEntry) -> Option<Splice> {
        let v = e.version.unwrap_or(0);
        let first = if v >= 3 { 2 } else { 1 };
        let weights = [e.f32(first)?, e.f32(first + 1)?, e.f32(first + 2)?, e.f32(first + 3)?];
        let (blend_in, blend_out) = if v >= 3 { (e.f32(6)?, e.f32(7)?) } else { (0.0, 0.0) };
        let additive = v >= 3 && e.str(8) == Some("true");
        let weapon_pose = e.str(if v >= 3 { 9 } else { 5 }) == Some("true");
        let stretch = v >= 4 && e.str(10) == Some("true");
        let on_skeleton = |path: &str| {
            let mut anim = Animation::decode(&read(&file_path(path))?, usize::MAX)?;
            anim.on_skeleton(&self.skeleton);
            Some(anim)
        };

        let anim = on_skeleton(e.str(0)?)?;
        // The engine takes the clip itself where the splice names no reference.
        let reference = match e.str(1).filter(|r| additive && !r.is_empty()) {
            Some(path) => Some(on_skeleton(path)?.sample(0.0)),
            None => None,
        };
        Some(Splice { anim, reference, weights, blend_in, blend_out, additive, weapon_pose, stretch, start: e.start, end: e.end })
    }

    /// Lays a clip's splices over a pose at `t` of the clip, as the engine does: a splice plays as far along as the clip is (`stretch`: as
    /// its own window), whatever its length.
    fn apply_splices(&self, clip: &Clip, t: f32, locals: &mut [BoneLocal]) {
        let t = t.clamp(0.0, clip.anim.duration());
        for s in &clip.splices {
            let weight = entry_weight(t, s.start, s.end, s.blend_in, s.blend_out);
            if weight <= 0.0 {
                continue;
            }

            let along =
                if s.stretch && s.end - s.start > 1e-3 { (t - s.start) / (s.end - s.start) } else { t / clip.anim.duration().max(1e-3) };
            let pose = s.anim.sample(along.clamp(0.0, 1.0) * s.anim.duration());
            // What it adds to: the pose as it was before this splice, over all its regions.
            let target: Vec<BoneLocal> = if s.additive {
                let own;
                let reference = match &s.reference {
                    Some(r) => r,
                    None => {
                        own = clip.anim.sample(0.0);
                        &own
                    }
                };
                locals.iter().zip(reference).zip(&pose).map(|((l, base), over)| add_local(*l, *base, *over)).collect()
            } else {
                pose
            };
            for (bones, w) in self.regions.iter().zip(s.weights).filter(|(_, w)| *w > 0.0) {
                for &i in bones {
                    if let (Some(l), Some(to)) = (locals.get_mut(i), target.get(i)) {
                        *l = blend_local(*l, *to, (w * weight).min(1.0));
                    }
                }
            }
        }
    }

    /// Holds the weapon bones a clip's `WEAPON_LHAND`, `WEAPON_RHAND` and `WEAPON_HIP` entries name to the hand (the hips) of the pose at
    /// `t`, as they are to the hand of the clip itself; or, when one of its splices is a weapon pose, of the first such at its start.
    fn hold_weapons(&self, clip: &Clip, t: f32, locals: &mut [BoneLocal]) {
        let holds = |e: &&MetaEntry| matches!(e.kind.as_str(), "WEAPON_LHAND" | "WEAPON_RHAND" | "WEAPON_HIP");
        let mut entries: Vec<&MetaEntry> = clip.meta.iter().flat_map(|m| &m.entries).filter(holds).collect();
        if entries.is_empty() {
            return;
        }

        // The right hand's, the left's, then the hips'.
        entries.sort_by_key(|e| ["WEAPON_RHAND", "WEAPON_LHAND"].iter().position(|k| *k == e.kind).unwrap_or(2));
        let source = clip.splices.iter().find(|s| s.weapon_pose).map_or_else(|| clip.anim.sample(t), |s| s.anim.sample(0.0));
        let parents = &self.skeleton.parents;
        for e in entries {
            let by = match e.kind.as_str() {
                "WEAPON_LHAND" => "bn_lefthand",
                "WEAPON_RHAND" => "bn_righthand",
                _ => "bn_hips",
            };
            let weight = entry_weight(t, e.start, e.end, e.f32(1).unwrap_or(0.0), e.f32(2).unwrap_or(0.0));
            let weapon = e.u32(0).and_then(|n| WEAPON_BONES.get((n as usize).checked_sub(1)?)).and_then(|w| self.bone(w));
            let (Some(weapon), Some(by), true) = (weapon.map(|b| b as usize), self.bone(by).map(|b| b as usize), weight > 0.0) else {
                continue;
            };
            let held = (|| {
                let hold = relative(bone_world(parents, &source, by)?, bone_world(parents, &source, weapon)?);
                let world = compose(bone_world(parents, locals, by)?, hold);
                Some(match usize::try_from(*parents.get(weapon)?) {
                    Ok(p) => relative(bone_world(parents, locals, p)?, world),
                    Err(_) => world,
                })
            })();
            if let (Some(held), Some(l)) = (held, locals.get_mut(weapon)) {
                *l = blend_local(*l, held, weight);
            }
        }
    }

    /// A `PROP` or `ANIMATED_PROP` entry: model, clip (may be empty), position, rotation, bone.
    fn prop(read: &Reader, e: &wce_formats::anim_meta::MetaEntry) -> Option<Prop> {
        let f: Vec<f32> = (2..9).map(|i| e.f32(i)).collect::<Option<_>>()?;
        let offset = world_pose(&[-1], &[([f[0], f[1], f[2]], [f[3], f[4], f[5], f[6]])])[0];
        let anim = Some(e.str(1)?).filter(|a| !a.is_empty()).and_then(|path| {
            let mut anim = Animation::decode(&read(&file_path(path))?, usize::MAX)?;
            let rig = Self::of_skeleton(read, &AnimationSet::default(), &anim.skeleton.clone())?;
            anim.on_skeleton(&rig.skeleton);
            Some((rig, anim))
        });
        // Told apart by the data (every `ANIMATED_PROP` of Attila's and TDD's, 2026-12-27): the men on a Mûmakil's howdah have 1 in the
        // field after the bone, and flags and wheels a clip whose first bone is at its origin; a weapon's is at the hand.
        let from_origin = |(_, a): &(Rig, Animation)| a.sample(0.0).first().is_some_and(|(at, _)| at.iter().all(|v| v.abs() < 0.01));
        let on_bone = e.u32(10) == Some(1) || anim.as_ref().is_none_or(from_origin);
        Some(Prop { model: file_path(e.str(0)?), start: e.start, end: e.end, bone: e.u32(9)?, offset, anim, on_bone })
    }

    /// The hand pose number in force at `t`: the last entry of `kind` that has started, else the relaxed hand.
    fn hand_at(clip: &Clip, kind: &str, t: f32) -> usize {
        let entries = clip.meta.iter().flat_map(|m| &m.entries).filter(|e| e.kind == kind);
        entries
            .filter(|e| e.start <= t)
            .max_by(|a, b| a.start.total_cmp(&b.start))
            .and_then(|e| e.u32(0))
            .map_or(HAND_RELAXED, |n| n as usize)
    }

    /// The bones' local transforms of a clip at `t` (seconds, held at its end).
    pub fn locals(&self, clip: &Clip, t: f32) -> Vec<BoneLocal> {
        let mut locals = clip.anim.sample(t);
        self.apply_splices(clip, t, &mut locals);
        self.hold_weapons(clip, t, &mut locals);
        let (left, right) = (Self::hand_at(clip, "LHAND_POSE", t), Self::hand_at(clip, "RHAND_POSE", t));
        for (i, name) in clip.anim.bones.iter().enumerate() {
            let Some(is_left) = hand_side(name) else { continue };
            let Some(pose) = self.hands.get(if is_left { left } else { right }).and_then(Option::as_ref) else {
                continue;
            };
            if let (Some(l), Some(p)) = (locals.get_mut(i), pose.get(i)) {
                *l = *p;
            }
        }

        locals
    }

    /// A pose as the palette and the bones of a [`SkinnedInstance`].
    pub fn pose(&self, locals: &[BoneLocal]) -> (Arc<Vec<[f32; 12]>>, Arc<Vec<[f32; 12]>>) {
        let world = world_pose(&self.skeleton.parents, locals);
        let skin: Vec<Float4x4> = world.iter().zip(&self.binds).map(|(w, i)| *w * *i).collect();
        (Arc::new(palette(&skin)), Arc::new(palette(&world)))
    }
}

/// The parts a figure shows: per part, which of the figure's it is ([`UnitInstance::sources`]), and as they are drawn.
#[derive(Clone, Debug)]
struct DrawnParts {
    sources: Arc<Vec<Option<usize>>>,
    parts: Arc<Vec<SkinnedPart>>,
}

/// A skeleton as it stands at a moment: a figure's, or that of a weapon or prop with a clip of its own.
#[derive(Clone, Debug)]
pub struct PosedSkeleton<'a> {
    /// Its name, its bones' names and their parents.
    pub skeleton: &'a Animation,

    /// Where each bone is (metres, in the soldier's space).
    pub points: Vec<Float3>,
}

/// One figure of a unit: a soldier or his mount.
#[derive(Clone, Debug, Default)]
pub struct Figure {
    parts: AssembledUnit,
    pub rig: Rig,

    /// What he shows with each set of his five weapon bones displayed, once asked for: the men posed from him share one list of parts, so a
    /// pose copies none and the renderer knows them for the same.
    drawn: [[OnceLock<DrawnParts>; 32]; 2],
    pub set: AnimationSet,
    pub segments: Vec<Segment>,

    /// A sequence played once ([`UnitModel::play_sequence`]): its last frame holds after its end. Else the segments loop.
    pub held: bool,

    /// A rider's weapon pose, laid over his riding body ([`carries`]): his weapon's `RIDER_CARRY_WEAPON`.
    pub carry: Option<Arc<Layer>>,

    /// A standard bearer: his weapon bone 1, the standard, always shows.
    pub bearer: bool,
}

/// How long a schedule is, in clips, for a slot with idles.
const SCHEDULE_CLIPS: usize = 8;

/// A line that is a layer over another clip ([`Layer`]): a rider's weapon pose, or a clip the game keeps with its layers
/// (`.../additive/...`).
fn is_layer(e: &FragmentEntry) -> bool {
    e.slot == "RIDER_CARRY_WEAPON" || e.filename.contains("/additive/")
}

/// A line of a slot, by `selection_weight`, among the ones without `single_frame_variant`. A slot of nothing but those plays its first: the flag is on
/// plain looping clips too (the horse's `STAND` is two such lines, `horse_stand` first), and what it does in the engine isn't traced.
fn pick<'a>(lines: &'a [FragmentEntry], rng: &mut Rng) -> Option<&'a FragmentEntry> {
    let usable: Vec<&FragmentEntry> = lines.iter().filter(|e| e.flag("single_frame_variant").is_none()).collect();
    if usable.is_empty() {
        return lines.first();
    }

    let weight = |e: &FragmentEntry| e.flag("selection_weight").and_then(|w| w.parse::<f32>().ok()).unwrap_or(1.0).max(0.0);
    let mut left = rng.unit() * usable.iter().map(|e| weight(e)).sum::<f32>();
    for e in &usable {
        left -= weight(e);
        if left <= 0.0 {
            return Some(e);
        }
    }

    usable.last().copied()
}

impl Clip {
    /// Where its root is on the ground plane at `t` from where it starts (metres of the clip, frames interpolated).
    pub fn root_offset(&self, t: f32) -> [f32; 2] {
        let frames = &self.anim.frames;
        let Some(a) = frames.first().and_then(|f| f.first()) else { return [0.0; 2] };
        let at = (t.max(0.0) * self.anim.fps.max(1.0)).min(frames.len().saturating_sub(1) as f32);
        let (k, w) = (at.floor() as usize, at.fract());
        let p = |k: usize| frames.get(k).and_then(|f| f.first()).map_or(a.0, |l| l.0);
        let (p0, p1) = (p(k), p(k + 1));
        [p0[0] + (p1[0] - p0[0]) * w - a.0[0], p0[2] + (p1[2] - p0[2]) * w - a.0[2]]
    }

    /// Its root at `t` (clamped to the clip) as made: x, z (metres of the clip) and its heading (radians about y: where its local z
    /// axis points on the ground, `atan2(x, z)`).
    pub fn root_pose(&self, t: f32) -> [f32; 3] {
        let Some(&(p, [x, y, z, w])) = self.anim.sample(t.clamp(0.0, self.anim.duration())).first() else { return [0.0; 3] };
        let (fx, fz) = (2.0 * (x * z + y * w), 1.0 - 2.0 * (x * x + y * y));
        [p[0], p[2], fx.atan2(fz)]
    }

    /// How far the clip has travelled on the ground plane at `t`, evenly along it.
    pub fn travel(&self, t: f32) -> [f32; 2] {
        let (Some(first), Some(last)) = (self.anim.frames.first(), self.anim.frames.last()) else { return [0.0; 2] };
        let (Some(a), Some(b)) = (first.first(), last.first()) else { return [0.0; 2] };
        let at = (t / self.anim.duration().max(1e-3)).clamp(0.0, 1.0);
        [(b.0[0] - a.0[0]) * at, (b.0[2] - a.0[2]) * at]
    }
}

impl Figure {
    fn load(read: &Reader, table: &AnimationTable, variant: &str, seed: u64) -> Result<Self, String> {
        let set = AnimationSet::load(read, table);
        let rig = Rig::load(read, &set).ok_or_else(|| format!("skeleton '{}' does not load", set.skeleton))?;
        let parts = assemble(read, &variant_path(variant), seed).ok_or_else(|| format!("variant '{variant}' does not load"))?;
        Ok(Self::new(parts, rig, set))
    }

    /// A figure that plays nothing yet.
    pub(crate) fn new(parts: AssembledUnit, rig: Rig, set: AnimationSet) -> Self {
        Self { parts, rig, set, ..Self::default() }
    }

    pub fn parts(&self) -> &AssembledUnit {
        &self.parts
    }

    /// Dresses him in other parts.
    pub fn set_parts(&mut self, parts: AssembledUnit) {
        self.parts = parts;
        self.drawn = Default::default();
    }

    /// The parts he shows with the weapon bones of `shown` displayed (bit n: weapon bone n + 1).
    fn drawn_parts(&self, shown: usize) -> &DrawnParts {
        self.drawn[shown >> 5][shown & 31].get_or_init(|| {
            let (sources, parts) = self
                .parts
                .parts
                .iter()
                .enumerate()
                // Its weapon slots, by name: hidden while their bone isn't displayed, whatever it is attached to.
                .filter(|(_, p)| p.weapon_bones(self.set.three_kingdoms).all(|n| shown & (1 << (n - 1)) != 0))
                .map(|(k, p)| {
                    let (bone, offset) = match &p.attach {
                        Attach::None => (None, SKINNED_NO_OFFSET),
                        Attach::Bone(name) => (self.rig.bone(name), SKINNED_NO_OFFSET),
                        Attach::Point { bone, matrix } => (Some(*bone), *matrix),
                    };
                    let part = SkinnedPart {
                        model: p.model.clone(),
                        tint: p.tint,
                        dirt_offset: p.dirt_offset,
                        decal_diffuse: p.decal_diffuse.clone(),
                        decal_normal: p.decal_normal.clone(),
                        masks: p.masks,
                        bone,
                        offset,
                    };
                    (Some(k), part)
                })
                .unzip();
            DrawnParts { sources: Arc::new(sources), parts: Arc::new(parts) }
        })
    }

    /// A clip of `entry` as a layer: its reference the first frame of the base slot (among the rider's or a man's on foot) whose lower
    /// body is nearest its first frame's.
    fn layer(&self, read: &Reader, entry: &FragmentEntry) -> Option<Layer> {
        let mut anim = Animation::decode(&read(&file_path(&entry.filename))?, usize::MAX)?;
        anim.on_skeleton(&self.rig.skeleton);
        let first = anim.sample(0.0);
        let bases: &[&str] = if entry.slot.starts_with("RIDER_") { &RIDER_BASES } else { &FOOT_BASES };
        let (base, reference) = bases
            .iter()
            .filter_map(|b| {
                let e = self.set.slots.get(*b)?.iter().find(|e| !is_layer(e))?;
                let mut a = Animation::decode(&read(&file_path(&e.filename))?, 1)?;
                a.on_skeleton(&self.rig.skeleton);
                Some(((*b).to_owned(), a.sample(0.0)))
            })
            .min_by(|(_, a), (_, b)| {
                let d = |p: &[BoneLocal]| lower_body_distance(&self.rig.skeleton.bones, &first, p);
                d(a).total_cmp(&d(b))
            })?;
        Some(Layer { anim, reference, base })
    }

    /// Takes his weapon's pose: the weapon in hand's `RIDER_CARRY_WEAPON`, a line by the seed.
    fn arm(&mut self, read: &Reader, rng: &mut Rng) {
        let entry = self.set.slots.get("RIDER_CARRY_WEAPON").and_then(|lines| pick(lines, rng)).cloned();
        self.carry = entry.and_then(|e| self.layer(read, &e)).map(Arc::new);
    }

    /// A segment of a slot; `length` 0: the clip's. A clip's own skeleton wins over the table's (a mod's rider is on one of its own), unless
    /// the table's goes on after its bones: a cinematic character keeps his face in a soldier's clip.
    fn segment(&mut self, read: &Reader, slot: &str, rng: &mut Rng, length: f32) -> Option<Segment> {
        // An animation file of the packs (a matched combat's clip): its metadata beside it, as the fragments name them.
        let entry = match slot.strip_prefix(FILE_SLOT) {
            // A rider's names his mount's clip after his own: the mount plays that one.
            Some(file) => {
                let file = file.split(MOUNT_SEPARATOR).next().unwrap_or(file);
                let beside = |ending: &str| {
                    let path = file.strip_suffix(".anim").map(|stem| format!("{stem}{ending}")).unwrap_or_default();
                    if read(&file_path(&path)).is_some() { path } else { String::new() }
                };
                FragmentEntry {
                    slot: slot.to_owned(),
                    filename: file.to_owned(),
                    metadata: beside(".meta"),
                    metadata_sound: beside(".snd.meta"),
                    ..FragmentEntry::default()
                }
            }
            None => pick(self.set.slots.get(slot)?, rng)?.clone(),
        };
        // The weapons shown are the slot's own line's (a layer's, as the carried lance's: ASSUMPTION, not its base's).
        let equipment = (!slot.starts_with(FILE_SLOT)).then(|| entry.equipment_display());
        // A layer plays over its base: the clip is the base's, the layer the slot's.
        let (entry, layer, body) = match is_layer(&entry).then(|| self.layer(read, &entry)).flatten() {
            Some(layer) => {
                let base = self.set.slots.get(&layer.base).and_then(|lines| lines.iter().find(|e| !is_layer(e))).cloned()?;
                let body = layer.base.clone();
                (base, Some(Arc::new(layer)), body)
            }
            None => (entry, None, slot.to_owned()),
        };
        let mut clip = self.rig.clip(read, &entry)?;
        let own = clip.anim.skeleton.clone();
        let on_the_tables = self.rig.skeleton.skeleton.eq_ignore_ascii_case(&self.set.skeleton);
        if own != self.rig.skeleton.skeleton
            && !(on_the_tables && self.rig.carries(read, &own))
            && let Some(other) = Rig::of_skeleton(read, &self.set, &own)
        {
            self.rig = other;
            // The bones that carry his parts are another skeleton's.
            self.drawn = Default::default();
            clip = self.rig.clip(read, &entry)?;
        }

        let blend_in = entry.flag("blend_in_time").and_then(|b| b.parse().ok()).unwrap_or(0.0);
        let length = if length > 0.0 { length } else { clip.anim.duration().max(1e-3) };
        Some(Segment { clip: Arc::new(clip), slot: slot.to_owned(), body, layer, length, blend_in, equipment, ..Segment::default() })
    }

    /// The slots of a schedule for `slot`: the slot alone, or mixed with its idles.
    fn schedule(&self, slot: &str, rng: &mut Rng) -> Vec<String> {
        let prefix = format!("{slot}_IDLE_");
        let mut idles: Vec<&String> = self.set.slots.keys().filter(|k| k.starts_with(&prefix)).collect();
        idles.sort();
        if idles.is_empty() {
            return vec![slot.to_owned()];
        }

        (0..SCHEDULE_CLIPS)
            .map(|k| if k == 0 || rng.below(3) != 0 { slot.to_owned() } else { idles[rng.below(idles.len())].clone() })
            .collect()
    }

    /// Plays `slots` in a loop, at `lengths` where given; false when none of them is there.
    pub(crate) fn play(&mut self, read: &Reader, slots: &[String], lengths: &[f32], rng: &mut Rng) -> bool {
        let segments: Vec<Segment> =
            slots.iter().enumerate().filter_map(|(k, s)| self.segment(read, s, rng, lengths.get(k).copied().unwrap_or(0.0))).collect();
        let done = !segments.is_empty();
        if done {
            self.segments = segments;
        }

        done
    }

    pub(crate) fn duration(&self) -> f32 {
        self.segments.iter().map(|s| s.length).sum::<f32>().max(1e-3)
    }

    /// The segment at `t`, its index and the time inside it.
    fn at(&self, t: f32) -> Option<(usize, f32)> {
        // A sequence holds its last frame after its end (and its first before its start); a schedule loops.
        let mut left = if self.held { t.clamp(0.0, self.duration() - 1e-4) } else { t.rem_euclid(self.duration()) };
        for (k, s) in self.segments.iter().enumerate() {
            if left < s.length {
                return Some((k, left));
            }

            left -= s.length;
        }

        (!self.segments.is_empty()).then(|| (self.segments.len() - 1, 0.0))
    }

    /// The pose at `t`: the segment's clip, coming in from the one before over its blend.
    fn locals_at(&self, k: usize, inside: f32) -> Vec<BoneLocal> {
        let s = &self.segments[k];
        let in_place = |seg: &Segment, t: f32| {
            let clip = &seg.clip;
            let mut locals = self.rig.locals(clip, t);
            let carried = self.carry.as_ref().filter(|_| carries(&seg.body));
            if let Some(layer) = seg.layer.as_ref().or(carried) {
                layer.apply(t, &mut locals);
            }
            let [x, z] = seg.removed(t);
            let [ox, oz, turn] = seg.root;
            let (sin, cos) = turn.sin_cos();
            let q_turn = [0.0, (turn * 0.5).sin(), 0.0, (turn * 0.5).cos()];
            for (l, _) in locals.iter_mut().zip(&clip.anim.parents).filter(|(_, p)| **p < 0) {
                let (px, pz) = (l.0[0] - x, l.0[2] - z);
                (l.0[0], l.0[2]) = (px * cos + pz * sin + ox, -px * sin + pz * cos + oz);
                if turn != 0.0 {
                    l.1 = normalised(qmul(q_turn, l.1));
                }
            }

            locals
        };

        let mut locals = in_place(s, s.clip_time(inside));
        if s.blend_in > 0.0 && inside < s.blend_in && !(self.held && k == 0) {
            let before = &self.segments[(k + self.segments.len() - 1) % self.segments.len()];
            let from = in_place(before, before.clip_time(before.length + inside).min(before.clip.anim.duration()));
            let w = inside / s.blend_in;
            let w = w * w * (3.0 - 2.0 * w);
            for (l, f) in locals.iter_mut().zip(from) {
                *l = blend_local(f, *l, w);
            }
        }

        locals
    }

    /// The entries of `kind` its clips have come to by `t`: the segment, how long ago (seconds), the entry. A sequence's earlier
    /// clips' too, a looped clip's for its last few rounds.
    fn met(&self, t: f32, kind: &str) -> Vec<(usize, f32, &MetaEntry)> {
        let Some((k, inside)) = self.at(t) else { return vec![] };
        let mut out = vec![];
        for j in if self.held { 0 } else { k }..=k {
            let s = &self.segments[j];
            let played = if j == k { inside } else { s.length };
            let since_start = inside + self.segments[j..k].iter().map(|s| s.length).sum::<f32>();
            let rate = if s.rate > 0.0 { s.rate } else { 1.0 };
            let period = s.clip.anim.duration() / rate;
            for e in s.clip.meta.iter().flat_map(|m| &m.entries).filter(|e| e.kind == kind) {
                // Before the segment's start when its front is trimmed off: it has happened.
                let at = (e.start - s.offset) / rate;
                if s.looped && period > 1e-4 {
                    let at = at.rem_euclid(period);
                    let round = ((played - at) / period).floor() as i32;
                    out.extend((0..=round).rev().take(LOOP_ROUNDS).map(|r| (j, since_start - at - r as f32 * period, e)));
                } else if at <= played {
                    out.push((j, since_start - at, e));
                }
            }
        }

        out
    }

    /// The limb its clips have cut off by `t`, the last one; a looped clip's comes back with each round.
    fn limb(&self, t: f32, seed: u64) -> Option<Limb> {
        let (k, inside) = self.at(t)?;
        let cuts = self.met(t, "DISMEMBER");
        let (j, since, e) = cuts.into_iter().rev().find(|&(j, since, _)| {
            let s = &self.segments[j];
            let rate = if s.rate > 0.0 { s.rate } else { 1.0 };
            j < k || !s.looped || since <= s.clip_time(inside) / rate + 1e-4
        })?;
        let v = |i: usize| Some([e.f32(i)?, e.f32(i + 1)?, e.f32(i + 2)?]);
        let (bone, threshold, direction, rotation) = (e.u32(0)?, e.f32(1)?, v(2)?, v(5)?);
        let parents = &self.rig.skeleton.parents;
        if bone as usize >= parents.len() {
            return None;
        }

        let before: f32 = self.segments[j..k].iter().map(|s| s.length).sum();
        let locals = self.locals_at(j, (inside + before - since).max(0.0));
        let world = world_pose(parents, &locals);
        let at = world[bone as usize];
        let turn = self.segments[j].root[2];
        let turned3 = |[x, y, z]: [f32; 3]| {
            let [x, z] = turned(turn, [x, z]);
            [x, y, z]
        };
        let local = unit_gore::limb_flight([at.m[0][3], at.m[1][3], at.m[2][3]], turned3(direction), turned3(rotation), since, seed);
        let (palette, bones) = self.rig.pose(&locals);
        let gone = unit_gore::below(parents, bone as usize);
        let weights = |limb: bool| Arc::new(gone.iter().map(|&g| if g == limb { KEPT_BONE } else { 0.0 }).collect::<Vec<f32>>());
        let cut = |limb: bool| SkinnedCut { weights: weights(limb), threshold };
        Some(Limb { segment: j, local, palette, bones, body: cut(false), limb: cut(true) })
    }

    /// The effects its clips play at `t`: their sprays of blood, and the fires of its burning ones. `figure` tells them from another
    /// figure's.
    fn effects(&self, t: f32, figure: usize, scale: f32) -> Vec<FigureEffect> {
        let Some((k, inside)) = self.at(t) else { return vec![] };
        let s = &self.segments[k];
        let now = s.clip_time(inside);
        let entries = s.clip.meta.iter().flat_map(|m| m.entries.iter().enumerate());
        let on = entries.filter(|(_, e)| e.start <= now && (now < e.end || e.end <= e.start)).filter_map(|(i, e)| {
            let name = e.str(0)?;
            let blood = e.kind == "BLOOD";
            (blood || (e.kind == "EFFECT" && unit_gore::is_fire(name))).then_some((i, e, name, blood))
        });
        let mut pose: Option<Vec<Float4x4>> = None;
        on.filter_map(|(i, e, name, blood)| {
            let f: Vec<f32> = (2..9).map(|n| e.f32(n)).collect::<Option<_>>()?;
            let offset = world_pose(&[-1], &[([f[0], f[1], f[2]], [f[3], f[4], f[5], f[6]])])[0];
            // One that doesn't track its bone stays where it started.
            let tracks = e.str(1) != Some("false");
            let started;
            let world = if tracks {
                &*pose.get_or_insert_with(|| world_pose(&self.rig.skeleton.parents, &self.locals_at(k, inside)))
            } else {
                let rate = if s.rate > 0.0 { s.rate } else { 1.0 };
                started = world_pose(&self.rig.skeleton.parents, &self.locals_at(k, (inside - (now - e.start) / rate).max(0.0)));
                &started
            };
            let bone = e.u32(9).and_then(|b| world.get(b as usize)).copied().unwrap_or(Float4x4::IDENTITY);
            let size = e.f32(10).filter(|s| *s > 0.0).unwrap_or(1.0);
            Some(FigureEffect {
                id: (figure, k, i),
                effect: name.to_owned(),
                local: scaled(bone * offset, scale),
                scale: size,
                blood,
                fades: true,
            })
        })
        .collect()
    }

    /// The figure at `t`, then the props the clip holds by then.
    /// A bone's point at `t` (model space), by name; none without it or a clip.
    pub fn bone_point(&self, name: &str, t: f32) -> Option<Float3> {
        let (k, inside) = self.at(t)?;
        let bone = self.rig.bone(name)? as usize;
        let world = world_pose(&self.rig.skeleton.parents, &self.locals_at(k, inside));
        let m = world.get(bone)?;
        Some(Float3::new(m.m[0][3], m.m[1][3], m.m[2][3]))
    }

    /// Where a model with a clip of its own stands `inside` seconds into a segment's clip: as the figure's root is, the travel taken
    /// out, then turned and moved by the segment's root (a matched pair's place); without it a kill's gore stayed where the pair was made.
    fn own_clip_place(&self, k: usize, inside: f32) -> Float4x4 {
        let [x, z] = self.segments[k].removed(inside);
        let [ox, oz, turn] = self.segments[k].root;
        translation(Float3::new(ox, 0.0, oz)) * rotation_y(turn) * translation(Float3::new(-x, 0.0, -z))
    }

    /// Where a prop's model stands, `world` being the figure's bones then.
    fn prop_place(&self, k: usize, inside: f32, prop: &Prop, world: &[Float4x4]) -> Float4x4 {
        let carrier = if prop.on_bone {
            world.get(prop.bone as usize).copied().unwrap_or(Float4x4::IDENTITY)
        } else {
            self.own_clip_place(k, inside)
        };
        carrier * prop.offset
    }

    /// His skeleton at `t`, then those of what he holds that has a clip of its own (a bow).
    fn skeletons(&self, t: f32, scale: f32) -> Vec<PosedSkeleton<'_>> {
        let Some((k, inside)) = self.at(t) else { return vec![] };
        let at = |place: Float4x4, skeleton: &Animation, locals: &[BoneLocal]| -> Vec<Float3> {
            let world = world_pose(&skeleton.parents, locals);
            world.iter().map(|m| place.transform_point(Float3::new(m.m[0][3], m.m[1][3], m.m[2][3])) * scale).collect()
        };
        let own = &self.rig.skeleton;
        let mut out = vec![PosedSkeleton { skeleton: own, points: at(Float4x4::IDENTITY, own, &self.locals_at(k, inside)) }];
        let (within, inside) = (inside, self.segments[k].clip_time(inside));
        // A stump of a cut limb is made on the man's own.
        let duration = self.segments[k].clip.anim.duration();
        let world = world_pose(&own.parents, &self.locals_at(k, within));
        for prop in self.segments[k].clip.props.iter().filter(|p| p.shown(inside, duration) && !p.model.contains("/bloodpack/")) {
            if let Some((rig, anim)) = &prop.anim {
                let place = self.prop_place(k, inside, prop, &world);
                let points = at(place, &rig.skeleton, &anim.sample(inside - prop.start));
                out.push(PosedSkeleton { skeleton: &rig.skeleton, points });
            }
        }

        out
    }

    pub(crate) fn instances(
        &self,
        t: f32,
        scale: f32,
        faction_colours: [[f32; 3]; 4],
        casts_shadow: bool,
        harm: &Harm,
    ) -> Vec<UnitInstance> {
        let Some((k, inside)) = self.at(t) else { return vec![] };
        // A burning man isn't cut: the burn shaders draw him whole.
        let limb = if harm.gore && harm.burn <= 0.0 { self.limb(t, harm.seed) } else { None };
        let wounds = Wounds {
            blood: if harm.gore { harm.bloodied(self.met(t, "BLOOD").into_iter().map(|(_, since, _)| since)) } else { 0.0 },
            burn: harm.burn.clamp(0.0, 1.0),
            cut: limb.as_ref().map(|l| l.body.clone()),
        };
        let clip = &self.segments[k].clip;
        let locals = self.locals_at(k, inside);
        // The props and weapons as the clip has them at the time played (its offset, rate and loop).
        let inside = self.segments[k].clip_time(inside);
        let world = world_pose(&self.rig.skeleton.parents, &locals);
        let (body_palette, body_bones) = self.rig.pose(&locals);
        // The stumps of a cut limb show with it only, and stay after the clip that cut it.
        let stump = |p: &Prop| p.model.contains("/bloodpack/");
        let duration = clip.anim.duration();
        let mut held: Vec<&Prop> = clip.props.iter().filter(|p| p.shown(inside, duration) && (limb.is_some() || !stump(p))).collect();
        if let Some(l) = limb.as_ref().filter(|l| l.segment != k) {
            held.extend(self.segments[l.segment].clip.props.iter().filter(|p| stump(p)));
        }
        let equipment = self.segments[k].equipment;
        // Whether weapon bone `n` is displayed (`display_weapon_bone`): inside a `WEAPON_ON` window for it (start and end 0: the whole
        // clip) and not outside them when the clip has any; else not under an active prop on it; else as the fragment line's flags say.
        let displayed = |n: u32| {
            if self.bearer && n == 1 {
                return true;
            }

            let mut ons = clip.meta.iter().flat_map(|m| &m.entries).filter(|e| e.kind == "WEAPON_ON" && e.u32(0) == Some(n)).peekable();
            if ons.peek().is_some() {
                return ons.any(|e| (e.start == 0.0 && e.end == 0.0) || (e.start <= inside && inside <= e.end));
            }

            !held.iter().any(|h| h.bone == n) && equipment.is_none_or(|mask| mask & (1 << (n - 1)) != 0)
        };
        let shown = (1..=6).filter(|&n| displayed(n)).fold(0, |mask, n| mask | 1 << (n - 1));
        let DrawnParts { sources, parts } = self.drawn_parts(shown).clone();
        // The limb: his parts with its bones alone, as they were when it was cut, all bloody. No shadow: the game's shadow shaders
        // don't cut, it would be the whole man's.
        let severed = limb.map(|l| {
            let wounds = Wounds { blood: 1.0, burn: 0.0, cut: Some(l.limb) };
            let instance =
                SkinnedInstance { parts: parts.clone(), palette: l.palette, bones: l.bones, casts_shadow: false, faction_colours, wounds };
            UnitInstance { scale, local: l.local, instance, sources: sources.clone(), mount: false }
        });
        let burnt = Wounds { burn: wounds.burn, ..Wounds::default() };
        let pose = (body_palette.clone(), body_bones.clone());
        let body = SkinnedInstance { parts, palette: body_palette, bones: body_bones, casts_shadow, faction_colours, wounds };
        let mut out = vec![UnitInstance { scale, local: Float4x4::IDENTITY, instance: body, sources, mount: false }];
        out.extend(severed);
        for prop in held {
            // A stump is made on the man's own skeleton, about its cut: it takes his pose.
            let on_man = stump(prop);
            let (prop_palette, bones) = match &prop.anim {
                _ if on_man => pose.clone(),
                Some((rig, anim)) => rig.pose(&anim.sample(inside - prop.start)),
                None => (Arc::new(palette(&[Float4x4::IDENTITY])), Arc::new(vec![])),
            };

            let part = SkinnedPart {
                model: prop.model.clone(),
                tint: [0.0; 4],
                dirt_offset: [0.0; 2],
                decal_diffuse: None,
                decal_normal: None,
                masks: [0, 1, 2, 3],
                bone: None,
                offset: SKINNED_NO_OFFSET,
            };

            let wounds = burnt.clone();
            let instance =
                SkinnedInstance { parts: Arc::new(vec![part]), palette: prop_palette, bones, casts_shadow, faction_colours, wounds };
            let local = if on_man { Float4x4::IDENTITY } else { self.prop_place(k, inside, prop, &world) };
            out.push(UnitInstance { scale, local, instance, sources: Arc::new(vec![None]), mount: false });
        }

        out
    }
}

/// How many of a looped clip's rounds its entries are looked for in ([`Figure::met`]): as many as fill the blood.
const LOOP_ROUNDS: usize = 4;

/// `m` in a figure's frame at the figure's size: its place scaled, its turn as it is.
fn scaled(mut m: Float4x4, scale: f32) -> Float4x4 {
    for row in m.m.iter_mut().take(3) {
        row[3] *= scale;
    }

    m
}

/// Ground (metres) a clip played once must cover for its travel to be kept: a transition that moves (`WALK_TO_STAND`).
const MOVING_ONCE: f32 = 0.05;

/// A sequence's clips played once that cover ground (a transition: `WALK_TO_STAND` slows down over 0.7 m) keep their travel, and the
/// clips after them stand where they ended. Taken out at an even speed, the slowing down pulled the man back on planted feet. A looped
/// clip (a walk on the spot, the unit's movement carrying it) stays in place. A clip kept as made (a matched combat's) is placed in its
/// pair's space, never moved; the clips after it without a place of their own (a stance after the fight) start where it ended, turned
/// as he is, instead of back at the unit's origin.
fn carry_travel(segments: &mut [Segment]) {
    let mut carry = [0.0f32; 2];
    // Where the man stands after a clip kept as made: the root the clips after it without a place are laid on.
    let mut base: Option<[f32; 3]> = None;
    for s in segments.iter_mut() {
        if s.travel {
            let end = s.clip_time(s.length).min(s.clip.anim.duration());
            let [x, z, heading] = s.clip.root_pose(end);
            let [px, pz] = turned(s.root[2], [x, z]);
            base = Some([px + s.root[0], pz + s.root[1], heading + s.root[2]]);
            carry = [0.0; 2];
            continue;
        }
        match base {
            // His own root laid on where the man stands: the clip's start on the end of the one kept before it.
            Some([bx, bz, heading]) if s.root == [0.0; 3] => {
                let [x, z, own] = s.clip.root_pose(s.clip_time(0.0));
                let turn = heading - own;
                let [px, pz] = turned(turn, [x, z]);
                s.root = [bx - px, bz - pz, turn];
            }
            Some(_) => base = None,
            None => {}
        }
        s.root[0] += carry[0];
        s.root[1] += carry[1];
        if s.looped || s.locked {
            continue;
        }
        let end = s.clip_time(s.length).min(s.clip.anim.duration());
        let [x, z] = s.clip.travel(end);
        if x.hypot(z) < MOVING_ONCE {
            continue;
        }
        // Its root as made (at its start where an in-place clip's is), turned and placed by the segment's root; the next clips from
        // where it ends.
        s.travel = true;
        let [x, z] = turned(s.root[2], [x, z]);
        carry[0] += x;
        carry[1] += z;
    }
}

/// `p` (x, z) turned by `turn` about y, as a segment's root turns its clip.
fn turned(turn: f32, [x, z]: [f32; 2]) -> [f32; 2] {
    let (sin, cos) = turn.sin_cos();
    [x * cos + z * sin, -x * sin + z * cos]
}

/// Who a model shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Who {
    /// One of the unit's soldiers.
    #[default]
    Soldier,

    /// The man of the unit's own `unit_variants` row: in Three Kingdoms a row is one kind of a unit's men, a standard bearer or an officer as
    /// well. In the other games, a soldier.
    Row,

    /// A `battle_personalities` row (an officer, standard bearer or musician), on his own animations (Three Kingdoms: a `unit_variants` row,
    /// on his own mount too).
    Personality(String),

    /// A general's battle variant (`agent_uniforms.battle_filename`), on the unit's animations.
    Uniform(String),
}

/// A soldier of a unit, and his mount if he rides.
#[derive(Clone, Debug, Default)]
pub struct UnitModel {
    pub man: Figure,
    pub mount: Option<Figure>,

    /// The man's scale over the skeleton's size (`height_scale`, and `height_variation` by the seed).
    pub scale: f32,

    /// His mount's, the same way.
    pub mount_scale: f32,
    pub faction_colours: [[f32; 3]; 4],

    /// The mount's: the faction's, whatever the unit's own are (`empire.retail.dll` fn 0x10422cb0's kind 5; **ASSUMPTION**: that kind is
    /// the mount).
    pub mount_colours: [[f32; 3]; 4],

    /// Where in its schedule the unit is at time 0: soldiers aren't in step.
    pub phase: f32,
    seed: u64,

    /// A definition no unit wears stands here in the unit's place, on its own skeleton ([`Self::stand_as`]).
    pub alone: bool,

    /// A Three Kingdoms rider's table on foot.
    on_foot: Option<AnimationTable>,

    /// What a Three Kingdoms standard bearer carries for his faction: its flag, the first weapon, and a sword.
    standard: Option<AssembledUnit>,
}

/// The skeleton a definition's models are made for: the one most of their files name (a static model names none), or one that goes on after
/// its bones when another file names it (a `rome_man` head on `rome_man_game` clothes: all of them move with the head's).
pub fn skeleton_of(read: &Reader, parts: &AssembledUnit) -> Option<String> {
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for p in parts.parts.iter().filter(|p| p.attach == Attach::None) {
        if let Some(name) = read(&p.model).and_then(|b| wce_formats::rigid_model::skeleton_name(&b)) {
            *named.entry(name).or_default() += 1;
        }
    }

    let most = named.iter().max_by_key(|(_, n)| **n).map(|(name, _)| name.clone())?;
    let bones = |name: &str| Some(Animation::decode(&read(&format!("animations/skeletons/{name}.anim"))?, 1)?.bones);
    let longer = |own: &Vec<String>| {
        let others = named.keys().filter(|n| **n != most).filter_map(|n| Some((n, bones(n)?)));
        others.filter(|(_, b)| b.len() > own.len() && b.starts_with(own)).max_by_key(|(_, b)| b.len()).map(|(n, _)| n.clone())
    };
    let longer = if named.len() > 1 { bones(&most).as_ref().and_then(longer) } else { None };
    Some(longer.unwrap_or(most))
}

/// Whether a skeleton is an animal's: the game names it so (`fauna_bird_flock`), it has a tail, or no hands and
/// an animation table (a spider; a campaign ship has none).
/// Trolls, ents and the like stand on two legs, with hands and no tail, though the game rides them as mounts.
pub fn is_animal(read: &Reader, catalog: &UnitCatalog, skeleton: &str) -> bool {
    let Some(a) = read(&format!("animations/skeletons/{skeleton}.anim")).and_then(|b| Animation::decode(&b, 1)) else { return false };
    let has = |word: &str| a.bones.iter().any(|b| b.to_lowercase().contains(word));
    skeleton.to_lowercase().starts_with("fauna")
        || has("tail")
        || (!has("hand") && catalog.tables.values().any(|t| t.skeleton.eq_ignore_ascii_case(skeleton)))
}

impl UnitModel {
    /// A soldier of `unit` for `faction` (a `factions` key, or anything for the unit's general row), the same for the same seed, standing.
    ///
    /// # Errors
    ///
    /// Returns which link of the unit's data is missing.
    pub fn load(read: &Reader, catalog: &UnitCatalog, unit: &str, faction: &str, seed: u64) -> Result<Self, String> {
        Self::load_as(read, catalog, unit, faction, &Who::Soldier, seed)
    }

    /// [`Self::load`] for `who`: one of the unit's soldiers, or a man of its command group or a general in his place, on the unit's mount.
    ///
    /// # Errors
    ///
    /// Returns which link of the unit's data is missing.
    pub fn load_as(read: &Reader, catalog: &UnitCatalog, unit: &str, faction: &str, who: &Who, seed: u64) -> Result<Self, String> {
        let of_row = |key: &String| catalog.entry(key, faction).filter(|e| e.man.is_some());
        let entry = match who {
            Who::Row => catalog.entry(unit, faction),
            Who::Personality(key) => of_row(key).or_else(|| catalog.soldier(unit, faction)),
            _ => catalog.soldier(unit, faction),
        };
        let entry = entry.ok_or_else(|| format!("no unit_variants row for '{unit}'"))?;
        let mount = catalog.mount_of(entry);
        let (animation, additional, variant, kind, shoots) = if let Some(man) = &entry.man {
            // His own clips lie over his table's.
            let variant = if let Who::Uniform(variant) = who { variant } else { &entry.variant };
            (man.animation.as_str(), man.additional_animation.as_str(), variant.as_str(), man.kind.as_str(), man.shoots)
        } else {
            let land = catalog.land_units.get(unit).ok_or_else(|| format!("no land unit for '{unit}'"))?;
            let (animation, variant, kind) = match who {
                Who::Soldier | Who::Row => (land.man_animation.as_str(), entry.variant.as_str(), "soldier"),
                Who::Personality(key) => {
                    let p = catalog.personalities.get(key).ok_or_else(|| format!("no battle_personalities row '{key}'"))?;
                    (p.animation.as_str(), p.variant.as_str(), p.kind.as_str())
                }
                Who::Uniform(variant) => (land.man_animation.as_str(), variant.as_str(), "officer"),
            };
            (animation, "", variant, kind, land.missile.is_some() && !matches!(who, Who::Personality(_)))
        };
        let table = |name: &str, additional: &str, on_foot: bool| {
            catalog.man_table(name, additional, on_foot).ok_or_else(|| format!("no animation table '{name}'"))
        };
        let own = table(animation, additional, mount.is_none())?;
        let on_foot = if own.three_kingdoms && mount.is_some() { Some(table(animation, additional, true)?) } else { None };
        let mut man = Figure::load(read, &own, variant, seed)?;
        man.bearer = kind == "standard_bearer";
        // His unit's missile weapon is its soldiers'. **ASSUMPTION**: the men of the command group don't shoot.
        man.set.rides = mount.is_some();
        man.set.shoots = shoots;
        man.set.set_weapon(None);
        let ridden = |m: &Mount| {
            let own = table(&m.animation, "", false)?;
            // Two mounts of Three Kingdoms name a rider's table: theirs is the one it names for its mount.
            let of_rider = own.mount_table.as_ref().filter(|_| own.three_kingdoms).and_then(|t| catalog.tables.get(t));
            Figure::load(read, of_rider.unwrap_or(&own), &m.variant, seed.wrapping_add(1))
        };
        let figure = mount.map(ridden).transpose()?;

        // Evenly over the variation, either way. **ASSUMPTION**: the engine's distribution isn't traced.
        let scaled = |seed: u64, scale: f32, variation: f32| {
            let spread = ((seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / (1u64 << 24) as f32).mul_add(2.0, -1.0);
            scale.max(0.01) * (1.0 + variation * spread)
        };
        let scale = scaled(seed, entry.height_scale, entry.height_variation);
        let mount_scale = mount.map_or(1.0, |m| scaled(seed.wrapping_add(1), m.scale, m.scale_variation));
        let flag = catalog.battle_flags.get(faction).filter(|_| kind == "standard_bearer" && entry.man.is_some());
        let standard = flag.and_then(|f| assemble(read, &variant_path(f), seed));
        let white = [[1.0; 3], [1.0; 3], [1.0; 3], [0.0; 3]];
        let colours = catalog.colours_as(entry, faction, kind).unwrap_or(white);
        let mount_colours = catalog.colours.get(faction).copied().unwrap_or(white);
        let mut model = Self {
            man,
            mount: figure,
            scale,
            mount_scale,
            faction_colours: colours,
            mount_colours,
            phase: 0.0,
            seed,
            alone: false,
            on_foot,
            standard,
        };
        let own = std::mem::take(&mut model.man.parts);
        model.wear(own);
        model.arm(read);
        let slots: &[&str] = if model.mount.is_some() {
            &["RIDER_STAND", "STAND", "MISSING_ANIM"]
        } else if model.man.set.missile() {
            &["SHOOT_STAND", "STAND", "MISSING_ANIM"]
        } else {
            &["STAND", "MISSING_ANIM"]
        };
        if !slots.iter().any(|s| model.play(read, s)) {
            return Err(format!("none of the slots {slots:?} in table '{animation}'"));
        }

        Ok(model)
    }

    /// Dresses the man in `parts`. A standard bearer holds his faction's flag as his first weapon, and its other weapons where his own
    /// definition has none (**ASSUMPTION**: that his own go first isn't traced).
    pub fn wear(&mut self, mut parts: AssembledUnit) {
        if let Some(standard) = &self.standard {
            parts.parts.retain(|p| p.weapons & FIRST_WEAPON == 0);
            let own = parts.parts.iter().fold(0, |all, p| all | p.weapons);
            let held = standard.parts.iter().filter(|p| p.weapons & own == 0);
            parts.parts.extend(held.map(|p| AssembledPart { node: None, ..p.clone() }));
            parts.missing.extend_from_slice(&standard.missing);
        }

        self.man.set_parts(parts);
    }

    /// Stands the definition `path`, which no unit wears, in the man's place on the skeleton it is made for: a boar isn't a soldier. The
    /// character's own animation table when a `battle_personalities` row has the definition, else the table of the skeleton its models
    /// name that most units use (when they name none, the table of the mounts with the same model); one without a table that goes on after the bones of one that has (`rome_man`) plays that one's clips;
    /// another stands as it is bound. False, and nothing changed, when the man's own skeleton is the one, or it doesn't load.
    pub fn stand_as(&mut self, read: &Reader, catalog: &UnitCatalog, path: &str) -> bool {
        let Some(parts) = assemble(read, path, self.seed) else { return false };
        let own = catalog.personalities.values().filter(|p| variant_path(&p.variant) == path).map(|p| &p.animation).min();
        let named = skeleton_of(read, &parts);
        let bodies = || parts.parts.iter().filter(|p| p.attach == Attach::None);
        let mounts = if named.is_none() { bodies().find_map(|p| catalog.mount_table(read, &p.model)) } else { None };
        let own = mounts.or(own);
        let Some(skeleton) = named.or_else(|| Some(catalog.tables.get(mounts?)?.skeleton.clone())) else { return false };
        if own.is_none() && self.man.rig.carries(read, &skeleton) {
            return false;
        }

        let made_for = |name: &str| -> Vec<&String> {
            catalog.tables.iter().filter(|(_, t)| t.skeleton.eq_ignore_ascii_case(name)).map(|(k, _)| k).collect()
        };
        let mut tables = made_for(&skeleton);
        if tables.is_empty()
            && let Some(bare) = Rig::of_skeleton(read, &AnimationSet::default(), &skeleton)
        {
            let others: std::collections::BTreeSet<String> = catalog.tables.values().map(|t| t.skeleton.to_lowercase()).collect();
            tables = others.iter().filter(|s| bare.carries(read, s)).flat_map(|s| made_for(s)).collect();
        }

        let users = |table: &String| {
            catalog.land_units.values().filter(|l| l.man_animation == *table).count()
                + catalog.mounts.values().filter(|m| m.animation == *table).count()
                + catalog.personalities.values().filter(|p| p.animation == *table).count()
        };
        tables.sort_by_cached_key(|t| (own != Some(*t), std::cmp::Reverse(users(t)), (*t).clone()));

        let was = (std::mem::take(&mut self.man), self.mount.take(), self.scale);
        self.scale = 1.0;
        for table in tables {
            let mut set = AnimationSet::load(read, &catalog.tables[table]);
            set.skeleton.clone_from(&skeleton);
            let Some(rig) = Rig::load(read, &set) else { continue };
            self.man = Figure::new(parts.clone(), rig, set);
            self.arm(read);
            if ["STAND", "MISSING_ANIM"].iter().any(|s| self.play(read, s)) {
                self.alone = true;
                return true;
            }
        }

        let set = AnimationSet { skeleton, ..AnimationSet::default() };
        if let Some(rig) = Rig::load(read, &set) {
            let bound = format!("{FILE_SLOT}animations/skeletons/{}.anim", set.skeleton);
            self.man = Figure::new(parts, rig, set);
            if self.play(read, &bound) {
                self.alone = true;
                return true;
            }
        }

        (self.man, self.mount, self.scale) = was;
        false
    }

    /// Dismounts him, as the game swaps a mounted unit to its men on foot: the mount gone, the man standing on his own (his table
    /// has the slots on foot beside his `RIDER_` ones; in Three Kingdoms they are in a table of their own). Nothing for a man on foot.
    pub fn dismount(&mut self, read: &Reader) {
        if self.mount.take().is_some() {
            self.man.carry = None;
            if let Some(table) = self.on_foot.take() {
                self.man.set = AnimationSet { shoots: self.man.set.shoots, ..AnimationSet::load(read, &table) };
            }

            let _ = (self.man.set.missile() && self.play(read, "SHOOT_STAND")) || self.play(read, "STAND");
        }
    }

    /// Whether what he plays is made for a man on his mount: a `RIDER_` slot, a clip named by file (nothing tells there), or any slot of a
    /// table without a rider's standing one (its men ride with the slots of a man on foot). Never for a man of a unit on foot.
    pub fn plays_mounted(&self) -> bool {
        let riding = |s: &Segment| s.body.starts_with("RIDER_") || s.body.starts_with(FILE_SLOT);
        self.mount.is_some() && (!self.man.set.slots.contains_key("RIDER_STAND") || self.man.segments.iter().any(riding))
    }

    /// The weapons his table has for him, in its order: not the riders' for a man of a unit on foot.
    pub fn weapons(&self) -> impl Iterator<Item = &Weapon> {
        self.man.set.weapons.iter().filter(|w| self.man.set.rides || !w.rider)
    }

    /// The weapon in hand ([`AnimationSet::weapon`]).
    pub fn weapon(&self) -> Option<&Weapon> {
        self.man.set.weapon.and_then(|w| self.man.set.weapons.get(w))
    }

    /// Takes the weapon of `fragment` in hand (none, or one he hasn't: his default one): its slots and, riding, its pose. What he
    /// plays is played again by the caller.
    pub fn set_weapon(&mut self, read: &Reader, fragment: Option<&str>) {
        self.man.set.set_weapon(fragment);
        self.arm(read);
    }

    /// The rider's weapon pose, by the seed; none on foot.
    fn arm(&mut self, read: &Reader) {
        if self.mount.is_some() {
            let mut rng = Rng(self.seed ^ 0x2545_F491_4F6C_DD1D);
            self.man.arm(read, &mut rng);
        } else {
            self.man.carry = None;
        }
    }

    /// The models, for waiting on them.
    pub fn models(&self) -> Vec<String> {
        let figures = std::iter::once(&self.man).chain(self.mount.as_ref());
        figures
            .flat_map(|f| {
                f.parts
                    .parts
                    .iter()
                    .map(|p| p.model.clone())
                    .chain(f.segments.iter().flat_map(|s| s.clip.props.iter().map(|p| p.model.clone())))
            })
            .collect()
    }

    /// The slots the man can play, sorted.
    pub fn slots(&self) -> Vec<&str> {
        let mut slots: Vec<&str> = self.man.set.slots.keys().map(String::as_str).collect();
        slots.sort_unstable();
        slots
    }

    /// What the man plays at `t`: which of his segments, and where in its clip he is.
    pub fn playing(&self, t: f32) -> Option<(usize, f32)> {
        let (k, inside) = self.man.at(t + self.phase)?;
        Some((k, self.man.segments[k].clip_time(inside)))
    }

    /// How long what the man plays is before it begins again (seconds).
    pub fn round(&self) -> f32 {
        self.man.duration()
    }

    /// The skeletons at `t`: the man's and what he holds, then the mount's, and whether each is the mount's.
    pub fn skeletons(&self, t: f32) -> Vec<(bool, PosedSkeleton<'_>)> {
        let t = t + self.phase;
        let man = self.man.skeletons(t, self.scale).into_iter().map(|s| (false, s));
        let mount = self.mount.iter().flat_map(|m| m.skeletons(t, 1.0)).map(|s| (true, s));
        man.chain(mount).collect()
    }

    /// The time from 0 on at which he is `inside` seconds into a segment.
    pub fn time_of(&self, segment: usize, inside: f32) -> f32 {
        let before: f32 = self.man.segments.iter().take(segment).map(|s| s.length).sum();
        let length = self.man.segments.get(segment).map_or(0.0, |s| s.length);
        (before + inside.clamp(0.0, (length - 1e-4).max(0.0)) - self.phase).rem_euclid(self.man.duration())
    }

    /// Shows the man's clip of a file with these events instead of its own.
    pub fn show_events(&mut self, read: &Reader, clip: &str, meta: Option<&Meta>) {
        let man = &mut self.man;
        for s in man.segments.iter_mut().filter(|s| s.clip.files[0] == clip) {
            man.rig.put_events(read, Arc::make_mut(&mut s.clip), meta.cloned());
        }
    }

    /// Plays a slot, with its variations and idles, in a loop; a mount follows clip by clip, with its slots without the `RIDER_`. False when the man
    /// hasn't the slot.
    pub fn play(&mut self, read: &Reader, slot: &str) -> bool {
        let mut rng = Rng(self.seed ^ 0x5851_F42D_4C95_7F2D);
        let slots = self.man.schedule(slot, &mut rng);
        let there = slot.starts_with(FILE_SLOT) || self.man.set.slots.contains_key(slot);
        if !there || !self.man.play(read, &slots, &[], &mut rng) {
            return false;
        }

        let lengths: Vec<f32> = self.man.segments.iter().map(|s| s.length).collect();
        if let Some(mount) = &mut self.mount {
            let of_mount: Vec<String> = self.man.segments.iter().map(|s| mount_slot(&mount.set, &s.body)).collect();
            mount.play(read, &of_mount, &lengths, &mut rng);
        }

        self.phase = rng.unit() * self.man.duration();
        true
    }

    /// Plays `clips` once, one after the other (a timeline's keys): each for its length, placed and turned by its root, blending in from
    /// the one before over its fragment's blend or the clip's least one; after the last, its last frame holds. A slot the man hasn't plays
    /// his standing slot (his missile weapon's) for its length, so the clips after it keep their time. A mount follows clip by clip. False when none plays.
    pub fn play_sequence(&mut self, read: &Reader, clips: &[SequenceClip]) -> bool {
        let mut rng = Rng(self.seed ^ 0x5851_F42D_4C95_7F2D);
        let stand = if self.mount.is_some() {
            "RIDER_STAND"
        } else if self.man.set.missile() && self.man.set.slots.contains_key("SHOOT_STAND") {
            "SHOOT_STAND"
        } else {
            "STAND"
        };
        let mut segments = vec![];
        for (k, c) in clips.iter().enumerate() {
            let Some(mut s) = self
                .man
                .segment(read, &c.slot, &mut rng, c.length.max(1e-3))
                .or_else(|| self.man.segment(read, stand, &mut rng, c.length.max(1e-3)))
            else {
                continue;
            };
            s.root = c.root;
            s.travel = c.travel;
            s.locked = c.locked;
            s.blend_in = if k == 0 { 0.0 } else { s.blend_in.max(c.blend_in) };
            (s.looped, s.offset, s.rate) = (c.looped, c.offset, c.rate);
            segments.push(s);
        }

        if segments.is_empty() {
            return false;
        }

        carry_travel(&mut segments);
        let lengths: Vec<f32> = segments.iter().map(|s| s.length).collect();
        let roots: Vec<([f32; 3], bool, bool, f32)> = segments.iter().map(|s| (s.root, s.travel, s.locked, s.blend_in)).collect();
        let timing: Vec<(bool, f32, f32)> = segments.iter().map(|s| (s.looped, s.offset, s.rate)).collect();
        let slots: Vec<String> = segments.iter().map(|s| s.body.clone()).collect();
        self.man.segments = segments;
        self.man.held = true;
        if let Some(mount) = &mut self.mount {
            let of_mount: Vec<String> = slots.iter().map(|s| mount_slot(&mount.set, s)).collect();
            mount.play(read, &of_mount, &lengths, &mut rng);
            for ((s, (root, travel, locked, blend)), (looped, offset, rate)) in mount.segments.iter_mut().zip(roots).zip(timing) {
                (s.root, s.travel, s.locked, s.blend_in) = (root, travel, locked, blend);
                (s.looped, s.offset, s.rate) = (looped, offset, rate);
            }
            mount.held = true;
        }

        self.phase = 0.0;
        true
    }

    /// The duration of a slot's animation (or `file:` clip) for this man, seconds, as played (the first of a slot's lines); None
    /// when he has no such slot or the clip does not read.
    pub fn slot_duration(&mut self, read: &Reader, slot: &str) -> Option<f32> {
        let mut rng = Rng(self.seed ^ 0x5851_F42D_4C95_7F2D);
        self.man.segment(read, slot, &mut rng, 0.0).map(|s| s.clip.anim.duration())
    }

    /// How a slot's clip moves its man over the ground, for a path to follow it: its length (seconds), where its root is from its
    /// start at `samples` even times (metres at his size, x and z of his frame) and how far it turns him (radians about y, as a
    /// facing): the way he goes over its last 40 %, when he covers 20 cm or more there (the hips' own yaw swings 15 degrees with
    /// each stride, so it does not say).
    pub fn slot_motion(&mut self, read: &Reader, slot: &str, samples: usize) -> Option<(f32, Vec<[f32; 2]>, f32)> {
        let mut rng = Rng(self.seed ^ 0x5851_F42D_4C95_7F2D);
        let s = self.man.segment(read, slot, &mut rng, 0.0)?;
        let d = s.clip.anim.duration();
        let n = samples.max(2);
        let track = (0..n)
            .map(|i| {
                let [x, z] = s.clip.root_offset(d * i as f32 / (n - 1) as f32);
                [x * self.scale, z * self.scale]
            })
            .collect();
        let [ax, az] = s.clip.root_offset(d * 0.6);
        let [bx, bz] = s.clip.root_offset(d);
        let (dx, dz) = (bx - ax, bz - az);
        let turn = if dx.hypot(dz) * self.scale >= 0.2 { dx.atan2(dz) } else { 0.0 };
        Some((d, track, turn))
    }

    /// Where a slot's clip (or `file:` clip) has his root at clip time `t` (clamped to the clip), as made: x and z (metres of the
    /// clip, in his frame) and its heading (radians about y, the way its local z points on the ground; a place's turn adds to it).
    /// A matched combat's pairs are fitted to where the men are with it.
    pub fn slot_root(&mut self, read: &Reader, slot: &str, t: f32) -> Option<[f32; 3]> {
        let mut rng = Rng(self.seed ^ 0x5851_F42D_4C95_7F2D);
        let s = self.man.segment(read, slot, &mut rng, 0.0)?;
        (!s.clip.anim.frames.is_empty()).then(|| s.clip.root_pose(t))
    }

    /// What the scene draws at `t` (seconds). A man and his mount share one frame and one origin: their clips are made so.
    pub fn instances(&self, t: f32, casts_shadow: bool) -> Vec<UnitInstance> {
        self.instances_with(t, None, casts_shadow)
    }

    /// [`Self::instances`], the mount at its own time `mount_t` when it plays a sequence of its own ([`Self::play_mount_sequence`]).
    pub fn instances_with(&self, t: f32, mount_t: Option<f32>, casts_shadow: bool) -> Vec<UnitInstance> {
        self.instances_hurt(t, mount_t, casts_shadow, &Harm::default())
    }

    /// [`Self::instances_with`], and what a movie shows of a fight: blood, burns, the limb a clip cuts off.
    pub fn instances_hurt(&self, t: f32, mount_t: Option<f32>, casts_shadow: bool, harm: &Harm) -> Vec<UnitInstance> {
        let harm = &Harm { seed: self.seed, ..*harm };
        let t = t + self.phase;
        let mut out = self.man.instances(t, self.scale, self.faction_colours, casts_shadow, harm);
        if let Some(mount) = &self.mount {
            let mt = mount_t.map_or(t, |m| m + self.phase);
            let of_mount = mount.instances(mt, self.mount_scale, self.mount_colours, casts_shadow, harm);
            out.extend(of_mount.into_iter().map(|i| UnitInstance { mount: true, ..i }));
        }

        out
    }

    /// The effects his and his mount's clips play then: blood, and the burning clips' fire. A man set on fire by hand (`burning`) has
    /// the game's own, where its burning clips have it.
    pub fn effects(&self, t: f32, mount_t: Option<f32>, burning: bool) -> Vec<FigureEffect> {
        let t = t + self.phase;
        let mut out = self.man.effects(t, 0, self.scale);
        if burning && out.iter().all(|f| f.blood) {
            let bone = self.man.rig.bone(unit_gore::FIRE_BONE);
            let world = self.man.at(t).map(|(k, inside)| world_pose(&self.man.rig.skeleton.parents, &self.man.locals_at(k, inside)));
            if let Some(at) = world.zip(bone).and_then(|(w, b)| w.get(b as usize).copied()) {
                out.push(unit_gore::keyed_fire(scaled(at, self.scale)));
            }
        }
        if let Some(mount) = &self.mount {
            out.extend(mount.effects(mount_t.map_or(t, |m| m + self.phase), 1, self.mount_scale));
        }

        out
    }

    /// When a slot's clip draws blood (seconds into it) and how long it is.
    pub fn slot_blood(&mut self, read: &Reader, slot: &str) -> Option<(Vec<f32>, f32)> {
        let mut rng = Rng(self.seed ^ 0x5851_F42D_4C95_7F2D);
        let s = self.man.segment(read, slot, &mut rng, 0.0)?;
        let entries = s.clip.meta.iter().flat_map(|m| &m.entries);
        Some((entries.filter(|e| e.kind == "BLOOD").map(|e| e.start).collect(), s.clip.anim.duration()))
    }

    /// The slots the mount can play, sorted; none on foot.
    /// How long a slot of the mount's table is (seconds): None on foot or when the mount hasn't it.
    pub fn mount_slot_duration(&mut self, read: &Reader, slot: &str) -> Option<f32> {
        let mut rng = Rng(self.seed ^ 0x6A09_E667_F3BC_C908);
        let mount = self.mount.as_mut()?;
        mount.segment(read, slot, &mut rng, 0.0).map(|s| s.clip.anim.duration())
    }

    pub fn mount_slots(&self) -> Vec<&str> {
        let mut slots: Vec<&str> = self.mount.iter().flat_map(|m| m.set.slots.keys().map(String::as_str)).collect();
        slots.sort_unstable();
        slots
    }

    /// The mount plays `clips` of its own table once, one after the other, as [`Self::play_sequence`] plays the man's (its time is
    /// its own: [`Self::instances_with`]). False on foot, or when none plays.
    pub fn play_mount_sequence(&mut self, read: &Reader, clips: &[SequenceClip]) -> bool {
        let mut rng = Rng(self.seed ^ 0x6A09_E667_F3BC_C908);
        let Some(mount) = &mut self.mount else { return false };
        let mut segments = vec![];
        for (k, c) in clips.iter().enumerate() {
            let length = c.length.max(1e-3);
            let Some(mut s) = mount.segment(read, &c.slot, &mut rng, length).or_else(|| mount.segment(read, "STAND", &mut rng, length))
            else {
                continue;
            };
            (s.root, s.travel, s.locked) = (c.root, c.travel, c.locked);
            s.blend_in = if k == 0 { 0.0 } else { s.blend_in.max(c.blend_in) };
            (s.looped, s.offset, s.rate) = (c.looped, c.offset, c.rate);
            segments.push(s);
        }
        if segments.is_empty() {
            return false;
        }

        carry_travel(&mut segments);
        mount.segments = segments;
        mount.held = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use wce_formats::anim_meta::{Meta, MetaEntry, MetaField};

    use wce_formats::anim_tables::{AnimationTable, FragmentEntry};

    use super::{Animation, Float3, Prop, translation};
    use super::{
        AnimationSet, Clip, Figure, HAND_RELAXED, Rig, Segment, Splice, UnitModel, Weapon, add_local, blend_local, bone_world, compose,
        entry_weight, file_path, hand_side, pick, relative, rides, splice_regions,
    };
    use crate::unit_assembly::{AssembledPart, AssembledUnit, Attach, Rng};

    #[test]
    fn a_weapon_bone_is_found_under_both_games_names() {
        let rig = |bones: &[&str]| {
            let mut rig = Rig::default();
            rig.skeleton.bones = bones.iter().map(|b| (*b).to_owned()).collect();
            rig
        };
        let three_kingdoms = rig(&["root", "head", "weapon_1", "weapon_5"]);
        let found = ["bn_weapon_01", "bn_weapon_1", "bn_weapon_05", "weapon_5", "bn_head", "bn_weapon_06"].map(|b| three_kingdoms.bone(b));
        assert_eq!(found, [Some(2), Some(2), Some(3), Some(3), Some(1), None]);
        let attila = rig(&["root", "bn_weapon_01", "weapon_1"]);
        assert_eq!((attila.bone("bn_weapon_01"), attila.bone("bn_weapon_02")), (Some(1), None));
    }

    #[test]
    fn fingers_are_told_from_the_hand() {
        assert_eq!(hand_side("bn_lefthandring2"), Some(true));
        assert_eq!(hand_side("bn_righthandthumb1"), Some(false));
        assert_eq!((hand_side("bn_lefthand"), hand_side("bn_head")), (None, None));
    }

    /// A man of a few bones, all with no turn: the hips at 1 m, the arms' bones 0.2 m apart, the weapon bone 1 on his back.
    fn skeleton() -> wce_formats::anim::Animation {
        let bones = [
            ("animroot", -1, [0.0, 0.0, 0.0]),
            ("bn_hips", 0, [0.0, 1.0, 0.0]),
            ("bn_leftupleg", 1, [0.1, 0.0, 0.0]),
            ("bn_leftleg", 2, [0.0, -0.5, 0.0]),
            ("bn_spine", 1, [0.0, 0.2, 0.0]),
            ("bn_neck", 4, [0.0, 0.2, 0.0]),
            ("bn_head", 5, [0.0, 0.2, 0.0]),
            ("bn_leftshoulder", 4, [0.2, 0.0, 0.0]),
            ("bn_leftarm", 7, [0.2, 0.0, 0.0]),
            ("bn_lefthand", 8, [0.2, 0.0, 0.0]),
            ("bn_lefthandindex1", 9, [0.1, 0.0, 0.0]),
            ("bn_weapon_01", -1, [0.0, 1.2, -0.3]),
        ];
        wce_formats::anim::Animation {
            fps: 10.0,
            end: 1.0,
            bones: bones.iter().map(|b| b.0.to_owned()).collect(),
            parents: bones.iter().map(|b| b.1).collect(),
            frames: vec![bones.iter().map(|b| (b.2, [0.0, 0.0, 0.0, 1.0])).collect(); 2],
            ..Default::default()
        }
    }

    #[test]
    fn a_splices_regions_go_by_depth() {
        let s = skeleton();
        let [torso, left, right, legs] = splice_regions(&s).map(|r| r.iter().map(|&i| s.bones[i].as_str()).collect::<Vec<_>>());
        // The depths above the head's: the neck and the shoulder beside it. The hand, not its fingers. The hips alone, and the weapons.
        assert_eq!(torso, ["bn_spine", "bn_neck", "bn_leftshoulder"]);
        assert_eq!(left, ["bn_leftshoulder", "bn_leftarm", "bn_lefthand"]);
        assert!(right.is_empty());
        assert_eq!(legs, ["bn_hips", "bn_weapon_01", "bn_leftupleg", "bn_leftleg"]);
    }

    #[test]
    fn an_entry_counts_in_its_window_and_fades_outside_it() {
        assert_eq!(entry_weight(9.0, 0.0, 0.0, 0.0, 0.0), 1.0);
        assert_eq!([0.5, 1.0, 2.0, 2.5].map(|t| entry_weight(t, 1.0, 2.0, 0.0, 0.0)), [0.0, 1.0, 1.0, 0.0]);
        assert_eq!([0.5, 0.75, 2.5, 4.0].map(|t| entry_weight(t, 1.0, 2.0, 0.5, 1.0)), [0.0, 0.5, 0.5, 0.0]);
    }

    #[test]
    fn a_relative_bone_composes_back() {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let (a, b) = (([1.0, 2.0, 3.0], [0.0, s, 0.0, s]), ([0.5, -1.0, 2.0], [s, 0.0, 0.0, s]));
        let back = compose(a, relative(a, b));
        assert!(back.0.iter().zip(b.0).all(|(x, y)| (x - y).abs() < 1e-5), "{back:?}");
        assert!(back.1.iter().zip(b.1).all(|(x, y)| (x - y).abs() < 1e-5), "{back:?}");
    }

    #[test]
    fn a_weapon_is_held_as_the_weapon_pose_has_it() {
        let skeleton = skeleton();
        let regions = splice_regions(&skeleton);
        // The splice's clip: the weapon 0.1 m above the hand, and no weight on the body.
        let mut ready = skeleton.clone();
        for f in &mut ready.frames {
            f[11].0 = [0.6, 1.3, 0.0];
        }
        let hold = MetaEntry {
            kind: "WEAPON_LHAND".to_owned(),
            version: None,
            start: 0.0,
            end: 0.0,
            tag: String::new(),
            fields: vec![MetaField::U32(1)],
        };
        let mut clip = Clip {
            anim: skeleton.clone(),
            meta: Some(Meta { version: 2, entries: vec![hold] }),
            splices: vec![Splice { anim: ready, weapon_pose: true, ..Splice::default() }],
            ..Clip::default()
        };
        // The clip's arm raised by a metre since.
        for f in &mut clip.anim.frames {
            f[9].0[1] += 1.0;
        }
        let rig = Rig { skeleton, regions, ..Rig::default() };
        let at = |clip: &Clip| bone_world(&rig.skeleton.parents, &rig.locals(clip, 0.0), 11).unwrap().0;
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(at(&clip), [0.6, 2.3, 0.0]), "{:?}", at(&clip));
        // Without a weapon pose it stays where the clip has it: on his back.
        clip.splices.clear();
        assert!(near(at(&clip), [0.0, 1.2, -0.3]), "{:?}", at(&clip));
    }

    #[test]
    fn a_riders_fragment_is_told_by_its_slots() {
        let of = |slots: &[&str]| rides(&slots.iter().map(|s| ((*s).to_owned(), vec![])).collect());
        assert!(of(&["RIDER_ATTACK_1", "RIDER_CARRY_WEAPON", "VOMIT_SPLICE_1"]));
        assert!(!of(&["STAND", "ATTACK_1"]) && !of(&["STAND", "RIDER_ATTACK_1"]) && !of(&["VOMIT_SPLICE_1"]));
    }

    #[test]
    fn the_default_weapon_is_one_the_unit_uses() {
        let weapon = |fragment: &str, missile, shoots, rider| Weapon { fragment: fragment.to_owned(), missile, shoots, rider };
        let mut set = AnimationSet {
            weapons: vec![
                weapon("sword", false, false, false),
                weapon("javelin", true, true, false),
                weapon("rider_sword", false, false, true),
                weapon("rider_javelin", true, true, true),
            ],
            ..AnimationSet::default()
        };
        let mut of = |rides, shoots| {
            (set.rides, set.shoots) = (rides, shoots);
            set.default_weapon().map(|w| set.weapons[w].fragment.clone())
        };
        assert_eq!([of(false, false), of(false, true)].map(Option::unwrap), ["sword", "javelin"]);
        assert_eq!([of(true, false), of(true, true)].map(Option::unwrap), ["rider_sword", "rider_javelin"]);
        // A pike is held in the missile stance and doesn't shoot.
        set.weapons = vec![weapon("sword", false, false, false), weapon("pike", true, false, false)];
        set.rides = false;
        set.shoots = false;
        assert_eq!(set.default_weapon(), Some(1));
    }

    #[test]
    fn a_clip_travels_evenly() {
        let bone = |z: f32| ([0.0, 1.0, z], [0.0, 0.0, 0.0, 1.0]);
        let clip = Clip {
            anim: wce_formats::anim::Animation {
                fps: 10.0,
                end: 2.0,
                frames: vec![vec![bone(1.0)], vec![bone(3.0)]],
                ..Default::default()
            },
            ..Clip::default()
        };
        assert_eq!((clip.travel(0.0), clip.travel(1.0), clip.travel(2.0)), ([0.0, 0.0], [0.0, 1.0], [0.0, 2.0]));
    }

    #[test]
    fn a_blend_runs_between_the_two_poses() {
        let (a, b) = (([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]), ([2.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]));
        assert_eq!(blend_local(a, b, 0.0), a);
        let half = blend_local(a, b, 0.5);
        assert!((half.0[0] - 1.0).abs() < 1e-5);
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!((half.1[1] - s).abs() < 1e-3 && (half.1[3] - s).abs() < 1e-3, "{:?}", half.1);
    }

    #[test]
    fn an_additive_pose_adds_the_difference() {
        let q = |y: f32, w: f32| [0.0, y, 0.0, w];
        let s = std::f32::consts::FRAC_1_SQRT_2;
        // The reference at a quarter turn, the splice at a half turn: a quarter turn more.
        let out = add_local(([1.0, 0.0, 0.0], q(0.0, 1.0)), ([0.0, 0.0, 0.0], q(s, s)), ([0.5, 0.0, 0.0], q(1.0, 0.0)));
        assert!((out.0[0] - 1.5).abs() < 1e-5);
        assert!((out.1[1] - s).abs() < 1e-3 && (out.1[3] - s).abs() < 1e-3, "{:?}", out.1);
    }

    #[test]
    fn a_rooted_path_is_the_packs() {
        assert_eq!(file_path("/animations\\A.anim"), "animations/a.anim");
        assert_eq!(file_path("animations/a.anim"), "animations/a.anim");
    }

    #[test]
    fn a_standard_bearer_holds_the_flag_in_place_of_a_pole_arm() {
        let part = |model: &str, weapons: u8| AssembledPart {
            model: model.to_owned(),
            decal_diffuse: None,
            decal_normal: None,
            masks: [0; 4],
            dirt_offset: [0.0; 2],
            origin: Default::default(),
            tint: [0.0; 4],
            attach: Attach::None,
            weapons,
            node: Some(vec![0]),
        };
        let unit = |parts: Vec<AssembledPart>| AssembledUnit { parts, missing: vec![] };
        let mut bearer = UnitModel { standard: Some(unit(vec![part("flag", 0b1), part("sword", 0b10)])), ..UnitModel::default() };
        let mut worn = |parts: Vec<AssembledPart>| {
            bearer.wear(unit(parts));
            bearer.man.parts.parts.iter().map(|p| (p.model.clone(), p.node.is_some())).collect::<Vec<_>>()
        };
        let names = |models: &[(&str, bool)]| models.iter().map(|(m, own)| ((*m).to_owned(), *own)).collect::<Vec<_>>();
        assert_eq!(worn(vec![part("body", 0), part("spear", 0b1)]), names(&[("body", true), ("flag", false), ("sword", false)]));
        assert_eq!(worn(vec![part("body", 0), part("axe", 0b10)]), names(&[("body", true), ("axe", true), ("flag", false)]));
    }

    #[test]
    fn a_line_is_picked_by_its_weight() {
        let line = |name: &str, flags: &[(&str, &str)]| FragmentEntry {
            filename: name.to_owned(),
            flags: flags.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect(),
            ..FragmentEntry::default()
        };
        let lines = [line("never", &[("selection_weight", "0.00")]), line("pose", &[("single_frame_variant", "true")]), line("yes", &[])];
        let mut rng = Rng(7);
        assert!((0..50).all(|_| pick(&lines, &mut rng).is_some_and(|e| e.filename == "yes")));

        // A horse's STAND: every line flagged, the first the base clip.
        let flagged = [line("base", &[("single_frame_variant", "true")]), line("variation", &[("single_frame_variant", "true")])];
        assert!((0..50).all(|_| pick(&flagged, &mut rng).is_some_and(|e| e.filename == "base")));
    }

    #[test]
    fn a_later_fragment_of_three_kingdoms_wins_and_disables() {
        let slots = [
            r##""ATTACK_1": {"Entries": {"#1": {"animation": "a.anim"}}}, "SHOOT_STAND": {"Entries": {"#1": {"animation": "shoot.anim"}}},
                "STAND": {"Entries": {"#1": {"animation": "old.anim"}, "#2": {"animation": "older.anim"}}}"##,
            r##""ATTACK_1": {"Config": {"Disable": true}}, "STAND": {"Config": {"EquipmentDisplay": 2}, "Entries": {"#1": {"animation": "new.anim"}}}"##,
        ];
        let read = |path: &str| {
            let n = path.strip_prefix("animations/database/battle/fragments/")?.strip_suffix(".txt")?;
            Some(format!(r#"{{"Properties": {{}}, "SlotData": {{{}}}}}"#, slots.get(n.parse::<usize>().ok()?)?).into_bytes())
        };
        let table = AnimationTable { fragments: vec!["0".to_owned(), "1".to_owned()], three_kingdoms: true, ..AnimationTable::default() };
        let mut set = AnimationSet::load(&read, &table);
        let stand: Vec<(&str, u8)> = set.slots["STAND"].iter().map(|e| (e.filename.as_str(), e.equipment_display())).collect();
        assert_eq!((stand, set.slots.contains_key("ATTACK_1")), (vec![("new.anim", 0b10)], false));

        // It has no weapons to choose: whether he shoots is the unit's.
        assert_eq!((set.weapons.len(), set.missile()), (0, false));
        set.shoots = true;
        assert!(set.missile());
    }

    #[test]
    fn the_schedule_finds_its_segment_and_loops() {
        let segment = |length: f32| Segment { length, ..Segment::default() };
        let f = Figure { segments: vec![segment(1.0), segment(2.0)], ..Figure::default() };
        assert_eq!((f.at(0.5), f.at(1.5), f.at(3.5), f.at(-0.5)), (Some((0, 0.5)), Some((1, 0.5)), Some((0, 0.5)), Some((1, 1.5))));
        assert_eq!(Figure::default().at(1.0), None);
    }

    #[test]
    fn a_bows_skeleton_stands_where_the_clip_has_the_bow() {
        let skeleton = |name: &str, at: [f32; 3]| Animation {
            skeleton: name.to_owned(),
            bones: vec!["root".to_owned(), "tip".to_owned()],
            parents: vec![-1, 0],
            frames: vec![vec![([0.0; 3], [0.0, 0.0, 0.0, 1.0]), (at, [0.0, 0.0, 0.0, 1.0])]],
            ..Animation::default()
        };
        let bow = skeleton("bow", [0.0, 0.0, 3.0]);
        let prop = Prop {
            model: "bow.rigid_model_v2".to_owned(),
            start: 0.5,
            offset: translation(Float3::new(0.0, 1.0, 0.0)),
            anim: Some((Rig { skeleton: bow.clone(), ..Rig::default() }, bow)),
            ..Prop::default()
        };
        // A man in a howdah: from the figure's second bone, for a while.
        let passenger = Prop { start: 0.8, end: 0.9, bone: 1, on_bone: true, ..prop.clone() };
        let mut man = skeleton("man", [0.0, 2.0, 0.0]);
        man.frames = vec![man.frames[0].clone(); 11];
        man.fps = 10.0;
        let clip = Clip { anim: man.clone(), props: vec![prop, passenger], ..Clip::default() };
        let f = Figure {
            rig: Rig { skeleton: man, ..Rig::default() },
            segments: vec![Segment { clip: std::sync::Arc::new(clip), length: 1.0, root: [5.0, 0.0, 0.0], ..Segment::default() }],
            ..Figure::default()
        };
        let at = |t: f32| -> Vec<(String, Vec<[f32; 3]>)> {
            let points = |p: &[Float3]| p.iter().map(|p| [p.x, p.y, p.z]).collect();
            f.skeletons(t, 2.0).iter().map(|s| (s.skeleton.skeleton.clone(), points(&s.points))).collect()
        };
        let own = ("man".to_owned(), vec![[10.0, 0.0, 0.0], [10.0, 4.0, 0.0]]);
        assert_eq!(at(0.2), [own.clone()], "the bow isn't in his hand yet");
        let bow = ("bow".to_owned(), vec![[10.0, 2.0, 0.0], [10.0, 2.0, 6.0]]);
        assert_eq!(at(0.7), [own.clone(), bow.clone()]);
        let passenger = ("bow".to_owned(), vec![[10.0, 6.0, 0.0], [10.0, 6.0, 6.0]]);
        assert_eq!(at(0.85), [own.clone(), bow.clone(), passenger]);
        assert_eq!(at(0.95), [own, bow], "the passenger is gone at his end");
    }

    #[test]
    fn the_hand_pose_is_the_last_one_started() {
        let entry = |start: f32, pose: u32| MetaEntry {
            kind: "LHAND_POSE".to_owned(),
            version: Some(2),
            start,
            end: start,
            tag: String::new(),
            fields: vec![MetaField::U32(pose), MetaField::F32(1.0)],
        };
        let clip = Clip { meta: Some(Meta { version: 2, entries: vec![entry(0.0, 3), entry(0.5, 6)] }), ..Clip::default() };
        assert_eq!((Rig::hand_at(&clip, "LHAND_POSE", 0.2), Rig::hand_at(&clip, "LHAND_POSE", 0.7)), (3, 6));
        assert_eq!(Rig::hand_at(&clip, "RHAND_POSE", 0.7), HAND_RELAXED, "no entry for the hand");
        assert_eq!(Rig::hand_at(&Clip::default(), "LHAND_POSE", 0.0), HAND_RELAXED, "no metadata");
    }
}
