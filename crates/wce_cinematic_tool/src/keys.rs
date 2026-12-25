//! The Timeline's keys, by reference: a track, a list of it (a camera's Location, Rotation and Lens; a unit's Movement, Animation,
//! Men and Visible; one list for the other tracks) and an index. Reading their times and spans, moving, trimming and deleting them,
//! their interpolation and what a tooltip says of them.

use wce_cinematic::camera::Channel;
use wce_cinematic::scene::{CommandKind, Interp, Project, SECTION_LISTS, TrackContent, WEAPON_LISTS};

/// The row lanes' names, front row first.
const ROW_NAMES: [&str; wce_cinematic::scene::MAX_ROWS] =
    ["Row 1", "Row 2", "Row 3", "Row 4", "Row 5", "Row 6", "Row 7", "Row 8", "Row 9", "Row 10", "Row 11", "Row 12"];

/// A list of a unit's that holds sections ([`SECTION_LISTS`]).
pub fn is_sections(list: &str) -> bool {
    SECTION_LISTS.contains(&list)
}

/// A list of a unit's that holds weapon keys ([`WEAPON_LISTS`]).
pub fn is_weapons(list: &str) -> bool {
    WEAPON_LISTS.contains(&list)
}

/// A command group's lanes' names: its men's animations, their weapon.
fn command_names(kind: CommandKind) -> (&'static str, &'static str) {
    match kind {
        CommandKind::Officer => ("Officers", "Officers' weapon"),
        CommandKind::StandardBearer => ("Standard bearers", "Bearers' weapon"),
        CommandKind::Musician => ("Musicians", "Musicians' weapon"),
    }
}

/// Which key: the track, the list in it, the index.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyRef {
    pub track: u32,
    pub list: &'static str,
    pub index: usize,
}

/// A track's lists and their rows' names: several for a camera and a unit, one for the others.
pub fn lists(c: &TrackContent) -> Vec<(&'static str, &'static str)> {
    match c {
        TrackContent::Camera(_) => Channel::ALL.iter().map(|ch| (ch.list(), ch.name())).collect(),
        TrackContent::Unit { rows, command_lanes, .. } => {
            let mut v = vec![("path", "Movement"), ("actions", "Animation")];
            v.extend((0..rows.len().min(ROW_NAMES.len())).filter_map(|r| Some((wce_cinematic::scene::row_list(r)?, ROW_NAMES[r]))));
            for kind in CommandKind::ALL.into_iter().filter(|k| command_lanes.iter().any(|l| l.kind == *k)) {
                let (animations, weapon) = command_names(kind);
                v.extend([(kind.list(), animations), (kind.weapon_list(), weapon)]);
            }
            v.extend([("weapon", "Weapon"), ("men", "Men"), ("visible", "Visible"), ("mount", "Mounted"), ("mount_actions", "Mount's")]);
            v.extend([("blood", "Blood"), ("burn", "Burning")]);
            v
        }
        TrackContent::Cuts { .. } => vec![("cuts", "Cuts")],
        TrackContent::Sound { .. } => vec![("events", "Sounds")],
        TrackContent::Music { .. } => vec![("cues", "Cues")],
        TrackContent::Subtitles { .. } => vec![("lines", "Lines")],
        TrackContent::Vfx { .. } => vec![("instances", "Effects")],
        _ => vec![("keys", "Keys")],
    }
}

