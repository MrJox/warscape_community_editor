//! The matched-combat picker (user, 2026-11-28): a pair of the game's matched clips for a unit and its opponent at the playhead, both
//! sections made at once (as long as the attacker's clip), the opponent's placed in the unit's space as the pair was made. By default
//! only the pairs that carry on from where each man is (his last pair's end state, else ready for combat).
//!
//! On a row lane (user, 2026-12-09) the pair is the row's: row N of the unit against row N of its opponent, both sections in those
//! rows' lanes, laid on where those rows stand (each row's middle, [`crate::preview::Durations::row_offset`]).

use wce_cinematic::matched::{MatchedPair, Root, fit_pair, placed, state_after, turned};
use wce_cinematic::scene::*;
use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::icons;

use crate::scene_ui::{SceneUi, add_track, edit, for_track, scene_doc};

/// The states a pair may start from when a man has had none (on foot ready, a rider standing, either charging in).
const FRESH: [&str; 3] = ["combat_ready", "standing", "charging"];

/// Whether a pair's side starting in `start` carries on from a man's state (none: he has had no pair).
fn carries_on(state: Option<&str>, start: &str) -> bool {
    state.map_or(FRESH.contains(&start), |s| s == start)
}

#[derive(Default)]
pub struct MatchedUi {
    /// The picker is open for a unit's track at a time.
    pub open: Option<(u32, f64)>,
    /// The lane it was opened from: the unit's Animation lane (`actions`) or a row lane; the opponent's same lane plays the other side.
    pub lane: &'static str,
    opponent: Option<u32>,
    /// The unit defends (its opponent attacks).
    defends: bool,
    /// Every pair, not only those carrying on from the men's states.
    all: bool,
    filter: String,
}

/// A unit's state at `t`: the end state of its matched section ending there (or still playing); none before any.
fn state_at<'a>(pairs: &'a [MatchedPair], clip: &'a Clip, unit: u32, lane: &str, t: f64) -> Option<&'a str> {
    sections(clip, unit, lane).iter().rev().find(|a| a.t < t - 1e-6 && a.end() >= t - 0.05).and_then(|a| state_after(pairs, &a.slot))
}

/// The place of the matched section ending at `t` on a unit's track (a chain of pairs keeps its space), if any.
fn place_before(clip: &Clip, unit: u32, lane: &str, t: f64) -> Option<[f32; 3]> {
    sections(clip, unit, lane)
        .iter()
        .rev()
        .find(|a| a.t < t - 1e-6 && a.end() >= t - 0.05 && a.slot.starts_with(FILE_SLOT))
        .map(|a| a.place.unwrap_or([0.0; 3]))
}

/// A unit's sections of a lane, if it has a track (and the lane).
fn sections<'a>(clip: &'a Clip, unit: u32, lane: &str) -> &'a [ActionKey] {
    clip.tracks
        .iter()
        .find_map(|tr| match &tr.content {
            TrackContent::Unit { unit: u, .. } if *u == unit => tr.content.sections(lane).map(Vec::as_slice),
            _ => None,
        })
        .unwrap_or(&[])
}

/// A unit's place and facing moved to the middle of a lane's row (the unit's own for its Animation lane): `offset` metres along
/// its facing.
fn row_frame((position, facing): ([f32; 2], f32), offset: f32) -> ([f32; 2], f32) {
    ([position[0] + facing.sin() * offset, position[1] + facing.cos() * offset], facing)
}

/// A section's place as the preview plays it (its turn in radians).
fn place_of(a: &ActionKey) -> [f32; 3] {
    a.place.map_or([0.0; 3], |[x, z, turn]| [x, z, turn.to_radians()])
}

impl SceneUi {
    /// The time in a section's animation at `t` (its offset, rate and loop applied, held at its end).
    fn section_time(&self, unit: &SceneUnit, a: &ActionKey, t: f64) -> f32 {
        let rate = if a.rate > 0.0 { a.rate } else { 1.0 };
        let time = a.offset + (t.min(a.end()) - a.t).max(0.0) as f32 * rate;
        match self.anim_length(unit, &a.slot) {
            Some(d) if a.looped && d > 1e-3 => time.rem_euclid(d),
            Some(d) => time.min(d),
            None => time,
        }
    }

