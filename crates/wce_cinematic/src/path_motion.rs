//! A unit's path played with the game's start, stop and gait-change animations (docs/plans/cinematic.md, "Tester feedback, round 1",
//! 1): each stretch of movement between rests is one run of clips (a start, the gaits' loops, their changes, a stop, then standing),
//! blending into each other. While a transition plays the unit's place follows the clip's own root over the ground (the clip's root
//! held, [`RunClip::locked`]), so the feet do not slide; between them the path is retimed to meet the transitions' ends, its keyed
//! speeds kept in proportion. The stop ends on the arrival key, the start leaves from the departure key. A pause shorter than the
//! stop and the start together is not a stop: the unit halts as keyed. A key can leave out the transition there
//! ([`PathKey::no_transition`]).

use crate::curves::point;
use crate::eval::{RunClip, STANDING, SpeedTable, Speeds, slot_for_speed};
use crate::scene::{Gait, PathKey};

/// How an animation moves a man over the ground: its length (seconds), where his root is from where it starts at even times over
/// it (metres at his size, in his frame: x, z with z ahead) and how far it turns him about y (radians, as a facing).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    pub duration: f32,
    pub track: Vec<[f32; 2]>,
    pub turn: f32,
}

impl Motion {
    /// The root from its start `t` seconds in.
    pub fn at(&self, t: f32) -> [f32; 2] {
        let n = self.track.len();
        if n < 2 || self.duration <= 0.0 {
            return self.track.first().copied().unwrap_or([0.0; 2]);
        }
        let at = (t / self.duration).clamp(0.0, 1.0) * (n - 1) as f32;
        let (k, w) = ((at.floor() as usize).min(n - 2), at - at.floor().min((n - 2) as f32));
        let (a, b) = (self.track[k], self.track[k + 1]);
        [a[0] + (b[0] - a[0]) * w, a[1] + (b[1] - a[1]) * w]
    }

    pub fn end(&self) -> [f32; 2] {
        self.track.last().copied().unwrap_or([0.0; 2])
    }

    /// Metres a second it covers, on average.
    pub fn speed(&self) -> f32 {
        let [x, z] = self.end();
        if self.duration > 0.0 { x.hypot(z) / self.duration } else { 0.0 }
    }
}

/// The slots whose motion a path asks for: the gaits' loops and every transition.
pub const MOTION_SLOTS: [&str; 13] = [
    "WALK",
    "RUN",
    "STAND_TO_WALK",
    "WALK_TO_STAND",
    "WALK_TO_RUN",
    "RUN_TO_WALK",
    "RUN_TO_STAND",
    "TURN_LEFT_TO_WALK_45",
    "TURN_LEFT_TO_WALK_90",
    "TURN_LEFT_TO_WALK_180",
    "TURN_RIGHT_TO_WALK_45",
    "TURN_RIGHT_TO_WALK_90",
    "TURN_RIGHT_TO_WALK_180",
];

/// The starts that set off turning, besides [`MOTION_SLOTS`]' plain one.
const TURNS: [&str; 6] = [
    "TURN_LEFT_TO_WALK_45",
    "TURN_LEFT_TO_WALK_90",
    "TURN_LEFT_TO_WALK_180",
    "TURN_RIGHT_TO_WALK_45",
    "TURN_RIGHT_TO_WALK_90",
    "TURN_RIGHT_TO_WALK_180",
];

/// Where a unit on its path is at a time and the run it plays.
#[derive(Clone, Debug, PartialEq)]
pub struct PathRun {
    pub position: [f32; 2],
    pub facing: f32,
    /// Each man's facing from the unit's (a turning start: the formation turns as the men do).
    pub figure_turn: f32,
    pub speed: f32,
    /// The gait now (`WALK`, `RUN`, `CHARGE`, `STAND`).
    pub slot: &'static str,
    pub start: f64,
    pub clips: Vec<RunClip>,
}

/// A point of the path: when, how far along it (metres), where.
#[derive(Clone, Copy)]
struct Sample {
    t: f64,
    s: f32,
    p: [f32; 2],
}