/// A list's key times, in order.
pub fn list_times(c: &TrackContent, list: &str) -> Vec<f64> {
    match (c, list) {
        (TrackContent::Camera(rig), l) => Channel::of_list(l).map(|ch| rig.channel_times(ch)).unwrap_or_default(),
        (TrackContent::Cuts { cuts }, _) => cuts.iter().map(|k| k.t).collect(),
        (TrackContent::Unit { path, .. }, "path") => path.iter().map(|k| k.t).collect(),
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => c.sections(l).map(|v| v.iter().map(|k| k.t).collect()).unwrap_or_default(),
        (c @ TrackContent::Unit { .. }, l) if is_weapons(l) => c.weapons(l).map(|v| v.iter().map(|k| k.t).collect()).unwrap_or_default(),
        (TrackContent::Unit { men, .. }, "men") => men.iter().map(|k| k.t).collect(),
        (TrackContent::Unit { visible, .. }, "visible") => visible.iter().map(|k| k.t).collect(),
        (TrackContent::Unit { mount, .. }, "mount") => mount.iter().map(|k| k.t).collect(),
        (TrackContent::Unit { blood: keys, .. }, "blood") | (TrackContent::Unit { burn: keys, .. }, "burn") => {
            keys.iter().map(|k| k.t).collect()
        }
        (TrackContent::Unit { .. }, _) => vec![],
        (TrackContent::Sound { events }, _) => events.iter().map(|k| k.t).collect(),
        (TrackContent::Music { cues }, _) => cues.iter().map(|k| k.t).collect(),
        (TrackContent::Subtitles { lines }, _) => lines.iter().map(|k| k.t).collect(),
        (TrackContent::Vfx { instances }, _) => instances.iter().map(|k| k.start).collect(),
        (TrackContent::Fade { keys } | TrackContent::Letterbox { keys }, _) => keys.iter().map(|k| k.t).collect(),
        (TrackContent::DepthOfField { keys }, _) => keys.iter().map(|k| k.t).collect(),
        (TrackContent::Weather { keys }, _) => keys.iter().map(|k| k.t).collect(),
    }
}

/// Every key of a track: (list, index, time).
pub fn key_times(c: &TrackContent) -> Vec<(&'static str, usize, f64)> {
    lists(c).into_iter().flat_map(|(l, _)| list_times(c, l).into_iter().enumerate().map(move |(i, t)| (l, i, t))).collect()
}

/// A key that lasts: (start, end) of an animation section, a subtitle line, an effect, a music cue (to its stop).
pub fn key_span(c: &TrackContent, list: &str, i: usize, clip_end: f64) -> Option<(f64, f64)> {
    match (c, list) {
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => c.sections(l)?.get(i).map(|a| (a.t, a.end())),
        (TrackContent::Subtitles { lines }, _) => lines.get(i).map(|l| (l.t, l.end)),
        (TrackContent::Vfx { instances }, _) => instances.get(i).map(|v| (v.start, v.end)),
        (TrackContent::Music { cues }, _) => cues.get(i).map(|m| (m.t, m.stop.unwrap_or(clip_end))),
        _ => None,
    }
}

/// Moves a key to `t` (one that lasts keeps its length).
pub fn set_key_time(c: &mut TrackContent, list: &str, i: usize, t: f64) {
    fn at<T>(v: &mut [T], i: usize, f: impl FnOnce(&mut T)) {
        if let Some(x) = v.get_mut(i) {
            f(x);
        }
    }
    match (c, list) {
        (TrackContent::Camera(rig), l) => match Channel::of_list(l) {
            Some(Channel::Location) => at(&mut rig.location, i, |k| k.t = t),
            Some(Channel::Rotation) => at(&mut rig.rotation, i, |k| k.t = t),
            Some(Channel::Lens) => at(&mut rig.lens, i, |k| k.t = t),
            Some(Channel::Dof) => at(&mut rig.dof, i, |k| k.t = t),
            None => {}
        },
        (TrackContent::Cuts { cuts }, _) => at(cuts, i, |k| k.t = t),
        (TrackContent::Unit { path, .. }, "path") => at(path, i, |k| k.t = t),
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => {
            if let Some(v) = c.sections_mut(l) {
                at(v, i, |k| k.t = t);
            }
        }
        (c @ TrackContent::Unit { .. }, l) if is_weapons(l) => {
            if let Some(v) = c.weapons_mut(l) {
                at(v, i, |k| k.t = t);
            }
        }
        (TrackContent::Unit { men, .. }, "men") => at(men, i, |k| k.t = t),
        (TrackContent::Unit { visible, .. }, "visible") => at(visible, i, |k| k.t = t),
        (TrackContent::Unit { mount, .. }, "mount") => at(mount, i, |k| k.t = t),
        (TrackContent::Unit { blood: keys, .. }, "blood") | (TrackContent::Unit { burn: keys, .. }, "burn") => at(keys, i, |k| k.t = t),
        (TrackContent::Unit { .. }, _) => {}
        (TrackContent::Sound { events }, _) => at(events, i, |k| k.t = t),
        (TrackContent::Music { cues }, _) => at(cues, i, |k| {
            k.stop = k.stop.map(|s| s - k.t + t);
            k.t = t;
        }),
        (TrackContent::Subtitles { lines }, _) => at(lines, i, |k| {
            k.end = k.end - k.t + t;
            k.t = t;
        }),
        (TrackContent::Vfx { instances }, _) => at(instances, i, |k| {
            k.end = k.end - k.start + t;
            k.start = t;
        }),
        (TrackContent::Fade { keys } | TrackContent::Letterbox { keys }, _) => at(keys, i, |k| k.t = t),
        (TrackContent::DepthOfField { keys }, _) => at(keys, i, |k| k.t = t),
        (TrackContent::Weather { keys }, _) => at(keys, i, |k| k.t = t),
    }
}

