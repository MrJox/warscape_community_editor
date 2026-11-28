//! The matched-combat picker (user, 2026-11-28): a pair of the game's matched clips for a unit and its opponent at the playhead, both
//! sections made at once (as long as the attacker's clip), the opponent's placed in the unit's space as the pair was made. By default
//! only the pairs that carry on from where each man is (his last pair's end state, else ready for combat).

use wce_cinematic::matched::{MatchedPair, state_after};
use wce_cinematic::scene::*;
use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::icons;

use crate::scene_ui::{SceneUi, add_track, edit, for_track, scene_doc};

/// Where a man is before any pair.
const READY: &str = "combat_ready";

#[derive(Default)]
pub struct MatchedUi {
    /// The picker is open for a unit's track at a time.
    pub open: Option<(u32, f64)>,
    opponent: Option<u32>,
    /// The unit defends (its opponent attacks).
    defends: bool,
    /// Every pair, not only those carrying on from the men's states.
    all: bool,
    filter: String,
}

/// A unit's state at `t`: the end state of its matched section ending there (or still playing), else ready.
fn state_at<'a>(pairs: &'a [MatchedPair], clip: &'a Clip, unit: u32, t: f64) -> &'a str {
    clip.tracks
        .iter()
        .find_map(|tr| match &tr.content {
            TrackContent::Unit { unit: u, actions, .. } if *u == unit => {
                actions.iter().rev().find(|a| a.t < t - 1e-6 && a.end() >= t - 0.05).and_then(|a| state_after(pairs, &a.slot))
            }
            _ => None,
        })
        .unwrap_or(READY)
}

/// The place of the matched section ending at `t` on a unit's track (a chain of pairs keeps its space), if any.
fn place_before(clip: &Clip, unit: u32, t: f64) -> Option<[f32; 3]> {
    clip.tracks.iter().find_map(|tr| match &tr.content {
        TrackContent::Unit { unit: u, actions, .. } if *u == unit => actions
            .iter()
            .rev()
            .find(|a| a.t < t - 1e-6 && a.end() >= t - 0.05 && a.slot.starts_with(FILE_SLOT))
            .map(|a| a.place.unwrap_or([0.0; 3])),
        _ => None,
    })
}

impl SceneUi {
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
        let mut open = true;
        gui::set_next_window_size(v2(620.0, 460.0), gui::COND_FIRST_USE_EVER);
        if gui::begin(&format!("{}  Matched combat###matchedcombat", icons::SWORDS), Some(&mut open), 0) {
            let others: Vec<&SceneUnit> = p.units.iter().filter(|u| u.id != unit).collect();
            if others.is_empty() {
                gui::text_disabled("Place another unit first: a matched combat is two men");
            } else {
                // The opponent: the one picked, else the nearest.
                let frame = wce_cinematic::eval::evaluate(&p, &clip, &self.speeds, t);
                let at = |id: u32| frame.units.iter().find(|s| s.unit == id).map(|s| (s.position, s.facing));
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
                gui::text(&format!("{} at {t:.2} s, against", me.name));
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
                let (sa, sd) = (state_at(pairs, &clip, atk, t).to_owned(), state_at(pairs, &clip, def, t).to_owned());
                gui::checkbox("Every pair", &mut self.matched.all);
                if gui::is_item_hovered() {
                    gui::set_tooltip(&format!("Off: only pairs from where the men are now (attacker {sa}, defender {sd})"));
                }
                gui::same_line();
                gui::set_next_item_width(-1.0);
                gui::input_text("##mcfilter", Some("search (sword, spear, kill, counter...)"), &mut self.matched.filter, 64, 0);
                let words: Vec<String> = self.matched.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
                let list: Vec<(usize, String)> = pairs
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| self.matched.all || (m.attacker.start == sa && m.defender.start == sd))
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
                    self.make_matched(e, &clip, unit, opp, mine, opp_frame, &pair, t);
                    self.matched.open = None;
                }
            }
        }
        gui::end();
        if !open {
            self.matched.open = None;
        }
    }

    /// Both sections of a pair at `t`: the unit's and its opponent's (its track made if it has none), each as long as the attacker's
    /// clip, placed in one space: the unit's (where its last pair was, else where it is), the opponent's moved into it.
    #[allow(clippy::too_many_arguments)]
    fn make_matched(
        &mut self,
        e: &mut Editor,
        clip: &Clip,
        unit: u32,
        opp: u32,
        mine: ([f32; 2], f32),
        theirs: ([f32; 2], f32),
        pair: &MatchedPair,
        t: f64,
    ) {
        let (my_clip, their_clip) =
            if self.matched.defends { (&pair.defender.file, &pair.attacker.file) } else { (&pair.attacker.file, &pair.defender.file) };
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let atk_unit = if self.matched.defends { opp } else { unit };
        let length = p
            .unit(atk_unit)
            .and_then(|u| self.anim_length(u, &format!("{FILE_SLOT}{}", pair.attacker.file)))
            .map_or(1.5, f64::from)
            .max(0.1);
        // The pair's space: the unit's own, kept from its last pair.
        let my_place = place_before(clip, unit, t).unwrap_or([0.0; 3]);
        // The same space seen from the opponent: the unit's frame (and its place in it) in the opponent's.
        let (dx, dz) = (mine.0[0] - theirs.0[0], mine.0[1] - theirs.0[1]);
        let (s, c) = (-theirs.1).sin_cos();
        let (bx, bz) = (dx * c + dz * s, -dx * s + dz * c);
        let turn = mine.1 - theirs.1;
        let (ts, tc) = turn.sin_cos();
        let (px, pz) = (my_place[0] * tc + my_place[1] * ts, -my_place[0] * ts + my_place[1] * tc);
        let their_place = [bx + px, bz + pz, turn.to_degrees() + my_place[2]];
        let cid = clip.id;
        let (mine_slot, theirs_slot) = (format!("{FILE_SLOT}{my_clip}"), format!("{FILE_SLOT}{their_clip}"));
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
                    if let TrackContent::Unit { actions, .. } = &mut tr.content {
                        actions.retain(|a| (a.t - t).abs() > 1e-6);
                        actions.push(section(slot, place));
                    }
                });
            }
        });
        if let Some(id) = my_track {
            self.select_key_at(e, id, "actions", t);
        }
        e.status(&format!("Cinematic: matched combat {} ({length:.2} s)", pair.kind()), false);
    }
}
