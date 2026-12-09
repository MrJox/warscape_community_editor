//! A camera's keyed channels, as Unreal's CineCamera has them: its location, its rotation and its lens each keyed on their own, so
//! keying one never moves another (a camera keyed by place and look-at point turned whenever only its place was moved: user,
//! 2026-11-28). An optional look-at (a point, or a unit) aims it instead of its rotation channel.
//!
//! Rotation is yaw, pitch and roll in degrees: yaw 0 looks along +z and turns as a unit's facing does (towards +x), pitch is up,
//! roll turns the picture clockwise. Yaw and roll are kept unwrapped (each key the nearest turn to the one before), so a camera
//! always takes the short way round.

use serde::{Deserialize, Serialize};

use crate::curves::{around, point};
use crate::scene::{CameraKey, DofKey, Interp, ScalarKey};

/// The vertical field of view of a camera without lens keys (degrees).
pub const DEFAULT_FOV: f32 = 40.0;

/// How far ahead a camera's aim point lies when nothing gives one (metres): the battle's `cam:move_to` takes a point to look at.
pub const AIM_REACH: f32 = 100.0;

/// A unit looked at is aimed this high over its middle (metres): a man's chest.
pub const LOOK_AT_HEIGHT: f32 = 1.5;

/// A key of a three-valued channel: a location (metres) or a rotation (yaw, pitch, roll, degrees).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VecKey {
    pub t: f64,
    pub value: [f32; 3],
    #[serde(default)]
    pub interp: Interp,
}

/// What a camera keeps looking at, whatever its rotation channel says (its roll still applies).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LookAt {
    /// A point of the scene (metres).
    Point([f32; 3]),
    /// A unit (its id), at chest height over its middle.
    Unit(u32),
}

/// A camera's channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Channel {
    Location,
    Rotation,
    Lens,
    /// Depth of field (user, 2026-12-09: on the camera, as its lens): the game's `change_depth_of_field` values.
    Dof,
}

impl Channel {
    pub const ALL: [Channel; 4] = [Channel::Location, Channel::Rotation, Channel::Lens, Channel::Dof];

    pub fn name(self) -> &'static str {
        match self {
            Channel::Location => "Location",
            Channel::Rotation => "Rotation",
            Channel::Lens => "Lens",
            Channel::Dof => "Depth of field",
        }
    }

    /// The key list's name (the Timeline's key references).
    pub fn list(self) -> &'static str {
        match self {
            Channel::Location => "location",
            Channel::Rotation => "rotation",
            Channel::Lens => "lens",
            Channel::Dof => "dof",
        }
    }

    pub fn of_list(list: &str) -> Option<Channel> {
        Channel::ALL.into_iter().find(|c| c.list() == list)
    }
}

/// A camera: its keyed channels and its look-at.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraRig {
    #[serde(default)]
    pub location: Vec<VecKey>,
    #[serde(default)]
    pub rotation: Vec<VecKey>,
    /// The vertical field of view, degrees (the Lua `move_to`'s unit).
    #[serde(default)]
    pub lens: Vec<ScalarKey>,
    /// Depth of field; none keyed: the scene's (no blur).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dof: Vec<DofKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_at: Option<LookAt>,
    /// Scenes of format 1: one key holding a place, a point looked at and a field of view. Read, converted into the channels by
    /// [`CameraRig::normalize`], never written.
    #[serde(default, skip_serializing)]
    pub keys: Vec<CameraKey>,
}

/// Yaw and pitch (degrees) looking from `from` to `to`; None when they are the same point.
pub fn aim(from: [f32; 3], to: [f32; 3]) -> Option<[f32; 2]> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if flat < 1e-6 && d[1].abs() < 1e-6 {
        return None;
    }
    Some([d[0].atan2(d[2]).to_degrees(), d[1].atan2(flat).to_degrees()])
}

/// The unit vector a rotation looks along.
pub fn forward(rotation: [f32; 3]) -> [f32; 3] {
    let (yaw, pitch) = (rotation[0].to_radians(), rotation[1].to_radians());
    [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()]
}