/// The end of a key that lasts moves to `end` (at least `least` after its start).
pub fn set_span_end(c: &mut TrackContent, list: &str, i: usize, end: f64, least: f64) {
    match (c, list) {
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => {
            if let Some(a) = c.sections_mut(l).and_then(|v| v.get_mut(i)) {
                a.length = (end - a.t).max(least);
            }
        }
        (TrackContent::Subtitles { lines }, _) => {
            if let Some(l) = lines.get_mut(i) {
                l.end = end.max(l.t + least);
            }
        }
        (TrackContent::Vfx { instances }, _) => {
            if let Some(v) = instances.get_mut(i) {
                v.end = end.max(v.start + least);
            }
        }
        (TrackContent::Music { cues }, _) => {
            if let Some(m) = cues.get_mut(i) {
                m.stop = Some(end.max(m.t + least));
            }
        }
        _ => {}
    }
}

/// The start of a key that lasts moves to `start`, its end staying (at least `least` long). An animation section is trimmed: what
/// it plays at its end stays, so the part cut off its front adds to its offset (none before the animation's own start).
pub fn set_span_start(c: &mut TrackContent, list: &str, i: usize, start: f64, least: f64) {
    match (c, list) {
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => {
            if let Some(a) = c.sections_mut(l).and_then(|v| v.get_mut(i)) {
                let end = a.end();
                let rate = if a.rate > 0.0 { f64::from(a.rate) } else { 1.0 };
                // Not before the animation's start (offset 0).
                let start = start.min(end - least).max(a.t - f64::from(a.offset) / rate);
                a.offset = (f64::from(a.offset) + (start - a.t) * rate).max(0.0) as f32;
                a.t = start;
                a.length = end - start;
            }
        }
        (TrackContent::Subtitles { lines }, _) => {
            if let Some(l) = lines.get_mut(i) {
                l.t = start.min(l.end - least);
            }
        }
        (TrackContent::Vfx { instances }, _) => {
            if let Some(v) = instances.get_mut(i) {
                v.start = start.min(v.end - least);
            }
        }
        (TrackContent::Music { cues }, _) => {
            if let Some(m) = cues.get_mut(i) {
                let stop = m.stop;
                m.t = stop.map_or(start, |s| start.min(s - least));
            }
        }
        _ => {}
    }
}

/// Deletes a key.
pub fn remove_key(c: &mut TrackContent, list: &str, i: usize) {
    fn rm<T>(v: &mut Vec<T>, i: usize) {
        if i < v.len() {
            v.remove(i);
        }
    }
    match (c, list) {
        (TrackContent::Camera(rig), l) => match Channel::of_list(l) {
            Some(Channel::Location) => rm(&mut rig.location, i),
            Some(Channel::Rotation) => rm(&mut rig.rotation, i),
            Some(Channel::Lens) => rm(&mut rig.lens, i),
            Some(Channel::Dof) => rm(&mut rig.dof, i),
            None => {}
        },
        (TrackContent::Cuts { cuts }, _) => rm(cuts, i),
        (TrackContent::Unit { path, .. }, "path") => rm(path, i),
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => {
            if let Some(v) = c.sections_mut(l) {
                rm(v, i);
            }
        }
        (c @ TrackContent::Unit { .. }, l) if is_weapons(l) => {
            if let Some(v) = c.weapons_mut(l) {
                rm(v, i);
            }
        }
        (TrackContent::Unit { men, .. }, "men") => rm(men, i),
        (TrackContent::Unit { visible, .. }, "visible") => rm(visible, i),
        (TrackContent::Unit { mount, .. }, "mount") => rm(mount, i),
        (TrackContent::Unit { blood: keys, .. }, "blood") | (TrackContent::Unit { burn: keys, .. }, "burn") => rm(keys, i),
        (TrackContent::Unit { .. }, _) => {}
        (TrackContent::Sound { events }, _) => rm(events, i),
        (TrackContent::Music { cues }, _) => rm(cues, i),
        (TrackContent::Subtitles { lines }, _) => rm(lines, i),
        (TrackContent::Vfx { instances }, _) => rm(instances, i),
        (TrackContent::Fade { keys } | TrackContent::Letterbox { keys }, _) => rm(keys, i),
        (TrackContent::DepthOfField { keys }, _) => rm(keys, i),
        (TrackContent::Weather { keys }, _) => rm(keys, i),
    }
}

