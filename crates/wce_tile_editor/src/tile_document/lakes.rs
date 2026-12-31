//! Lakes (docs/plans/rivers.md, step 5): a lake is the kit's: one `water_plane` model (`SIMPLE_MESH_INSTANCE`), freeform at the water's
//! height and scaled over it, the ground dug under it (docs/re/water.md; the kit's 22 `lakes` tiles: one plane each, unturned, water at
//! -4 .. -15 in the game's units). Drawn as an outline: the plane covers the outline's rectangle, its water just under the outline's lowest
//! ground (so that it does not stand over its shore), the outline kept on it (`wce_lake_outline`). A basin (`wce_lake_basin`, a depth) is
//! dug in the outline by the lake's own height layer (`river_beds.rs`, as a river's bed).

use wce_foundation::math::Float3;

use super::river_links::RIVER_ID_ATTR;
use super::{TileDocument, item_of};

/// The kit's lake model.
pub const WATER_PLANE_KEY: &str = "RigidModels/campaign/settlements/resources/water_plane.rigid_model_v2";

/// The model's bounds in x and z (its units; measured in the editor on `lakes/10x10`): not centred on its origin.
pub const WATER_PLANE_X: [f64; 2] = [-0.414_495_4, 0.908_746_8];
pub const WATER_PLANE_Z: [f64; 2] = [-0.631_774_3, 1.485_413_2];

/// A lake's outline (`x,z;x,z;...`, the editor's metres) and its basin's depth under the water (the editor's metres; missing or 0: none).
pub const OUTLINE_ATTR: &str = "wce_lake_outline";
pub const BASIN_ATTR: &str = "wce_lake_basin";

/// A lake shapes its ground (`1`: the height patch of its layer, its basin dug and its shore raised to keep the water in; `0`: the
/// ground as it is; missing: as its basin's depth says, the lakes made before it).
pub const GROUND_ATTR: &str = "wce_lake_ground";

/// A lake's cliff banks (docs/plans/shore_biomes.md, step 6): `none` (missing), `steep` (where its banks are: [`STEEP_RISE_M`]) or `all`
/// (all round). With its height patch only (the ground is raised behind them).
pub const CLIFFS_ATTR: &str = "wce_lake_cliffs";
pub const LAKE_CLIFF_MODES: [&str; 4] = ["none", "steep", "all", "painted"];

/// A lake's painted cliff banks (`painted`, the cliff brush: `TileDocument::lake_cliff_stroke`): places on its shore (`x,z;x,z;...`,
/// world metres), one every [`STEEP_STEP_M`] or so; its outline is a cliff within [`MARK_REACH_M`] of one. Places, not lengths along it:
/// they stay where they are when its outline is edited.
pub const MARKS_ATTR: &str = "wce_lake_cliff_marks";
const MARK_REACH_M: f64 = 2.5;

/// A steep bank: the ground [`STEEP_BEHIND_M`] out from the outline at least [`STEEP_RISE_M`] over the water (metres; the kit's lakes'
/// shores are gentle, 0.04 .. 0.13 a metre, docs/re/water.md: none of theirs is), looked at every [`STEEP_STEP_M`] along it; steep
/// stretches less than [`STEEP_GAP_M`] apart are one, shorter than [`STEEP_LEAST_M`] (a cliff piece) none.
pub const STEEP_BEHIND_M: f64 = 12.0;
pub const STEEP_RISE_M: f64 = 3.0;
const STEEP_STEP_M: f64 = 2.0;
const STEEP_GAP_M: f64 = 10.0;
const STEEP_LEAST_M: f64 = 18.0;

/// What a new lake's height patch is: its basin's depth (metres) and how far past its outline its shore is raised (metres).
pub const DEFAULT_BASIN_M: f64 = 2.0;
pub const LAKE_SHORE_M: f64 = 12.0;

/// Whether a lake shapes its ground ([`GROUND_ATTR`]).
pub fn shapes_ground(ground: Option<&str>, basin: f64) -> bool {
    match ground.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => basin > 0.0,
    }
}

