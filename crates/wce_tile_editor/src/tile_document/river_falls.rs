//! A river's waterfalls (docs/plans/shore_biomes.md, step 8): a point's drop (`wce_tile::river_files::FALLS_ATTR`, metres), the river's
//! water coming to the point at its height (the lip) and leaving it that much lower (the foot) towards its lower end. The ribbon and the
//! game's file step there (`view.rs`, `wce_tile::river_files`); the bed digs a plunge pool under the foot (`river_beds.rs`); the shore lays
//! the lip's rocks, the curtain's effects across the water and the splashes in the pool (`shores.rs`, `wce_tile::shores::falls_pieces`).

use wce_tile::river_bed::{BedSettings, Pool};
pub use wce_tile::river_files::FALLS_ATTR;

use super::commands::{ABSENT, TedPointAttrsCommand};
use super::{Tile, TileDocument};

/// How much deeper than its bed a falls' pool is dug, as a share of its drop (metres; at most [`POOL_DEEPER_MOST_M`]).
const POOL_DEEPER: f64 = 0.5;
const POOL_DEEPER_MOST_M: f64 = 4.0;

/// A river's waterfall as its ribbon has it: where (x, z), the way downstream there, the water's width, the lip's and the foot's water
/// (metres), and how far along the ribbon (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Falls {
    pub at: [f64; 2],
    pub dir: [f64; 2],
    pub width: f64,
    pub lip: f64,
    pub foot: f64,
}

impl Falls {
    /// Its drop (metres).
    #[must_use]
    pub fn drop(&self) -> f64 {
        self.lip - self.foot
    }

    /// Its pool: a bowl some way downstream of the foot, as wide as the water or the drop, dug past the bed's depth (the game's units).
    #[must_use]
    pub fn pool(&self, unit: f64) -> Pool {
        let radius = (self.width * 0.6).max(self.drop() * 0.8).max(3.0);
        let deeper = (self.drop() * POOL_DEEPER).min(POOL_DEEPER_MOST_M) * unit;
        let bottom = self.foot * unit - BedSettings::default_depth(self.width) - deeper;
        let at = [self.at[0] + self.dir[0] * radius * 0.5, self.at[1] + self.dir[1] * radius * 0.5];
        Pool { at, radius, bottom }
    }
}

impl Tile {
    /// A river point's drop (metres; 0: none).
    #[must_use]
    pub fn river_point_falls(&self, river: usize, point: usize) -> f64 {
        let sc = self.tscene();
        sc.polygon_points(river).get(point).map_or(0.0, |&p| wce_tile::river_files::point_falls(sc, p))
    }

    /// A river's waterfalls, from its ribbon ([`falls_in`]).
    #[must_use]
    pub fn river_falls(&self, river: usize) -> Vec<Falls> {
        self.river_ribbons_by_elem().remove(&river).map_or_else(Vec::new, |(_, samples)| falls_in(&samples))
    }
}

/// The waterfalls of a river's ribbon: each place where it has two samples at one place, the water dropping between them.
pub(super) fn falls_in(samples: &[super::view::RiverSample]) -> Vec<Falls> {
    if samples.len() < 2 {
        return vec![];
    }

    let forward = wce_tile::river_files::falls_downstream_forward(samples[0].y, samples[samples.len() - 1].y);
    let mut out = vec![];
    for i in 0..samples.len() - 1 {
        let (a, b) = (&samples[i], &samples[i + 1]);
        if (b.x - a.x).hypot(b.z - a.z) > 1e-6 || (a.y - b.y).abs() < 1e-6 {
            continue;
        }

        // The way along the ribbon there (from the sample before to the one after), downstream.
        let (p, n) = (&samples[i.saturating_sub(1)], &samples[(i + 2).min(samples.len() - 1)]);
        let (dx, dz) = (n.x - p.x, n.z - p.z);
        let len = dx.hypot(dz).max(1e-9);
        let s = if forward { 1.0 } else { -1.0 };
        out.push(Falls { at: [a.x, a.z], dir: [dx / len * s, dz / len * s], width: a.width, lip: a.y.max(b.y), foot: a.y.min(b.y) });
    }

    out
}

impl TileDocument {
    /// Sets river points' drop (metres; none or 0: no falls). Its terrain patch turned on (its pool, its bed's step), as a cliff bank
    /// does. One undo entry.
    pub fn set_river_falls(&mut self, river: usize, points: &[usize], drop: Option<f64>) -> bool {
        use wce_editor_core::document::Document;
        let sc = self.tile().tscene();
        if sc.type_of(river) != "SplineRiverInstance" {
            return false;
        }

        let new = drop.filter(|d| d.is_finite() && *d > 0.0).map_or_else(|| ABSENT.to_owned(), wce_tile::ted_scene::format_number);
        let pts = sc.polygon_points(river);
        let mut steps = vec![];
        for &i in points {
            let Some(&p) = pts.get(i) else { return false };
            let old = sc.get(p, FALLS_ATTR).unwrap_or_else(|| ABSENT.to_owned());
            if old != new {
                steps.push((i, FALLS_ATTR.to_owned(), old, new.clone()));
            }
        }

        if steps.is_empty() {
            return true;
        }

        let name = if new == ABSENT { "No waterfall" } else { "Waterfall" };
        self.end_stroke();
        let before = self.history().position();
        let g = self.next_gesture();
        self.history.push(Box::new(TedPointAttrsCommand { name: name.to_owned(), elem: river, steps, gesture: g }));
        if new != ABSENT {
            self.patch_for(river);
        }

        let n = self.history().position() - before;
        if n > 1 {
            self.join_last(n, name);
        }

        true
    }
}