/// The path sampled, with its arc length.
struct Line {
    samples: Vec<Sample>,
}

impl Line {
    fn new(path: &[PathKey]) -> Self {
        let times: Vec<f64> = path.iter().map(|k| k.t).collect();
        let points: Vec<[f32; 2]> = path.iter().map(|k| k.position).collect();
        let mut samples = vec![Sample { t: times[0], s: 0.0, p: points[0] }];
        for a in 0..path.len() - 1 {
            for k in 1..=crate::eval::SAMPLES {
                let u = k as f64 / crate::eval::SAMPLES as f64;
                let p = point(&points, &times, a, a + 1, u, path[a].interp);
                let last = samples[samples.len() - 1];
                let s = last.s + (p[0] - last.p[0]).hypot(p[1] - last.p[1]);
                samples.push(Sample { t: times[a] + (times[a + 1] - times[a]) * u, s, p });
            }
        }
        Self { samples }
    }

    /// The keyed arc length at a time.
    fn arc(&self, t: f64) -> f32 {
        let n = self.samples.len();
        let i = self.samples.partition_point(|x| x.t <= t);
        if i == 0 {
            return 0.0;
        }
        if i >= n {
            return self.samples[n - 1].s;
        }
        let (a, b) = (self.samples[i - 1], self.samples[i]);
        let w = if b.t > a.t { ((t - a.t) / (b.t - a.t)) as f32 } else { 1.0 };
        a.s + (b.s - a.s) * w
    }

    /// Where the path is `s` metres along it, and its direction there (a facing; None on a still stretch).
    fn at(&self, s: f32) -> ([f32; 2], Option<f32>) {
        let n = self.samples.len();
        let i = self.samples.partition_point(|x| x.s < s).clamp(1, n.max(2) - 1).min(n - 1);
        let (a, b) = (self.samples[i.saturating_sub(1)], self.samples[i]);
        let w = if b.s > a.s { ((s - a.s) / (b.s - a.s)).clamp(0.0, 1.0) } else { 1.0 };
        let p = [a.p[0] + (b.p[0] - a.p[0]) * w, a.p[1] + (b.p[1] - a.p[1]) * w];
        (p, self.direction(i))
    }

    /// The direction of the moving step at or before sample `i`, else after it.
    fn direction(&self, i: usize) -> Option<f32> {
        let dir = |k: usize| {
            let (a, b) = (self.samples[k - 1], self.samples[k]);
            let (dx, dz) = (b.p[0] - a.p[0], b.p[1] - a.p[1]);
            (dx * dx + dz * dz > 1e-8).then(|| dx.atan2(dz))
        };
        (1..=i.min(self.samples.len() - 1)).rev().find_map(dir).or_else(|| (i + 1..self.samples.len()).find_map(dir))
    }

    fn direction_at(&self, s: f32) -> Option<f32> {
        self.at(s).1
    }
}

/// A part of a go: a transition (its slot, motion, start time and arc, the facing it is played at) or a stretch of a gait between
/// them (the gait, `STAND` for a halt inside a go).
enum Part<'m> {
    Window { slot: &'static str, motion: &'m Motion, t0: f64, s0: f32, facing: f32 },
    Stretch { slot: &'static str, t0: f64, t1: f64, s0: f32, s1: f32 },
}

/// A stretch of movement between rests: its keys' range (`first` departs, `last` arrives) and each segment's gait.
struct Go {
    first: usize,
    last: usize,
}

fn rotate([x, z]: [f32; 2], facing: f32) -> [f32; 2] {
    let (sin, cos) = facing.sin_cos();
    [x * cos + z * sin, -x * sin + z * cos]
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

fn gait_name(g: Gait) -> &'static str {
    match g {
        Gait::Walk => "WALK",
        Gait::Run => "RUN",
        Gait::Charge => "CHARGE",
    }
}