/// The camera's up vector for a rotation (its roll turning the world's up about the view's axis).
pub fn up(rotation: [f32; 3]) -> [f32; 3] {
    let f = forward(rotation);
    // Right (level, to the view's right in the game's left-handed frame), then up = forward x right; roll turns up about forward.
    let r = [f[2], 0.0, -f[0]];
    let rl = (r[0] * r[0] + r[2] * r[2]).sqrt();
    let r = if rl < 1e-6 { [1.0, 0.0, 0.0] } else { [r[0] / rl, 0.0, r[2] / rl] };
    let u = [f[1] * r[2] - f[2] * r[1], f[2] * r[0] - f[0] * r[2], f[0] * r[1] - f[1] * r[0]];
    let (s, c) = rotation[2].to_radians().sin_cos();
    [u[0] * c - r[0] * s, u[1] * c - r[1] * s, u[2] * c - r[2] * s]
}

/// `angle` moved by whole turns to within half a turn of `near` (degrees).
pub fn unwrap_near(angle: f32, near: f32) -> f32 {
    near + (angle - near + 180.0).rem_euclid(360.0) - 180.0
}

fn vec_at(keys: &[VecKey], t: f64) -> Option<[f32; 3]> {
    let times: Vec<f64> = keys.iter().map(|k| k.t).collect();
    let (i, j, u) = around(&times, t)?;
    let values: Vec<[f32; 3]> = keys.iter().map(|k| k.value).collect();
    Some(point(&values, &times, i, j, u, keys[i].interp))
}

fn scalar_at(keys: &[ScalarKey], t: f64) -> Option<f32> {
    let times: Vec<f64> = keys.iter().map(|k| k.t).collect();
    let (i, j, u) = around(&times, t)?;
    let values: Vec<[f32; 1]> = keys.iter().map(|k| [k.value]).collect();
    Some(point(&values, &times, i, j, u, keys[i].interp)[0])
}

/// The index of the key at `t` (within a millisecond) in keys sorted by time.
fn key_at<T>(keys: &[T], time: impl Fn(&T) -> f64, t: f64) -> Option<usize> {
    keys.iter().position(|k| (time(k) - t).abs() < 1e-3)
}

impl CameraRig {
    /// A camera from format 1's keys (place, point looked at, field of view, all keyed together).
    pub fn from_keys(keys: Vec<CameraKey>) -> Self {
        let mut rig = Self { keys, ..Self::default() };
        rig.normalize();
        rig
    }

    /// Converts format 1's keys, sorts each channel by time and unwraps the yaws and rolls (each the nearest turn to the key before).
    pub fn normalize(&mut self) {
        for k in std::mem::take(&mut self.keys) {
            let rot = aim(k.position, k.target).unwrap_or([0.0, 0.0]);
            self.location.push(VecKey { t: k.t, value: k.position, interp: k.interp });
            self.rotation.push(VecKey { t: k.t, value: [rot[0], rot[1], 0.0], interp: k.interp });
            self.lens.push(ScalarKey { t: k.t, value: k.fov, interp: k.interp });
        }
        self.location.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.rotation.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.lens.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.dof.sort_by(|a, b| a.t.total_cmp(&b.t));
        for i in 1..self.rotation.len() {
            let before = self.rotation[i - 1].value;
            let r = &mut self.rotation[i].value;
            r[0] = unwrap_near(r[0], before[0]);
            r[1] = r[1].clamp(-89.9, 89.9);
            r[2] = unwrap_near(r[2], before[2]);
        }
        if let Some(r) = self.rotation.first_mut() {
            r.value[1] = r.value[1].clamp(-89.9, 89.9);
        }
    }

    /// No place keyed: the camera is nowhere.
    pub fn is_empty(&self) -> bool {
        self.location.is_empty()
    }

