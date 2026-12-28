//! Painting the shown map: the LF brush, its strokes and ring, the cells under the cursor, and what follows an edit.

use super::*;
use crate::rows;

/// The shown map's LF and its pyramid: where a ray meets the LF (what the LF brushes paint).
pub(super) struct LfPick {
    pub(super) lf: Arc<wce_scene::render_scene::LfMap>,
    pub(super) pyramid: HeightPyramid,
}

impl LfPick {
    pub(super) fn new(lf: Arc<wce_scene::render_scene::LfMap>) -> Self {
        let (nx, nz) = (lf.nx.max(0) as u32, lf.nz.max(0) as u32);
        let values = lf.values.read();
        let pyramid = HeightPyramid::new(nx, nz, |x, y| values[(y * nx + x) as usize]);
        drop(values);
        Self { lf, pyramid }
    }

    /// Where the ray (frame, scene units) meets the LF: the point (scene units) and the sample's raw height there.
    pub(super) fn hit(&self, o: Float3, d: Float3) -> Option<(Float3, f32)> {
        let lf = &self.lf;
        let (s, sz, k) = (lf.step, lf.dz(), 65535.0 / lf.scale.max(1e-6));
        let os = [(o.x - lf.x0) / s, (o.y + lf.offset) * k, (o.z - lf.z0) / sz];
        let ds = [d.x / s, d.y * k, d.z / sz];
        let nx = lf.nx as u32;
        let values = lf.values.read();
        let t = self.pyramid.intersect(os, ds, |x, y| values[(y * nx + x) as usize])?;
        drop(values);
        let p = o + d * t;
        Some((p, os[1] + ds[1] * t))
    }
}

/// The LF brush's settings (the Terrain panel's "LF brush").
#[derive(Clone, Debug)]
pub(super) struct LfPaint {
    pub(super) on: bool,

    /// The sea LF (`lf_sea_heights.tif`, under the sea tiles), not the land's.
    pub(super) sea: bool,

    /// 0 raise, 1 lower, 2 smooth, 3 flatten (to the height where the stroke starts), 4 noise.
    pub(super) op: i32,
    pub(super) radius_m: f32,

    /// Metres a dab at full weight (raise, lower, noise); flatten and smooth go this share of the way (0 .. 1) per dab.
    pub(super) amount_m: f32,
    pub(super) share: f32,
    pub(super) falloff: f32,
    pub(super) aspect: f32,
    pub(super) rotation_deg: f32,
    pub(super) noise_scale_m: f32,

    /// A dab every this share of the radius along the stroke's path (the stroke the same however fast the mouse goes).
    pub(super) spacing: f32,
}

impl Default for LfPaint {
    fn default() -> Self {
        Self {
            on: false,
            sea: false,
            op: 0,
            radius_m: 300.0,
            amount_m: 2.0,
            share: 0.2,
            falloff: 1.0,
            aspect: 1.0,
            rotation_deg: 0.0,
            noise_scale_m: 400.0,
            spacing: 0.25,
        }
    }
}

pub(super) const LF_OPS: [&str; 5] = ["raise", "lower", "smooth", "flatten", "noise"];

/// A stroke being painted: on which document and field, its record so far, the view's mirror and the flatten target (raw).
pub(super) struct Painting {
    pub(super) doc: DocumentId,
    pub(super) role: LfRole,
    pub(super) stroke: LfStroke,
    pub(super) mirror: Option<Arc<LfMirror>>,
    pub(super) target: f64,

    /// The last dab (field samples): the next ones go along the path from it.
    pub(super) last: Option<(f64, f64)>,
}

/// What the big tiles under the brush were looked for with: the placements, the brush's cell, box, shape and colour.
pub(super) type BigTilesKey = (usize, (i64, i64), [i64; 4], bool, wce_terrain::cells::Rgba);

impl TerrainTool {
    /// The field the brush paints.
    pub(super) fn role(&self) -> LfRole {
        if self.paint.sea { LfRole::Sea } else { LfRole::Land }
    }

    /// The view's LF of the brush's field, and its mirror.
    pub(super) fn target_lf(&self) -> Option<&Arc<wce_scene::render_scene::LfMap>> {
        if self.paint.sea { self.sea_lf.as_ref() } else { self.pick.as_ref().map(|p| &p.lf) }
    }