/// The unit on its path at `t` with its transitions: None before its first move, without a path or without any transition's motion
/// (the plain path then).
pub fn path_run(
    path: &[PathKey],
    start_facing: f32,
    sp: Speeds,
    speeds: &SpeedTable,
    kind: &str,
    clip_end: f64,
    t: f64,
) -> Option<PathRun> {
    if path.len() < 2 {
        return None;
    }
    let motion = |slot: &str| speeds.motion(kind, slot);
    // Without the unit's stop and start, nothing to do: its men are not loaded yet.
    motion("WALK_TO_STAND")?;
    let line = Line::new(path);
    // Each segment's gait (STAND: still).
    let gaits: Vec<&'static str> = path
        .windows(2)
        .map(|w| {
            let len = line.arc(w[1].t) - line.arc(w[0].t);
            let dt = (w[1].t - w[0].t) as f32;
            let speed = if dt > 0.0 { len / dt } else { 0.0 };
            if speed < STANDING || w[0].interp == crate::scene::Interp::Step {
                "STAND"
            } else {
                w[0].gait.map_or_else(|| slot_for_speed(speed, sp), gait_name)
            }
        })
        .collect();
    let moving = |a: usize| gaits[a] != "STAND";
    let stop_of = |gait: &str| if gait == "WALK" { "WALK_TO_STAND" } else { "RUN_TO_STAND" };
    let length = |slot: &str| motion(slot).map_or(0.0, |m| m.duration as f64);

    // The goes, a short halt inside one (shorter than its stop and the next start) kept in it.
    let mut goes: Vec<Go> = vec![];
    let mut a = 0;
    while a < gaits.len() {
        if !moving(a) {
            a += 1;
            continue;
        }
        let first = a;
        while a < gaits.len() && moving(a) {
            a += 1;
        }
        let last = a; // the arrival key
        match goes.last_mut() {
            Some(g)
                if {
                    let before = gaits[g.last - 1];
                    (path[first].t - path[g.last].t) < length(stop_of(before)) + length("STAND_TO_WALK")
                } =>
            {
                g.last = last;
            }
            _ => goes.push(Go { first, last }),
        }
    }
    let k = goes.iter().rposition(|g| path[g.first].t <= t)?;
    let go = &goes[k];
    let (t0, t1) = (path[go.first].t, path[go.last].t);
    let run_end = goes.get(k + 1).map_or(clip_end.max(t1), |n| path[n.first].t);
    let (s_first, s_last) = (line.arc(t0), line.arc(t1));

    // Where it faced before setting off: where the last go ended facing, else its start.
    let before = if k == 0 { start_facing } else { line.direction_at(line.arc(path[goes[k - 1].last].t)).unwrap_or(start_facing) };
    let leaving = line.direction_at(s_first + 0.01).unwrap_or(before);
    let arriving = line.direction_at(s_last).unwrap_or(leaving);

    // The transitions wanted: (slot, time it starts, arc it starts at, facing it plays at).
    let mut windows: Vec<(&'static str, f64, f32, f32)> = vec![];
    let first_gait = gaits[go.first];
    if !path[go.first].no_transition {
        // Setting off turning: the clip whose turn is nearest the turn wanted (the plain start for none).
        let turn = wrap(leaving - before);
        let start = std::iter::once("STAND_TO_WALK")
            .chain(TURNS)
            .filter_map(|s| motion(s).map(|m| (s, (wrap(turn - m.turn)).abs())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(s, _)| s);
        if let Some(s) = start
            && let Some(m) = motion(s)
        {
            windows.push((s, t0, s_first, leaving - m.turn));
            if first_gait != "WALK" && motion("WALK_TO_RUN").is_some() {
                let after = t0 + m.duration as f64;
                windows.push(("WALK_TO_RUN", after, s_first + forward(m, leaving - m.turn, leaving), leaving));
            }
        }
    }
    for a in go.first + 1..go.last {
        if path[a].no_transition || gaits[a] == gaits[a - 1] {
            continue;
        }
        let slot = match (gaits[a - 1], gaits[a]) {
            ("WALK", "RUN" | "CHARGE") => "WALK_TO_RUN",
            ("RUN" | "CHARGE", "WALK") => "RUN_TO_WALK",
            _ => continue,
        };
        if motion(slot).is_some() {
            let s = line.arc(path[a].t);
            windows.push((slot, path[a].t, s, line.direction_at(s + 0.01).unwrap_or(arriving)));
        }
    }
    if !path[go.last].no_transition {
        let slot = stop_of(gaits[go.last - 1]);
        if let Some(m) = motion(slot) {
            let ahead = forward(m, arriving, arriving);
            windows.push((slot, t1 - m.duration as f64, s_last - ahead, arriving));
        }
    }
    // Only the transitions that fit, in order, none over another (the gait changes go first, then the start, then the stop).
    windows.sort_by(|a, b| a.1.total_cmp(&b.1));
    let fits = |w: &[(&'static str, f64, f32, f32)]| {
        w.iter().all(|x| x.1 >= t0 - 1e-6 && x.1 + length(x.0) <= t1 + 1e-6)
            && w.windows(2).all(|p| {
                let end_t = p[0].1 + length(p[0].0);
                let end_s = p[0].2 + motion(p[0].0).map_or(0.0, |m| forward(m, p[0].3, p[0].3));
                end_t <= p[1].1 + 1e-6 && end_s <= p[1].2 + 0.05
            })
    };
    while !windows.is_empty() && !fits(&windows) {
        let drop = windows
            .iter()
            .position(|w| w.0 == "WALK_TO_RUN" || w.0 == "RUN_TO_WALK")
            .or_else(|| windows.iter().position(|w| w.1 <= t0 + 1e-6))
            .unwrap_or(windows.len() - 1);
        windows.remove(drop);
    }

    // The go's parts: the transitions, and between them the gaits' stretches.
    let mut parts: Vec<Part> = vec![];
    let (mut at_t, mut at_s) = (t0, s_first);
    let gait_at = |time: f64| {
        let a = path.partition_point(|k| k.t <= time).saturating_sub(1).clamp(go.first, go.last - 1);
        gaits[a]
    };
    let stretches = |parts: &mut Vec<Part>, to_t: f64, to_s: f32, from_t: f64, from_s: f32| {
        // Split at the keys where the gait changes (without a transition), so each loop is one gait.
        let mut cuts: Vec<f64> = (go.first + 1..go.last).map(|a| path[a].t).filter(|&k| k > from_t + 1e-6 && k < to_t - 1e-6).collect();
        cuts.push(to_t);
        let (mut ta, mut sa) = (from_t, from_s);
        let (ka, kb) = (line.arc(from_t), line.arc(to_t));
        for tb in cuts {
            let kt = line.arc(tb);
            let sb = if kb - ka > 1e-3 { from_s + (to_s - from_s) * (kt - ka) / (kb - ka) } else { to_s };
            let slot = gait_at((ta + tb) * 0.5);
            if let Some(Part::Stretch { slot: last, t1, s1, .. }) = parts.last_mut()
                && *last == slot
            {
                (*t1, *s1) = (tb, sb);
            } else if tb > ta + 1e-6 {
                parts.push(Part::Stretch { slot, t0: ta, t1: tb, s0: sa, s1: sb });
            }
            (ta, sa) = (tb, sb);
        }
    };
    for &(slot, wt, ws, facing) in &windows {
        let Some(m) = motion(slot) else { continue };
        if wt > at_t + 1e-6 {
            stretches(&mut parts, wt, ws, at_t, at_s);
        }
        parts.push(Part::Window { slot, motion: m, t0: wt, s0: ws, facing });
        at_t = wt + m.duration as f64;
        at_s = ws + forward(m, facing, facing);
    }
    if t1 > at_t + 1e-6 {
        stretches(&mut parts, t1, s_last.max(at_s), at_t, at_s);
    }

    // The run's clips, and where the unit is at t.
    let mut clips: Vec<RunClip> = vec![];
    // Where, the unit's facing, each man's from it, speed, gait.
    let mut now: Option<([f32; 2], f32, f32, f32, &'static str)> = None;
    for part in &parts {
        match *part {
            Part::Window { slot, motion: m, t0: wt, s0, facing } => {
                clips.push(RunClip {
                    slot: slot.into(),
                    length: f64::from(m.duration),
                    place: None,
                    looped: false,
                    offset: 0.0,
                    rate: 1.0,
                    locked: true,
                });
                let end = wt + m.duration as f64;
                if now.is_none() && t < end {
                    let (from, _) = line.at(s0);
                    let into = (t - wt).max(0.0) as f32;
                    let d = rotate(m.at(into), facing);
                    // A stop is placed by where it ends (on its key), the others by where they start.
                    let origin = if slot.ends_with("_TO_STAND") {
                        let (key, _) = line.at(s_last);
                        let e = rotate(m.end(), facing);
                        [key[0] - e[0], key[1] - e[1]]
                    } else {
                        from
                    };
                    let v = rotate(m.at(into + 0.05), facing);
                    let speed = (v[0] - d[0]).hypot(v[1] - d[1]) / 0.05;
                    let gait = slot.rsplit("_TO_").next().map_or("WALK", |g| if g.starts_with("RUN") { "RUN" } else { "WALK" });
                    // The men turn as the clip turns them; the formation with them.
                    let facing_now = facing + m.turn * (into / m.duration.max(1e-3));
                    let gait = if slot.ends_with("_TO_STAND") { "STAND" } else { gait };
                    now = Some(([origin[0] + d[0], origin[1] + d[1]], facing_now, facing - facing_now, speed, gait));
                }
            }
            Part::Stretch { slot, t0: a, t1: b, s0, s1 } => {
                let speed = (s1 - s0) / (b - a).max(1e-6) as f32;
                let natural =
                    if slot == "STAND" { 0.0 } else { motion(if slot == "WALK" { "WALK" } else { "RUN" }).map_or(0.0, Motion::speed) };
                let rate = if natural > 0.1 { (speed / natural).clamp(0.3, 3.0) } else { 1.0 };
                clips.push(RunClip { slot: slot.into(), length: b - a, place: None, looped: true, offset: 0.0, rate, locked: false });
                if now.is_none() && t < b {
                    let (ka, kb, kt) = (line.arc(a), line.arc(b), line.arc(t));
                    let s =
                        if kb - ka > 1e-3 { s0 + (s1 - s0) * (kt - ka) / (kb - ka) } else { s0 + (s1 - s0) * ((t - a) / (b - a)) as f32 };
                    let (p, dir) = line.at(s);
                    now = Some((p, dir.unwrap_or(arriving), 0.0, if slot == "STAND" { 0.0 } else { speed }, slot));
                }
            }
        }
    }
    // Then standing where it arrived, to the next go.
    clips.push(RunClip {
        slot: "STAND".into(),
        length: (run_end - t1).max(0.1),
        place: None,
        looped: true,
        offset: 0.0,
        rate: 1.0,
        locked: false,
    });
    let (position, facing, figure_turn, speed, slot) = now.unwrap_or_else(|| (line.at(s_last).0, arriving, 0.0, 0.0, "STAND"));
    Some(PathRun { position, facing, figure_turn, speed, slot, start: t0, clips })
}

/// How far ahead along `along` a clip played at `facing` carries the man (metres, at least 0).
fn forward(m: &Motion, facing: f32, along: f32) -> f32 {
    let e = rotate(m.end(), facing);
    let (sin, cos) = along.sin_cos();
    (e[0] * sin + e[1] * cos).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Interp;

    /// A walk-to-stand of 1 s over 0.8 m slowing down, a start of 1 s over 0.6 m, a walk of 1.2 m/s.
    fn table() -> SpeedTable {
        let mut t = SpeedTable::new();
        let line = |d: f32, n: usize, f: &dyn Fn(f32) -> f32| (0..n).map(|i| [0.0, d * f(i as f32 / (n - 1) as f32)]).collect();
        let m = |duration: f32, track: Vec<[f32; 2]>| Motion { duration, track, turn: 0.0 };
        t.set_motion("u", "WALK_TO_STAND", m(1.0, line(0.8, 9, &|u| 1.0 - (1.0 - u) * (1.0 - u))));
        t.set_motion("u", "STAND_TO_WALK", m(1.0, line(0.6, 9, &|u| u * u)));
        t.set_motion("u", "WALK", m(1.0, line(1.2, 9, &|u| u)));
        t
    }

    fn key(t: f64, z: f32) -> PathKey {
        PathKey { t, position: [0.0, z], interp: Interp::Linear, gait: None, no_transition: false }
    }

    #[test]
    fn a_go_starts_walks_and_stops_on_its_key() {
        let path = [key(0.0, 0.0), key(10.0, 12.0)];
        let sp = Speeds::default();
        let run = |t| path_run(&path, 0.0, sp, &table(), "u", 20.0, t).expect("a run");
        let r = run(5.0);
        let slots: Vec<&str> = r.clips.iter().map(|c| c.slot.as_str()).collect();
        assert_eq!(slots, ["STAND_TO_WALK", "WALK", "WALK_TO_STAND", "STAND"]);
        assert!(r.clips[0].locked && r.clips[2].locked && !r.clips[1].locked);
        // Starting: where the start's root has got to; stopping: on the key at the end, and moving forward all the way.
        assert!((run(0.5).position[1] - 0.6 * 0.25).abs() < 1e-3, "{:?}", run(0.5).position);
        assert!((run(10.0).position[1] - 12.0).abs() < 1e-3);
        assert!((run(15.0).position[1] - 12.0).abs() < 1e-3, "it stays");
        let mut last = -1.0;
        for i in 0..=100 {
            let z = run(i as f64 * 0.1).position[1];
            assert!(z >= last - 1e-4, "it goes back at {} s: {z} after {last}", i as f64 * 0.1);
            last = z;
        }
        // The walk between them covers the rest at the loop's speed.
        let walk = &r.clips[1];
        assert!((walk.length - 8.0).abs() < 1e-6 && (walk.rate - (12.0 - 1.4) / 8.0 / 1.2).abs() < 1e-3, "{walk:?}");
    }

    #[test]
    fn a_key_can_leave_its_transition_out_and_a_short_halt_is_no_stop() {
        let mut path = vec![key(0.0, 0.0), key(5.0, 6.0)];
        path[1].no_transition = true;
        let r = path_run(&path, 0.0, Speeds::default(), &table(), "u", 10.0, 2.0).unwrap();
        assert_eq!(r.clips.iter().map(|c| c.slot.as_str()).collect::<Vec<_>>(), ["STAND_TO_WALK", "WALK", "STAND"]);
        // Halting 1 s (the stop and the start take 2): one go.
        let path = [key(0.0, 0.0), key(5.0, 6.0), key(6.0, 6.0), key(11.0, 12.0)];
        let r = path_run(&path, 0.0, Speeds::default(), &table(), "u", 20.0, 8.0).unwrap();
        assert_eq!(r.start, 0.0);
        assert_eq!(
            r.clips.iter().map(|c| c.slot.as_str()).collect::<Vec<_>>(),
            ["STAND_TO_WALK", "WALK", "STAND", "WALK", "WALK_TO_STAND", "STAND"]
        );
        // Halting 4 s: two goes, each with its stop and start.
        let path = [key(0.0, 0.0), key(5.0, 6.0), key(9.0, 6.0), key(14.0, 12.0)];
        let r = path_run(&path, 0.0, Speeds::default(), &table(), "u", 20.0, 10.0).unwrap();
        assert_eq!(r.start, 9.0);
    }

    #[test]
    fn without_motions_the_plain_path() {
        let path = [key(0.0, 0.0), key(10.0, 12.0)];
        assert!(path_run(&path, 0.0, Speeds::default(), &SpeedTable::new(), "u", 20.0, 5.0).is_none());
    }
}
