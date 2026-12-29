//! The area brush (`tile_document::area_brush`): every closed polygon can be painted instead of clicked. While a closed shape is drawn
//! (the Create panel, a holder's buttons, a biome) **Paint** makes a left drag grow the shape of that kind under the mouse, or make a new
//! one with the draft's values; Ctrl + drag takes away. A selected closed polygon's **Paint its shape** grows or cuts that one. The stroke
//! shows the area as it will be, filled and outlined on the ground. A biome is painted with a soft brush instead (docs/plans/biome_painting.md):
//! its plants and textures themselves show as the stroke goes.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons};
use wce_foundation::math::Float3;
use wce_scene::render_scene::{Overlay, OverlayVertex, overlay_colour};
use wce_tile::biome_mask::{Brush, Spray};
use wce_tile_editor::tile_document::TileDocument;
use wce_tile_editor::tile_document::area_brush::{NewArea, paintable_kind, stroke_cell};

use crate::gesture::Gesture;
use crate::styled;
use crate::tool::{TileMode, TileTool, document, document_id, primary};

/// The brush's radius at first, metres.
pub const DEFAULT_RADIUS: f32 = 12.0;

/// How much of a biome's brush is falloff, at first.
const DEFAULT_SOFTNESS: f32 = 0.5;

/// How fast a biome's brush paints, at first: of [`SPRAY_RATE`].
const DEFAULT_STRENGTH: f32 = 0.5;

/// How many times a biome's density its brush gives in a second at full strength, and what the click itself gives, in seconds.
const SPRAY_RATE: f32 = 6.0;
const CLICK: f32 = 0.06;

/// The area brush's state, shared by every closed type.
pub struct AreaBrushUi {
    /// Closed shapes being drawn are painted (else their points are clicked).
    pub paint: bool,

    /// The selected closed polygon's shape is painted.
    pub reshape: bool,

    /// The radius (0: the default).
    pub radius: f32,

    /// A biome's brush: how much of its radius is falloff (0..1), and how fast it paints (0..1).
    pub softness: f32,
    pub strength: f32,

    /// The selected lake's cliff banks are painted (docs/plans/shore_biomes.md, step 6: the cliff brush): a left drag along its shore
    /// makes it a cliff, Ctrl + drag takes it off.
    pub cliffs: bool,

    pub(crate) stroke: Option<AreaStroke>,
}

impl Default for AreaBrushUi {
    fn default() -> Self {
        Self {
            paint: false,
            reshape: false,
            radius: 0.0,
            softness: DEFAULT_SOFTNESS,
            strength: DEFAULT_STRENGTH,
            cliffs: false,
            stroke: None,
        }
    }
}

/// A biome's stroke: its spray over the area's strength so far, where along the dabs it has got, and (a new area) the biome and the seed.
struct SoftStroke {
    spray: Spray,
    sprayed: usize,
    biome: String,
    seed: u64,
}

/// A stroke: taking away or adding, the area it works on (none: a new one) and its outline when it began, the dabs so far (world metres),
/// and what it shows: the area as the stroke leaves it, filled and outlined on the ground (made again as dabs come).
pub(crate) struct AreaStroke {
    erase: bool,

    /// A lake's cliff brush stroke (`area`: the lake), not an area's.
    cliff: bool,
    area: Option<usize>,
    points: Vec<(f32, f32)>,
    dabs: Vec<(f32, f32)>,
    soft: Option<SoftStroke>,
    fill: Vec<OverlayVertex>,
    outline: Vec<OverlayVertex>,
}

/// The stroke's colours: the area it leaves, filled and outlined.
fn stroke_fill() -> u32 {
    overlay_colour(0.3, 0.95, 0.45, 0.22)
}

fn stroke_line() -> u32 {
    overlay_colour(0.35, 1.0, 0.5, 1.0)
}

/// How far over the ground the stroke is drawn, metres.
const LIFT: f32 = 0.3;

impl TileTool {
    pub(crate) fn area_radius(&self) -> f32 {
        if self.area_brush.radius > 0.0 { self.area_brush.radius } else { DEFAULT_RADIUS }
    }

    /// The brush a biome is painted with (`erase`: taken away).
    pub(crate) fn biome_brush(&self, erase: bool) -> Brush {
        let b = &self.area_brush;
        Brush { radius: self.area_radius(), softness: b.softness.clamp(0.0, 1.0), strength: b.strength.clamp(0.05, 1.0), erase }
    }

