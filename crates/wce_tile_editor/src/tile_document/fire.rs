//! The burning sequence's preview: a building set on fire plays the engine's stages over time, as a battle burns it (docs/re/buildings.md,
//! "Burning, the sequence"). A view state of the tile, not an edit: the file keeps its `burn` and `burn_amount`.
//!
//! Per piece, as the engine's `BUILDING_DISPLAY::build_fire_render_data` (Linux; empire.retail.dll fn 0x10438340) gives a piece's char
//! (the fire shaders' burn amount, POSITION6.x), with t the time since the fire started and d the time since the piece was destroyed
//! (`BUILDING_PIECE_PROXY::m_destroyed_duration`: set when the piece reaches its last destruction level, `set_destruction_level`):
//! - Stage one, `BUILDING_FIRE_STAGE_ONE_DURATION` (18 s): the flames (`burning_entity` over the pieces' meshes and the pieces' `ip_fire`
//!   effects); the char rises from 0 to `BURN_SHADER_AMOUNT` (0.3).
//! - After it, a standing piece keeps 0.3 and its flames. A destroyed one: `BURN_SHADER_AMOUNT + (1 - BURN_SHADER_AMOUNT) * d /
//!   BUILDING_FIRE_STAGE_TWO_DURATION` (10 s), but never under `1 - BURN_SHADER_AMOUNT` (the game's own floor: 0.7, so the char jumps from
//!   0.3 to 0.7, holds until d = 5.7 s, then rises to 1), and 1 from d = 10 s.
//!
//! A piece is destroyed in the preview when it is shown at its last destruction level: from when the fire started if it was then, else
//! from when its level was set to it (the Inspector, `tile_edit`). ASSUMPTION: the collapse effects (`burning_entity_collapse`,
//! `entity_collapse`, `burning_entity_aftermath`) play from when the burning piece is destroyed, in place of the flames. The engine's
//! `burning_entity_pre_smoke` (for entities whose virtual says so) and `burning_entity_small` set (entity type 0xb) are not played: which
//! buildings take them is not known.

use std::collections::HashMap;

use wce_scene::render_scene::{EntityId, Payload, RenderScene};

use super::Tile;

/// The engine's tweakers (empire.retail.dll, their registrations at 0x10047e00..): seconds and burn amounts.
pub const STAGE_ONE_SECONDS: f64 = 18.0;
pub const STAGE_TWO_SECONDS: f64 = 10.0;
pub const BURN_SHADER_AMOUNT: f32 = 0.3;

/// What a fire stage plays over a burning piece's mesh (stage 1: the flames; 2: the collapse and the aftermath).
pub(crate) fn stage_effects(stage: u8) -> &'static [&'static str] {
    match stage {
        1 => &["burning_entity"],
        2 => &["burning_entity_collapse", "entity_collapse", "burning_entity_aftermath"],
        _ => &[],
    }
}

/// The burn amount and the stage of a standing piece `t` seconds into the fire (stage 1 throughout: it burns on at 0.3).
pub fn fire_at(t: f64) -> (f32, u8) {
    fire_at_piece(t, None)
}

/// The burn amount and the stage of a piece `t` seconds into the fire, destroyed `destroyed` seconds ago (`None`: standing). The stage is
/// 2 from the piece's destruction (its collapse effects).
pub fn fire_at_piece(t: f64, destroyed: Option<f64>) -> (f32, u8) {
    let stage = if destroyed.is_some() { 2 } else { 1 };
    if t < STAGE_ONE_SECONDS {
        return (BURN_SHADER_AMOUNT * (t.max(0.0) / STAGE_ONE_SECONDS) as f32, stage);
    }

    let amount = match destroyed {
        Some(d) if d > 0.0 && d < STAGE_TWO_SECONDS => {
            let v = BURN_SHADER_AMOUNT + (1.0 - BURN_SHADER_AMOUNT) * (d / STAGE_TWO_SECONDS) as f32;
            v.clamp(1.0 - BURN_SHADER_AMOUNT, 1.0)
        }
        Some(d) if d > 0.0 => 1.0,
        _ => BURN_SHADER_AMOUNT,
    };

    (amount, stage)
}