    /// Every key's time over the channels, sorted, the same time once.
    pub fn times(&self) -> Vec<f64> {
        let mut t: Vec<f64> = self
            .location
            .iter()
            .map(|k| k.t)
            .chain(self.rotation.iter().map(|k| k.t))
            .chain(self.lens.iter().map(|k| k.t))
            .chain(self.dof.iter().map(|k| k.t))
            .collect();
        t.sort_by(f64::total_cmp);
        t.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        t
    }

    /// The view's key times (location, rotation, lens: not the depth of field), sorted, the same time once.
    pub fn view_times(&self) -> Vec<f64> {
        let mut t: Vec<f64> =
            self.location.iter().map(|k| k.t).chain(self.rotation.iter().map(|k| k.t)).chain(self.lens.iter().map(|k| k.t)).collect();
        t.sort_by(f64::total_cmp);
        t.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        t
    }

    /// A channel's key times, in order.
    pub fn channel_times(&self, c: Channel) -> Vec<f64> {
        match c {
            Channel::Location => self.location.iter().map(|k| k.t).collect(),
            Channel::Rotation => self.rotation.iter().map(|k| k.t).collect(),
            Channel::Lens => self.lens.iter().map(|k| k.t).collect(),
            Channel::Dof => self.dof.iter().map(|k| k.t).collect(),
        }
    }

    pub fn location_at(&self, t: f64) -> Option<[f32; 3]> {
        vec_at(&self.location, t)
    }

    /// The rotation channel's value (none keyed: level, along +z).
    pub fn rotation_at(&self, t: f64) -> [f32; 3] {
        vec_at(&self.rotation, t).unwrap_or([0.0; 3])
    }

    pub fn fov_at(&self, t: f64) -> f32 {
        scalar_at(&self.lens, t).unwrap_or(DEFAULT_FOV)
    }

    /// The depth of field at `t`: None without keys.
    pub fn dof_at(&self, t: f64) -> Option<crate::eval::DofState> {
        let times: Vec<f64> = self.dof.iter().map(|k| k.t).collect();
        let (i, j, u) = around(&times, t)?;
        let values: Vec<[f32; 3]> = self.dof.iter().map(|k| [k.focus_distance, k.focal_length, k.blur_size]).collect();
        let [focus_distance, focal_length, blur_size] = point(&values, &times, i, j, u, self.dof[i].interp);
        Some(crate::eval::DofState { focus_distance, focal_length, blur_size })
    }

    /// Keys the depth of field at `t` (the key there takes the value, else a new one).
    pub fn set_dof(&mut self, t: f64, d: &crate::eval::DofState, interp: Interp) {
        let key = DofKey { t, focus_distance: d.focus_distance, focal_length: d.focal_length, blur_size: d.blur_size, interp };
        match key_at(&self.dof, |k| k.t, t) {
            Some(i) => self.dof[i] = DofKey { interp: self.dof[i].interp, ..key },
            None => self.dof.push(key),
        }
        self.normalize();
    }

    /// The interpolation of a channel's key at `t`, or of the key before it.
    pub fn interp_at(&self, c: Channel, t: f64) -> Interp {
        let pick = |times: Vec<f64>, interps: Vec<Interp>| around(&times, t).map_or(Interp::Smooth, |(i, _, _)| interps[i]);
        match c {
            Channel::Location => pick(self.channel_times(c), self.location.iter().map(|k| k.interp).collect()),
            Channel::Rotation => pick(self.channel_times(c), self.rotation.iter().map(|k| k.interp).collect()),
            Channel::Lens => pick(self.channel_times(c), self.lens.iter().map(|k| k.interp).collect()),
            Channel::Dof => pick(self.channel_times(c), self.dof.iter().map(|k| k.interp).collect()),
        }
    }

    /// Keys a channel at `t` (the key there takes the value, else a new one), with `interp` for a new key. Rotations are unwrapped
    /// against the keys around them by [`CameraRig::normalize`].
    pub fn set_location(&mut self, t: f64, value: [f32; 3], interp: Interp) {
        match key_at(&self.location, |k| k.t, t) {
            Some(i) => self.location[i].value = value,
            None => self.location.push(VecKey { t, value, interp }),
        }
        self.normalize();
    }

