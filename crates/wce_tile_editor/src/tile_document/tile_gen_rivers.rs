//! The tile generator's rivers on the open tile (docs/plans/tile_generator.md, Phase 8; `wce_tile::tile_gen::rivers`): the kit rivers
//! and their links handed to the stage, the kit river a rivers stage replaces taken off with what lies by it (its bridge, its reeds, its
//! hints) and kept in the record ([`Stashed`]) so that taking the generator off puts them back, and the generated rivers laid as rivers
//! the editor draws (their bed, their shore and their joins to the links made as any drawn river's).

use std::collections::BTreeMap;

use wce_foundation::math::Float3;
use wce_tile::tile_gen::claims::{OldRiver, RiverLink};
use wce_tile::tile_gen::record::Stashed;
use wce_tile::tile_gen::{GenRiver, StageOutput};

use super::{Create, Tile, TileDocument};

/// The kit's elements by a replaced river that go with it (its bridge, its reeds and stones, its hints and no-go areas, its decals).
const BY_RIVER: [&str; 7] = [
    "BUILDING_INSTANCE",
    "VEGETATION_INSTANCE",
    "AI_HINT_POLYGON_INSTANCE",
    "NOGO_REGION_POLYGON_INSTANCE",
    "ProjectedDecalInstance",
    "PARTICLE_EMITTER_INSTANCE",
    "VegetationExclusionPolygonInstance",
];

/// How far past a replaced river's water an element of [`BY_RIVER`] goes with it (metres).
const BY_RIVER_M: f64 = 15.0;

impl Tile {
    /// The tile's river links as the generator takes them (`river_link_points`: the end's place past the edge, the water in the height
    /// map's units, the link's width).
    pub(super) fn gen_river_links(&self) -> Vec<RiverLink> {
        self.river_link_points()
            .iter()
            .map(|l| RiverLink {
                at: [f64::from(l.snapped.x), f64::from(l.snapped.z)],
                inward: [f64::from(l.inward[0]), f64::from(l.inward[1])],
                water: l.connection.water,
                width: l.connection.width,
            })
            .collect()
    }

    /// The kit's rivers (not the generator's) as the generator takes them: their samples along them (x, z, half the width, the water
    /// in the height map's units).
    pub(super) fn kit_rivers(&self) -> Vec<(usize, OldRiver)> {
        let sc = self.tscene();
        let unit_scale = self.project.unit_scale;
        let mut out = self
            .river_ribbons_by_elem()
            .into_iter()
            .filter(|(e, _)| sc.get(*e, wce_tile::new_instances::GEN_STAGE).is_none())
            .map(|(e, (_, samples))| {
                let points = samples.iter().map(|s| [s.x, s.z, s.width * 0.5, s.y * unit_scale]).collect();
                (e, OldRiver { points })
            })
            .filter(|(_, r)| r.points.len() >= 2)
            .collect::<Vec<_>>();
        out.sort_by_key(|(e, _)| *e);
        out
    }

    /// The kit's elements of [`BY_RIVER`] by any of `rivers` (their place or a point of theirs within [`BY_RIVER_M`] of its water).
    fn by_rivers(&self, rivers: &[OldRiver]) -> Vec<usize> {
        let sc = self.tscene();
        let near = |p: [f64; 2]| rivers.iter().any(|r| r.inside(p) > -BY_RIVER_M);
        BY_RIVER
            .iter()
            .flat_map(|k| sc.find_all(k))
            .filter(|&e| sc.get(e, wce_tile::new_instances::GEN_STAGE).is_none())
            .filter(|&e| {
                let w = wce_tile::world_transform::world_transform(sc, e);
                let u = self.unit();
                let at = [w.position.x / u, w.position.z / u];
                near(at) || self.polygon_world_points(e).iter().any(|q| near([f64::from(q.x), f64::from(q.z)]))
            })
            .collect()
    }

    /// The layer an element is in (its nearest holder that is a layer), by name; empty for the scene graph.
    fn layer_name_of(&self, elem: usize) -> String {
        let sc = self.tscene();
        let els = sc.doc().elements();
        let mut p = els[elem].parent;
        while let Some(q) = p {
            if sc.is_layer(q) {
                return if sc.type_of(q) == "SCENE_GRAPH" { String::new() } else { sc.name(q) };
            }

            p = els[q].parent;
        }

        String::new()
    }
}

impl TileDocument {
    /// Takes the kit's rivers and what lies by them off the tile (one undo entry): what was taken, for the record.
    pub(super) fn stash_kit_rivers(&mut self) -> Vec<Stashed> {
        let t = self.tile();
        let rivers = t.kit_rivers();
        if rivers.is_empty() {
            return vec![];
        }

        let olds = rivers.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>();
        let mut elems = rivers.iter().map(|(e, _)| *e).chain(t.by_rivers(&olds)).collect::<Vec<_>>();
        elems.sort_unstable();
        elems.dedup();
        let sc = t.tscene();
        // The outermost alone (an element inside another taken goes with it).
        elems = elems.iter().copied().filter(|&e| !elems.iter().any(|&a| a != e && sc.is_descendant(e, a))).collect();
        let stash = elems
            .iter()
            .map(|&e| Stashed {
                parent: t.layer_name_of(e),
                text: String::from_utf8_lossy(&sc.element_text(e)).into_owned(),
                river: rivers.iter().find(|(r, _)| *r == e).map(|(_, r)| r.points.clone()).unwrap_or_default(),
            })
            .collect();
        self.remove_items(&elems);
        stash
    }