    /// Where a unit's man is just before `t`, in the unit's frame: the root of the section ending there (a matched clip's as it moved,
    /// a stance after one where that ended, another on its spot), else of his standing animation. None while his men load.
    fn man_before(&self, p: &Project, clip: &Clip, unit: u32, lane: &str, t: f64) -> Option<Root> {
        let su = p.unit(unit)?;
        let actions = sections(clip, unit, lane);
        let root = |slot: &str, time: f32| self.durations.lock().ok()?.root(su, slot, time);
        let Some(a) = actions.iter().rev().find(|a| a.t < t - 1e-6 && a.end() >= t - 0.05) else { return root("STAND", 0.0) };
        let time = self.section_time(su, a, t);
        if a.slot.starts_with(FILE_SLOT) {
            return Some(placed(place_of(a), root(&a.slot, time)?));
        }
        let [x, z, start] = root(&a.slot, 0.0)?;
        let heading = root(&a.slot, time)?[2];
        // A stance without a place after a matched clip stands where that ended (the preview lays it there).
        let before = actions.iter().rev().find(|b| b.t < a.t && b.slot.starts_with(FILE_SLOT) && b.end() >= a.t - 0.05);
        if a.place.is_none()
            && let Some(b) = before
        {
            let [bx, bz, bh] = placed(place_of(b), root(&b.slot, self.section_time(su, b, a.t))?);
            return Some([bx, bz, bh + heading - start]);
        }
        Some(placed(place_of(a), [x, z, heading]))
    }

    /// The game's matched pairs men on foot play.
    pub fn matched_pairs_for(&self, _unit: &SceneUnit) -> &[MatchedPair] {
        &self.lists.matched
    }