/// How far under the outline's lowest ground a lake's water is put (metres), and how far past the outline its plane reaches.
pub const LAKE_FREEBOARD_M: f32 = 0.25;
pub(super) const PLANE_MARGIN_M: f64 = 8.0;

/// A lake's outline read.
pub fn lake_outline(text: &str) -> Vec<[f64; 2]> {
    text.split(';')
        .filter_map(|p| {
            let (x, z) = p.split_once(',')?;
            Some([x.trim().parse().ok()?, z.trim().parse().ok()?])
        })
        .collect()
}

/// A closed outline rounded off (two passes of Chaikin's corner cutting: each edge's quarter and three-quarter points): an area brush's
/// outline follows its grid in steps, which a lake's shore would show.
pub fn smooth_outline(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut pts = points.to_vec();
    for _ in 0..2 {
        let n = pts.len();
        if n < 3 {
            break;
        }

        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            out.push((a.0 * 0.75 + b.0 * 0.25, a.1 * 0.75 + b.1 * 0.25));
            out.push((a.0 * 0.25 + b.0 * 0.75, a.1 * 0.25 + b.1 * 0.75));
        }

        pts = out;
    }

    pts
}

/// Whether a point is inside a polygon (even-odd).
pub fn inside(poly: &[[f64; 2]], x: f64, z: f64) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a[1] > z) != (b[1] > z) && x < (b[0] - a[0]) * (z - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
    }

    c
}

/// The plane over an outline's rectangle (with a margin) at a water height: where its origin goes (world metres) and its scale in x and
/// z (scene units), its lowest corner on the rectangle's (the model is not centred on its origin).
fn plane_for(outline: &[Float3], level: f32, u: f64) -> (Float3, f64, f64) {
    let xs = outline.iter().map(|p| f64::from(p.x));
    let zs = outline.iter().map(|p| f64::from(p.z));
    let (x0, x1) = (xs.clone().fold(f64::INFINITY, f64::min) - PLANE_MARGIN_M, xs.fold(f64::NEG_INFINITY, f64::max) + PLANE_MARGIN_M);
    let (z0, z1) = (zs.clone().fold(f64::INFINITY, f64::min) - PLANE_MARGIN_M, zs.fold(f64::NEG_INFINITY, f64::max) + PLANE_MARGIN_M);
    let sx = (x1 - x0) * u / (WATER_PLANE_X[1] - WATER_PLANE_X[0]);
    let sz = (z1 - z0) * u / (WATER_PLANE_Z[1] - WATER_PLANE_Z[0]);
    let origin = Float3::new((x0 - WATER_PLANE_X[0] * sx / u) as f32, level, (z0 - WATER_PLANE_Z[0] * sz / u) as f32);
    (origin, sx, sz)
}

fn scale_text(sx: f64, sz: f64) -> String {
    use wce_tile::ted_scene::format_number;
    format!("vector({},1,{})", format_number(sx), format_number(sz))
}

fn outline_text(outline: &[Float3]) -> String {
    use wce_tile::ted_scene::format_number;
    outline.iter().map(|p| format!("{},{}", format_number(f64::from(p.x)), format_number(f64::from(p.z)))).collect::<Vec<_>>().join(";")
}