/// How a key goes on to the next, for the keys that have it.
pub fn key_interp(c: &TrackContent, list: &str, i: usize) -> Option<Interp> {
    match (c, list) {
        (TrackContent::Camera(rig), l) => match Channel::of_list(l)? {
            Channel::Location => rig.location.get(i).map(|k| k.interp),
            Channel::Rotation => rig.rotation.get(i).map(|k| k.interp),
            Channel::Lens => rig.lens.get(i).map(|k| k.interp),
            Channel::Dof => rig.dof.get(i).map(|k| k.interp),
        },
        (TrackContent::Unit { path, .. }, "path") => path.get(i).map(|k| k.interp),
        (TrackContent::Unit { blood: keys, .. }, "blood") | (TrackContent::Unit { burn: keys, .. }, "burn") => {
            keys.get(i).map(|k| k.interp)
        }
        (TrackContent::Fade { keys } | TrackContent::Letterbox { keys }, _) => keys.get(i).map(|k| k.interp),
        (TrackContent::DepthOfField { keys }, _) => keys.get(i).map(|k| k.interp),
        (TrackContent::Weather { keys }, _) => keys.get(i).map(|k| k.interp),
        _ => None,
    }
}

pub fn set_key_interp(c: &mut TrackContent, list: &str, i: usize, m: Interp) {
    match (c, list) {
        (TrackContent::Camera(rig), l) => match Channel::of_list(l) {
            Some(Channel::Location) => rig.location.get_mut(i).into_iter().for_each(|k| k.interp = m),
            Some(Channel::Rotation) => rig.rotation.get_mut(i).into_iter().for_each(|k| k.interp = m),
            Some(Channel::Lens) => rig.lens.get_mut(i).into_iter().for_each(|k| k.interp = m),
            Some(Channel::Dof) => rig.dof.get_mut(i).into_iter().for_each(|k| k.interp = m),
            None => {}
        },
        (TrackContent::Unit { path, .. }, "path") => path.get_mut(i).into_iter().for_each(|k| k.interp = m),
        (TrackContent::Unit { blood: keys, .. }, "blood") | (TrackContent::Unit { burn: keys, .. }, "burn") => {
            keys.get_mut(i).into_iter().for_each(|k| k.interp = m);
        }
        (TrackContent::Fade { keys } | TrackContent::Letterbox { keys }, _) => keys.get_mut(i).into_iter().for_each(|k| k.interp = m),
        (TrackContent::DepthOfField { keys }, _) => keys.get_mut(i).into_iter().for_each(|k| k.interp = m),
        (TrackContent::Weather { keys }, _) => keys.get_mut(i).into_iter().for_each(|k| k.interp = m),
        _ => {}
    }
}

pub fn interp_name(m: Interp) -> &'static str {
    match m {
        Interp::Step => "hold",
        Interp::Linear => "linear",
        Interp::Smooth => "smooth",
    }
}

/// An animation's name as the Timeline shows it: a slot as it is, a file by its name alone.
pub fn slot_label(slot: &str) -> String {
    match slot.strip_prefix(wce_cinematic::scene::FILE_SLOT) {
        Some(file) => file.rsplit('/').next().unwrap_or(file).trim_end_matches(".anim").to_owned(),
        None => slot.to_owned(),
    }
}