    /// The picker's window, while open.
    pub fn matched_window(&mut self, e: &mut Editor) {
        let Some((track, t)) = self.matched.open else { return };
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let Some(clip) = self.current_clip(&p).cloned() else { return };
        let Some(unit) = clip.tracks.iter().find(|tr| tr.id == track).and_then(|tr| match &tr.content {
            TrackContent::Unit { unit, .. } => Some(*unit),
            _ => None,
        }) else {
            self.matched.open = None;
            return;
        };
        let Some(me) = p.unit(unit).cloned() else { return };
        let lane = if self.matched.lane.is_empty() { "actions" } else { self.matched.lane };
        let row = list_row(lane);
        let mut open = true;
        gui::set_next_window_size(v2(620.0, 460.0), gui::COND_FIRST_USE_EVER);
        if gui::begin(&format!("{}  Matched combat###matchedcombat", icons::SWORDS), Some(&mut open), 0) {
            let others: Vec<&SceneUnit> = p.units.iter().filter(|u| u.id != unit).collect();
            if others.is_empty() {
                gui::text_disabled("Place another unit first: a matched combat is two men");
            } else {
                // The opponent: the one picked, else the nearest.
                let frame = wce_cinematic::eval::evaluate(&p, &clip, &self.speeds, t);
                let offset = |id: u32| row.and_then(|r| self.durations.lock().ok()?.row_offset(id, r)).unwrap_or(0.0);
                let at = |id: u32| frame.units.iter().find(|s| s.unit == id).map(|s| row_frame((s.position, s.facing), offset(id)));
                let mine = at(unit).unwrap_or((me.start, me.facing));
                if self.matched.opponent.is_none_or(|o| !others.iter().any(|u| u.id == o)) {
                    self.matched.opponent = others
                        .iter()
                        .min_by(|a, b| {
                            let d = |u: &SceneUnit| {
                                let q = at(u.id).map_or(u.start, |s| s.0);
                                (q[0] - mine.0[0]).hypot(q[1] - mine.0[1])
                            };
                            d(a).total_cmp(&d(b))
                        })
                        .map(|u| u.id);
                }
                let names: Vec<String> = others.iter().map(|u| u.name.clone()).collect();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                let mut k = others.iter().position(|u| Some(u.id) == self.matched.opponent).unwrap_or(0) as i32;
                let who = row.map_or_else(|| me.name.clone(), |r| format!("{} row {}", me.name, r + 1));
                gui::text(&format!("{who} at {t:.2} s, against"));
                gui::same_line();
                gui::set_next_item_width(200.0);
                if gui::combo("##opponent", &mut k, &refs) {
                    self.matched.opponent = Some(others[k as usize].id);
                }
                gui::same_line();
                gui::checkbox("It defends", &mut self.matched.defends);
                if gui::is_item_hovered() {
                    gui::set_tooltip("Off: it attacks (the pair's first clip); on: its opponent does");
                }
                let opp = self.matched.opponent.unwrap_or(others[0].id);
                let pairs = &self.lists.matched;
                let (atk, def) = if self.matched.defends { (opp, unit) } else { (unit, opp) };
                let (sa, sd) = (state_at(pairs, &clip, atk, lane, t), state_at(pairs, &clip, def, lane, t));
                // Who each unit's men are (riders, animals, men on foot): the pairs they can play. Unknown until loaded.
                let fighter = |id: u32| p.unit(id).and_then(|u| self.durations.lock().ok()?.fighter(u));
                let (fa, fd) = (fighter(atk), fighter(def));
                gui::checkbox("Every pair", &mut self.matched.all);
                if gui::is_item_hovered() {
                    gui::set_tooltip(&format!(
                        "Off: only pairs from where the men are now (attacker {}, defender {})",
                        sa.unwrap_or("fresh"),
                        sd.unwrap_or("fresh")
                    ));
                }
                gui::same_line();
                gui::set_next_item_width(-1.0);
                gui::input_text("##mcfilter", Some("search (sword, spear, kill, counter...)"), &mut self.matched.filter, 64, 0);
                let words: Vec<String> = self.matched.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
                let list: Vec<(usize, String)> = pairs
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| fa.is_none_or(|f| m.attacker.fighter() == f) && fd.is_none_or(|f| m.defender.fighter() == f))
                    .filter(|(_, m)| self.matched.all || (carries_on(sa, &m.attacker.start) && carries_on(sd, &m.defender.start)))
                    .map(|(i, m)| (i, m.label()))
                    .filter(|(_, l)| words.iter().all(|w| l.to_lowercase().contains(w)))
                    .collect();
                gui::text_disabled(&format!("{} pairs", list.len()));
                let mut picked = None;
                if gui::begin_child("##mcpairs", v2(0.0, 0.0), gui::CHILD_BORDERS, 0) {
                    for (i, label) in list.iter().take(600) {
                        if gui::selectable(&format!("{label}##mc{i}"), false, 0) {
                            picked = Some(*i);
                        }
                    }
                }
                gui::end_child();
                if let Some(i) = picked {
                    let pair = pairs[i].clone();
                    let opp_frame = at(opp).unwrap_or_else(|| {
                        let u = p.unit(opp);
                        (u.map_or([0.0; 2], |u| u.start), u.map_or(0.0, |u| u.facing))
                    });
                    self.make_matched(e, &clip, (unit, opp, lane), mine, opp_frame, &pair, t);
                    self.matched.open = None;
                }
            }
        }
        gui::end();
        if !open {
            self.matched.open = None;
        }
    }

    /// The places of a pair's two sections starting at `t` (x, z metres, a turn in degrees), each in its unit's frame: the pair's
    /// space laid on where both men are then (their clips start from there, so they don't jump; [`fit_pair`]). Before their men
    /// load: the unit's last pair's place. `me` and `them`: each unit and its place and facing at `t`; `slots`: their clips.
    fn pair_places(
        &self,
        p: &Project,
        clip: &Clip,
        me: (u32, ([f32; 2], f32)),
        them: (u32, ([f32; 2], f32)),
        slots: (&str, &str),
        lane: &str,
        t: f64,
    ) -> ([f32; 3], [f32; 3]) {
        let ((unit, mine), (opp, theirs)) = (me, them);
        // The unit's frame seen from the opponent's: where its origin is there, and how far it is turned.
        let [bx, bz] = turned(-theirs.1, [mine.0[0] - theirs.0[0], mine.0[1] - theirs.0[1]]);
        let turn = mine.1 - theirs.1;
        let root = |u: u32, slot: &str| self.durations.lock().ok()?.root(p.unit(u)?, slot, 0.0);
        let fitted = (|| {
            let (a0, b0) = (root(unit, slots.0)?, root(opp, slots.1)?);
            let a1 = self.man_before(p, clip, unit, lane, t)?;
            // The opponent's man in the unit's frame.
            let b1 = self.man_before(p, clip, opp, lane, t).map(|[x, z, h]| {
                let [x, z] = turned(-turn, [x - bx, z - bz]);
                [x, z, h - turn]
            });
            let [x, z, r] = fit_pair(a0, b0, a1, b1);
            Some([x, z, r.to_degrees()])
        })();
        let my_place = fitted.or_else(|| place_before(clip, unit, lane, t)).unwrap_or([0.0; 3]);
        // The same space seen from the opponent: the unit's frame (and its place in it) in the opponent's.
        let [px, pz] = turned(turn, [my_place[0], my_place[1]]);
        (my_place, [bx + px, bz + pz, turn.to_degrees() + my_place[2]])
    }

    /// The other unit's section of the matched pair a unit's section at `t` plays: its unit and track.
    fn pair_partner(&self, clip: &Clip, unit: u32, lane: &str, t: f64) -> Option<(u32, String, u32, String)> {
        let mine = sections(clip, unit, lane).iter().find(|a| (a.t - t).abs() < 1e-6)?.slot.clone();
        mine.strip_prefix(FILE_SLOT)?;
        let partners: Vec<String> = self
            .lists
            .matched
            .iter()
            .filter_map(|m| {
                if m.attacker.plays(&mine) {
                    Some(m.defender.slot())
                } else if m.defender.plays(&mine) {
                    Some(m.attacker.slot())
                } else {
                    None
                }
            })
            .collect();
        clip.tracks.iter().find_map(|tr| match &tr.content {
            TrackContent::Unit { unit: u, .. } if *u != unit => tr
                .content
                .sections(lane)?
                .iter()
                .find(|a| (a.t - t).abs() < 1e-6 && partners.contains(&a.slot))
                .map(|a| (*u, a.slot.clone(), tr.id, mine.clone())),
            _ => None,
        })
    }

    /// Whether a unit's section at `t` is one side of a matched pair the other side of which another unit plays then.
    pub fn is_paired(&self, clip: &Clip, unit: u32, lane: &str, t: f64) -> bool {
        self.pair_partner(clip, unit, lane, t).is_some()
    }

    /// Lays a matched pair (a unit's section at `t` and its opponent's) again on where both men are when it starts.
    pub fn refit_matched(&mut self, e: &mut Editor, clip: &Clip, unit: u32, lane: &'static str, t: f64) {
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let Some((opp, their_slot, their_track, my_slot)) = self.pair_partner(clip, unit, lane, t) else { return };
        let frame = wce_cinematic::eval::evaluate(&p, clip, &self.speeds, t);
        let offset = |id: u32| list_row(lane).and_then(|r| self.durations.lock().ok()?.row_offset(id, r)).unwrap_or(0.0);
        let at = |id: u32| frame.units.iter().find(|s| s.unit == id).map(|s| row_frame((s.position, s.facing), offset(id)));
        let (Some(mine), Some(theirs)) = (at(unit), at(opp)) else { return };
        let (my_place, their_place) = self.pair_places(&p, clip, (unit, mine), (opp, theirs), (&my_slot, &their_slot), lane, t);
        let cid = clip.id;
        let my_track = clip.tracks.iter().find(|tr| matches!(tr.content, TrackContent::Unit { unit: u, .. } if u == unit)).map(|tr| tr.id);
        edit(e, "fit matched combat", |p| {
            for (track, place) in my_track.map(|id| (id, my_place)).into_iter().chain([(their_track, their_place)]) {
                for_track(p, cid, track, |tr| {
                    if let Some(a) = tr.content.sections_mut(lane).and_then(|l| l.iter_mut().find(|a| (a.t - t).abs() < 1e-6)) {
                        a.place = (place != [0.0; 3]).then_some(place);
                    }
                });
            }
        });
        e.status("Cinematic: matched combat laid on where the men are", false);
    }

    /// Both sections of a pair at `t`: the unit's and its opponent's (its track made if it has none), each as long as the attacker's
    /// clip, placed in one space: the unit's (where its last pair was, else where it is), the opponent's moved into it.
    #[allow(clippy::too_many_arguments)]
    fn make_matched(
        &mut self,
        e: &mut Editor,
        clip: &Clip,
        (unit, opp, lane): (u32, u32, &'static str),
        mine: ([f32; 2], f32),
        theirs: ([f32; 2], f32),
        pair: &MatchedPair,
        t: f64,
    ) {
        let (my_clip, their_clip) = if self.matched.defends { (&pair.defender, &pair.attacker) } else { (&pair.attacker, &pair.defender) };
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let atk_unit = if self.matched.defends { opp } else { unit };
        let length = p.unit(atk_unit).and_then(|u| self.anim_length(u, &pair.attacker.slot())).map_or(1.5, f64::from).max(0.1);
        let (mine_slot, theirs_slot) = (my_clip.slot(), their_clip.slot());
        let (my_place, their_place) = self.pair_places(&p, clip, (unit, mine), (opp, theirs), (&mine_slot, &theirs_slot), lane, t);
        let cid = clip.id;
        let my_track = clip.tracks.iter().find(|tr| matches!(tr.content, TrackContent::Unit { unit: u, .. } if u == unit)).map(|tr| tr.id);
        let their_track =
            clip.tracks.iter().find(|tr| matches!(tr.content, TrackContent::Unit { unit: u, .. } if u == opp)).map(|tr| tr.id);
        edit(e, "matched combat", |p| {
            let section = |slot: &str, place: [f32; 3]| {
                let mut a = ActionKey::new(t, slot, length);
                a.place = (place != [0.0; 3]).then_some(place);
                a
            };
            for (track, u, slot, place) in [(my_track, unit, &mine_slot, my_place), (their_track, opp, &theirs_slot, their_place)] {
                let Some(id) = track.or_else(|| add_track(p, cid, "Unit", Some(u), "")) else { continue };
                for_track(p, cid, id, |tr| {
                    if let Some(actions) = tr.content.sections_mut(lane) {
                        actions.retain(|a| (a.t - t).abs() > 1e-6);
                        actions.push(section(slot, place));
                    }
                });
            }
        });
        if let Some(id) = my_track {
            self.select_key_at(e, id, lane, t);
        }
        e.status(&format!("Cinematic: matched combat {} ({length:.2} s)", pair.kind()), false);
    }
}