impl super::Tile {
    /// A lake's cliff banks' mode ([`CLIFFS_ATTR`]).
    #[must_use]
    pub fn lake_cliffs_mode(&self, e: usize) -> &'static str {
        let v = self.tscene().get(e, CLIFFS_ATTR).unwrap_or_default();
        LAKE_CLIFF_MODES.iter().copied().find(|m| *m == v.trim()).unwrap_or("none")
    }

    /// A lake's cliff banks along its outline's walk (`wce_tile::river_bed::lake_walk`): none without its height patch; all round; or
    /// its steep banks, as the ground under its own layer has them (its cliffs' raised ground does not make more of them).
    #[must_use]
    pub fn lake_cliffs_on(&self, e: usize) -> Vec<wce_tile::river_bed::LakeCliff> {
        use wce_tile::river_bed::{LakeCliff, lake_walk, walk_length};
        let sc = self.tscene();
        let basin = sc.get(e, BASIN_ATTR).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        if !shapes_ground(sc.get(e, GROUND_ATTR).as_deref(), basin) {
            return vec![];
        }

        let mode = self.lake_cliffs_mode(e);
        match mode {
            "all" => return vec![LakeCliff::WHOLE],
            "steep" | "painted" => {}
            _ => return vec![],
        }

        let Some(text) = sc.get(e, OUTLINE_ATTR) else { return vec![] };
        let walk = lake_walk(&lake_outline(&text));
        let length = walk_length(&walk);
        if length <= 0.0 {
            return vec![];
        }

        let looks = walk_looks(&walk, length);
        if mode == "painted" {
            let marks = lake_marks(sc.get(e, MARKS_ATTR).as_deref().unwrap_or_default());
            let near = |p: [f64; 2]| marks.iter().any(|m| (m[0] - p[0]).hypot(m[1] - p[1]) <= MARK_REACH_M);
            let painted = looks.iter().map(|&(p, _)| near(p)).collect::<Vec<_>>();
            return steep_stretches(&painted, length);
        }

        // Steep or not every few metres along the walk (out of it: its left).
        let water = f64::from(self.world_position(e).y);
        let ground = self.ground_under_river_layer(sc.get(e, super::river_links::RIVER_ID_ATTR).and_then(|v| v.trim().parse().ok()));
        let steep = looks
            .iter()
            .map(|&(p, out)| ground(p[0] + out[0] * STEEP_BEHIND_M, p[1] + out[1] * STEEP_BEHIND_M) - water >= STEEP_RISE_M)
            .collect::<Vec<_>>();
        steep_stretches(&steep, length)
    }

    /// A lake's cliff banks as places along its outline (world metres, every [`STEEP_STEP_M`]): where they stand now (painted or not), for
    /// the overlay and the brush's first stroke.
    #[must_use]
    pub fn lake_cliff_places(&self, e: usize) -> Vec<[f64; 2]> {
        use wce_tile::river_bed::{lake_walk, walk_length};
        let cliffs = self.lake_cliffs_on(e);
        let Some(text) = self.tscene().get(e, OUTLINE_ATTR) else { return vec![] };
        let walk = lake_walk(&lake_outline(&text));
        let length = walk_length(&walk);
        let n = (length / STEEP_STEP_M).ceil().max(1.0) as usize;
        walk_looks(&walk, length)
            .into_iter()
            .enumerate()
            .filter(|&(k, _)| cliffs.iter().any(|c| c.holds(length * k as f64 / n as f64, length, 0.0)))
            .map(|(_, (p, _))| p)
            .collect()
    }

    /// The ground (metres) under a river's or a lake's own height layer (by its id), else the terrain as it is.
    fn ground_under_river_layer(&self, id: Option<u32>) -> Box<dyn Fn(f64, f64) -> f64 + '_> {
        let p = &self.project;
        let stack = p.layers.as_ref().and_then(|l| l.height.as_ref());
        let layer = stack.zip(id).and_then(|(s, id)| {
            s.layers.iter().find(|l| super::river_beds::parse_owner(&l.owner).is_some_and(|o| o.id == id)).map(|l| l.id)
        });
        match (stack, p.height.as_ref()) {
            (Some(s), Some(hf)) => {
                let (mx, mz, border, unit) = (p.mpp_x(), p.mpp_z(), p.border_m(), self.unit());
                let (w, h) = (hf.width(), hf.height());
                Box::new(move |x: f64, z: f64| {
                    let px = (((x + border) / mx).round().max(0.0) as u32).min(w.saturating_sub(1));
                    let py = (((z + border) / mz).round().max(0.0) as u32).min(h.saturating_sub(1));
                    let mut v = [0.0f32];
                    s.below(layer.unwrap_or(u64::MAX), px, py, &mut v);
                    f64::from(v[0]) / unit
                })
            }
            _ => Box::new(move |x: f64, z: f64| f64::from(self.terrain_height(x as f32, z as f32))),
        }
    }

    /// Whether an element is a lake: a water plane with an outline.
    pub fn is_lake(&self, e: usize) -> bool {
        let sc = self.tscene();
        sc.type_of(e) == "SIMPLE_MESH_INSTANCE" && sc.get(e, OUTLINE_ATTR).is_some()
    }

    /// A paintable area's outline (world metres, x and z): a lake's, else the polygon's points.
    pub fn area_outline(&self, e: usize) -> Vec<(f32, f32)> {
        if self.is_lake(e) {
            return lake_outline(&self.tscene().get(e, OUTLINE_ATTR).unwrap_or_default())
                .into_iter()
                .map(|p| (p[0] as f32, p[1] as f32))
                .collect();
        }

        self.polygon_world_points(e).into_iter().map(|p| (p.x, p.z)).collect()
    }
}

