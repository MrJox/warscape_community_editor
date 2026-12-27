//! Animations (`.anim`, versions 4, 5 and 7; rpfm_lib reads the header only): units, and the buildings' working animations and collapses.
//!
//! Layout: u32 version, u32 (bone table version), f32 frame rate, string skeleton name, f32 end time, u32 bone count; per bone
//! its name (string) and parent (i32, -1 for a root); per bone the index of its translation track, then per bone the index of its rotation
//! track (i32, -1: none); u32 translation track count, u32 rotation track count, u32 frame count; per frame the translations (3 f32 each)
//! then the rotations (4 i16 each, x y z w over 32767). The data sizes of all of Attila's version 5 files match to the byte.
//!
//! Version 4 (31 files, siege towers and archers firing from walls) has UTF-16 strings and no track tables: after the bones, two bit sets
//! (the bone count, then a u32 per 32 bones; the bones a version 5 file would give tracks), the frame count, then per frame per bone a
//! translation and a rotation, all f32, whatever the sets say; 4 bytes end the file.
//!
//! Version 7 (Three Kingdoms: 4,663 of its 4,677 files, the rest version 5) is version 5 with two additions. After the skeleton's name
//! comes a list of names (u32 count, strings; empty but in `skeletons/horse01_3k.anim`: "none"). After the track tables comes a static
//! frame (u32 translation count, u32 rotation count, its translations and rotations) for the tracks that do not change; the counts of
//! the moving tracks and of the frames follow, then the frames. A track index from 10,000 on is the static frame's track (index - 10,000).
//! 220 files have static tracks only.
//!
//! A bone without a track keeps its skeleton's pose (`on_skeleton`), not the identity: a unit's clip moves 6 of its 50 bones and turns 32.

use crate::bytes::{ByteReader, format_reader};

/// A bone's local transform: translation, rotation quaternion (x y z w, normalised).
pub type BoneLocal = ([f32; 3], [f32; 4]);

/// A decoded animation: per frame, per bone its local transform (relative to its parent).
#[derive(Clone, Debug, Default)]
pub struct Animation {
    pub fps: f32,
    pub end: f32,

    /// The skeleton's name (`rome_man_game`, `horse_r2`, `building`).
    pub skeleton: String,

    /// The bones' names.
    pub bones: Vec<String>,
    pub parents: Vec<i32>,

    /// Per bone, whether it has a translation track and a rotation track.
    pub tracked: Vec<(bool, bool)>,
    pub frames: Vec<Vec<BoneLocal>>,
}

/// The name of the skeleton an `.anim` is made for, from its first bytes; `None` for what isn't one.
pub fn skeleton_name(bytes: &[u8]) -> Option<String> {
    let mut r = Reader(ByteReader::new(bytes));
    let version = r.u32().ok()?;
    if !matches!(version, 4 | 5 | 7) {
        return None;
    }

    r.u32().ok()?;
    r.f32().ok()?;
    r.string(version == 4)
}

/// The index of a version 7 file's first static track.
const STATIC: usize = 10_000;

format_reader!(Reader);

impl Reader<'_> {
    /// A string with a u16 length, in characters: UTF-16 when `wide`, else one byte each.
    fn string(&mut self, wide: bool) -> Option<String> {
        let n = usize::from(self.u16().ok()?);
        if wide {
            let b = self.take(n * 2).ok()?;
            Some(String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
        } else {
            self.take(n).ok().map(|b| String::from_utf8_lossy(b).into_owned())
        }
    }

    /// A frame of version 5 or 7: `nt` translations, `nr` rotations.
    fn frame(&mut self, nt: usize, nr: usize) -> Option<(Vec<[f32; 3]>, Vec<[f32; 4]>)> {
        let ts = (0..nt).map(|_| Some([self.f32().ok()?, self.f32().ok()?, self.f32().ok()?])).collect::<Option<Vec<_>>>()?;
        let qs = (0..nr)
            .map(|_| {
                let q = [self.i16().ok()?, self.i16().ok()?, self.i16().ok()?, self.i16().ok()?];
                Some(normalised(q.map(|v| f32::from(v) / 32767.0)))
            })
            .collect::<Option<Vec<_>>>()?;
        Some((ts, qs))
    }
}

fn normalised(q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len < 1e-6 { [0.0, 0.0, 0.0, 1.0] } else { q.map(|v| v / len) }
}

