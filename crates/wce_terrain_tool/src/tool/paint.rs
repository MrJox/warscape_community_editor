//! Painting the shown map: the LF brush, its strokes and ring, the cells under the cursor, and what follows an edit.

use wce_scene::render_scene::{Overlay, overlay_colour};
use wce_tile_editor::tile_document::BrushSettings;
use wce_tool_ui::brushes::ShiftSmooth;
use wce_tool_ui::image::AltAdjust;
use wce_tool_ui::sculpt::{BrushItem, SCULPT_NOTE, brush_chip};
use wce_tool_ui::{Ranges, SculptBrush};

use super::create_panel::TerrainSettings;
use super::*;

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

/// The brush on the map's heights (the mode strip's Sculpt chip): the Tile tool's brushes (`wce_tool_ui`), and what is this map's.
#[derive(Clone, Debug)]
pub(super) struct LfPaint {
    pub(super) on: bool,
    pub(super) kind: SculptBrush,

    /// The sea LF (`lf_sea_heights.tif`, under the sea tiles), not the land's.
    pub(super) sea: bool,

    /// The brush stretched along its own x, and turned.
    pub(super) aspect: f32,
    pub(super) rotation_deg: f32,

    /// The most between two dabs along the stroke's path, as a share of the radius.
    pub(super) spacing: f32,

    /// The metres along the ground in one of the units the brushes keep their radius in (`BATTLE_ACROSS`; a campaign map: 1).
    pub(super) across: f32,

    /// Shift held: Smooth stands in for the brush.
    shift: ShiftSmooth<SculptBrush>,

    /// Ctrl held at the press: the pinch brush spreads.
    spread: bool,

    /// Where the last stroke ended (Ctrl + Shift + a click goes on from there).
    last_end: Option<(DocumentId, LfRole, (f64, f64))>,
}

impl Default for LfPaint {
    fn default() -> Self {
        Self {
            on: false,
            kind: SculptBrush::Raise,
            sea: false,
            aspect: 1.0,
            rotation_deg: 0.0,
            spacing: 0.25,
            across: 1.0,
            shift: ShiftSmooth::default(),
            spread: false,
            last_end: None,
        }
    }
}

/// A map's brushes before they are used: a map is seen from much further than a tile.
pub(super) fn first_brush() -> BrushSettings {
    BrushSettings {
        radius_m: 300.0,
        strength: 20.0,
        falloff: 1.0,
        noise_scale_m: 400.0,
        stamp_height_m: 50.0,
        terrace_step_m: 20.0,
        ..BrushSettings::default()
    }
}

/// The metres along a battle map's ground in one of the units the brushes keep their radius in: they are kept for both kinds of map with
/// 16 of them a sample of the heights, and a battle map's samples are 64 m apart (a cell is 256 m).
pub(super) const BATTLE_ACROSS: f32 = 4.0;

/// The least and most radius, as the brushes keep it.
const RADIUS: (f32, f32) = (20.0, 5000.0);

/// The brushes' settings on a map, in metres.
fn ranges(across: f32) -> Ranges {
    Ranges {
        unit: 1.0,
        across,
        radius: (RADIUS.0 * across, RADIUS.1 * across),
        strength: (1.0, 200.0),
        noise: (32.0 * across, 5000.0 * across),
        stamp: 1000.0,
        terrace: (1.0, 500.0),
        drag: 0.5,
    }
}

/// A height the game's battle maps keep under some tiles, for Flatten: the coast's and the ports' tiles are made for it.
pub(super) struct Bedding {
    /// Its name in the commands, and on its button.
    pub(super) name: &'static str,
    label: &'static str,
    tip: &'static str,
    pub(super) metres: f32,
}

/// Most of the land LF's samples under those tiles of the kit's `main_attila_map` (raw 478, 440 and 0; docs/plans/terrain_battle_finish.md).
pub(super) const BEDDING: [Bedding; 3] = [
    Bedding { name: "beach", label: "Beach", tip: "1.88 m: under the coast and landing tiles, and the river mouths", metres: 1.88144 },
    Bedding { name: "port", label: "Port", tip: "0.14 m: under the port settlements' tiles", metres: 0.141909 },
    Bedding { name: "deep", label: "Sea", tip: "-20 m, the lowest: under the sea tiles (the water stands at 0 m)", metres: -20.0 },
];