impl TileDocument {
    /// The water height a lake drawn on an outline gets: just under the lowest ground along it (the editor's metres).
    pub fn lake_level(&self, outline: &[Float3]) -> Option<f32> {
        let t = self.tile();
        let n = outline.len();
        if n < 3 {
            return None;
        }

        let mut low = f32::INFINITY;
        for i in 0..n {
            let (a, b) = (outline[i], outline[(i + 1) % n]);
            let steps = ((b.x - a.x).hypot(b.z - a.z) / 2.0).ceil().max(1.0) as usize;
            for k in 0..steps {
                let f = k as f32 / steps as f32;
                low = low.min(t.terrain_height(a.x + (b.x - a.x) * f, a.z + (b.z - a.z) * f));
            }
        }

        Some(low - LAKE_FREEBOARD_M)
    }

    /// A lake on a drawn outline (3 points or more) in `into`: a freeform water plane over the outline's rectangle at `level` (the editor's
    /// metres; none: [`Self::lake_level`]), the outline kept on it, an id for its basin's layer. One undo entry; returns the plane.
    ///
    /// # Errors
    ///
    /// Fewer than 3 points, a game whose water plane is not known ([`super::Tile::lays_pieces`]), or the scene could not be edited.
    pub fn create_lake(&mut self, into: usize, outline: &[Float3], level: Option<f32>) -> Result<usize, String> {
        use wce_tile::new_instances::element_text;
        use wce_tile::ted_scene::format_number;

        if !self.tile().lays_pieces() {
            return Err("lakes can't be made for this game yet: the editor doesn't know its water plane".to_owned());
        }

        let Some(level) = level.or_else(|| self.lake_level(outline)) else {
            return Err("draw a lake's outline: 3 points or more".to_owned());
        };
        self.check_structure(&[], Some(into))?;
        let t = self.tile();
        let u = t.unit();
        let (origin, sx, sz) = plane_for(outline, level, u);
        let local = t.to_local(into, origin);
        let mut element = super::edits::point_instance("SIMPLE_MESH_INSTANCE", local, WATER_PLANE_KEY, u)?;
        let id = t.next_river_id();
        for (k, v) in [
            ("scale", scale_text(sx, sz)),
            ("surface_mode", "MSM_FREEFORM".to_owned()),
            ("name", "Lake".to_owned()),
            (OUTLINE_ATTR, outline_text(outline)),
            (super::shores::SHORES_ATTR, "1".to_owned()),
            (GROUND_ATTR, "1".to_owned()),
            (BASIN_ATTR, format_number(DEFAULT_BASIN_M)),
            (RIVER_ID_ATTR, id.to_string()),
        ] {
            element.attrs.insert(k.to_owned(), v);
        }

        self.check_fits([element.kind.as_str()], into)?;
        let text = element_text(&element)?;
        let mark = self.begin()?;
        match self.tscene_mut().insert_element_text(into, &text) {
            Ok(e) => {
                self.push_splice_added("Add lake".to_owned(), mark, vec![], vec![item_of(e)], &[e]);
                Ok(e)
            }

            Err(err) => self.rolled_back(mark, err),
        }
    }