    pub(super) fn target_mirror(&self) -> Option<Arc<LfMirror>> {
        if self.paint.sea { self.sea_mirror.clone() } else { self.mirror.clone() }
    }

    /// Metres between two samples of the brush's field.
    pub(super) fn sample_metres(&self) -> f64 {
        self.target_lf().map_or(16.0, |lf| f64::from(lf.step) / UNIT)
    }

    /// The sample of the brush's field (x along the columns, y down the rows of the file) under a frame point.
    pub(super) fn field_xy(&self, p: Float3) -> Option<(f64, f64)> {
        let lf = self.target_lf()?;
        let (fi, fj) = (f64::from((p.x - lf.x0) / lf.step), f64::from((p.z - lf.z0) / lf.dz()));
        Some((fi, f64::from(lf.nz - 1) - fj))
    }

    /// The brush at a field sample.
    pub(super) fn brush_at(&self, cx: f64, cy: f64) -> LfBrush {
        let r = f64::from(self.paint.radius_m) / self.sample_metres();
        let strength = if matches!(self.paint.op, 2 | 3) { f64::from(self.paint.share) } else { 1.0 };
        let brush = wce_tile::height_field::Brush {
            cx,
            cy,
            radius: r.max(1.0),
            strength,
            falloff: f64::from(self.paint.falloff),
            curve: None,
            image: None,
        };
        LfBrush { brush, aspect: f64::from(self.paint.aspect).max(0.05), rotation: f64::from(self.paint.rotation_deg).to_radians() }
    }

    /// The operation of a dab (raw units of the brush's field: the sea LF spans 400 m, the land's its map's: 3000 m, 712 on the campaign).
    pub(super) fn op(&self, target: f64) -> LfOp {
        use wce_tile::battle_map::context::{LF_HEIGHT, SEA_LF_HEIGHT};
        let land = self.view.frame().map_or(LF_HEIGHT, |f| f.map.lf_height);
        let raw = f64::from(self.paint.amount_m) / if self.paint.sea { SEA_LF_HEIGHT } else { land } * 65535.0;
        match self.paint.op {
            1 => LfOp::Raise(-raw),
            2 => LfOp::Smooth,
            3 => LfOp::Flatten(target),
            4 => LfOp::Noise { amount: raw, scale: f64::from(self.paint.noise_scale_m) / self.sample_metres() },
            _ => LfOp::Raise(raw),
        }
    }

    /// Starts a stroke on the shown map (a kit map: its model has the field); the flatten target is the height at `at`.
    pub(super) fn begin_stroke(&mut self, e: &mut Editor, at: Option<(f64, f64)>) -> bool {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return false };
        let role = self.role();
        let Some(field) = d.lf_field(role) else {
            let why = if d.model().is_none() {
                "this map is from the game's packs: open the kit's map to paint its LF"
            } else {
                "this map has no lf_sea_heights.tif"
            };
            e.status(why, true);
            return false;
        };