    /// Whether what the area brush paints now is a biome: the draft, or the selected area whose shape is painted.
    pub(crate) fn painting_biome(&self, e: &Editor) -> bool {
        if let Some(sel) = self.reshaped_area(e) {
            let d = document_id(e).and_then(|id| e.docs.find_as::<TileDocument>(id));
            return d.is_some_and(|d| d.tile().tscene().get(sel, wce_tile::biomes::BIOME_ATTR).is_some_and(|b| !b.is_empty()));
        }

        self.painting_draft() && self.draft.as_ref().is_some_and(|d| d.attrs.contains_key(wce_tile::biomes::BIOME_ATTR))
    }

    /// Whether the shape being drawn is a closed one that can be painted.
    pub(crate) fn draft_paintable(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| {
            paintable_kind(&d.kind, d.attrs.get("name").map(String::as_str), d.attrs.get("polygon_shape").map(String::as_str))
                && (d.kind != "AI_HINT_POLYGON_INSTANCE"
                    || wce_tile_editor::tile_document::ai_hint_closed(d.attrs.get("hint_type").map(String::as_str)))
        })
    }

    /// The closed shape being drawn is painted.
    pub(crate) fn painting_draft(&self) -> bool {
        self.drawing && self.area_brush.paint && self.draft_paintable()
    }

    /// The selected polygon whose shape is painted (Paint its shape on, a closed one, nothing drawn or placed).
    pub(crate) fn reshaped_area(&self, e: &Editor) -> Option<usize> {
        if !self.area_brush.reshape || self.drawing || self.placing.is_some() {
            return None;
        }

        let sel = primary(e)?;
        document_id(e)?;
        let d = e.docs.find_as::<TileDocument>(document_id(e)?)?;
        d.tile().paintable(sel).then_some(sel)
    }

    /// The lake whose cliff banks are painted (Paint cliffs on, a lake alone selected, nothing drawn or placed).
    pub(crate) fn cliff_lake(&self, e: &Editor) -> Option<usize> {
        if !self.area_brush.cliffs || self.drawing || self.placing.is_some() || e.selection.items().len() != 1 {
            return None;
        }

        let sel = primary(e)?;
        let d = e.docs.find_as::<TileDocument>(document_id(e)?)?;
        d.tile().is_lake(sel).then_some(sel)
    }

    /// Whether a left drag in the viewport is the area brush's (Select mode).
    pub(crate) fn area_painting(&self, e: &Editor) -> bool {
        self.mode == TileMode::Select && (self.painting_draft() || self.reshaped_area(e).is_some() || self.cliff_lake(e).is_some())
    }

    /// A stroke begins at the cursor: on the selected polygon (Paint its shape), else on the area of the drawn kind under it (Ctrl: taking
    /// away from it), else a new one.
    pub(crate) fn begin_area_stroke(&mut self, e: &mut Editor, erase: bool) {
        let at = (self.cursor.x, self.cursor.z);
        let r = self.area_radius();
        // A lake's cliff brush: its shore under the brush.
        if let Some(lake) = self.cliff_lake(e) {
            let stroke = AreaStroke {
                erase,
                cliff: true,
                area: Some(lake),
                points: vec![],
                dabs: vec![at],
                soft: None,
                fill: vec![],
                outline: vec![],
            };
            self.area_brush.stroke = Some(stroke);
            self.gesture = Some(Gesture::AreaStroke);
            self.area_stroke_preview(e);
            return;
        }

        let reshaped = self.reshaped_area(e);
        let painting_biome = self.painting_biome(e);
        let brush = self.biome_brush(erase);
        let sel = primary(e);
        let Some(d) = document(e) else { return };
        let target = match reshaped {
            Some(a) => Some((a, d.tile().area_outline(a))),
            None => {
                let Some(draft) = &self.draft else { return };
                let needs_holder = !wce_tile::parents::holders(&draft.kind).is_empty();
                let within = if needs_holder { self.drawing_into(d, sel).ok() } else { None };
                let biome = draft.attrs.contains_key(wce_tile::biomes::BIOME_ATTR);
                let mut areas = d.tile().paint_targets(&draft.kind, biome, within);
                // Nothing grows in an area whose contents were made objects: painting over it makes another.
                if biome {
                    let made = d.tile().biome_areas().into_iter().filter(|a| a.objects).map(|a| a.elem).collect::<Vec<_>>();
                    areas.retain(|a| !made.contains(&a.0));
                }

                let edge = |p: &[(f32, f32)]| wce_tile::biomes::boundary_distance(p, at.0, at.1);
                areas
                    .iter()
                    .find(|a| wce_tile::biomes::inside(&a.1, at.0, at.1))
                    .or_else(|| areas.iter().filter(|a| edge(&a.1) < r).min_by(|a, b| edge(&a.1).total_cmp(&edge(&b.1))))
                    .cloned()
            }
        };

        if erase && target.is_none() {
            self.status = "nothing under the brush to take away from".to_owned();
            return;
        }

        let (area, points) = target.map_or((None, vec![]), |(a, p)| (Some(a), p));
        let soft = painting_biome.then(|| {
            let mut spray = Spray::new(&area.and_then(|a| d.tile().biome_strength(a)).unwrap_or_default());
            spray.paint(at, at, &brush, SPRAY_RATE * CLICK);
            let attr = |k: &str| self.draft.as_ref().and_then(|dr| dr.attrs.get(k)).cloned().unwrap_or_default();
            let soft = SoftStroke {
                spray,
                sprayed: 0,
                biome: attr(wce_tile::biomes::BIOME_ATTR),
                seed: attr(wce_tile::biomes::SEED_ATTR).parse().unwrap_or(1),
            };
            d.show_biome_live(area, &soft.biome, soft.seed, soft.spray.mask());
            soft
        });
        let stroke = AreaStroke { erase, cliff: false, area, points, dabs: vec![at], soft, fill: vec![], outline: vec![] };
        self.area_brush.stroke = Some(stroke);
        self.gesture = Some(Gesture::AreaStroke);
        self.area_stroke_preview(e);
    }

    /// A dab at the cursor, a quarter of the radius from the last one at least; what the stroke shows follows.
    pub(crate) fn area_dab(&mut self, e: &mut Editor) {
        let r = self.area_radius();
        let at = (self.cursor.x, self.cursor.z);
        if let Some(AreaStroke { soft: Some(_), dabs, .. }) = self.area_brush.stroke.as_mut() {
            // Painted each frame, moved or not (`spray_biome`).
            if dabs.last() != Some(&at) {
                dabs.push(at);
            }

            return;
        }

        if let Some(s) = self.area_brush.stroke.as_mut()
            && s.dabs.last().is_none_or(|l| (l.0 - at.0).hypot(l.1 - at.1) >= r * 0.25)
        {
            s.dabs.push(at);
            self.area_stroke_preview(e);
        }
    }

    /// A biome's stroke under way goes on by a frame of `dt` seconds: the brush sprays along the way it went since the last one, or where
    /// it is held.
    pub(crate) fn spray_biome(&mut self, e: &mut Editor, dt: f32) {
        let Some(brush) = self.area_brush.stroke.as_ref().map(|s| self.biome_brush(s.erase)) else { return };
        let Some(AreaStroke { soft: Some(soft), dabs, area, .. }) = self.area_brush.stroke.as_mut() else { return };
        let way = &dabs[soft.sprayed..];
        let long = |w: &[(f32, f32)]| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1);
        let whole = way.windows(2).map(long).sum::<f32>();
        // A frame that hung is not made up for.
        let amount = SPRAY_RATE * dt.min(0.1);
        let mut changed = false;
        if whole > 0.0 {
            for w in way.windows(2) {
                changed |= soft.spray.paint(w[0], w[1], &brush, amount * long(w) / whole);
            }
        } else if let Some(&at) = way.last() {
            changed = soft.spray.paint(at, at, &brush, amount);
        }

        soft.sprayed = dabs.len() - 1;
        if changed && let Some(d) = document(e) {
            d.show_biome_live(*area, &soft.biome, soft.seed, soft.spray.mask());
        }
    }

    /// The stroke under way, in words (a script's check): its dabs and what it shows.
    pub(crate) fn area_stroke_state(&self) -> String {
        self.area_brush.stroke.as_ref().map_or_else(
            || "no stroke".to_owned(),
            |s| format!("{} dab(s), {} fill triangle(s), {} outline segment(s)", s.dabs.len(), s.fill.len() / 3, s.outline.len() / 2),
        )
    }

    /// The stroke under way on tile `id` given up. A biome's leaves nothing; another area's is put into the tile, as its release would
    /// (what [`Self::end_area_stroke`] says).
    pub(crate) fn cancel_area_stroke(&mut self, e: &mut Editor, id: wce_scene::render_scene::DocumentId) -> Result<String, String> {
        if self.area_brush.stroke.as_ref().is_none_or(|s| s.soft.is_none()) {
            return self.end_area_stroke(e);
        }

        self.area_brush.stroke = None;
        if let Some(d) = e.docs.find_as_mut::<TileDocument>(id) {
            d.end_biome_live();
        }

        Ok("biome brush: the stroke was given up".to_owned())
    }

    /// A biome's stroke under way, given up by its key.
    pub(crate) fn biome_stroke_held(&self) -> bool {
        self.area_brush.stroke.as_ref().is_some_and(|s| s.soft.is_some())
    }

    /// The stroke into the tile (`TileDocument::area_stroke`, one undo entry). A new area takes the draft's values, its seeds rolled again
    /// for the next one.
    ///
    /// # Errors
    ///
    /// No tile, nowhere to put a new area (a holder's shape with no holder), or the stroke made nothing.
    pub(crate) fn end_area_stroke(&mut self, e: &mut Editor) -> Result<String, String> {
        // Where it went since the last frame.
        if self.area_brush.stroke.as_ref().is_some_and(|s| s.soft.as_ref().is_some_and(|soft| soft.sprayed + 1 < s.dabs.len())) {
            self.spray_biome(e, e.clock.dt());
        }

        let Some(stroke) = self.area_brush.stroke.take() else { return Ok(String::new()) };
        let radius = self.area_radius();
        if stroke.cliff {
            let (Some(lake), Some(d)) = (stroke.area, document(e)) else { return Err("no lake".to_owned()) };
            return d.lake_cliff_stroke(lake, &stroke.dabs, radius, stroke.erase);
        }

        let sel = primary(e);
        let id = document_id(e).ok_or("no tile is open")?;
        let d = document(e).ok_or("no tile is open")?;
        let out = match stroke.area {
            Some(area) if let Some(soft) = &stroke.soft => {
                let out = d.paint_biome(Some(area), 0, &Default::default(), soft.spray.mask());
                d.end_biome_live();
                out?
            }

            Some(area) => d.area_stroke(Some(area), None, &stroke.dabs, radius, stroke.erase)?,
            None => {
                let made = (|| {
                    let draft = self.draft.clone().ok_or("nothing is being drawn")?;
                    let into = self.drawing_into(d, sel)?;
                    if let Some(soft) = &stroke.soft {
                        return d.paint_biome(None, into, &draft.attrs, soft.spray.mask());
                    }

                    let new = NewArea { kind: &draft.kind, into, key: &draft.key, attrs: &draft.attrs };
                    d.area_stroke(None, Some(new), &stroke.dabs, radius, false)
                })();
                d.end_biome_live();
                let out = made?;
                if let Some(dr) = self.draft.as_mut() {
                    let seeds = dr.attrs.keys().filter(|k| k.ends_with("seed")).cloned().collect::<Vec<_>>();
                    for k in seeds {
                        dr.attrs.insert(k, ((self.random.unit() * 1.0e6) as u32).to_string());
                    }
                }

                out
            }
        };

        // The painted area is the selected one, at once: left to the next frame, the Inspector is drawn without it in between.
        let kept_off = !stroke.erase
            && stroke.soft.as_ref().is_some_and(|s| {
                d.tile().biome_named(&s.biome).is_some_and(|b| b.exclude_zones) && d.tile().in_exclusion_zones(&stroke.dabs)
            });
        let items = d.take_selection_hint();
        let items = items.unwrap_or_else(|| out.first().map(|&a| wce_tile_editor::tile_document::item_of(a)).into_iter().collect());
        self.poly_point = None;
        e.selection.clear();
        for item in items {
            e.selection.add(wce_scene::render_scene::SourceRef { doc: id, item });
        }

        if kept_off {
            return Ok(
                "nothing grows here: it is inside a vegetation exclusion area of the tile (the biome's Keep out of, Exclusion areas)"
                    .to_owned(),
            );
        }

        Ok(match (stroke.erase, stroke.area, out.len()) {
            (true, _, 0) => "area brush: the area went".to_owned(),
            (true, _, n) => format!("area brush: taken away ({n} piece(s) left)"),
            (false, None, _) => "area brush: a new area".to_owned(),
            (false, Some(_), _) => "area brush: the area grown".to_owned(),
        })
    }

    /// The area as the stroke leaves it, on the ground: its cells filled, its outline (as the stroke's end makes it) drawn over them.
    fn area_stroke_preview(&mut self, e: &mut Editor) {
        let radius = self.area_radius();
        let Some(d) = document(e) else { return };
        let Some(s) = self.area_brush.stroke.as_mut().filter(|s| s.soft.is_none()) else { return };
        let t = d.tile();
        let ground = |x: f32, z: f32| Float3::new(x, t.terrain_height(x, z) + LIFT, z);

        // A cliff brush stroke: its path (red taking off), the cliffs' places drawn by the overlay.
        if s.cliff {
            s.fill.clear();
            s.outline.clear();
            let colour = if s.erase { overlay_colour(1.0, 0.35, 0.3, 1.0) } else { stroke_line() };
            for w in s.dabs.windows(2) {
                s.outline.push(OverlayVertex { p: ground(w[0].0, w[0].1), rgba: colour });
                s.outline.push(OverlayVertex { p: ground(w[1].0, w[1].1), rgba: colour });
            }

            return;
        }

        // The same grid as the stroke's end (`TileDocument::area_stroke`): its outlines, filled (their triangles cut until they follow the
        // ground).
        let cell = stroke_cell(radius);
        let outlines = wce_tile::biomes::stroke_outline(&s.points, &s.dabs, radius, s.erase, cell);
        s.fill.clear();
        let colour = stroke_fill();
        for poly in &outlines {
            let mut todo =
                wce_tile::biomes::triangulate(poly).into_iter().map(|t| [poly[t[0]], poly[t[1]], poly[t[2]]]).collect::<Vec<_>>();
            while let Some([a, b, c]) = todo.pop() {
                let long = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).hypot(p.1 - q.1) > 2.0 * cell;
                if long(a, b) || long(b, c) || long(c, a) {
                    let mid = |p: (f32, f32), q: (f32, f32)| ((p.0 + q.0) * 0.5, (p.1 + q.1) * 0.5);
                    let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
                    todo.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
                    continue;
                }

                for p in [a, b, c] {
                    s.fill.push(OverlayVertex { p: ground(p.0, p.1), rgba: colour });
                }
            }
        }

        // The outlines, their edges cut a cell long so that they follow the ground.
        s.outline.clear();
        let colour = stroke_line();
        for poly in &outlines {
            for k in 0..poly.len() {
                let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
                let steps = ((b.0 - a.0).hypot(b.1 - a.1) / cell).ceil().max(1.0) as usize;
                for n in 0..steps {
                    let (t0, t1) = (n as f32 / steps as f32, (n + 1) as f32 / steps as f32);
                    let p = |t: f32| ground(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    s.outline.push(OverlayVertex { p: p(t0), rgba: colour });
                    s.outline.push(OverlayVertex { p: p(t1), rgba: colour });
                }
            }
        }
    }

    /// The stroke under way in the viewport (the brush's circle is the tool's, at the mouse).
    pub(crate) fn area_brush_overlay(&self, o: &mut Overlay) {
        if let Some(s) = self.area_brush.stroke.as_ref() {
            o.triangles.extend_from_slice(&s.fill);
            o.lines.extend_from_slice(&s.outline);
        }
    }

    /// How a closed shape being drawn is drawn: its points clicked, or painted; the brush's radius. Shown above the shape's values.
    pub(crate) fn area_paint_rows(&mut self) {
        if !self.drawing || !self.draft_paintable() {
            return;
        }

        let row = styled::inspector_row(
            "Draw by",
            "Click its points on the ground, or paint it: a left drag grows the area under the mouse or makes a new one, Ctrl + drag takes away.",
        );
        if let Some(i) = styled::segmented("area_draw", &["Click points", "Paint"], Some(usize::from(self.area_brush.paint)), row.width) {
            self.set_area_paint(i == 1);
        }

        if self.area_brush.paint {
            self.area_radius_row(self.scene_unit);
            if self.draft.as_ref().is_some_and(|d| d.attrs.contains_key(wce_tile::biomes::BIOME_ATTR)) {
                self.biome_brush_rows(styled::inspector_row);
            }
        }
    }

    /// Paints the closed shapes being drawn, or clicks their points: the points clicked so far go.
    pub(crate) fn set_area_paint(&mut self, paint: bool) {
        self.area_brush.paint = paint;
        self.draw_pts.clear();
        self.area_brush.reshape = false;
    }

    /// A biome brush's softness and strength; `row_of`: the rows of the panel they are in.
    pub(crate) fn biome_brush_rows(&mut self, row_of: fn(&str, &str) -> styled::Row) {
        let row = row_of("Softness", "How much of the brush fades out towards its rim: the biome thins out there");
        gui::set_next_item_width(row.width);
        gui::slider_float("##biome_softness", &mut self.area_brush.softness, 0.0, 1.0, "%.2f");
        let row = row_of(
            "Strength",
            "How fast the brush paints: plants come in for as long as it is held, and going over a place again fills its gaps, until it \
             is full. Ctrl + drag takes them away as fast",
        );
        gui::set_next_item_width(row.width);
        gui::slider_float("##biome_strength", &mut self.area_brush.strength, 0.05, 1.0, "%.2f");
    }

    /// (`u`: the game's metres in a scene unit, `units.rs`.)
    fn area_radius_row(&mut self, u: f32) {
        let row = styled::inspector_row("Radius", "The brush's radius (Ctrl + click to type).");
        let mut r = self.area_radius();
        gui::set_next_item_width(row.width);
        if crate::units::slider_m("##area_radius", &mut r, u, 2.0, 200.0, "%.1f m") {
            self.area_brush.radius = r;
        }
    }

    /// The selected lake's cliff banks on its shore while its cliff brush is on: a short post at each place of them.
    pub(crate) fn lake_cliff_overlay(&self, e: &Editor, t: &wce_tile_editor::tile_document::Tile, o: &mut Overlay) {
        let Some(lake) = self.cliff_lake(e) else { return };
        let colour = overlay_colour(1.0, 0.55, 0.15, 1.0);
        for p in t.lake_cliff_places(lake) {
            let (x, z) = (p[0] as f32, p[1] as f32);
            let y = t.terrain_height(x, z);
            o.line(Float3::new(x, y, z), Float3::new(x, y + 3.0, z), colour);
        }
    }

    /// A lake alone selected (its height patch on): Paint cliffs (left drag along its shore makes it a cliff bank, Ctrl + drag takes it
    /// off) and the brush's radius.
    pub(crate) fn inspect_lake_cliffs(&mut self, e: &mut Editor) {
        if self.drawing || self.placing.is_some() {
            return;
        }

        let Some(sel) = primary(e) else { return };
        let one = e.selection.items().len() == 1;
        let Some(d) = document(e) else { return };
        if !one || !d.tile().is_lake(sel) {
            return;
        }

        gui::separator_text("Cliff banks");
        let w = gui::content_region_avail().x;
        if styled::toggle_button(
            "lake_cliffs",
            &format!("{}  Paint cliffs", icons::BRUSH),
            self.area_brush.cliffs,
            w,
            "Left drag along the lake's shore in the viewport (Select mode): makes it a cliff bank; Ctrl + drag takes it off. Its cliffs \
             show as orange posts. The first stroke starts from where they stand now (its steep banks, or all round)",
        ) {
            self.area_brush.cliffs = !self.area_brush.cliffs;
            if self.area_brush.cliffs {
                self.area_brush.reshape = false;
            }
        }

        if self.area_brush.cliffs {
            self.area_radius_row(self.scene_unit);
        }
    }

    /// A selected closed polygon: Paint its shape (left drag grows it, Ctrl + drag cuts it) and the brush's radius.
    pub(crate) fn inspect_area_reshape(&mut self, e: &mut Editor) {
        if self.drawing || self.placing.is_some() {
            return;
        }

        let Some(sel) = primary(e) else { return };
        let one = e.selection.items().len() == 1;
        let Some(d) = document(e) else { return };
        if !one || !d.tile().paintable(sel) {
            return;
        }

        gui::separator_text("Shape");
        let w = gui::content_region_avail().x;
        if styled::toggle_button(
            "area_reshape",
            &format!("{}  Paint its shape", icons::BRUSH),
            self.area_brush.reshape,
            w,
            "Left drag in the viewport (Select mode): grows it under the brush; Ctrl + drag cuts it (what is cut off in pieces becomes copies of it)",
        ) {
            self.area_brush.reshape = !self.area_brush.reshape;
            if self.area_brush.reshape {
                self.area_brush.cliffs = false;
            }
        }

        if self.area_brush.reshape {
            self.area_radius_row(self.scene_unit);
            if self.painting_biome(e) {
                self.biome_brush_rows(styled::inspector_row);
            }
        }
    }
}
