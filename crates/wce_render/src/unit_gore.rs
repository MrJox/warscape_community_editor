//! What a fight does to a soldier beyond his pose, as a movie shows it: blood, burns, a cut limb's flight (docs/re/units.md "Blood, burns
//! and cut limbs"). The clips say when: their `BLOOD` and `DISMEMBER` entries. All of it follows from the clip's time, so scrubbing a
//! timeline back gives the same picture.

use std::sync::Arc;

use wce_foundation::math::{Float3, Float4x4, cross, dot, length, normalize, translation};
use wce_scene::render_scene::SkinnedCut;

use crate::anim_pose::world_pose;
use crate::unit_assembly::Rng;

/// What a movie shows on a figure; nothing by default (the Tile and Unit tools).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Harm {
    /// His clips bloody him and cut his limbs off.
    pub gore: bool,

    /// How bloodied he is at least, 0 to 1 (keyed).
    pub blood: f32,

    /// The hits he took before what he plays, each up to 1 as its blood came out.
    pub hits: f32,

    /// How charred he is, 0 to 1.
    pub burn: f32,

    /// What a limb's flight is drawn from (the soldier's own, whatever is given).
    pub seed: u64,
}

/// The engine's tweaks: what a hit adds (`BLOOD_INTENSITY_INCREMENT`), how long its blood takes to come out
/// (`BLOOD_INTENSITY_RAMP_IN_TIME`, seconds) and the most a man gets so (`ENTITY_TRACKER_BLOOD_INTENSITY_CLAMP_MAN`).
const HIT_BLOOD: f32 = 0.25;
const BLOOD_RAMP: f32 = 1.5;
const MOST_BLOOD: f32 = 0.8;

/// How far a hit's blood has come out `since` seconds after it, 0 to 1.
pub fn hit_at(since: f32) -> f32 {
    (since / BLOOD_RAMP).clamp(0.0, 1.0)
}

impl Harm {
    /// How bloodied he is, his clips' own hits `since` seconds ago added. **ASSUMPTION**: each `BLOOD` entry of a clip a hit (the engine
    /// counts the fight's own, which a movie hasn't).
    pub(crate) fn bloodied(&self, since: impl Iterator<Item = f32>) -> f32 {
        let hits = self.hits + since.map(hit_at).sum::<f32>();
        (hits * HIT_BLOOD).min(MOST_BLOOD).max(self.blood).clamp(0.0, 1.0)
    }
}

/// An effect a figure's clip plays.
#[derive(Clone, Debug, PartialEq)]
pub struct FigureEffect {
    /// Which it is of the man's: his figure or his mount's, the clip of the sequence, its entry.
    pub id: (usize, usize, usize),
    pub effect: String,

    /// From it to the unit's origin (metres, at the figure's size).
    pub local: Float4x4,
    pub scale: f32,

    /// Blood; else fire.
    pub blood: bool,

    /// Its emitters end at their `LifeTime`; else they go on while it is there.
    pub fades: bool,
}

/// A figure's limb, cut off.
pub(crate) struct Limb {
    /// The clip that cut it.
    pub segment: usize,

    /// Where it has flown.
    pub local: Float4x4,

    /// The pose it keeps: the one it was cut in.
    pub palette: Arc<Vec<[f32; 12]>>,
    pub bones: Arc<Vec<[f32; 12]>>,

    /// The body without it, and it alone.
    pub body: SkinnedCut,
    pub limb: SkinnedCut,
}

/// The bone and the effect of the game's burning clips (`action_vfx_fire_man_loop` in 32 of them), and how it sits on it.
pub(crate) const FIRE_BONE: &str = "bn_spine1";
const FIRE_EFFECT: &str = "action_vfx_fire_man_loop";
const FIRE_OFFSET: ([f32; 3], [f32; 4]) = ([0.0896, 0.0005, 0.0428], [-0.7238, -0.0391, -0.0385, 0.6878]);

/// An effect of a clip that is its man burning, by its name.
pub(crate) fn is_fire(effect: &str) -> bool {
    effect.starts_with("action_vfx_fire") || effect.contains("burning")
}

/// The fire of a man set on fire by hand, its bone at `at`.
pub(crate) fn keyed_fire(at: Float4x4) -> FigureEffect {
    let local = at * world_pose(&[-1], &[FIRE_OFFSET])[0];
    FigureEffect { id: (usize::MAX, 0, 0), effect: FIRE_EFFECT.into(), local, scale: 1.0, blood: false, fades: false }
}

/// Per bone, whether it is `bone` or hangs from it.
pub(crate) fn below(parents: &[i32], bone: usize) -> Vec<bool> {
    let mut out = vec![false; parents.len()];
    for b in 0..parents.len() {
        let (mut at, mut steps) = (b as i32, 0);
        while at >= 0 && steps <= parents.len() {
            if at as usize == bone {
                out[b] = true;
                break;
            }
            at = parents.get(at as usize).copied().unwrap_or(-1);
            steps += 1;
        }
    }

    out
}