        let mirror = self.target_mirror();
        let target = at.map_or(0.0, |(x, y)| {
            f64::from(field.at((x.round().max(0.0) as u32).min(field.width() - 1), (y.round().max(0.0) as u32).min(field.height() - 1)))
        });
        self.painting = Some(Painting { doc: self.shown, role, stroke: LfStroke::default(), mirror, target, last: None });
        true
    }

    /// A dab at a field sample: the model's field, the view (mirror, picking).
    pub(super) fn dab(&mut self, e: &mut Editor, cx: f64, cy: f64) {
        let b = self.brush_at(cx, cy);
        let Some(target) = self.painting.as_ref().map(|p| p.target) else { return };
        let op = self.op(target);
        let Some(paint) = self.painting.as_mut() else { return };
        let Some(d) = e.docs.find_as_mut::<MapDocument>(paint.doc) else { return };
        let Some(field) = d.lf_field_mut(paint.role) else { return };
        let Some(rect) = paint.stroke.dab(field, &b, op) else { return };
        if let Some(m) = &paint.mirror {
            m.copy(field, rect);
            if paint.role == LfRole::Land
                && let Some(pick) = self.pick.as_mut()
            {
                let v = m.view_rect(rect);
                let values = pick.lf.values.read();
                let nx = pick.lf.nx as u32;
                pick.pyramid.update((v[0], v[1], v[2], v[3]), |x, y| values[(y * nx + x) as usize]);
            }
        }
    }

    /// What the LF edits (strokes, undo, redo) moved, once no stroke is being painted: the picking there, and the chunks whose objects
    /// stand on it built again.
    pub(super) fn follow_lf_edits(&mut self, e: &Editor) {
        if self.painting.is_some() {
            return;
        }

        for (m, land) in [(self.mirror.clone(), true), (self.sea_mirror.clone(), false)] {
            let Some(m) = m else { continue };
            let Some(rect) = m.take_touched() else { continue };
            if land && let Some(pick) = self.pick.as_mut() {
                let v = m.view_rect(rect);
                let values = pick.lf.values.read();
                let nx = pick.lf.nx as u32;
                pick.pyramid.update((v[0], v[1], v[2], v[3]), |x, y| values[(y * nx + x) as usize]);
            }

            let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
            let (sx, sy) = (f64::from(m.w) / f64::from(d.placed.width.max(1)), f64::from(m.h) / f64::from(d.placed.height.max(1)));
            let cells = [
                (f64::from(rect[0]) / sx).floor() as i32 - 1,
                (f64::from(rect[1]) / sy).floor() as i32 - 1,
                (f64::from(rect[2]) / sx).ceil() as i32 + 1,
                (f64::from(rect[3]) / sy).ceil() as i32 + 1,
            ];

            if land {
                self.props.land_moved(cells);
                self.layout.cells_changed(cells);
            }

            if let Some(s) = self.view.streamer.as_mut() {
                s.rebuild(cells);
            }
        }
    }

    /// Dabs from the last one towards a field sample, `spacing` of the radius apart (the narrow side of an elongated brush); the first
    /// of a stroke where it is.
    pub(super) fn dab_to(&mut self, e: &mut Editor, x: f64, y: f64) {
        let Some(last) = self.painting.as_ref().map(|p| p.last) else { return };
        let Some((mut lx, mut ly)) = last else {
            self.dab(e, x, y);
            if let Some(p) = self.painting.as_mut() {
                p.last = Some((x, y));
            }

            return;
        };

        let b = self.brush_at(x, y);
        let step = (b.brush.radius * b.aspect.min(1.0) * f64::from(self.paint.spacing)).max(0.5);
        let (dx, dy) = (x - lx, y - ly);
        let len = dx.hypot(dy);
        let n = (len / step).floor() as usize;
        for _ in 0..n {
            (lx, ly) = (lx + dx / len * step, ly + dy / len * step);
            self.dab(e, lx, ly);
        }

        if let Some(p) = self.painting.as_mut() {
            p.last = Some((lx, ly));
        }
    }

    /// Terry's "Apply Per-Tile LF Patches" on the shown map (`wce_terrain::lf_patch`): every placement whose variation folder has an
    /// `lf_mask.tif` (the custom-mesh cliffs and the `sea` set, whose masks are all 0; looked for in the kits' order) lays it into the land
    /// LF, one step on the history. No kit map has them applied (Attila's 113: every low sample changes).
    pub(super) fn apply_lf_patches(&mut self, e: &mut Editor) -> Result<String, String> {
        let roots = kit_roots(e);
        let mirror = self.mirror.clone();
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?;
        let placed = d.placed.clone();
        let field = d.lf_field_mut(LfRole::Land).ok_or("this map is from the game's packs: open the kit's map to patch its LF")?;
        let per_cell = field.width() / placed.width.max(1);
        let mut masks: std::collections::HashMap<(Arc<str>, Arc<str>), Option<lf_patch::LfPatch>> = std::collections::HashMap::new();
        let mut stroke = LfStroke::default();
        let (mut laid, mut outside, mut written, mut changed) = (0usize, 0usize, 0usize, 0usize);
        for p in &placed.placements {
            let mask = masks.entry((p.location.clone(), p.variation.clone())).or_insert_with(|| {
                let rel = format!("{}/{}/lf_mask.tif", p.location.replace('\\', "/"), p.variation);
                roots
                    .iter()
                    .find_map(|r| std::fs::read(r.join(&rel)).ok())
                    .and_then(|b| wce_formats::image_containers::TiffFile::parse(&b).ok())
                    .and_then(|t| Some(lf_patch::LfPatch { w: t.width, h: t.height, values: t.samples_u16()? }))
            });

            let Some(mask) = mask else { continue };
            match lf_patch::apply(&mut stroke, field, mask, (p.x, p.y), p.rotation, per_cell) {
                Some((w, c)) => (laid, written, changed) = (laid + 1, written + w, changed + c),
                None => outside += 1,
            }
        }

        let tiles = masks.values().filter(|m| m.is_some()).count();
        let Some(record) = stroke.finish(field) else {
            return Ok(format!("{laid} placements of {tiles} tiles with an lf_mask.tif ({outside} off the map): the LF already had them"));
        };

        if let Some(m) = &mirror {
            m.copy(field, record.rect);
        }

        let kb = record.bytes() / 1024;
        d.push_stroke(LfStrokeCommand { role: LfRole::Land, record: Arc::new(record), mirror });
        Ok(format!(
            "{laid} placements of {tiles} tiles with an lf_mask.tif patched ({outside} off the map): {changed} of their {written} low samples changed, the record keeps {kb} KB"
        ))
    }

    /// The map cell under the cursor.
    pub(super) fn cursor_cell(&self) -> Option<(i64, i64)> {
        let ((p, _), f) = self.cursor.zip(self.view.frame())?;
        let (x, y) = f.cell_of(f64::from(p.x), f64::from(p.z));
        Some((x.floor() as i64, y.floor() as i64))
    }

    /// The cell paint on the 3D view's ground.
    pub(super) fn cell_input(&mut self, e: &mut Editor, kind: wce_editor::tool::ViewportEventKind) -> bool {
        use wce_editor::tool::ViewportEventKind as K;
        let cell = self.cursor_cell();

        match kind {
            K::Press => cell.is_some_and(|c| self.cells.press(e, self.shown, c)),
            K::Drag => {
                if let Some(c) = cell {
                    self.cells.drag(e, c);
                }

                true
            }

            K::Release => {
                if let Some(m) = self.cells.release(e) {
                    e.status(&m, false);
                }

                true
            }

            _ => false,
        }
    }

    /// What the cell edits (strokes, undo, redo) changed: the Map panel's picture (and its copy on the ground once no stroke is painted).
    pub(super) fn follow_cell_edits(&mut self, e: &mut Editor) {
        wce_foundation::wce_prof!("terrain_tool.follow_cells");
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        let touched = d.cells.take();
        let fill_reads = |k: usize| {
            k == wce_terrain_editor::cells::EXPLICIT
                || k == wce_terrain_editor::cells::TILE_LIST
                || d.model()
                    .and_then(|m| m.layers.get(k))
                    .is_some_and(|(r, _)| matches!(r, wce_terrain::LayerRole::TileMap | wce_terrain::LayerRole::Climate))
        };
        self.refill_wanted |= touched.iter().any(|(k, _)| fill_reads(*k));
        if !touched.is_empty() {
            self.cells.cells_changed();
        }
        let drape = !self.cells.painting();
        let layout = d.model().and_then(|m| m.layers.iter().position(|(r, _)| *r == wce_terrain::LayerRole::Layout));
        for (k, rect) in touched {
            if Some(k) == layout {
                self.layout.cells_changed(rect.map(|c| c as i32));
            }
            self.map_panel.cells_changed(e, self.shown, k, rect, drape);
        }

        // The fill again once the stroke is done.
        if self.refill_wanted
            && !self.cells.painting()
            && let Some(frame) = self.view.frame()
            && let Some(d) = e.docs.find_as::<MapDocument>(self.shown)
        {
            self.refill_wanted = false;
            if self.refill.request(d, self.shown, frame, false) {
                e.status("Terrain: choosing the tiles at the edit...", false);
            }
        }
    }

    /// The whole kit map filled again as BOB fills it (`terrain_refill_bob`, the Cells section's button): every tile chosen again, the
    /// map's own placements dropped.
    pub(crate) fn refill_whole(&mut self, e: &mut Editor) -> Result<String, String> {
        if self.refill.busy() {
            return Err("the tiles are being chosen again already".to_owned());
        }

        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        if d.kit_fill.is_none() || d.model().is_none_or(|m| m.built) {
            return Err("only a kit map (made of a tile map image) has BOB's fill".to_owned());
        }

        let frame = self.view.frame().ok_or("the map's view is not made yet")?;
        self.refill_wanted = false;
        if !self.refill.request(d, self.shown, frame, true) {
            return Err("the map has no tile map to fill".to_owned());
        }

        let m = "Terrain: filling the whole map with tiles as BOB does (a campaign map: about half a minute)...".to_owned();
        e.status(&m, false);
        Ok(m)
    }

    /// A fill done: the map's placements replaced, the chunks whose placements changed built again.
    pub(super) fn follow_refill(&mut self, e: &mut Editor) {
        wce_foundation::wce_prof!("terrain_tool.follow_refill");
        let done = match self.refill.poll() {
            None => return,
            Some(Ok(done)) => done,
            Some(Err(err)) => {
                self.status.clone_from(&err);
                e.status(&format!("Terrain: {err}"), true);
                return;
            }
        };
        if done.doc == self.shown
            && let Some(d) = e.docs.find_as_mut::<MapDocument>(done.doc)
        {
            d.placed = done.map.clone();
            d.fill_messages.clone_from(&done.messages);
            d.kit_fill.clone_from(&done.fill);
            if let Some(s) = self.view.streamer.as_mut() {
                s.swap_frame(done.frame.clone(), &done.changed);
            }
            // A tile reaches past the chunk it starts in: a chunk more on each side.
            let side = wce_tile_editor::tile_document::context::CHUNK;
            for (x, y) in done.changed.iter().map(|k| (k.0 * side, k.1 * side)) {
                self.props.tiles_changed([x - side, y - side, x + 2 * side, y + 2 * side]);
            }

            self.map_panel.placements_changed();
            let failed =
                if done.messages.is_empty() { String::new() } else { format!(", {} cells with no tile that fits", done.messages.len()) };
            let m = format!(
                "Terrain: filled again in {:.1} s: {} placements, {} chunks changed{failed}",
                done.secs,
                done.map.placements.len(),
                done.changed.len()
            );
            self.status = m.clone();
            e.status(&m, false);
        }

        if self.refill.again
            && let Some(frame) = self.view.frame()
            && let Some(d) = e.docs.find_as::<MapDocument>(self.shown)
        {
            self.refill.again = false;
            self.refill.request(d, self.shown, frame, false);
        }
    }

    /// The stroke onto the document's history.
    pub(super) fn end_stroke(&mut self, e: &mut Editor) -> Option<usize> {
        let paint = self.painting.take()?;
        let d = e.docs.find_as_mut::<MapDocument>(paint.doc)?;
        let record = paint.stroke.finish(d.lf_field(paint.role)?)?;
        let bytes = record.bytes();
        d.push_stroke(LfStrokeCommand { role: paint.role, record: Arc::new(record), mirror: paint.mirror });
        Some(bytes)
    }

    /// The tiles the cell brush at the cursor would take away and leave holes of (`big_tiles`): looked for again when the brush, its cell
    /// or the map's tiles are others.
    pub(super) fn follow_big_tiles(&mut self, e: &Editor) {
        let d = e.docs.find_as::<MapDocument>(self.shown).filter(|_| self.cells.on);
        let at = self.cursor_cell();
        let found = (|| {
            let (d, at) = (d?, at?);
            let role = &d.model()?.layers.get(self.cells.layer)?.0;
            let rect = self.cells.reach(at).filter(|_| matches!(role, wce_terrain::LayerRole::TileMap))?;
            Some((d, at, rect))
        })();
        let Some((d, at, rect)) = found else {
            self.big_tiles.clear();
            self.big_tiles_of = None;
            return;
        };

        let key = (Arc::as_ptr(&d.placed) as usize, at, rect, self.cells.round, self.cells.colour);
        if self.big_tiles_of == Some(key) {
            return;
        }
        self.big_tiles_of = Some(key);
        self.big_tiles = d.cell_layer(self.cells.layer).map_or_else(Vec::new, |layer| {
            let reach = crate::big_tiles::Reach { rect, paints: &|c| self.cells.paints(at, c) };
            crate::big_tiles::broken(&d.db, &d.placed, layer, self.cells.colour, &reach)
        });
    }

    /// The map cell the mouse is over, in the viewport or in the Map panel.
    pub(super) fn pointed_cell(&self, e: &Editor) -> Option<(i64, i64)> {
        self.map_panel.input.map(|i| i.cell).or_else(|| self.cursor_cell().filter(|_| e.viewport.hovered || self.cells.painting()))
    }

    /// The Tiles page's outlines on the ground: what the button takes, the tiles placed one by one, the big tiles that would break.
    pub(super) fn follow_cell_marks(&mut self, e: &mut Editor) {
        use crate::cell_marks::Shape;
        let mut marks = vec![];
        self.fill_told.clear();
        if self.page == Page::Tiles && self.shown != 0 {
            let at = self.pointed_cell(e);
            if self.cells.on && self.cells.steepness.is_none() {
                self.cells.steepness = self.steepness();
            }
            if let Some(d) = e.docs.find_as::<MapDocument>(self.shown) {
                if let Some(t) = at.filter(|_| self.cells.on).and_then(|at| self.cells.taken(d, at)) {
                    marks.extend(t.of.map(|of| (of, crate::armies::SELECTED)));
                    marks.push((t.cells, if self.cells.mode == 3 { crate::armies::SELECTED } else { crate::armies::FITS }));
                    self.fill_told = t.told;
                }
                let placed = if self.tiles_by == pages::TilesBy::Place { self.explicit.marks(d) } else { vec![] };
                marks.extend(placed.into_iter().map(|(rect, c)| (Shape::Rect(rect), u32::from_le_bytes(c))));
            }
            marks.extend(self.big_tiles.iter().map(|b| (Shape::Cells(b.cells.clone()), crate::big_tiles::COLOUR)));
        }
        let frame = self.view.frame();
        self.cell_marks.show(e, self.shown, marks, frame.as_deref(), &|x, z| self.view.ground_at(x, z));
    }

    /// How steep the cells of the shown map are: the land's heights across each, as the view has them.
    fn steepness(&self) -> Option<crate::cell_paint::Steepness> {
        let (lf, frame) = (self.pick.as_ref()?.lf.clone(), self.view.frame()?);
        Some(Arc::new(move |(x, y)| {
            let values = lf.values.read();
            let at = |dx: f64, dy: f64| {
                let (fx, fz) = frame.from_map.apply(x as f64 + dx, y as f64 + dy);
                Float3::new(fx as f32, lf.height_in(&values, fx as f32, fz as f32), fz as f32)
            };
            // The mean slope over the cell, each way.
            let rise = |a: [Float3; 2], b: [Float3; 2]| {
                let along = (b[0].x - a[0].x).hypot(b[0].z - a[0].z).max(1e-6);
                ((b[0].y + b[1].y) - (a[0].y + a[1].y)) * 0.5 / along
            };
            let [a, b, c, d] = [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)];
            rise([a, c], [b, d]).hypot(rise([a, b], [c, d])).atan().to_degrees()
        }))
    }

    /// The brush's ring on the ground at the cursor (an overlay on a layer of the tool's), or none.
    pub(super) fn update_ring(&mut self, e: &mut Editor) {
        let ring = (|| {
            if self.trees.brush() {
                let ((p, _), frame) = (self.cursor?, self.view.frame()?);
                let (cx, cy) = frame.cell_of(f64::from(p.x), f64::from(p.z));
                let at = |k: i32| {
                    let (s, c) = (f64::from(k) / 64.0 * std::f64::consts::TAU).sin_cos();
                    let r = f64::from(self.trees.radius);
                    let (x, z) = frame.from_map.apply(cx + c * r, cy + s * r);
                    wce_scene::render_scene::OverlayVertex {
                        p: Float3::new(x as f32, self.view.ground_at(x, z) + 0.5, z as f32),
                        rgba: 0xFF40_D0FF,
                    }
                };
                let lines = (0..64).flat_map(|k| [at(k), at(k + 1)]).collect();
                return Some(wce_scene::render_scene::Overlay { lines, depth_test: false, ..Default::default() });
            }
            if !self.paint.on {
                return None;
            }

            let (p, _) = self.cursor?;
            let (cx, cy) = self.field_xy(p)?;
            let lf = self.target_lf()?;
            let b = self.brush_at(cx, cy);
            let (s, c) = b.rotation.sin_cos();
            let values = lf.values.read();
            let mut pts = vec![];
            for k in 0..=64 {
                let a = f64::from(k) / 64.0 * std::f64::consts::TAU;
                let (u, v) = (a.cos() * b.brush.radius * b.aspect, a.sin() * b.brush.radius);
                let (fx, fy) = (cx + c * u - s * v, cy + s * u + c * v);
                let (x, z) = (lf.x0 + fx as f32 * lf.step, lf.z0 + (f64::from(lf.nz - 1) - fy) as f32 * lf.dz());
                pts.push(Float3::new(x, lf.height_in(&values, x, z) + 0.5, z));
            }

            let col = 0xFF40_D0FFu32;
            let lines =
                pts.windows(2).flat_map(|w| [w[0], w[1]]).map(|p| wce_scene::render_scene::OverlayVertex { p, rgba: col }).collect();
            Some(wce_scene::render_scene::Overlay { lines, depth_test: false, ..Default::default() })
        })();

        let (layer, id) = self.ring;
        match ring {
            Some(o) => {
                if layer == 0 || e.scene.layer(layer).is_none() {
                    self.ring.0 = e.scene.add_layer(self.shown, "terrain brush");
                    self.ring.1 = 0;
                }

                if self.ring.1 != 0 && e.scene.find(self.ring.1).is_some() {
                    e.scene.update_payload(self.ring.1, wce_scene::render_scene::Payload::Overlay(o));
                } else {
                    let src = wce_scene::render_scene::SourceRef { doc: self.shown, item: u64::MAX };
                    self.ring.1 = e.scene.add(
                        self.ring.0,
                        wce_foundation::math::Float4x4::IDENTITY,
                        wce_scene::render_scene::Payload::Overlay(o),
                        src,
                    );
                }
            }

            None => {
                if id != 0 {
                    e.scene.remove_layer(layer);
                    self.ring = (0, 0);
                }
            }
        }
    }

    pub(super) fn draw_paint_section(&mut self, e: &mut Editor) {
        let can = e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| d.lf_field(LfRole::Land).is_some());
        if !can {
            gui::text_wrapped("This map's heights can only be looked at: open a kit's map to paint them.");
            self.paint.on = false;
            return;
        }

        gui::separator_text("Brush");
        let mut field = usize::from(self.paint.sea);
        let width = gui::content_region_avail().x;
        let tips = ["The land's heights", "The sea bed's, under the sea tiles"];
        if let Some(i) = styled::segmented_tips("lf_field", &["Land", "Sea bed"], &tips, Some(field), width) {
            field = i;
        }
        self.paint.sea = field == 1;
        if self.paint.sea && self.sea_mirror.is_none() {
            gui::text_wrapped("This map has no sea bed to paint (no lf_sea_heights.tif).");
        }

        rows::choice("Tool", "The left button paints with it on the ground", &mut self.paint.op, &LF_OPS);
        rows::float("Radius (m)", "", &mut self.paint.radius_m, 20.0, 5000.0, "%.0f");
        match self.paint.op {
            2 | 3 => {
                rows::float("Strength", "", &mut self.paint.share, 0.01, 1.0, "%.2f");
            }

            _ => {
                rows::float("Metres", "How much a dab changes the height", &mut self.paint.amount_m, 0.05, 50.0, "%.2f");
            }
        }

        if self.paint.op == 4 {
            rows::float("Noise (m)", "The size of its bumps", &mut self.paint.noise_scale_m, 32.0, 5000.0, "%.0f");
        }

        rows::float("Falloff", "How much of the brush fades to its edge", &mut self.paint.falloff, 0.0, 1.0, "%.2f");
        rows::float("Aspect", "Its width over its length", &mut self.paint.aspect, 0.1, 10.0, "%.2f");
        rows::float("Rotation", "Of a brush that is not round, in degrees", &mut self.paint.rotation_deg, -180.0, 180.0, "%.0f");
        rows::float("Spacing", "Between dabs, as a part of the radius", &mut self.paint.spacing, 0.05, 1.0, "%.2f");
        gui::text_disabled(&format!("a sample every {:.1} m", self.sample_metres()));

        gui::separator_text("From the tiles");
        let tip = "The cliff and sea tiles' own heights (lf_mask.tif) pressed into the land's";
        if styled::wide_button("Apply the tiles' height patches", gui::content_region_avail().x, true, tip) {
            match self.apply_lf_patches(e) {
                Ok(m) => e.status(&format!("LF patches: {m}"), false),
                Err(err) => e.status(&err, true),
            }
        }
    }
}