    /// A lake's outline and its plane set to `outline` (world metres), its water where it is: inside an edit begun (`begin`), as the
    /// area brush makes them.
    ///
    /// # Errors
    ///
    /// Fewer than 3 points, or the scene could not be edited.
    pub(super) fn set_lake_outline(&mut self, lake: usize, outline: &[Float3]) -> Result<(), String> {
        use wce_tile::new_instances::vector;
        if outline.len() < 3 {
            return Err("a lake's outline needs 3 points or more".to_owned());
        }

        let t = self.tile();
        let u = t.unit();
        let (origin, sx, sz) = plane_for(outline, self.lake_water(lake), u);
        // The plane's own place, in its parent's frame.
        let pw = super::edits::parent_transform(t.tscene(), lake);
        let local = pw.rotation.transpose() * (super::edits::scene_point(origin, u) - pw.position);
        let sc = self.tscene_mut();
        sc.set_attr(lake, "position", &vector(local));
        sc.set_attr(lake, "scale", &scale_text(sx, sz));
        sc.set_attr(lake, OUTLINE_ATTR, &outline_text(outline));
        Ok(())
    }

    /// A lake's water height (the editor's metres): its plane's.
    pub fn lake_water(&self, lake: usize) -> f32 {
        self.tile().world_position(lake).y
    }

    /// Sets a lake's water height (the editor's metres): its plane moved up or down. One undo entry per `gesture`.
    ///
    /// # Errors
    ///
    /// The scene could not be edited.
    pub fn set_lake_water(&mut self, lake: usize, level: f32, gesture: u64) -> Result<(), String> {
        let at = self.tile().world_position(lake);
        let local = self.tile().local_for_world_y(lake, f64::from(level));
        if (f64::from(at.y) - f64::from(level)).abs() < 1e-6 {
            return Ok(());
        }

        if self.set_local(lake, Some(local), None, gesture) { Ok(()) } else { Err("the lake's plane could not be moved".to_owned()) }
    }

    /// The tile's lakes: its water planes with an outline.
    pub fn lakes(&self) -> Vec<usize> {
        let sc = self.tile().tscene();
        sc.find_all("SIMPLE_MESH_INSTANCE").into_iter().filter(|&e| sc.get(e, OUTLINE_ATTR).is_some()).collect()
    }

    /// Where a lake's water stands over ground outside its outline (it floods past its shore): places of its plane's rectangle outside the
    /// outline whose ground is under its water, every 4 m; how many, and the lowest of them.
    pub fn lake_spills(&self, lake: usize) -> (usize, Option<Float3>) {
        let t = self.tile();
        let poly = lake_outline(&t.tscene().get(lake, OUTLINE_ATTR).unwrap_or_default());
        if poly.len() < 3 {
            return (0, None);
        }

        let water = self.lake_water(lake);
        let (ex, ez) = (t.extent_x(), t.extent_z());
        let x0 = poly.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min) - PLANE_MARGIN_M;
        let x1 = poly.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max) + PLANE_MARGIN_M;
        let z0 = poly.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min) - PLANE_MARGIN_M;
        let z1 = poly.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max) + PLANE_MARGIN_M;
        let (mut n, mut worst): (usize, Option<(f32, Float3)>) = (0, None);
        let mut z = z0;
        while z <= z1 {
            let mut x = x0;
            while x <= x1 {
                if x >= 0.0 && z >= 0.0 && x <= ex && z <= ez && !inside(&poly, x, z) {
                    let g = t.terrain_height(x as f32, z as f32);
                    if g < water - 0.05 {
                        n += 1;
                        if worst.is_none_or(|w| g < w.0) {
                            worst = Some((g, Float3::new(x as f32, g, z as f32)));
                        }
                    }
                }

                x += 4.0;
            }

            z += 4.0;
        }

        (n, worst.map(|w| w.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brushed_outline_is_rounded_off() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let round = smooth_outline(&square);
        assert_eq!(round.len(), 16);
        // No corner left: every point inside the square, none on its corners.
        assert!(round.iter().all(|p| p.0 > 0.0 && p.0 < 10.0 || p.1 > 0.0 && p.1 < 10.0));
        assert!(!round.contains(&(0.0, 0.0)));
    }

    #[test]
    fn an_outline_reads_back_and_holds_its_inside() {
        let poly = lake_outline("0,0;10,0;10,10;0,10");
        assert_eq!(poly.len(), 4);
        assert!(inside(&poly, 5.0, 5.0) && !inside(&poly, 11.0, 5.0));
    }
}