/// The engine's flight of a cut limb (empire.retail.dll, fn 0x10467620): its entry's direction as a velocity and its spin, times
/// `DISMEMBER_VELOCITY_MULTIPLIER` and `DISMEMBER_ANGULAR_VELOCITY_MULTIPLIER`, each up to a tenth more by chance; steps of 10 ms.
const SPEED: f32 = 2.0;
const SPIN: f32 = 2.0;
const CHANCE: f32 = 0.1;
const STEP: f32 = 0.01;
const GRAVITY: f32 = 9.8;

/// What a bounce keeps of its fall, the slowest fall that bounces (m/s) and how many there are.
const BOUNCE: f32 = 0.3;
const SLOWEST_BOUNCE: f32 = 0.25;
const BOUNCES: u32 = 4;

/// Longer than any limb flies, seconds.
const LONGEST_FLIGHT: f32 = 10.0;

/// Where a limb is, `since` seconds after it flew off with its bone at `from`: from its place in the figure's frame when it was cut to
/// there. It turns about that bone, lands when the bone reaches the figure's ground (y = 0) and lies there.
pub(crate) fn limb_flight(from: [f32; 3], direction: [f32; 3], rotation: [f32; 3], since: f32, seed: u64) -> Float4x4 {
    let mut rng = Rng(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut roll = || 1.0 + CHANCE * rng.unit();
    let (speed, spin) = (SPEED * roll(), SPIN * roll());
    let from = Float3::new(from[0], from[1], from[2]);
    let mut v = Float3::new(direction[0], direction[1], direction[2]) * speed;
    let (axis, angle) = spin_of(v, Float3::new(rotation[0], rotation[1], rotation[2]));
    let (mut p, mut flown, mut bounces) = (from, 0.0, 0);
    let since = since.clamp(0.0, LONGEST_FLIGHT);
    while flown < since {
        let dt = STEP.min(since - flown);
        if p.y < 0.0 && v.y <= 0.0 {
            if v.y >= -SLOWEST_BOUNCE || bounces >= BOUNCES {
                break;
            }
            v.y *= -BOUNCE;
            bounces += 1;
        } else {
            p = p + v * dt;
            v.y -= GRAVITY * dt;
        }
        flown += dt;
    }

    let half = angle * spin * flown * 0.5;
    let q = [axis.x * half.sin(), axis.y * half.sin(), axis.z * half.sin(), half.cos()];
    translation(p) * world_pose(&[-1], &[([0.0; 3], q)])[0] * translation(from * -1.0)
}

/// A limb's spin, an axis and radians a second: the turn from its direction back to upright, then to its entry's rotation, a direction
/// too (zero, so none, in every vanilla clip). **ASSUMPTION**: the order of the two and the side it turns to are read from the engine's
/// quaternions, not seen in game.
fn spin_of(v: Float3, rotation: Float3) -> (Float3, f32) {
    let up = Float3::new(0.0, 1.0, 0.0);
    let from_up = |d: Float3| {
        let axis = cross(up, d);
        if length(d) < 1e-6 || length(axis) < 1e-6 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let (axis, half) = (normalize(axis), dot(up, normalize(d)).clamp(-1.0, 1.0).acos() * 0.5);
        [axis.x * half.sin(), axis.y * half.sin(), axis.z * half.sin(), half.cos()]
    };
    let ([x, y, z, w], b) = (from_up(v), from_up(rotation));
    let mut q = crate::unit_animation::qmul(b, [-x, -y, -z, w]);
    if q[3] < 0.0 {
        q = q.map(|c| -c);
    }

    let axis = Float3::new(q[0], q[1], q[2]);
    if length(axis) < 1e-6 { (up, 0.0) } else { (normalize(axis), 2.0 * q[3].min(1.0).acos()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_add_up_to_the_most_a_man_gets() {
        let none = Harm::default();
        assert_eq!(none.bloodied([0.0].into_iter()), 0.0);
        assert!((none.bloodied([0.75].into_iter()) - 0.125).abs() < 1e-6);
        assert!((none.bloodied([9.0; 2].into_iter()) - 0.5).abs() < 1e-6);
        assert_eq!(none.bloodied([9.0; 6].into_iter()), MOST_BLOOD);
        // Keyed: at least that, past the most the hits give.
        assert_eq!(Harm { blood: 1.0, ..none }.bloodied([9.0; 6].into_iter()), 1.0);
        assert!((Harm { hits: 1.0, ..none }.bloodied([9.0].into_iter()) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_bone_takes_what_hangs_from_it() {
        assert_eq!(below(&[-1, 0, 1, 1, 3, 0], 1), [false, true, true, true, true, false]);
    }

    #[test]
    fn a_limb_flies_lands_and_lies() {
        let at = |since: f32| {
            let m = limb_flight([0.1, 1.6, 0.0], [-0.35, 1.45, -0.84], [0.0; 3], since, 7);
            m.transform_point(Float3::new(0.1, 1.6, 0.0))
        };
        assert!(length(at(0.0) - Float3::new(0.1, 1.6, 0.0)) < 1e-5);
        assert!(at(0.2).y > 1.8 && at(0.2).x < 0.0);
        // On the ground, near enough, and still.
        assert!(at(4.0).y.abs() < 0.1, "{:?}", at(4.0));
        assert_eq!(at(4.0), at(9.0));
        assert_eq!(at(0.7), at(0.7));
    }
}