/// Shift's steps of the turns made with the mouse, and R's (degrees).
pub(crate) const TURN_STEP: f32 = 15.0;

/// A stroke being painted: on which document and field, its record so far, the view's mirror.
pub(super) struct Painting {
    pub(super) doc: DocumentId,
    pub(super) role: LfRole,
    pub(super) stroke: LfStroke,
    pub(super) mirror: Option<Arc<LfMirror>>,

    /// The last dab (field samples): the next ones go along the path from it; and the way it went.
    last: Option<(f64, f64)>,
    dir: Option<(f64, f64)>,
}

/// What the big tiles under the brush were looked for with: the placements, the brush's cell, box, shape and colour.
pub(super) type BigTilesKey = (usize, (i64, i64), [i64; 4], bool, wce_terrain::cells::Rgba);

/// Whether a map has [`BEDDING`]'s heights: a battle map (a campaign map's metres are others).
pub(super) fn has_bedding(d: &MapDocument) -> bool {
    map_kind(&d.name).0 == MapKind::Battle
}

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

    /// What is between two samples of the brush's field, in the units the brushes keep their radius in.
    fn sample_kept(&self) -> f64 {
        self.target_lf().map_or(16.0, |lf| f64::from(lf.step) / UNIT)
    }

    /// Metres between two samples of the brush's field.
    pub(super) fn sample_metres(&self) -> f64 {
        self.sample_kept() * f64::from(self.paint.across)
    }

    /// The sample of the brush's field (x along the columns, y down the rows of the file) under a frame point.
    pub(super) fn field_xy(&self, p: Float3) -> Option<(f64, f64)> {
        let lf = self.target_lf()?;
        let (fi, fj) = (f64::from((p.x - lf.x0) / lf.step), f64::from((p.z - lf.z0) / lf.dz()));
        Some((fi, f64::from(lf.nz - 1) - fj))
    }

    /// The point of the ground over a sample of the brush's field, a little above it.
    fn over_field(lf: &wce_scene::render_scene::LfMap, values: &wce_scene::render_scene::LfRead, fx: f64, fy: f64) -> Float3 {
        let (x, z) = (lf.x0 + fx as f32 * lf.step, lf.z0 + (f64::from(lf.nz - 1) - fy) as f32 * lf.dz());
        Float3::new(x, lf.height_in(values, x, z) + 0.5, z)
    }

    /// The brush at a field sample.
    fn brush_at(&self, (cx, cy): (f64, f64), strength: f64) -> LfBrush {
        let b = &self.brushes.brush;
        let brush = wce_tile::height_field::Brush {
            cx,
            cy,
            radius: (f64::from(b.radius_m) / self.sample_kept()).max(1.0),
            strength,
            falloff: f64::from(b.falloff),
            curve: b.curve,
            image: b.brush_image(),
        };
        LfBrush { brush, aspect: f64::from(self.paint.aspect).max(0.05), rotation: f64::from(self.paint.rotation_deg).to_radians() }
    }

    /// Metres of height in the raw units of a field (the sea LF spans 400 m, the land's its map's: 3000 m, 712 on the campaign).
    pub(super) fn raw_of(&self, metres: f64, sea: bool) -> f64 {
        use wce_tile::battle_map::context::{LF_HEIGHT, SEA_LF_HEIGHT};
        let land = self.view.frame().map_or(LF_HEIGHT, |f| f.map.lf_height);
        metres / if sea { SEA_LF_HEIGHT } else { land } * 65535.0
    }

    /// The raw value of 0 m in the brush's field.
    pub(super) fn raw_zero(&self) -> f64 {
        self.target_lf().map_or(0.0, |lf| f64::from(lf.offset) / f64::from(lf.scale.max(1e-6)) * 65535.0)
    }

    /// What `dt` seconds of the brush do (the Tile tool's, `Tile::apply_brush`): its strength and the operation.
    fn op(&self, dt: f32, dir: Option<(f64, f64)>) -> (f64, LfOp) {
        let b = &self.brushes.brush;
        let raw = |metres: f32| self.raw_of(f64::from(metres), self.paint.sea);
        let soft = (f64::from(b.strength) * f64::from(dt) * 0.5).min(1.0);
        match self.paint.kind {
            SculptBrush::Raise => (1.0, LfOp::Raise(raw(b.strength * dt))),
            SculptBrush::Lower => (1.0, LfOp::Raise(-raw(b.strength * dt))),
            SculptBrush::Smooth => (b.smooth_amount(dt), LfOp::Smooth),
            SculptBrush::Flatten => (soft, LfOp::Flatten(self.raw_zero() + raw(b.flatten_height))),
            SculptBrush::Level => (soft, LfOp::Level),
            SculptBrush::Noise => {
                (1.0, LfOp::Noise { amount: raw(b.strength * dt), scale: f64::from(b.noise_scale_m) / self.sample_kept() })
            }
            SculptBrush::Stamp => (1.0, LfOp::Raise(raw(b.stamp_height_m))),
            SculptBrush::Terrace => {
                let (step, sharpness) = (raw(b.terrace_step_m), f64::from(b.terrace_sharpness));
                (soft, LfOp::Terrace { zero: self.raw_zero(), step, sharpness })
            }
            SculptBrush::Pinch => {
                let sign = if self.paint.spread { -1.0 } else { 1.0 };
                let lift = raw(b.pinch_crease * b.strength * dt) * 0.25;
                (1.0, LfOp::Pinch { dir, amount: sign * soft * 0.1, lift: sign * lift })
            }
        }
    }

    /// The brush on the left button, or none: back to what the page's button does.
    pub(super) fn sculpt(&mut self, e: &mut Editor, kind: Option<SculptBrush>) {
        let Some(kind) = kind else {
            if self.paint.on {
                self.end_stroke(e);
                self.set_page(self.page);
            }
            return;
        };
        if !e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| d.lf_field(LfRole::Land).is_some()) {
            e.status("this map's heights can only be looked at: open a kit's map to shape them", true);
            return;
        }

        if !self.paint.on {
            self.stop_making();
            self.set_page(self.page);
        }
        self.armies.on = false;
        self.paint.on = true;
        self.paint.kind = kind;
        self.brushes.switch(Some(kind.name()));
    }

    /// Per frame: the brush's settings, and Shift's Smooth.
    pub(super) fn follow_sculpt(&mut self, e: &mut Editor) {
        // Something else took the button.
        if self.paint.on && self.others_take_the_button() {
            self.end_stroke(e);
            (self.paint.on, self.armies.on) = (false, true);
        }

        if self.painting.is_none()
            && let Some(kind) =
                self.paint.shift.step(ShiftSmooth::<SculptBrush>::held(), self.paint.kind, self.paint.on, SculptBrush::Smooth)
            && self.paint.on
        {
            self.paint.kind = kind;
        }

        self.brushes.sync::<TerrainSettings>(e, self.paint.on.then(|| self.paint.kind.name()));
        let by = AltAdjust {
            on: self.paint.on,
            cursor: self.cursor.map(|c| c.0),
            radius: RADIUS,
            unit: self.paint.across,
            angle_step: TURN_STEP,
        };
        if let Some(said) = self.brushes.alt_adjust::<TerrainSettings>(e, &by) {
            self.said = Some(said);
        }
    }

    /// The Sculpt chip of the mode strip.
    pub(super) fn draw_sculpt_chip(&mut self, e: &mut Editor) {
        let items = SculptBrush::ALL.map(|b| BrushItem {
            icon: b.icon(),
            label: b.label(),
            tip: b.tip(),
            on: self.paint.on && self.paint.kind == b,
            key: sculpt_key(b),
        });
        if let Some(i) = brush_chip("Sculpt", icons::MOUNTAIN, &items, SCULPT_NOTE, "Terrain: brushes") {
            self.pick_sculpt(e, SculptBrush::ALL[i]);
        }
    }

    /// A brush's row or key: on, or off when it is on.
    pub(super) fn pick_sculpt(&mut self, e: &mut Editor, b: SculptBrush) {
        if self.paint.on && self.paint.kind == b {
            self.sculpt(e, None);
            return;
        }
        self.sculpt(e, Some(b));
        if self.paint.on {
            e.pending_focus = Some("Inspector".to_owned());
        }
    }

    /// The left button with the brush.
    pub(super) fn sculpt_input(&mut self, e: &mut Editor, ev: &wce_editor::tool::ViewportEvent) -> bool {
        use wce_editor::tool::ViewportEventKind as K;
        let at = self.cursor.and_then(|(p, _)| self.field_xy(p));
        let dt = e.clock.dt().min(0.05);
        match ev.kind {
            K::Press => {
                if wce_editor::shortcuts::down(EYEDROPPER) && !gui::io().WantTextInput {
                    self.pick_height(e);
                    return true;
                }
                let Some(at) = at else { return true };
                if self.painting.is_some() || !self.begin_stroke(e) {
                    return true;
                }

                self.paint.spread = ev.ctrl && !ev.shift;
                let role = self.role();
                let from = self.paint.last_end.filter(|l| (l.0, l.1) == (self.shown, role)).map(|l| l.2);
                if let (true, Some(from), false) = (ev.ctrl && ev.shift, from, self.paint.kind == SculptBrush::Stamp) {
                    let n = self.straight(e, from, at);
                    self.end_stroke(e);
                    let far = (at.0 - from.0).hypot(at.1 - from.1) * self.sample_metres();
                    e.status(&format!("a straight stroke of {n} dabs, {far:.0} m (Ctrl + Shift + click: on from here)"), false);
                    return true;
                }

                self.step(e, at, dt);
                // A stamp is one click.
                if self.paint.kind == SculptBrush::Stamp {
                    self.end_stroke(e);
                }
                true
            }

            K::Drag => {
                if let Some(at) = at.filter(|_| self.painting.is_some()) {
                    self.step(e, at, dt);
                }
                true
            }

            K::Release => {
                self.end_stroke(e);
                true
            }

            _ => false,
        }
    }

    /// The height under the cursor for Flatten.
    fn pick_height(&mut self, e: &mut Editor) {
        let Some((p, _)) = self.cursor else { return };
        let Some(lf) = self.target_lf() else { return };
        // The view's height as a part of the field's, then in metres: a campaign's heights are not drawn at UNIT a metre.
        let part = f64::from(lf.height_in(&lf.values.read(), p.x, p.z)) / f64::from(lf.scale.max(1e-6));
        let h = (part * 65535.0 / self.raw_of(1.0, self.paint.sea)) as f32;
        self.sculpt(e, Some(SculptBrush::Flatten));
        self.brushes.brush.flatten_height = h;
        e.status(&format!("Eyedropper: Flatten to {h:.2} m"), false);
    }

    /// The most between two dabs (samples): of the narrow side of a stretched brush.
    fn spacing(&self) -> f64 {
        let b = self.brush_at((0.0, 0.0), 1.0);
        (b.brush.radius * b.aspect.min(1.0) * f64::from(self.paint.spacing)).max(0.5)
    }

    /// `dt` seconds of the stroke, which goes on to a field sample: shared out among the dabs along the path, so that the stroke is as
    /// strong and has no gaps however fast the mouse goes.
    fn step(&mut self, e: &mut Editor, to: (f64, f64), dt: f32) {
        let spacing = self.spacing();
        let Some(p) = self.painting.as_mut() else { return };
        let from = p.last.replace(to).unwrap_or(to);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        if dx.hypot(dy) > 1e-3 {
            p.dir = Some((dx, dy));
        }

        let dir = p.dir;
        let n = (dx.hypot(dy) / spacing).ceil().max(1.0);
        for k in 1..=n as usize {
            let f = k as f64 / n;
            self.dab_for(e, (from.0 + dx * f, from.1 + dy * f), dt / n as f32, dir);
        }
    }

    /// A straight stroke, each dab with the most a frame gives. How many.
    fn straight(&mut self, e: &mut Editor, from: (f64, f64), to: (f64, f64)) -> usize {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let n = (dx.hypot(dy) / self.spacing()).ceil().max(1.0);
        for k in 0..=n as usize {
            let f = k as f64 / n;
            self.dab_for(e, (from.0 + dx * f, from.1 + dy * f), 0.05, Some((dx, dy)));
        }
        if let Some(p) = self.painting.as_mut() {
            p.last = Some(to);
        }
        n as usize + 1
    }

    fn dab_for(&mut self, e: &mut Editor, at: (f64, f64), dt: f32, dir: Option<(f64, f64)>) {
        self.brushes.turn_by_chance(|| self.terry.chance.next() as f32);
        let (strength, op) = self.op(dt, dir);
        let b = self.brush_at(at, strength);
        self.dab(e, &b, op);
    }

    /// Starts a stroke on the shown map (a kit map: its model has the field).
    pub(super) fn begin_stroke(&mut self, e: &mut Editor) -> bool {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return false };
        let role = self.role();
        if d.lf_field(role).is_none() {
            let why = if d.model().is_none() {
                "this map is from the game's packs: open the kit's map to paint its LF"
            } else {
                "this map has no lf_sea_heights.tif"
            };
            e.status(why, true);
            return false;
        }

        let mirror = self.target_mirror();
        self.painting = Some(Painting { doc: self.shown, role, stroke: LfStroke::default(), mirror, last: None, dir: None });
        true
    }

    /// A dab: the model's field, the view (mirror, picking).
    pub(super) fn dab(&mut self, e: &mut Editor, b: &LfBrush, op: LfOp) {
        let Some(paint) = self.painting.as_mut() else { return };
        let Some(d) = e.docs.find_as_mut::<MapDocument>(paint.doc) else { return };
        let Some(field) = d.lf_field_mut(paint.role) else { return };
        let Some(rect) = paint.stroke.dab(field, b, op) else { return };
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

    /// The cell stroke done and on the history: one of the trees' image with the trees it plants and takes away. What happened, for the
    /// status line.
    pub(super) fn release_cells(&mut self, e: &mut Editor) -> Option<String> {
        let stroke = self.cells.release(e)?;
        if stroke.role != wce_terrain::LayerRole::Trees {
            e.docs.find_as_mut::<MapDocument>(stroke.doc)?.push_cells(stroke.command);
            return Some(stroke.said);
        }

        let forest = e.docs.find_as::<MapDocument>(stroke.doc)?.forest().cloned();
        let known = forest.map(|f| self.trees.known_models(e, &f)).unwrap_or_default();
        let (view, trees) = (&self.view, &mut self.trees);
        let mut by = wce_terrain_editor::trees_image::Planting {
            ground: &|x, z| view.ground_so_far(x, z),
            models: &|folder| crate::trees::models_in(&known, folder),
            chance: &mut || trees.chance.next(),
        };
        let done = e.docs.find_as_mut::<MapDocument>(stroke.doc)?.plant_cells(stroke.command, &mut by);
        match done {
            Ok(p) => {
                let mut said = format!("trees: {} planted, {} taken away", p.planted, p.removed);
                if !p.guessed.is_empty() {
                    said += &format!("; {} stand on ground not loaded yet: go there and press To the ground", p.guessed.len());
                    if self.trees.guessed.0 != stroke.doc {
                        self.trees.guessed = (stroke.doc, vec![]);
                    }
                    self.trees.guessed.1.extend(p.guessed);
                }
                if p.without_models > 0 {
                    said += &format!("; {} hexes without a tree: the game has no models for their kind", p.without_models);
                }
                Some(said)
            }
            Err(err) => {
                e.status(&format!("Terrain: the image is painted, but no trees planted: {err}"), true);
                None
            }
        }
    }

    /// The trees painted where the ground was not read yet, that still stand.
    fn guessed_trees(&self, e: &Editor) -> Vec<wce_terrain::forest::TreeId> {
        let (doc, ids) = &self.trees.guessed;
        let forest = e.docs.find_as::<MapDocument>(self.shown).filter(|_| *doc == self.shown).and_then(|d| d.forest());
        forest.map_or_else(Vec::new, |f| ids.iter().copied().filter(|&id| f.tree(id).is_some()).collect())
    }

    /// Puts those of them on the ground whose ground is read now.
    pub(super) fn trees_to_ground(&mut self, e: &mut Editor) -> Result<String, String> {
        let (ids, view) = (self.guessed_trees(e), &self.view);
        let ground = |x, z| Some(view.ground_so_far(x, z)).filter(|g| g.1).map(|g| g.0);
        let put = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?.trees_to_ground(&ids, &ground)?;
        self.trees.guessed.1.retain(|id| !put.contains(id));
        let left = ids.len() - put.len();
        let more = if left > 0 { format!("; {left} are where the ground is not loaded yet") } else { String::new() };
        Ok(format!("{} trees put on the ground{more}", put.len()))
    }

    /// Those trees, under the Trees layer's settings.
    pub(super) fn draw_guessed_trees(&mut self, e: &mut Editor) {
        let n = self.guessed_trees(e).len();
        if n == 0 {
            return;
        }
        gui::separator_text("To the ground");
        gui::text_wrapped(&format!("{n} painted before the ground under them was loaded: they may float or sink."));
        let tip = "Those near the view, whose ground is loaded now";
        let label = format!("{}  To the ground", icons::ARROW_DOWN_TO_LINE);
        if styled::wide_button(&label, gui::content_region_avail().x, true, tip) {
            let said = self.trees_to_ground(e);
            crate::armies::Armies::say(e, said);
        }
    }

    /// What the cell brush asks of the ground, once the view has it.
    pub(super) fn ready_cells(&mut self) {
        if self.cells.steepness.is_none() {
            self.cells.steepness = self.steepness();
            self.cells.dry = self.dry();
        }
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
                if let Some(m) = self.release_cells(e) {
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
        let nogo = d.model().and_then(|m| m.layers.iter().position(|(r, _)| *r == wce_terrain::LayerRole::NoGo));
        if nogo.is_some_and(|k| touched.iter().any(|t| t.0 == k)) {
            self.areas.nogo_painted();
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

    /// Gives a battle map without a no-go map one made from its tiles, and paints on it.
    pub(crate) fn new_nogo(&mut self, e: &mut Editor) -> Result<String, String> {
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?;
        self.cells.layer = d.make_nogo()?;
        let l = d.cell_layer(self.cells.layer).expect("just made");
        let count = |what| l.cells().iter().filter(|&&i| wce_terrain::nogo::Allowed::of(l.palette()[usize::from(i)]) == what).count();
        let (land, sea) = (count(wce_terrain::nogo::Allowed::Land), count(wce_terrain::nogo::Allowed::Sea));
        Ok(format!("a no-go map made: {land} cells for land battles, {sea} for sea battles, {} for none", l.cells().len() - land - sea))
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
        if let Some(at) = paint.last {
            self.paint.last_end = Some((paint.doc, paint.role, at));
        }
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

    /// The outlines on the ground of what a chip of the tiles' has the button for: what the button takes, the tiles placed one by one, the big tiles that would break.
    pub(super) fn follow_cell_marks(&mut self, e: &mut Editor) {
        use crate::cell_marks::Shape;
        let mut marks = vec![];
        self.fill_told.clear();
        if self.tiles.is_some() && self.shown != 0 {
            let at = self.pointed_cell(e);
            if self.cells.on {
                self.ready_cells();
            }
            if let Some(d) = e.docs.find_as::<MapDocument>(self.shown) {
                if let Some(t) = at.filter(|_| self.cells.on).and_then(|at| self.cells.taken(d, at)) {
                    marks.extend(t.of.map(|of| (of, crate::armies::SELECTED)));
                    marks.push((t.cells, if self.cells.mode == 3 { crate::armies::SELECTED } else { crate::armies::FITS }));
                    self.fill_told = t.told;
                }
                let placed = if self.tiles == Some(tiles::TilesBy::Place) { self.explicit.marks(d) } else { vec![] };
                marks.extend(placed.into_iter().map(|(rect, c)| (Shape::Rect(rect), u32::from_le_bytes(c))));
            }
            marks.extend(self.big_tiles.iter().map(|b| (Shape::Cells(b.cells.clone()), crate::big_tiles::COLOUR)));
        }
        let frame = self.view.frame();
        self.cell_marks.show(e, self.shown, marks, frame.as_deref(), &|x, z| self.view.ground_at(x, z));
    }

    /// Which cells' corners are over the sea on the shown map's land.
    fn dry(&self) -> Option<crate::cell_paint::Dry> {
        let (lf, frame) = (self.pick.as_ref()?.lf.clone(), self.view.frame()?);
        Some(Arc::new(move |(x, y)| {
            let (x, z) = frame.from_map.apply(x as f64, y as f64 + 1.0);
            lf.height_in(&lf.values.read(), x as f32, z as f32) > frame.sea_y()
        }))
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
            if !self.paint.on {
                return None;
            }

            // Where it is while it is turned or sized with the mouse.
            let at = self.cursor.map(|c| self.brushes.centre(c.0))?;
            let (cx, cy) = self.field_xy(at)?;
            let lf = self.target_lf()?;
            let b = self.brush_at((cx, cy), 1.0);
            let (s, c) = b.rotation.sin_cos();
            let values = lf.values.read();
            let mut o = Overlay { depth_test: false, ..Default::default() };
            // From the brush's own axes to the field.
            let on_ground = |u: f64, v: f64| {
                let u = u * b.aspect;
                Self::over_field(lf, &values, cx + c * u - s * v, cy + s * u + c * v)
            };
            let gold = overlay_colour(1.0, 0.85, 0.2, 1.0);
            if let Some((image, angle)) = &b.brush.image {
                wce_tool_ui::image::image_outline(image, b.brush.radius, *angle, &on_ground, &mut o);
            } else {
                let on_ring = |k: u32| {
                    let (s, c) = (f64::from(k) / 64.0 * std::f64::consts::TAU).sin_cos();
                    on_ground(c * b.brush.radius, s * b.brush.radius)
                };
                (0..64).for_each(|k| o.line(on_ring(k), on_ring(k + 1), gold));
            }

            // Ctrl + Shift: the straight stroke a click would paint.
            let from = self.paint.last_end.filter(|l| (l.0, l.1) == (self.shown, self.role())).map(|l| l.2);
            if let Some((x, y)) = from.filter(|_| gui::io().KeyShift && gui::io().KeyCtrl && self.paint.kind != SculptBrush::Stamp) {
                let n = ((cx - x).hypot(cy - y) / 2.0).ceil().clamp(1.0, 400.0);
                let on_way = |k: usize| {
                    let f = k as f64 / n;
                    Self::over_field(lf, &values, x + (cx - x) * f, y + (cy - y) * f)
                };
                (0..n as usize).for_each(|k| o.line(on_way(k), on_way(k + 1), gold));
            }
            Some(o)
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

    /// The dial of the brush's picture while the mouse turns it.
    pub(super) fn draw_sculpt_turn(&self, e: &Editor, origin: gui::Vec2) {
        if let Some(lf) = self.target_lf().filter(|_| self.paint.on) {
            // The picture's y goes down the rows, which is south.
            let k = self.sample_kept() as f32;
            self.brushes.draw_turn(e, origin, (lf.step / k, -lf.dz() / k));
        }
    }

    /// The brush's settings in the Inspector, as the Tile tool's, and what is this map's.
    pub(super) fn inspect_sculpt(&mut self, e: &mut Editor) -> bool {
        if !self.paint.on {
            return false;
        }

        let b = self.paint.kind;
        if styled::inspector_header(&format!("{}  {} brush", b.icon(), b.label()), b.tip()) {
            self.sculpt(e, None);
            return true;
        }

        let row = styled::row("Heights", "Which of the map's heights the brush shapes");
        let tips = ["The land's heights", "The sea bed's, under the sea tiles"];
        if let Some(i) = styled::segmented_tips("lf_field", &["Land", "Sea bed"], &tips, Some(usize::from(self.paint.sea)), row.width) {
            self.paint.sea = i == 1;
        }
        if self.paint.sea && self.sea_mirror.is_none() {
            gui::text_wrapped("This map has no sea bed to shape (no lf_sea_heights.tif).");
        }

        let ranges = ranges(self.paint.across);
        self.brushes.radius_row(&ranges);
        self.brushes.sculpt_rows(b, &ranges);
        if b == SculptBrush::Flatten && !self.paint.sea && e.docs.find_as::<MapDocument>(self.shown).is_some_and(has_bedding) {
            let row =
                styled::row("Flatten for", "The heights the game's battle maps keep under some tiles. For a swamp or a lake use Level");
            let now = BEDDING.iter().position(|h| (h.metres - self.brushes.brush.flatten_height).abs() < 0.005);
            if let Some(i) = styled::segmented_tips("bedding", &BEDDING.map(|h| h.label), &BEDDING.map(|h| h.tip), now, row.width) {
                self.brushes.brush.flatten_height = BEDDING[i].metres;
            }
        }
        self.brushes.shape_rows::<TerrainSettings>(e);
        let slider = |label: &str, tip: &str, v: &mut f32, lo: f32, hi: f32, format: &str| {
            let row = styled::row(label, tip);
            gui::set_next_item_width(row.width);
            gui::slider_float(&format!("##lf{label}"), v, lo, hi, format);
        };
        slider("Stretch", "How much wider than long the brush is (1: round)", &mut self.paint.aspect, 0.1, 10.0, "%.2f");
        slider("Rotation", "Of a stretched brush", &mut self.paint.rotation_deg, -180.0, 180.0, "%.0f deg");
        gui::separator_text("Stroke");
        let tip = "The most between two dabs along the way, as a part of the radius";
        slider("Spacing", tip, &mut self.paint.spacing, 0.05, 1.0, "%.2f");
        let tip = format!("The map cell under the mouse and its height; the heights have a sample every {:.1} m", self.sample_metres());
        styled::row("Cursor", &tip);
        gui::text_disabled(&self.cursor_line().unwrap_or_else(|| "-".to_owned()));
        true
    }

    /// The Map menu: what is done to the heights of the whole map or of a piece of it.
    pub(super) fn draw_map_menu(&mut self, e: &mut Editor) {
        if !gui::begin_menu("Map") {
            return;
        }

        let there = e.docs.find_as::<MapDocument>(self.shown);
        let (read, paint) = there.map_or((false, false), |d| (d.land_region_field().is_ok(), d.lf_field(LfRole::Land).is_some()));
        if gui::menu_item(&format!("{}  Heights as a picture...", icons::IMAGE), None, false, read) {
            self.lf_region.open = true;
        }
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("A piece of the land's heights written to a 16-bit grayscale PNG, or read from one.");
        }
        if gui::menu_item(&format!("{}  Apply the tiles' height patches", icons::MOUNTAIN), None, false, paint && self.painting.is_none()) {
            match self.apply_lf_patches(e) {
                Ok(m) => e.status(&format!("LF patches: {m}"), false),
                Err(err) => e.status(&err, true),
            }
        }
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "The cliff and sea tiles' own heights (lf_mask.tif) pressed into the land's, as Terry's Apply Per-Tile LF Patches.",
            );
        }
        gui::end_menu();
    }
}

/// The key held while a click takes the height under it for Flatten.
pub(super) const EYEDROPPER: &str = "terrain.eyedropper";

/// A brush's shortcut.
pub(super) fn sculpt_key(b: SculptBrush) -> &'static str {
    match b {
        SculptBrush::Raise => "terrain.brush.raise",
        SculptBrush::Lower => "terrain.brush.lower",
        SculptBrush::Smooth => "terrain.brush.smooth",
        SculptBrush::Flatten => "terrain.brush.flatten",
        SculptBrush::Level => "terrain.brush.level",
        SculptBrush::Noise => "terrain.brush.noise",
        SculptBrush::Stamp => "terrain.brush.stamp",
        SculptBrush::Terrace => "terrain.brush.terrace",
        SculptBrush::Pinch => "terrain.brush.pinch",
    }
}