/// A closed walk looked at every [`STEEP_STEP_M`] or so, evenly round it (of `length`): each place and the way out of the lake there
/// (its left, of length 1).
fn walk_looks(walk: &[[f64; 2]], length: f64) -> Vec<([f64; 2], [f64; 2])> {
    let n = (length / STEEP_STEP_M).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(n);
    let (mut walked, mut seg) = (0.0, 0);
    for k in 0..n {
        let along = length * k as f64 / n as f64;
        while seg + 2 < walk.len() && walked + seg_len(walk, seg) < along {
            walked += seg_len(walk, seg);
            seg += 1;
        }

        let (a, b) = (walk[seg], walk[seg + 1]);
        let l = seg_len(walk, seg).max(1e-9);
        let t = ((along - walked) / l).clamp(0.0, 1.0);
        let (dx, dz) = ((b[0] - a[0]) / l, (b[1] - a[1]) / l);
        out.push(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], [-dz, dx]));
    }

    out
}

/// A lake's painted cliff marks read ([`MARKS_ATTR`]).
fn lake_marks(text: &str) -> Vec<[f64; 2]> {
    lake_outline(text)
}

/// Marks as text (to a decimetre).
fn marks_text(marks: &[[f64; 2]]) -> String {
    marks.iter().map(|m| format!("{:.1},{:.1}", m[0], m[1])).collect::<Vec<_>>().join(";")
}

impl super::TileDocument {
    /// A cliff brush stroke on a lake (`dabs`, world metres, `radius` metres): its shore under the brush made a cliff bank, or not
    /// (`erase`). Its cliffs become painted ones first (from where they stand now: its steep banks, or all round). One undo entry.
    ///
    /// # Errors
    ///
    /// Not a lake, or its height patch is off (its cliffs raise the ground behind them).
    pub fn lake_cliff_stroke(&mut self, lake: usize, dabs: &[(f32, f32)], radius: f32, erase: bool) -> Result<String, String> {
        use wce_editor_core::document::Document;
        use wce_tile::river_bed::{lake_walk, walk_length};
        let t = self.tile();
        let sc = t.tscene();
        let Some(text) = sc.get(lake, OUTLINE_ATTR) else { return Err("not a lake".to_owned()) };
        let basin = sc.get(lake, BASIN_ATTR).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        if !shapes_ground(sc.get(lake, GROUND_ATTR).as_deref(), basin) {
            return Err("turn the lake's height patch on first: its cliffs raise the ground behind them".to_owned());
        }

        let mut marks = if t.lake_cliffs_mode(lake) == "painted" {
            lake_marks(sc.get(lake, MARKS_ATTR).as_deref().unwrap_or_default())
        } else {
            t.lake_cliff_places(lake)
        };
        let under = |p: [f64; 2]| dabs.iter().any(|d| (f64::from(d.0) - p[0]).hypot(f64::from(d.1) - p[1]) <= f64::from(radius));
        let before = marks.len();
        if erase {
            marks.retain(|&m| !under(m));
        } else {
            let walk = lake_walk(&lake_outline(&text));
            for (p, _) in walk_looks(&walk, walk_length(&walk)) {
                if under(p) && !marks.iter().any(|m| (m[0] - p[0]).hypot(m[1] - p[1]) < STEEP_STEP_M * 0.5) {
                    marks.push(p);
                }
            }
        }

        let changed = marks.len() as i64 - before as i64;
        let start = self.history().position();
        self.set_attribute(lake, CLIFFS_ATTR, "painted");
        self.set_attribute(lake, MARKS_ATTR, &marks_text(&marks));
        let n = self.history().position() - start;
        if n > 1 {
            self.join_last(n, "Lake cliffs");
        }

        Ok(match (erase, changed) {
            (true, c) => format!("cliff brush: {} place(s) of the shore taken off", -c),
            (false, c) => format!("cliff brush: {c} place(s) of the shore made cliffs"),
        })
    }
}