/// What a key holds, in a line (its tooltip): its value, without the time.
pub fn describe(p: &Project, c: &TrackContent, list: &str, i: usize, lang: &str) -> String {
    let v3 = |v: [f32; 3]| format!("{:.1}, {:.1}, {:.1}", v[0], v[1], v[2]);
    match (c, list) {
        (TrackContent::Camera(rig), l) => match Channel::of_list(l) {
            Some(Channel::Location) => rig.location.get(i).map_or_else(String::new, |k| format!("Location {}", v3(k.value))),
            Some(Channel::Rotation) => {
                rig.rotation.get(i).map_or_else(String::new, |k| format!("Rotation: yaw {:.1}, pitch {:.1}", k.value[0], k.value[1]))
            }
            Some(Channel::Lens) => rig
                .lens
                .get(i)
                .map_or_else(String::new, |k| format!("Lens {:.0} mm ({:.1} degrees)", crate::inspect::focal_length(k.value), k.value)),
            Some(Channel::Dof) => rig.dof.get(i).map_or_else(String::new, |k| {
                format!("Depth of field: focus {:.1} m, sharp over {:.1} m, blur {:.2}", k.focus_distance, k.focal_length, k.blur_size)
            }),
            None => String::new(),
        },
        (TrackContent::Cuts { cuts }, _) => cuts.get(i).map_or_else(String::new, |k| {
            let name = p.clips.iter().flat_map(|c| &c.tracks).find(|t| t.id == k.camera).map_or("?", |t| t.name.as_str());
            format!("Cut to {name}")
        }),
        (TrackContent::Unit { path, .. }, "path") => path.get(i).map_or_else(String::new, |k| {
            let gait = k.gait.map_or("gait from speed".to_owned(), |g| format!("{g:?}").to_lowercase());
            let abrupt = if k.no_transition { ", no transition" } else { "" };
            format!("Move to {:.1}, {:.1} ({gait}{abrupt})", k.position[0], k.position[1])
        }),
        (c @ TrackContent::Unit { .. }, l) if is_sections(l) => c.sections(l).and_then(|v| v.get(i)).map_or_else(String::new, |a| {
            let mut s = format!("{}: {:.2} s", slot_label(&a.slot), a.length);
            if a.looped {
                s += ", looped";
            }
            if a.offset > 0.0 {
                s += &format!(", from {:.2} s in", a.offset);
            }
            if (a.rate - 1.0).abs() > 1e-3 {
                s += &format!(", x{:.2}", a.rate);
            }
            s
        }),
        (TrackContent::Unit { men, .. }, "men") => men.get(i).map_or_else(String::new, |k| format!("{} men", k.men)),
        (c @ TrackContent::Unit { .. }, l) if is_weapons(l) => c.weapons(l).and_then(|v| v.get(i)).map_or_else(String::new, |k| {
            if !k.weapon.is_empty() {
                format!("Weapon: {}", k.weapon)
            } else if l == "weapon" {
                "Weapon: the unit's default".into()
            } else {
                "Weapon: their default".into()
            }
        }),
        (TrackContent::Unit { visible, .. }, "visible") => {
            visible.get(i).map_or_else(String::new, |k| if k.visible { "Shown".into() } else { "Hidden".into() })
        }
        (TrackContent::Unit { mount, .. }, "mount") => {
            mount.get(i).map_or_else(String::new, |k| if k.mounted { "Mounts".into() } else { "Dismounts".into() })
        }
        (TrackContent::Unit { blood, .. }, "blood") => {
            blood.get(i).map_or_else(String::new, |k| format!("Bloodied {:.0} %", k.value * 100.0))
        }
        (TrackContent::Unit { burn, .. }, "burn") => burn.get(i).map_or_else(String::new, |k| format!("Burnt {:.0} %", k.value * 100.0)),
        (TrackContent::Sound { events }, _) => events
            .get(i)
            .map_or_else(String::new, |k| if k.event.is_empty() { "Sound: none picked".into() } else { format!("Sound {}", k.event) }),
        (TrackContent::Music { cues }, _) => cues.get(i).map_or_else(String::new, |k| format!("Music: {}", k.moods.join(", "))),
        (TrackContent::Subtitles { lines }, _) => {
            lines.get(i).map_or_else(String::new, |k| format!("\"{}\"", p.text(&k.text, lang).unwrap_or_default()))
        }
        (TrackContent::Vfx { instances }, _) => instances
            .get(i)
            .map_or_else(String::new, |k| if k.vfx.is_empty() { "Effect: none picked".into() } else { format!("Effect {}", k.vfx) }),
        (TrackContent::Fade { keys }, _) => keys.get(i).map_or_else(String::new, |k| format!("Fade {:.0} % black", k.value * 100.0)),
        (TrackContent::Letterbox { keys }, _) => keys.get(i).map_or_else(String::new, |k| format!("Bars {:.0} %", k.value * 100.0)),
        (TrackContent::DepthOfField { keys }, _) => keys
            .get(i)
            .map_or_else(String::new, |k| format!("Focus {:.0} m, {:.0} mm, blur {:.1}", k.focus_distance, k.focal_length, k.blur_size)),
        (TrackContent::Weather { keys }, _) => keys
            .get(i)
            .map_or_else(String::new, |k| format!("Weather {}", k.environment.rsplit(['\\', '/']).next().unwrap_or(&k.environment))),
        _ => String::new(),
    }
}