/// The buildings on fire in the preview: when each started (the editor's clock), when each of their pieces was destroyed, and what was
/// last shown of each piece.
#[derive(Default)]
pub(crate) struct FirePreview {
    started: HashMap<usize, f64>,
    now: f64,
    destroyed: HashMap<(usize, usize), f64>,
    shown: HashMap<(usize, usize), (f32, u8)>,
}

impl Tile {
    /// The elements were renumbered: what burns follows.
    pub(crate) fn fire_shifted(&mut self, map: &super::shift::ElementMap) {
        map.keys(&mut self.fire.started);
        fn pieces<V>(map: &super::shift::ElementMap, kept: &mut HashMap<(usize, usize), V>) {
            *kept = std::mem::take(kept).into_iter().filter_map(|((e, k), v)| Some(((map.map(e)?, k), v))).collect();
        }

        pieces(map, &mut self.fire.destroyed);
        pieces(map, &mut self.fire.shown);
    }

    /// Sets a building on fire in the preview (again from the start when it burns already), at the editor's time `now`.
    pub fn fire_start(&mut self, elem: usize, now: f64) {
        self.fire.started.insert(elem, now);
        self.fire.now = now;
        self.fire.destroyed.retain(|&(e, _), _| e != elem);
        for k in 0..self.fire_pieces(elem) {
            if self.piece_destroyed(elem, k) {
                self.fire.destroyed.insert((elem, k), now);
            }
        }
    }

    /// Ends a building's fire preview (all of them for `None`): the buildings look as their properties say again.
    pub fn fire_stop(&mut self, elem: Option<usize>) {
        let stopped: Vec<usize> = match elem {
            Some(e) => self.fire.started.remove(&e).map(|_| e).into_iter().collect(),
            None => self.fire.started.drain().map(|(e, _)| e).collect(),
        };

        for e in stopped {
            self.fire.shown.retain(|&(x, _), _| x != e);
            self.fire.destroyed.retain(|&(x, _), _| x != e);
            self.fire_refresh(e, true);
        }
    }

    /// The editor's time the preview last saw.
    pub fn fire_now(&self) -> f64 {
        self.fire.now
    }

    /// Seconds into a building's fire preview, `None` when it is not burning in the preview.
    pub fn fire_time(&self, elem: usize) -> Option<f64> {
        self.fire.started.get(&elem).map(|&s| self.fire.now - s)
    }

    /// The burn amount and stage the preview gives a building's piece now.
    pub fn fire_look(&self, elem: usize, piece: usize) -> Option<(f32, u8)> {
        let t = self.fire_time(elem)?;
        Some(fire_at_piece(t, self.fire.destroyed.get(&(elem, piece)).map(|&at| self.fire.now - at)))
    }

    /// How many pieces a building draws.
    fn fire_pieces(&self, elem: usize) -> usize {
        self.model_of(elem).filter(|m| m.ok).map_or(0, |m| m.pieces.len())
    }

    /// Whether a building's piece is shown destroyed: at its last destruction level (the engine sets a piece destroyed when it reaches it,
    /// `BUILDING_PIECE::set_destruction_level`); a piece of one level never is.
    fn piece_destroyed(&self, elem: usize, piece: usize) -> bool {
        let Some(m) = self.model_of(elem).filter(|m| m.ok) else { return false };
        let levels = i64::from(m.piece_levels.get(piece).copied().unwrap_or(m.levels));
        let p = self.piece_props_or_building(elem, piece);
        let level = if p.destruction_level < 0 { self.saved_destruction_level(elem, m.levels) } else { p.destruction_level };
        levels > 1 && level >= levels - 1
    }