/// A bone's value in a frame, by its track's index: one of the frame's own, or of the static frame's (version 7; empty for the others).
fn track<T: Copy>(index: i32, moving: &[T], fixed: &[T]) -> Option<T> {
    let k = usize::try_from(index).ok()?;
    k.checked_sub(STATIC).and_then(|k| fixed.get(k)).or_else(|| moving.get(k)).copied()
}

impl Animation {
    /// Decodes a `.anim`; `None` when it isn't one this reads. `max_frames` limits how many frames are read (1: the first frame only).
    pub fn decode(bytes: &[u8], max_frames: usize) -> Option<Self> {
        let mut r = Reader(ByteReader::new(bytes));
        let version = r.u32().ok()?;
        if !matches!(version, 4 | 5 | 7) {
            return None;
        }

        let wide = version == 4;
        r.u32().ok()?;
        let fps = r.f32().ok()?;
        let skeleton = r.string(wide)?;
        if version == 7 {
            for _ in 0..r.u32().ok()? {
                r.string(false)?;
            }
        }

        let end = r.f32().ok()?;
        let n = r.u32().ok()? as usize;
        let mut bones = Vec::with_capacity(n.min(4096));
        let mut parents = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            bones.push(r.string(wide)?);
            parents.push(r.i32().ok()?);
        }

