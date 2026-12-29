//! A battle map's battle catchment areas (BCAs): the generated ones and the protected (docs/plans/terrain_battle_finish.md, "Protected
//! BCAs: the design"), and the generator's work done to them as one step of the history.

use std::collections::HashSet;

use wce_editor_core::inspector::Inspector;
use wce_terrain::MapModel;
use wce_terrain::bca::plan::{Fate, Made, Plan, text_hash};
use wce_terrain::bca::{is_generated, procedural};
use wce_terrain::terry::EntityKind;

use crate::MapDocument;

/// The generated BCAs' ids and texts as the file or the generator had them: one that is in neither was edited by hand.
#[derive(Default)]
pub struct Seen(HashSet<(u64, u64)>);

impl Seen {
    pub(crate) fn of(model: Option<&MapModel>) -> Self {
        let p = model.and_then(|m| m.project.as_ref()).map(|p| p.get());
        Self(p.map(|p| procedural(p).into_iter().map(|id| (id, text_hash(p, id))).collect()).unwrap_or_default())
    }
}

impl MapDocument {
    /// Whether an entity is a battle map's BCA.
    pub fn is_battle_area(&self, id: u64) -> bool {
        !self.terry_frame.y_from_lf && self.project().is_some_and(|p| p.entity(id).is_some_and(|e| matches!(p.kind(e), EntityKind::Bca(_))))
    }

    /// Whether an entity is a BCA the generator leaves as it is.
    pub fn is_protected_area(&self, id: u64) -> bool {
        self.is_battle_area(id) && self.project().is_some_and(|p| p.entity(id).is_some_and(|e| !is_generated(p, e)))
    }

    /// Protects BCAs from the generator, or gives them to it: one step on the history. How many it changed.
    ///
    /// # Errors
    ///
    /// None of them is a BCA, or the scene can't be edited.
    pub fn protect_areas(&mut self, ids: &[u64], on: bool) -> Result<usize, String> {
        let ids: Vec<u64> = ids.iter().copied().filter(|&id| self.is_battle_area(id)).collect();
        if ids.is_empty() {
            return Err("no battle catchment area is selected".to_owned());
        }

        let ids: Vec<u64> = ids.into_iter().filter(|&id| self.is_protected_area(id) != on).collect();
        if !ids.is_empty() {
            let name = if on { "protect battle catchment areas" } else { "unprotect battle catchment areas" };
            self.edit_scene(name, |p| p.set_generated(&ids, !on).map_err(|e| e.to_string()))?;
        }

        Ok(ids.len())
    }

    /// The generated BCAs a plan would change or take away that were edited by hand since the map was opened.
    pub fn areas_by_hand(&self, plan: &Plan) -> Vec<u64> {
        let Some(p) = self.project() else { return vec![] };
        let rows = [Fate::Changed, Fate::Gone].into_iter().flat_map(|f| plan.of(f));
        rows.filter_map(|r| r.id).filter(|&id| !self.areas.0.contains(&(id, text_hash(p, id)))).collect()
    }

    /// Does what a plan of this scene says: one step on the history, or none when it changes nothing.
    ///
    /// # Errors
    ///
    /// The map has no scene, or its text can't be edited.
    pub fn generate_areas(&mut self, plan: &Plan, made: &Made) -> Result<(), String> {
        if !plan.changes() {
            return Ok(());
        }

        let (placed, frame) = (self.placed.clone(), self.terry_frame);
        let height = |x: f64, z: f64| {
            let (cx, cy) = frame.cell_of(x, z, placed.width, placed.height);
            placed.lf_metres(cx, cy)
        };
        let before = self.project().map_or(0, wce_terrain::terry::TerryProject::next_id);
        self.edit_scene("generate battle catchment areas", |p| plan.apply(p, made, &height).map_err(|e| e.to_string()))?;
        if let Some(p) = self.project() {
            let new: Vec<(u64, u64)> = procedural(p).into_iter().filter(|&id| id >= before).map(|id| (id, text_hash(p, id))).collect();
            self.areas.0.extend(new);
        }

        Ok(())
    }

    /// The Inspector's *protected* switch of some BCAs: what it was set to.
    pub(crate) fn inspect_protected(&self, ids: &[u64], ins: &mut dyn Inspector) -> Option<bool> {
        let n = ids.iter().filter(|&&id| self.is_protected_area(id)).count();
        let mut on = n == ids.len();
        let label = if n == 0 || on { "protected".to_owned() } else { format!("protected ({n} of {})", ids.len()) };
        let set = ins.edit_bool("protected", &label, &mut on);
        ins.tooltip("Generate leaves a protected battle catchment area as it is, and makes no other of its type on its tile. One that isn't is the generator's: the next Generate may change it or take it away.");
        set.then_some(on)
    }
}