    /// Puts the kit's elements the generator took off back on the tile, each in the layer of its name (the scene graph without one),
    /// after what that layer holds (one undo entry). False when there is none to put back or the scene cannot be edited.
    pub(super) fn restore_stashed(&mut self, stash: &[Stashed]) -> bool {
        if stash.is_empty() {
            return false;
        }

        let Ok(mark) = self.begin() else { return false };
        let mut new = vec![];
        for st in stash {
            let sc = self.tile().tscene();
            let layer = sc
                .find_all("LayerInstance")
                .into_iter()
                .find(|&l| !st.parent.is_empty() && sc.name(l) == st.parent)
                .or_else(|| sc.scene_graph());
            let Some(layer) = layer else { continue };
            match self.tscene_mut().insert_element_text(layer, st.text.as_bytes()) {
                Ok(e) => new.push(e),
                Err(e) => wce_foundation::log::warn(format!("tile generator: a kit element could not be put back: {e}")),
            }
        }

        self.push_splice_structure("Put back the kit's river".to_owned(), mark, vec![], vec![]);
        !new.is_empty()
    }

    /// Lays the generated rivers in `layer` (each as a river the editor draws, snapped to its links, its water from link to link, its
    /// widths, its cliff bank, its ford and its shore set as the stage made them). How many it made.
    ///
    /// # Errors
    ///
    /// A river could not be made.
    pub(super) fn lay_gen_rivers(&mut self, outputs: &[StageOutput], layer: usize) -> Result<usize, String> {
        use super::shores::{REEDS_ATTR, SHORE_BIOME_ATTR, STONES_ATTR};
        let mut made = 0;
        for o in outputs {
            for (k, r) in o.output.rivers.iter().enumerate() {
                let t = self.tile();
                let points = r
                    .points
                    .iter()
                    .map(|q| Float3::new(q[0] as f32, t.terrain_height(q[0] as f32, q[1] as f32), q[1] as f32))
                    .collect::<Vec<_>>();
                let attrs = [
                    (wce_tile::new_instances::GEN_STAGE, o.id.clone()),
                    ("name", format!("River {}", k + 1)),
                    (SHORE_BIOME_ATTR, r.shore_biome.clone()),
                    (REEDS_ATTR, r.reeds.clone()),
                    (STONES_ATTR, r.stones.clone()),
                ]
                .into_iter()
                .map(|(a, v)| (a.to_owned(), v))
                .collect::<BTreeMap<_, _>>();
                let river = self.create_with("SplineRiverInstance", layer, &Create::Line(points), "", &attrs)?;
                self.shape_gen_river(river, r)?;
                made += 1;
            }
        }

        Ok(made)
    }

    /// A generated river made as the stage has it: its ends snapped to the links, its water the stage's at each point (its valley
    /// was cut for it: an end inside the tile, made at the ground, cut its bed under the valley's floor), its widths, its cliff bank
    /// and its ford.
    fn shape_gen_river(&mut self, river: usize, r: &GenRiver) -> Result<(), String> {
        self.snap_river_to_links(river)?;
        if let Some(profile) = self.river_profile(river) {
            // A point joined to a link keeps the link's water. The stage's water is the height map's units; the river's heights are
            // the link's water over the unit scale (as `river_links` puts an end on its link).
            let unit = self.tile().unit();
            let heights = profile
                .points
                .iter()
                .filter(|q| !q.locked)
                .filter_map(|q| r.water.get(q.index).map(|&w| (q.index, w / unit)))
                .collect::<Vec<_>>();
            let g = self.next_gesture();
            self.set_river_heights(river, &heights, "River water as generated", g)?;
        }

        let g = self.next_gesture();
        for (i, &w) in r.widths.iter().enumerate() {
            self.set_river_point_width(river, i, w, g);
        }

        if !r.cliffs.is_empty() {
            for side in [1.0, -1.0] {
                let points = r.cliffs.iter().filter(|(_, s)| *s == side).map(|(i, _)| *i).collect::<Vec<_>>();
                if !points.is_empty() {
                    self.set_river_cliff(river, &points, Some(super::river_cliffs::cliff_mark(side)));
                }
            }
        }

        if let Some((p, length)) = r.ford
            && let Some((along, _)) = self.river_along_at(river, p[0] as f32, p[1] as f32)
        {
            self.add_river_ford(river, along, length);
        }

        Ok(())
    }
}