        if version == 4 {
            for _ in 0..2 {
                r.u32().ok()?;
                r.take(n.div_ceil(32) * 4).ok()?;
            }

            let count = r.u32().ok()? as usize;
            if count == 0 || r.left() < count.checked_mul(n)?.checked_mul(28)? {
                return None;
            }

            // Frames without data (no bones) are all one pose: one is kept, as their count is not bounded by the file's bytes.
            let keep = if n == 0 { 1 } else { count.min(max_frames) };
            let frames = (0..keep.min(max_frames))
                .map(|_| {
                    (0..n)
                        .map(|_| {
                            let t = [r.f32().ok()?, r.f32().ok()?, r.f32().ok()?];
                            Some((t, normalised([r.f32().ok()?, r.f32().ok()?, r.f32().ok()?, r.f32().ok()?])))
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .collect::<Option<Vec<_>>>()?;
            return Some(Self { fps, end, skeleton, bones, parents, tracked: vec![(true, true); n], frames });
        }

        let tmap = (0..n).map(|_| r.i32().ok()).collect::<Option<Vec<_>>>()?;
        let rmap = (0..n).map(|_| r.i32().ok()).collect::<Option<Vec<_>>>()?;

        let (static_ts, static_qs) = if version == 7 {
            let (nt, nr) = (r.u32().ok()? as usize, r.u32().ok()? as usize);
            if r.left() < nt.checked_mul(12)?.checked_add(nr.checked_mul(8)?)? {
                return None;
            }

            r.frame(nt, nr)?
        } else {
            (vec![], vec![])
        };

        let (nt, nr, count) = (r.u32().ok()? as usize, r.u32().ok()? as usize, r.u32().ok()? as usize);
        if count == 0 || r.left() < count.checked_mul(nt.checked_mul(12)?.checked_add(nr.checked_mul(8)?)?)? {
            return None;
        }

        // A version 7 file whose bones name tracks it doesn't have is damaged: none of the game's does.
        let held = |tracks: &[i32], moving: usize, fixed: usize| {
            tracks.iter().filter_map(|k| usize::try_from(*k).ok()).all(|k| k.checked_sub(STATIC).map_or(k < moving, |k| k < fixed))
        };
        if version == 7 && !(held(&tmap, nt, static_ts.len()) && held(&rmap, nr, static_qs.len())) {
            return None;
        }

        // Frames without data (no tracks) are all one pose: one is kept, as their count is not bounded by the file's bytes.
        let keep = if nt == 0 && nr == 0 { 1.min(max_frames) } else { count.min(max_frames) };
        let mut frames = Vec::with_capacity(keep.min(4096));
        for _ in 0..keep {
            let (ts, qs) = r.frame(nt, nr)?;
            frames.push(
                (0..n)
                    .map(|i| {
                        let t = track(tmap[i], &ts, &static_ts).unwrap_or([0.0; 3]);
                        let q = track(rmap[i], &qs, &static_qs).unwrap_or([0.0, 0.0, 0.0, 1.0]);
                        (t, q)
                    })
                    .collect(),
            );
        }

        let tracked = tmap.iter().zip(&rmap).map(|(t, q)| (*t >= 0, *q >= 0)).collect();
        Some(Self { fps, end, skeleton, bones, parents, tracked, frames })
    }

    /// Gives the bones without a track their pose in `skeleton` (`animations/skeletons/<name>.anim`, whose first frame is the bind pose),
    /// by name. A skeleton that goes on after the clip's own bones (`rome_man`: the soldiers' `rome_man_game`, then a face) gives it the
    /// rest of them, in that pose.
    pub fn on_skeleton(&mut self, skeleton: &Animation) {
        let Some(rest) = skeleton.frames.first() else { return };
        let own = self.bones.len();
        if own < rest.len() && skeleton.bones.starts_with(&self.bones) && skeleton.parents.starts_with(&self.parents) {
            self.bones.extend_from_slice(&skeleton.bones[own..]);
            self.parents.extend_from_slice(&skeleton.parents[own..]);
            self.tracked.resize(rest.len(), (false, false));
            self.frames.iter_mut().for_each(|f| f.extend_from_slice(&rest[own..]));
        }

        let of: Vec<Option<BoneLocal>> =
            self.bones.iter().map(|b| skeleton.bones.iter().position(|n| n == b).and_then(|i| rest.get(i)).copied()).collect();
        for frame in &mut self.frames {
            for (i, (t, q)) in frame.iter_mut().enumerate() {
                let Some((rt, rq)) = of[i] else { continue };
                if !self.tracked[i].0 {
                    *t = rt;
                }

                if !self.tracked[i].1 {
                    *q = rq;
                }
            }
        }
    }

    /// How long it plays, in seconds: its end time, else its frames at its rate.
    pub fn duration(&self) -> f32 {
        if self.end > 0.0 { self.end } else { self.frames.len().saturating_sub(1) as f32 / self.fps.max(1e-3) }
    }

    /// The bones' local transforms at time `t` (seconds), between the two nearest frames (translations lerped, rotations nlerped along the
    /// shorter arc); held at the last frame after the end.
    pub fn sample(&self, t: f32) -> Vec<BoneLocal> {
        let Some(last) = self.frames.len().checked_sub(1) else { return vec![] };
        let f = (t.max(0.0) * self.fps).min(last as f32);
        let (i, w) = (f.floor() as usize, f.fract());
        let (a, b) = (&self.frames[i], &self.frames[(i + 1).min(last)]);
        a.iter()
            .zip(b)
            .map(|((ta, qa), (tb, qb))| {
                let t = std::array::from_fn(|c| ta[c] + (tb[c] - ta[c]) * w);
                let sign = if qa.iter().zip(qb).map(|(x, y)| x * y).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
                (t, normalised(std::array::from_fn(|c| qa[c] + (sign * qb[c] - qa[c]) * w)))
            })
            .collect()
    }
}

/// What a version 5 file has of its bones, read without its frames.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tracks {
    pub table_version: u32,

    /// Per bone, if it moves and if it turns.
    pub bones: Vec<(bool, bool)>,
}

impl Tracks {
    /// The skeleton's name and what the clip has; `None` for anything but a version 5 file.
    pub fn read(bytes: &[u8]) -> Option<(String, Self)> {
        let mut r = Reader(ByteReader::new(bytes));
        if r.u32().ok()? != 5 {
            return None;
        }

        let table_version = r.u32().ok()?;
        r.u32().ok()?;
        let skeleton = r.string(false)?;
        r.u32().ok()?;
        let n = r.u32().ok()? as usize;
        for _ in 0..n {
            r.string(false)?;
            r.i32().ok()?;
        }

        let mut tracks = || (0..n).map(|_| r.i32().ok().map(|t| t >= 0)).collect::<Option<Vec<bool>>>();
        let (moves, turns) = (tracks()?, tracks()?);
        Some((skeleton, Self { table_version, bones: moves.into_iter().zip(turns).collect() }))
    }
}

/// A version 5 `.anim` as stored, to be changed and written back ([`RawAnim::encode`] gives a file back byte for byte): the header, the
/// bones, the track tables and each frame's translations and rotations (x y z w, i16 over 32767), and whatever follows the frames.
#[derive(Clone, Debug, PartialEq)]
pub struct RawAnim {
    /// The second header word (the bone table's version).
    pub table_version: u32,
    pub fps: f32,
    pub skeleton: String,
    pub end: f32,
    pub bones: Vec<String>,
    pub parents: Vec<i32>,

    /// Per bone, its translation track and its rotation track (-1: none).
    pub translation_track: Vec<i32>,
    pub rotation_track: Vec<i32>,

    /// Per frame, the translation tracks and the rotation tracks.
    pub translations: Vec<Vec<[f32; 3]>>,
    pub rotations: Vec<Vec<[i16; 4]>>,
    pub tail: Vec<u8>,
}

impl RawAnim {
    /// Reads a version 5 file; `None` for anything else.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(ByteReader::new(bytes));
        if r.u32().ok()? != 5 {
            return None;
        }

        let table_version = r.u32().ok()?;
        let fps = r.f32().ok()?;
        let skeleton = r.string(false)?;
        let end = r.f32().ok()?;
        let n = r.u32().ok()? as usize;
        let (mut bones, mut parents) = (Vec::with_capacity(n.min(4096)), Vec::with_capacity(n.min(4096)));
        for _ in 0..n {
            bones.push(r.string(false)?);
            parents.push(r.i32().ok()?);
        }

        let translation_track = (0..n).map(|_| r.i32().ok()).collect::<Option<Vec<_>>>()?;
        let rotation_track = (0..n).map(|_| r.i32().ok()).collect::<Option<Vec<_>>>()?;
        let (nt, nr, count) = (r.u32().ok()? as usize, r.u32().ok()? as usize, r.u32().ok()? as usize);
        if r.left() < count.checked_mul(nt.checked_mul(12)?.checked_add(nr.checked_mul(8)?)?)? {
            return None;
        }

        let (mut translations, mut rotations) = (Vec::with_capacity(count), Vec::with_capacity(count));
        for _ in 0..count {
            translations.push((0..nt).map(|_| Some([r.f32().ok()?, r.f32().ok()?, r.f32().ok()?])).collect::<Option<Vec<_>>>()?);
            rotations
                .push((0..nr).map(|_| Some([r.i16().ok()?, r.i16().ok()?, r.i16().ok()?, r.i16().ok()?])).collect::<Option<Vec<_>>>()?);
        }

        let left = r.left();
        let tail = r.take(left).ok()?.to_vec();
        Some(Self { table_version, fps, skeleton, end, bones, parents, translation_track, rotation_track, translations, rotations, tail })
    }

    /// The file.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut b = vec![];
        let string = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u16).to_le_bytes());
            b.extend(s.as_bytes());
        };
        b.extend(5u32.to_le_bytes());
        b.extend(self.table_version.to_le_bytes());
        b.extend(self.fps.to_le_bytes());
        string(&mut b, &self.skeleton);
        b.extend(self.end.to_le_bytes());
        b.extend((self.bones.len() as u32).to_le_bytes());
        for (name, parent) in self.bones.iter().zip(&self.parents) {
            string(&mut b, name);
            b.extend(parent.to_le_bytes());
        }

        self.translation_track.iter().chain(&self.rotation_track).for_each(|t| b.extend(t.to_le_bytes()));
        let nt = self.translations.first().map_or(0, Vec::len);
        let nr = self.rotations.first().map_or(0, Vec::len);
        b.extend((nt as u32).to_le_bytes());
        b.extend((nr as u32).to_le_bytes());
        b.extend((self.translations.len() as u32).to_le_bytes());
        for (ts, qs) in self.translations.iter().zip(&self.rotations) {
            ts.iter().flatten().for_each(|v| b.extend(v.to_le_bytes()));
            qs.iter().flatten().for_each(|v| b.extend(v.to_le_bytes()));
        }

        b.extend(&self.tail);
        b
    }

    /// A bone's local transform at a frame: its tracks' values, the identity for a track it has none of.
    #[must_use]
    pub fn local(&self, frame: usize, bone: usize) -> BoneLocal {
        let t =
            usize::try_from(self.translation_track[bone]).ok().and_then(|k| self.translations[frame].get(k)).copied().unwrap_or([0.0; 3]);
        let q = usize::try_from(self.rotation_track[bone])
            .ok()
            .and_then(|k| self.rotations[frame].get(k))
            .map_or([0.0, 0.0, 0.0, 1.0], |q| normalised(q.map(|v| f32::from(v) / 32767.0)));
        (t, q)
    }

    /// Gives every bone a translation and a rotation track of its own (bone k: track k), each frame's values as they were (the identity
    /// for a bone that had no track), so that any bone can be moved.
    pub fn track_every_bone(&mut self) {
        let n = self.bones.len();
        let frames = (0..self.translations.len()).map(|f| (0..n).map(|k| self.local(f, k)).collect::<Vec<_>>()).collect::<Vec<_>>();
        self.translation_track = (0..n as i32).collect();
        self.rotation_track = (0..n as i32).collect();
        self.translations = frames.iter().map(|fr| fr.iter().map(|l| l.0).collect()).collect();
        self.rotations = frames.iter().map(|fr| fr.iter().map(|l| quantised(l.1)).collect()).collect();
    }

    /// Sets a bone's local transform at a frame (its tracks must be its own: [`Self::track_every_bone`]).
    pub fn set_local(&mut self, frame: usize, bone: usize, (t, q): BoneLocal) {
        if let Ok(k) = usize::try_from(self.translation_track[bone]) {
            self.translations[frame][k] = t;
        }

        if let Ok(k) = usize::try_from(self.rotation_track[bone]) {
            self.rotations[frame][k] = quantised(q);
        }
    }
}