    pub fn set_rotation(&mut self, t: f64, value: [f32; 3], interp: Interp) {
        // The nearest turn to the rotation there now, so a new key never spins the camera round.
        let now = self.rotation_at(t);
        let value = [unwrap_near(value[0], now[0]), value[1].clamp(-89.9, 89.9), unwrap_near(value[2], now[2])];
        match key_at(&self.rotation, |k| k.t, t) {
            Some(i) => self.rotation[i].value = value,
            None => self.rotation.push(VecKey { t, value, interp }),
        }
        self.normalize();
    }

    pub fn set_fov(&mut self, t: f64, value: f32, interp: Interp) {
        match key_at(&self.lens, |k| k.t, t) {
            Some(i) => self.lens[i].value = value,
            None => self.lens.push(ScalarKey { t, value, interp }),
        }
        self.normalize();
    }

    /// Keys every channel at `t` with a view: a place, a rotation and a field of view.
    pub fn set_view(&mut self, t: f64, position: [f32; 3], rotation: [f32; 3], fov: f32, interp: Interp) {
        self.set_location(t, position, interp);
        self.set_rotation(t, rotation, interp);
        self.set_fov(t, fov, interp);
    }

    /// The view at `t`; `look` is where a look-at unit stands then (the evaluation's), for a [`LookAt::Unit`]. None without a place.
    pub fn view_at(&self, t: f64, look: Option<[f32; 3]>) -> Option<crate::eval::CameraState> {
        let position = self.location_at(t)?;
        let mut rotation = self.rotation_at(t);
        let aim_point = match &self.look_at {
            Some(LookAt::Point(p)) => Some(*p),
            Some(LookAt::Unit(_)) => look,
            None => None,
        };
        let mut reach = AIM_REACH;
        if let Some(p) = aim_point
            && let Some([yaw, pitch]) = aim(position, p)
        {
            rotation = [unwrap_near(yaw, rotation[0]), pitch, rotation[2]];
            reach = (0..3).map(|i| (p[i] - position[i]).powi(2)).sum::<f32>().sqrt().max(1.0);
        }
        let f = forward(rotation);
        Some(crate::eval::CameraState {
            position,
            target: [position[0] + f[0] * reach, position[1] + f[1] * reach, position[2] + f[2] * reach],
            fov: self.fov_at(t),
            rotation,
        })
    }