    /// Per frame (the tool's update, with the editor's time): the burning buildings' char and stage; a piece is published again when its
    /// char moved, the effects when the stage changed.
    pub fn update_fire(&mut self, scene: &mut RenderScene, now: f64) {
        self.fire.now = now;
        if self.fire.started.is_empty() {
            return;
        }

        let elems: Vec<usize> = self.fire.started.keys().copied().collect();
        for e in elems {
            let (mut moved, mut stage_changed) = (false, false);
            for k in 0..self.fire_pieces(e) {
                // A piece destroyed now starts its second timer; one set back up loses it.
                match (self.piece_destroyed(e, k), self.fire.destroyed.contains_key(&(e, k))) {
                    (true, false) => _ = self.fire.destroyed.insert((e, k), now),
                    (false, true) => _ = self.fire.destroyed.remove(&(e, k)),
                    _ => {}
                }

                let Some(look) = self.fire_look(e, k) else { continue };
                // What was last published (not last seen: the char moves by less than the step every frame).
                let before = self.fire.shown.get(&(e, k)).copied();
                let changed = before.is_none_or(|b| b.1 != look.1);
                if before.is_none_or(|b| (b.0 - look.0).abs() > 0.002) || changed {
                    self.fire.shown.insert((e, k), look);
                    moved = true;
                    stage_changed |= changed;
                }
            }

            if stage_changed {
                self.fire_refresh(e, true);
            } else if moved {
                self.fire_char(scene, e);
            }
        }

        self.flush_pieces(scene);
    }

    /// A building's char moved: its pieces' instances follow, nothing else does (publishing them made the renderer build its draws and
    /// overlays again many times a second: the preview's stutter). A piece that is not drawn as burning yet goes the long way.
    fn fire_char(&mut self, scene: &mut RenderScene, elem: usize) {
        let first = self.first_entity.get(elem).copied().unwrap_or(0);
        for k in (0..self.entity_count.get(elem).copied().map_or(0, usize::from)).filter(|_| first != 0) {
            if self.collapse_target(elem, k).is_some() {
                continue;
            }

            let id = first + k as EntityId;
            let (p6, burning) = self.burn_of(elem, k, &self.piece_props_or_building(elem, k));
            match scene.find(id).map(|e| &e.payload) {
                Some(Payload::MeshInstance(mi)) if mi.burning == burning => scene.update_burn(id, p6),
                _ => self.piece_pending.push((elem, k)),
            }
        }
    }

    /// Publishes a building's pieces again (and its effects when `effects`).
    fn fire_refresh(&mut self, elem: usize, effects: bool) {
        let pieces = self.entity_count.get(elem).copied().map_or(0, usize::from);
        for k in 0..pieces {
            self.piece_pending.push((elem, k));
        }

        if effects {
            self.columns_element_changed(elem);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standing_piece_keeps_the_first_stages_char() {
        assert_eq!(fire_at(0.0), (0.0, 1));
        assert!((fire_at(9.0).0 - 0.15).abs() < 1e-6, "halfway through stage one");
        assert_eq!(fire_at(18.0), (0.3, 1));
        assert_eq!(fire_at(100.0), (0.3, 1));
    }

    #[test]
    fn a_destroyed_piece_chars_from_its_destruction_with_the_games_floor() {
        // Destroyed at 30 s into the fire: 0.3 up to then, then 0.7 (the floor) until 0.3 + 0.07 d reaches it, then up to 1 at 10 s.
        assert_eq!(fire_at_piece(30.0, Some(0.0)), (0.3, 2));
        assert_eq!(fire_at_piece(31.0, Some(1.0)), (0.7, 2));
        assert!((fire_at_piece(38.0, Some(8.0)).0 - 0.86).abs() < 1e-6);
        assert_eq!(fire_at_piece(40.0, Some(10.0)), (1.0, 2));
        // Destroyed when the fire started: stage one's char, then 1 at once (its second timer is past 10 s).
        assert!((fire_at_piece(9.0, Some(9.0)).0 - 0.15).abs() < 1e-6);
        assert_eq!(fire_at_piece(18.0, Some(18.0)), (1.0, 2));
    }
}