/// A rotation as a file stores it: x y z w over 32767, rounded.
fn quantised(q: [f32; 4]) -> [i16; 4] {
    normalised(q).map(|v| (v * 32767.0).round().clamp(-32767.0, 32767.0) as i16)
}

#[cfg(test)]
mod tests {
    use super::Animation;

    #[test]
    fn a_raw_file_writes_back_byte_for_byte_and_moves_a_bone() {
        let b = two_frames();
        let raw = super::RawAnim::decode(&b).expect("decodes");
        assert_eq!(raw.encode(), b);
        assert_eq!(raw.local(1, 0).0, [2.0, 4.0, 0.0]);

        let mut moved = raw.clone();
        moved.track_every_bone();
        assert_eq!(moved.encode(), b, "one bone with both tracks already: the same file");
        moved.set_local(0, 0, ([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0]));
        let back = Animation::decode(&moved.encode(), usize::MAX).expect("decodes");
        assert_eq!(back.frames[0][0].0, [1.0, 2.0, 3.0]);
        assert_eq!(back.frames[1][0].0, [2.0, 4.0, 0.0]);
    }

    /// A one-bone animation: two frames, translation (0, 0, 0) -> (2, 4, 0), rotation identity -> 180 degrees about y.
    fn two_frames() -> Vec<u8> {
        let mut b = vec![];
        b.extend(5u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(10f32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.push(b'b');
        b.extend(0.1f32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.push(b'x');
        b.extend((-1i32).to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(2u32.to_le_bytes());
        for (t, q) in [([0f32, 0.0, 0.0], [0i16, 0, 0, 32767]), ([2.0, 4.0, 0.0], [0, 32767, 0, 0])] {
            t.iter().for_each(|v| b.extend(v.to_le_bytes()));
            q.iter().for_each(|v| b.extend(v.to_le_bytes()));
        }

        b
    }

    #[test]
    fn samples_between_frames() {
        let a = Animation::decode(&two_frames(), usize::MAX).expect("decodes");
        assert_eq!((a.parents.clone(), a.frames.len()), (vec![-1], 2));
        let (t, q) = a.sample(0.05)[0];
        assert!((t[0] - 1.0).abs() < 1e-5 && (t[1] - 2.0).abs() < 1e-5, "{t:?}");
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!((q[1] - s).abs() < 1e-3 && (q[3] - s).abs() < 1e-3, "{q:?}");
        assert_eq!(a.sample(5.0)[0].0, [2.0, 4.0, 0.0], "held at the end");
        assert_eq!(Animation::decode(&two_frames(), 1).map(|a| a.frames.len()), Some(1));
    }

    #[test]
    fn a_bone_without_tracks_keeps_the_skeletons_pose() {
        let mut clip = Animation::decode(&two_frames(), usize::MAX).expect("decodes");
        clip.tracked = vec![(false, true)];
        let mut skeleton = clip.clone();
        skeleton.frames = vec![vec![([7.0, 8.0, 9.0], [0.0, 1.0, 0.0, 0.0])]];
        clip.on_skeleton(&skeleton);
        assert_eq!(clip.frames[1][0].0, [7.0, 8.0, 9.0], "the translation comes from the skeleton");
        assert_eq!(clip.frames[0][0].1, [0.0, 0.0, 0.0, 1.0], "the rotation is the clip's");

        // A longer skeleton: a jaw after the clip's bone.
        skeleton.bones.push("jaw".to_owned());
        skeleton.parents.push(0);
        skeleton.frames[0].push(([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0]));
        clip.on_skeleton(&skeleton);
        assert_eq!((clip.bones.len(), clip.parents.clone(), clip.sample(5.0).len()), (2, vec![-1, 0], 2));
        assert_eq!(clip.frames[1][1].0, [1.0, 2.0, 3.0]);
    }

    /// One bone, two frames, as version 4 stores them.
    fn version_4() -> Vec<u8> {
        let wide = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u16).to_le_bytes());
            s.encode_utf16().for_each(|c| b.extend(c.to_le_bytes()));
        };

        let mut b = vec![];
        b.extend(4u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(20f32.to_le_bytes());
        wide(&mut b, "man");
        b.extend(0.05f32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        wide(&mut b, "x");
        b.extend((-1i32).to_le_bytes());
        [1u32, 1, 1, 1, 2].iter().for_each(|v| b.extend(v.to_le_bytes()));
        for x in [1f32, 2.0] {
            [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0].iter().for_each(|v| b.extend(v.to_le_bytes()));
        }

        b
    }

    #[test]
    fn reads_version_4() {
        let a = Animation::decode(&version_4(), usize::MAX).expect("decodes");
        assert_eq!((a.skeleton.as_str(), a.bones[0].as_str(), a.frames.len()), ("man", "x", 2));
        assert_eq!(a.frames[1][0], ([2.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn reads_version_7() {
        let mut b = vec![];
        let ints = |b: &mut Vec<u8>, v: &[i32]| v.iter().for_each(|v| b.extend(v.to_le_bytes()));
        let floats = |b: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|v| b.extend(v.to_le_bytes()));
        let string = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u16).to_le_bytes());
            b.extend(s.as_bytes());
        };
        ints(&mut b, &[7, 1]);
        floats(&mut b, &[20.0]);
        string(&mut b, "male01");
        ints(&mut b, &[1]);
        string(&mut b, "none");
        floats(&mut b, &[0.05]);
        ints(&mut b, &[3]);
        for (name, parent) in [("animroot", -1), ("hand_left", 0), ("weapon_1", 0)] {
            string(&mut b, name);
            ints(&mut b, &[parent]);
        }

        // The translations: dynamic, static, none. The rotations: static, dynamic, none.
        ints(&mut b, &[0, 10_001, -1, 10_000, 0, -1]);
        ints(&mut b, &[2, 1]);
        floats(&mut b, &[9.0, 9.0, 9.0, 4.0, 5.0, 6.0]);
        [0i16, 32767, 0, 0].iter().for_each(|v| b.extend(v.to_le_bytes()));
        ints(&mut b, &[1, 1, 2]);
        for (x, q) in [(1f32, [0i16, 0, 0, 32767]), (2.0, [32767, 0, 0, 0])] {
            floats(&mut b, &[x, 0.0, 0.0]);
            q.iter().for_each(|v| b.extend(v.to_le_bytes()));
        }

        let a = Animation::decode(&b, usize::MAX).expect("decodes");
        assert_eq!((a.skeleton.as_str(), a.bones[2].as_str(), a.end, a.frames.len()), ("male01", "weapon_1", 0.05, 2));
        assert_eq!(a.tracked, [(true, true), (true, true), (false, false)]);
        assert_eq!(a.frames[0][0], ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]));
        assert_eq!(a.frames[1][0], ([2.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]));
        assert_eq!(a.frames[0][1], ([4.0, 5.0, 6.0], [0.0, 0.0, 0.0, 1.0]));
        assert_eq!(a.frames[1][1], ([4.0, 5.0, 6.0], [1.0, 0.0, 0.0, 0.0]));
        assert_eq!(a.frames[1][2], ([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn a_frame_count_past_the_file_is_not_a_clip() {
        let mut b = version_4();
        let at = b.len() - 2 * 28 - 4;
        b[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Animation::decode(&b, usize::MAX).is_none());
        let mut b = two_frames();
        let at = b.len() - 2 * 20 - 4;
        b[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Animation::decode(&b, usize::MAX).is_none());
    }
}