    /// Moves every key at `from` (any channel, within a millisecond) to `to`.
    pub fn retime(&mut self, from: f64, to: f64) {
        for k in self.location.iter_mut().filter(|k| (k.t - from).abs() < 1e-3) {
            k.t = to;
        }
        for k in self.rotation.iter_mut().filter(|k| (k.t - from).abs() < 1e-3) {
            k.t = to;
        }
        for k in self.lens.iter_mut().filter(|k| (k.t - from).abs() < 1e-3) {
            k.t = to;
        }
        for k in self.dof.iter_mut().filter(|k| (k.t - from).abs() < 1e-3) {
            k.t = to;
        }
        self.normalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn a_place_moved_alone_never_turns_the_camera() {
        let mut rig = CameraRig::default();
        rig.set_view(0.0, [0.0, 10.0, 0.0], [30.0, -10.0, 0.0], 40.0, Interp::Smooth);
        rig.set_location(5.0, [0.0, 10.0, 100.0], Interp::Smooth);
        rig.set_location(9.0, [0.0, 30.0, 140.0], Interp::Smooth);
        for t in [0.0, 1.0, 2.5, 5.0, 7.0, 9.0] {
            let v = rig.view_at(t, None).expect("placed");
            assert!(close(v.rotation, [30.0, -10.0, 0.0]), "at {t}: {:?}", v.rotation);
            let f = forward(v.rotation);
            let d = [v.target[0] - v.position[0], v.target[1] - v.position[1], v.target[2] - v.position[2]];
            assert!(close(d, [f[0] * AIM_REACH, f[1] * AIM_REACH, f[2] * AIM_REACH]));
        }
    }

    #[test]
    fn format_one_keys_become_channels() {
        let rig = CameraRig::from_keys(vec![
            CameraKey { t: 0.0, position: [0.0, 10.0, 0.0], target: [0.0, 10.0, 10.0], fov: 35.0, interp: Interp::Linear },
            CameraKey { t: 2.0, position: [0.0, 10.0, 0.0], target: [10.0, 0.0, 0.0], fov: 45.0, interp: Interp::Linear },
        ]);
        assert!(rig.keys.is_empty());
        assert_eq!((rig.location.len(), rig.rotation.len(), rig.lens.len()), (2, 2, 2));
        assert!(close(rig.rotation[0].value, [0.0, 0.0, 0.0]));
        assert!((rig.rotation[1].value[0] - 90.0).abs() < 1e-3 && rig.rotation[1].value[1] < -40.0);
        assert!((rig.fov_at(1.0) - 40.0).abs() < 1e-3);
    }

    #[test]
    fn the_short_way_round() {
        let mut rig = CameraRig::default();
        rig.set_view(0.0, [0.0; 3], [170.0, 0.0, 0.0], 40.0, Interp::Linear);
        rig.set_rotation(1.0, [-170.0, 0.0, 0.0], Interp::Linear);
        assert!((rig.rotation[1].value[0] - 190.0).abs() < 1e-3, "{:?}", rig.rotation[1].value);
        assert!((rig.rotation_at(0.5)[0] - 180.0).abs() < 1e-3);
    }

    #[test]
    fn a_look_at_aims_it() {
        let mut rig = CameraRig::default();
        rig.set_view(0.0, [0.0, 0.0, 0.0], [0.0, 0.0, 15.0], 40.0, Interp::Linear);
        rig.look_at = Some(LookAt::Point([10.0, 0.0, 0.0]));
        let v = rig.view_at(0.0, None).expect("placed");
        assert!((v.rotation[0] - 90.0).abs() < 1e-3 && (v.rotation[2] - 15.0).abs() < 1e-3);
        assert!(close(v.target, [10.0, 0.0, 0.0]));
    }

    #[test]
    fn up_is_up_without_roll() {
        let tilted = up([37.0, -20.0, 0.0]);
        assert!(tilted[1] > 0.9 && (0..3).map(|i| tilted[i] * forward([37.0, -20.0, 0.0])[i]).sum::<f32>().abs() < 1e-5);
        let u = up([0.0, 0.0, 0.0]);
        assert!(close(u, [0.0, 1.0, 0.0]), "{u:?}");
        let rolled = up([0.0, 0.0, 90.0]);
        assert!(close(rolled, [-1.0, 0.0, 0.0]) || close(rolled, [1.0, 0.0, 0.0]), "{rolled:?}");
    }

    #[test]
    fn depth_of_field_is_keyed_like_the_lens() {
        let mut rig = CameraRig::default();
        assert!(rig.dof_at(1.0).is_none());
        let d = |f: f32| crate::eval::DofState { focus_distance: f, focal_length: 4.0, blur_size: 1.0 };
        rig.set_dof(4.0, &d(40.0), Interp::Linear);
        rig.set_dof(0.0, &d(20.0), Interp::Linear);
        assert_eq!(rig.dof.iter().map(|k| k.t).collect::<Vec<_>>(), [0.0, 4.0]);
        assert!((rig.dof_at(2.0).unwrap().focus_distance - 30.0).abs() < 1e-4);
        assert_eq!(rig.channel_times(Channel::Dof), [0.0, 4.0]);
        // The view's beat ignores it.
        assert!(rig.view_times().is_empty());
        rig.retime(4.0, 8.0);
        assert_eq!(rig.dof[1].t, 8.0);
    }
}