/// A segment's length.
fn seg_len(walk: &[[f64; 2]], i: usize) -> f64 {
    (walk[i + 1][0] - walk[i][0]).hypot(walk[i + 1][1] - walk[i][1])
}

/// A closed walk's steep stretches (`steep`: looked at evenly round its `length`): runs of steep looks, joined across gaps shorter than
/// [`STEEP_GAP_M`], the shorter than [`STEEP_LEAST_M`] left out; one across the walk's start wraps round; all of it: all round.
fn steep_stretches(steep: &[bool], length: f64) -> Vec<wce_tile::river_bed::LakeCliff> {
    use wce_tile::river_bed::LakeCliff;
    let n = steep.len();
    if n == 0 || !steep.iter().any(|&s| s) {
        return vec![];
    }

    let step = length / n as f64;
    if steep.iter().all(|&s| s) {
        return vec![LakeCliff::WHOLE];
    }

    // Start at a look that is not steep: every run is then whole within one pass round.
    let start = steep.iter().position(|&s| !s).unwrap_or(0);
    let mut runs: Vec<(f64, f64)> = vec![];
    let mut open: Option<usize> = None;
    for k in 0..=n {
        let i = (start + k) % n;
        let s = k < n && steep[i];
        match (s, open) {
            (true, None) => open = Some(start + k),
            (false, Some(o)) => {
                runs.push((o as f64 * step, (start + k) as f64 * step));
                open = None;
            }
            _ => {}
        }
    }

    // Joined across short gaps (the last to the first round the start too).
    let mut joined: Vec<(f64, f64)> = vec![];
    for r in runs {
        match joined.last_mut() {
            Some(l) if r.0 - l.1 < STEEP_GAP_M => l.1 = r.1,
            _ => joined.push(r),
        }
    }

    if joined.len() > 1 {
        let (first, last) = (joined[0], joined[joined.len() - 1]);
        if first.0 + length - last.1 < STEEP_GAP_M {
            joined.pop();
            joined[0] = (last.0, first.1 + length);
        }
    }

    joined
        .into_iter()
        .filter(|r| r.1 - r.0 >= STEEP_LEAST_M)
        .map(|(a, b)| {
            let from = a.rem_euclid(length);
            LakeCliff { from, to: from + (b - a), whole: false }
        })
        .collect()
}

#[cfg(test)]
mod cliff_tests {
    use super::*;

    #[test]
    fn steep_looks_make_stretches_joined_over_short_gaps_wrapping_round() {
        // 100 looks round 200 m (2 m each).
        let mut steep = vec![false; 100];
        steep[15..20].iter_mut().for_each(|s| *s = true); // 10 m
        steep[22..30].iter_mut().for_each(|s| *s = true); // 4 m on: joined
        steep[50..55].iter_mut().for_each(|s| *s = true); // 10 m: too short
        // (the stretch round the start ends 18 m short of the first: not joined to it)
        steep[95..100].iter_mut().for_each(|s| *s = true); // round the start...
        steep[0..6].iter_mut().for_each(|s| *s = true); // ...one, 22 m
        let s = steep_stretches(&steep, 200.0);
        assert_eq!(s.len(), 2, "{s:?}");
        assert!(s.iter().any(|c| (c.from - 30.0).abs() < 1e-9 && (c.to - 60.0).abs() < 1e-9), "{s:?}");
        assert!(s.iter().any(|c| (c.from - 190.0).abs() < 1e-9 && (c.to - 212.0).abs() < 1e-9), "wraps: {s:?}");
        assert_eq!(steep_stretches(&vec![true; 10], 50.0), vec![wce_tile::river_bed::LakeCliff::WHOLE]);
        assert!(steep_stretches(&vec![false; 10], 50.0).is_empty());
    }
}