/// The index of the key of a list at `t` (within a millisecond), preferring `near` when several are.
pub fn index_at(c: &TrackContent, list: &str, t: f64, near: usize) -> Option<usize> {
    let times = list_times(c, list);
    let mut hits: Vec<usize> = (0..times.len()).filter(|&i| (times[i] - t).abs() < 1e-3).collect();
    hits.sort_by_key(|&i| i.abs_diff(near));
    hits.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_cinematic::scene::ActionKey;

    fn unit(actions: Vec<ActionKey>) -> TrackContent {
        TrackContent::unit(1, vec![], actions)
    }

    #[test]
    fn a_section_trimmed_at_its_front_keeps_its_end_and_plays_on_from_later() {
        let mut c = unit(vec![ActionKey::new(2.0, "ATTACK_1", 3.0)]);
        set_span_start(&mut c, "actions", 0, 2.5, 0.1);
        let TrackContent::Unit { actions, .. } = &c else { unreachable!() };
        assert_eq!((actions[0].t, actions[0].length, actions[0].offset), (2.5, 2.5, 0.5));
        // Not before the animation's own start.
        set_span_start(&mut c, "actions", 0, 0.0, 0.1);
        let TrackContent::Unit { actions, .. } = &c else { unreachable!() };
        assert_eq!((actions[0].t, actions[0].offset), (2.0, 0.0));
        set_span_end(&mut c, "actions", 0, 2.01, 0.1);
        let TrackContent::Unit { actions, .. } = &c else { unreachable!() };
        assert!((actions[0].length - 0.1).abs() < 1e-9);
    }

    #[test]
    fn a_command_groups_lanes_are_keyed_as_the_units() {
        let mut c = unit(vec![]);
        assert!(!lists(&c).iter().any(|l| l.0 == "officers"), "only once split out");
        // A lane not split out isn't made by a key.
        assert!(c.sections_mut("officers").is_none() && c.weapons_mut("officers_weapon").is_none());
        let TrackContent::Unit { command_lanes, .. } = &mut c else { unreachable!() };
        command_lanes.push(wce_cinematic::scene::CommandLane::new(CommandKind::Officer));
        assert!(lists(&c).contains(&("officers", "Officers")) && lists(&c).contains(&("officers_weapon", "Officers' weapon")));
        c.sections_mut("officers").unwrap().push(ActionKey::new(1.0, "TAUNT", 2.0));
        c.weapons_mut("officers_weapon").unwrap().push(wce_cinematic::scene::WeaponKey { t: 0.5, weapon: String::new() });
        set_key_time(&mut c, "officers", 0, 1.5);
        set_key_time(&mut c, "officers_weapon", 0, 0.7);
        assert_eq!((list_times(&c, "officers"), list_times(&c, "officers_weapon")), (vec![1.5], vec![0.7]));
        assert_eq!(c.times(), [0.7, 1.5]);
        assert_eq!(key_span(&c, "officers", 0, 9.0), Some((1.5, 3.5)));
        remove_key(&mut c, "officers_weapon", 0);
        remove_key(&mut c, "officers", 0);
        assert!(c.times().is_empty());
    }

    #[test]
    fn a_camera_has_four_lists() {
        let c = TrackContent::Camera(wce_cinematic::camera::CameraRig::default());
        assert_eq!(lists(&c).iter().map(|l| l.0).collect::<Vec<_>>(), ["location", "rotation", "lens", "dof"]);
    }
}
