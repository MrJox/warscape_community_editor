//! Painting the cell layers of a kit map, or of a map of Attila's packs (its made from its placements; docs/plans/terrain_editor.md,
//! Phase 4): the tile map (tile sets, tiles, variations by their colours in the tile database), the climates and the other layers, with
//! a brush (round or square), a rectangle, a flood fill and a picker, in
//! the Map panel or on the ground of the 3D view, all of them on steep ground alone when asked (`Slopes`). A stroke is one step on the map's history (`CellStrokeCommand`).

use crate::rows;
use std::collections::HashSet;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::DocumentId;
use wce_terrain::LayerRole;
use wce_terrain::cell_edit::CellStroke;
use wce_terrain::cells::Rgba;
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::cells::CellStrokeCommand;
use wce_tile::battle_map::tile_db::TileDatabase;

use crate::cell_marks::{Cell, Shape};
use crate::picker::{Picker, role_name};

/// The most cells a fill is outlined over before it is made.
const FILL_MOST: usize = 40_000;

/// What the tile database's colours name, as the list is split.
const KINDS: [&str; 3] = ["Sets", "Tiles", "Variations"];
const KIND_TIPS: [&str; 3] =
    ["A kind of ground: the map picks tiles of the set that fit", "One tile, in any of its variations", "One variation of a tile"];

/// A colour that can be painted: its name and which of [`KINDS`] it is (0 for the other layers').
struct Entry {
    name: String,
    colour: Rgba,
    kind: usize,
}

/// Painting on steep ground alone.
pub struct Slopes {
    pub on: bool,

    /// Degrees, as the map is seen.
    pub from: f32,

    /// The tile sets that tiles of more than a cell or linked ones make (mountains, roads, rivers, coasts) are left as they are.
    pub keep: bool,
}

/// What [`CellPaint::taken`] goes by: the layer, the tool, the cell, the rectangle dragged, the brush, a stroke going on, the slopes.
type Seen = (usize, i32, Cell, Option<[i64; 4]>, (i32, bool), bool, (bool, u32, bool));

/// What the button takes ([`CellPaint::taken`]).
#[derive(Clone, Debug)]
pub struct Taken {
    pub cells: Shape,

    /// The brush, the rectangle or the fill, when only a part of it is steep enough.
    pub of: Option<Shape>,

    /// How much a fill takes.
    pub told: String,
}

/// How steep a cell is, in degrees.
pub type Steepness = Arc<dyn Fn(Cell) -> f32>;

/// A stroke being painted.
struct Painting {
    doc: DocumentId,
    layer: usize,
    stroke: CellStroke,
    last: (i64, i64),
    start: (i64, i64),
}

pub struct CellPaint {
    pub on: bool,

    /// The layer's index in the model, the tool (0 brush, 1 rectangle, 2 fill, 3 pick), the brush's radius in cells (0: one cell) and shape.
    pub layer: usize,
    pub mode: i32,
    pub radius: i32,
    pub round: bool,
    pub colour: Rgba,
    picker: Picker,

    /// The palette list of a layer (document, layer): names and colours.
    entries: Option<(DocumentId, usize, Vec<Entry>)>,
    kind: usize,
    painting: Option<Painting>,
    pub slopes: Slopes,

    /// The ground's slopes, of the view (set by the tool; none: no view).
    pub steepness: Option<Steepness>,

    /// The cells a fill from the cell under the cursor takes (none: too many to outline), and that cell; until the cells change.
    fill: Option<(usize, Cell, Option<Arc<HashSet<Cell>>>)>,

    /// What [`Self::taken`] said last, and of what; until the cells change.
    seen: Option<(Seen, Option<Taken>)>,

    /// The rectangle being dragged (cells, inclusive corners), for the Map panel to outline.
    pub dragging: Option<[i64; 4]>,
}

impl Default for CellPaint {
    fn default() -> Self {
        Self {
            on: false,
            layer: 0,
            mode: 0,
            radius: 2,
            round: true,
            colour: [0, 0, 0, 255],
            picker: Picker::default(),
            entries: None,
            kind: 0,
            painting: None,
            slopes: Slopes { on: false, from: 15.0, keep: true },
            steepness: None,
            fill: None,
            seen: None,
            dragging: None,
        }
    }
}

fn rgba(c: [f32; 3]) -> Rgba {
    [c[0] as u8, c[1] as u8, c[2] as u8, 255]
}

/// What can be painted on a layer: the tile database's tile sets, tiles and variations (the tile map), its climates, else the colours the
/// layer has.
fn palette(db: &TileDatabase, role: &LayerRole, used: &[Rgba]) -> Vec<Entry> {
    let entry = |kind: usize, name: String, colour: Rgba| Entry { name, colour, kind };
    match role {
        LayerRole::TileMap => {
            let mut out = vec![entry(0, "nothing".to_owned(), [0, 0, 0, 255])];
            out.extend(db.sets.iter().map(|s| entry(0, s.name.clone(), rgba(s.colour))));
            // (A tile without a colour of its own cannot be named by the map.)
            let named = |c: [f32; 3]| c.iter().all(|v| *v >= 0.0) && c != [0.0; 3];
            for t in &db.tiles {
                if named(t.colour) {
                    out.push(entry(1, t.location.clone(), rgba(t.colour)));
                }
                let variations = t.variations.iter().filter(|v| named(v.colour));
                out.extend(variations.map(|v| entry(2, format!("{}\\{}", t.location, v.location), rgba(v.colour))));
            }

            out
        }

        LayerRole::Climate => db.climates.iter().map(|c| entry(0, c.name.clone(), rgba(c.colour))).collect(),
        _ => used.iter().map(|c| entry(0, format!("{}, {}, {}", c[0], c[1], c[2]), *c)).collect(),
    }
}

/// The colours of the tile map that name plain ground: the sets with tiles of one cell and none that link to others, but the sea.
fn plain_ground(db: &TileDatabase) -> HashSet<[u8; 3]> {
    let of = |s: usize| db.tiles.iter().filter(move |t| t.set == Some(s));
    let plain = |s: &usize| {
        db.sets[*s].name != "sea"
            && of(*s).any(|t| (t.width, t.height) == (1, 1))
            && of(*s).all(|t| t.links.is_empty() && t.link_targets.is_empty())
    };
    (0..db.sets.len()).filter(plain).map(|s| rgba(db.sets[s].colour)).map(|c| [c[0], c[1], c[2]]).collect()
}

fn capital(name: &str) -> String {
    let mut c = name.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

impl CellPaint {
    /// A stroke is being painted (the button not released yet).
    pub fn stroke_open(&self) -> bool {
        self.painting.is_some()
    }

    /// The section in the Terrain panel. Whether BOB's fill of the whole map was asked for.
    pub fn draw_section(&mut self, e: &mut Editor, doc: DocumentId) -> bool {
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return false };
        let Some(m) = d.model() else {
            gui::text_disabled("This map is read-only.");
            self.on = false;
            return false;
        };

        if m.built && !wce_terrain_io::built::painted(m) {
            gui::text_wrapped(
                "A map of a game without kit maps (Rome 2) is edited in its built form: its tiles as Placements, its heights with the brush of the Heights page.",
            );
            self.on = false;
            return false;
        }

        if m.layers.is_empty() {
            gui::text_disabled("This map has no cell layers.");
            return false;
        }

        let names: Vec<String> = m.layers.iter().map(|(r, _)| capital(&role_name(r))).collect();
        self.layer = self.layer.min(names.len() - 1);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut k = self.layer as i32;
        let tip = format!("What is painted: each layer is a picture of the map, a pixel a cell\n{}", m.layers[self.layer].1.path);
        if rows::choice("Layer", &tip, &mut k, &refs) {
            self.layer = k.max(0) as usize;
        }

        let width = gui::content_region_avail().x;
        let tools = [
            format!("{}  Brush", icons::BRUSH),
            format!("{}  Area", icons::SQUARE_DASHED),
            format!("{}  Fill", icons::LAND_PLOT),
            format!("{}  Pick", icons::PIPETTE),
        ];
        let tips = [
            "Drag to paint, on the ground or in the Map panel",
            "Drag a rectangle from corner to corner",
            "A click paints all the cells of one colour that touch",
            "A click takes the colour that is there",
        ];
        if let Some(i) = styled::segmented_tips("cell_tool", &tools.each_ref().map(String::as_str), &tips, Some(self.mode as usize), width)
        {
            self.mode = i as i32;
        }
        if self.mode == 0 {
            rows::int("Radius", "The brush's, in cells", &mut self.radius, 0, 64);
            let row = styled::row("Shape", "");
            if let Some(i) = styled::segmented("cell_shape", &["Round", "Square"], Some(usize::from(!self.round)), row.width) {
                self.round = i == 0;
            }
        }

        let (role, layer) = (&m.layers[self.layer].0, m.layers[self.layer].1.get());
        if self.mode != 3 {
            self.draw_slopes(matches!(role, LayerRole::TileMap));
        }

        // What it paints with.
        if self.entries.as_ref().is_none_or(|(dd, l, _)| *dd != doc || *l != self.layer) {
            let used: Vec<Rgba> = layer.histogram().into_iter().map(|(i, _)| layer.palette()[usize::from(i)]).collect();
            self.entries = Some((doc, self.layer, palette(&d.db, role, &used)));
        }

        gui::separator_text("Paint with");
        let entries = &self.entries.as_ref().expect("made above").2;
        let colour = self.colour;
        let current = entries.iter().find(|e| e.colour[..3] == colour[..3]);
        crate::picker::swatch(colour);
        gui::text_wrapped(current.map_or("a colour this map gives no meaning", |e| &e.name));
        if entries.iter().any(|e| e.kind > 0)
            && let Some(i) = styled::segmented_tips("cell_kind", &KINDS, &KIND_TIPS, Some(self.kind), width)
        {
            self.kind = i;
        }
        let kind = if entries.iter().any(|e| e.kind == self.kind) { self.kind } else { 0 };
        let shown: Vec<&Entry> = entries.iter().filter(|e| e.kind == kind).collect();
        let list = shown.iter().map(|e| (e.name.as_str(), Some(e.colour)));
        let picked = self.picker.draw("cells", "Search", 220.0, list, |i| shown[i].colour[..3] == colour[..3]);
        if let Some(i) = picked {
            self.colour = shown[i].colour;
        }

        if m.built {
            self.picker.end();
            return false;
        }

        gui::separator_text("The whole map");
        let own = d.kit_fill.as_ref().is_some_and(|f| f.local);
        let tip = format!(
            "Now: {}\nAn edit chooses again only the tiles at it. This chooses every tile of the map again, as the Assembly Kit's BOB would \
             from the images: the whole map changes, and the tiles chosen here before are dropped",
            if own { "this map's own tiles" } else { "the tiles BOB chooses" }
        );
        let again = styled::wide_button(&format!("{}  Choose every tile again", icons::REFRESH_CW), width, true, &tip);
        self.picker.end();
        again
    }

    /// The rows of [`Slopes`].
    fn draw_slopes(&mut self, tiles: bool) {
        rows::switch("Only on slopes", "Leaves flatter ground as it is: rock on the hillsides, not on the fields", &mut self.slopes.on);
        if self.slopes.on {
            rows::float("Steeper than", "Degrees, as the map is seen", &mut self.slopes.from, 1.0, 80.0, "%.0f\u{b0}");
            if tiles {
                let tip = "Paints over plain ground alone: roads, rivers, coasts, mountains and other tiles of several cells stay";
                rows::switch("Keep roads, rivers and mountains", tip, &mut self.slopes.keep);
            }
        }
    }

    /// Whether a cell may be painted (all of them, unless [`Slopes`] is on).
    fn takes(&self, d: &MapDocument, layer: usize) -> impl Fn(&wce_terrain::cells::CellLayer, i64, i64) -> bool + use<> {
        let steep = self.steepness.clone().filter(|_| self.slopes.on).map(|s| (s, self.slopes.from));
        let tiles = d.model().and_then(|m| m.layers.get(layer)).is_some_and(|(r, _)| matches!(r, LayerRole::TileMap));
        let plain = (self.slopes.on && self.slopes.keep && tiles).then(|| plain_ground(&d.db));
        move |l, x, y| {
            let inside = x >= 0 && y >= 0 && x < i64::from(l.width()) && y < i64::from(l.height());
            inside
                && plain.as_ref().is_none_or(|p| {
                    let c = l.colour(x as u32, y as u32);
                    p.contains(&[c[0], c[1], c[2]])
                })
                && steep.as_ref().is_none_or(|(s, from)| s((x, y)) >= *from)
        }
    }

    /// The cells of a layer changed: what a fill takes is looked for again.
    pub fn cells_changed(&mut self) {
        (self.fill, self.seen) = (None, None);
    }

    /// The cells a fill from `at` takes, looked for again when it is not one of those found last.
    fn fill_at(&mut self, d: &MapDocument, at: Cell) -> Option<Arc<HashSet<Cell>>> {
        let known = self
            .fill
            .as_ref()
            .is_some_and(|(layer, from, cells)| *layer == self.layer && (*from == at || cells.as_ref().is_some_and(|c| c.contains(&at))));
        if !known {
            let l = d.cell_layer(self.layer)?;
            let (x, y) = (u32::try_from(at.0).ok()?, u32::try_from(at.1).ok()?);
            self.fill = Some((self.layer, at, CellStroke::flooded(l, x, y, FILL_MOST).map(Arc::new)));
        }
        self.fill.as_ref().and_then(|f| f.2.clone())
    }

    /// What the button would paint at `at`, or does now, to outline.
    pub fn taken(&mut self, d: &MapDocument, at: Cell) -> Option<Taken> {
        let slopes = (self.slopes.on, self.slopes.from.to_bits(), self.slopes.keep);
        let key = (self.layer, self.mode, at, self.dragging, (self.radius, self.round), self.painting.is_some(), slopes);
        if self.seen.as_ref().is_none_or(|s| s.0 != key) {
            let found = self.look(d, at);
            self.seen = Some((key, found));
        }
        self.seen.as_ref().and_then(|s| s.1.clone())
    }

    fn look(&mut self, d: &MapDocument, at: Cell) -> Option<Taken> {
        let taken = |cells: Shape, told: String| Some(Taken { cells, of: None, told });
        let l = d.cell_layer(self.layer)?;
        let on_map = |c: Cell| c.0 >= 0 && c.1 >= 0 && c.0 < i64::from(l.width()) && c.1 < i64::from(l.height());
        if !on_map(at) && self.painting.is_none() {
            return None;
        }

        let one = Shape::Rect([at.0, at.1, at.0 + 1, at.1 + 1]);
        let (whole, told) = match self.mode {
            3 => return taken(one, String::new()),
            2 if self.painting.is_some() => return None,
            2 => match self.fill_at(d, at) {
                Some(c) => {
                    let told = if c.len() == 1 { "Fills 1 cell".to_owned() } else { format!("Fills {} cells", c.len()) };
                    (Shape::Cells(c), told)
                }
                None => return taken(one, format!("Fills more than {FILL_MOST} cells")),
            },
            _ => {
                let rect = self.reach(at)?;
                if self.mode == 0 && self.round && self.radius > 0 {
                    let cells = (rect[1]..rect[3]).flat_map(|y| (rect[0]..rect[2]).map(move |x| (x, y)));
                    (Shape::Cells(Arc::new(cells.filter(|&c| self.paints(at, c)).collect())), String::new())
                } else {
                    (Shape::Rect(rect), String::new())
                }
            }
        };
        if !self.slopes.on {
            return taken(whole, told);
        }

        // Of those, the steep ones.
        let takes = self.takes(d, self.layer);
        let cells: HashSet<Cell> = match &whole {
            Shape::Rect([x0, y0, x1, y1]) => {
                (*y0..*y1).flat_map(|y| (*x0..*x1).map(move |x| (x, y))).filter(|&(x, y)| takes(l, x, y)).collect()
            }
            Shape::Cells(c) => c.iter().copied().filter(|&(x, y)| takes(l, x, y)).collect(),
        };
        let told = if self.mode == 2 { format!("Fills {} cells of {}", cells.len(), told.trim_start_matches("Fills ")) } else { told };
        Some(Taken { cells: Shape::Cells(Arc::new(cells)), of: Some(whole), told })
    }

    /// The left button pressed on cell `at` of the shown map. Whether a gesture started (the tool owns it until release).
    pub fn press(&mut self, e: &mut Editor, doc: DocumentId, at: (i64, i64)) -> bool {
        let Some(d) = e.docs.find_as_mut::<MapDocument>(doc) else { return false };
        let Some(l) = d.cell_layer(self.layer) else { return false };
        if at.0 < 0 || at.1 < 0 || at.0 >= i64::from(l.width()) || at.1 >= i64::from(l.height()) {
            return false;
        }

        // The picker takes the colour and is done.
        if self.mode == 3 {
            self.colour = l.colour(at.0 as u32, at.1 as u32);
            return true;
        }

        self.painting = Some(Painting { doc, layer: self.layer, stroke: CellStroke::default(), last: at, start: at });
        match self.mode {
            1 => self.dragging = Some([at.0, at.1, at.0, at.1]),
            2 if self.slopes.on => {
                let all = {
                    let l = e.docs.find_as::<MapDocument>(doc).and_then(|d| d.cell_layer(self.layer));
                    l.and_then(|l| CellStroke::flooded(l, at.0 as u32, at.1 as u32, usize::MAX)).unwrap_or_default()
                };
                let area = all
                    .iter()
                    .fold([at.0, at.1, at.0 + 1, at.1 + 1], |a, c| [a[0].min(c.0), a[1].min(c.1), a[2].max(c.0 + 1), a[3].max(c.1 + 1)]);
                self.apply_in(e, area, |x, y| all.contains(&(x, y)));
            }
            2 => self.apply(e, |s, l, c| s.flood(l, at.0 as u32, at.1 as u32, c)),
            _ => self.dab(e, at),
        }

        true
    }

    /// The cells (their box, end exclusive) the button would paint at `at`, or does now; none for the fill and the picker.
    pub fn reach(&self, at: (i64, i64)) -> Option<[i64; 4]> {
        match self.mode {
            0 => {
                let r = i64::from(self.radius.max(0));
                Some([at.0 - r, at.1 - r, at.0 + r + 1, at.1 + r + 1])
            }
            1 => Some(self.dragging.map_or([at.0, at.1, at.0 + 1, at.1 + 1], |[x0, y0, x1, y1]| [x0, y0, x1 + 1, y1 + 1])),
            _ => None,
        }
    }

    /// Whether the button at `at` paints a cell of its `reach`.
    pub fn paints(&self, at: (i64, i64), cell: (i64, i64)) -> bool {
        let Some([x0, y0, x1, y1]) = self.reach(at) else { return false };
        if cell.0 < x0 || cell.1 < y0 || cell.0 >= x1 || cell.1 >= y1 {
            return false;
        }
        self.mode != 0 || !self.round || wce_terrain::cell_edit::in_round_brush(self.radius.max(0) as u32, cell.0 - at.0, cell.1 - at.1)
    }

    /// The button held over cell `at`: the brush along the way from the last cell, the rectangle's corner.
    pub fn drag(&mut self, e: &mut Editor, at: (i64, i64)) {
        let Some(p) = self.painting.as_mut() else { return };
        match self.mode {
            0 => {
                let from = p.last;
                p.last = at;
                let n = (at.0 - from.0).abs().max((at.1 - from.1).abs());
                for k in 1..=n {
                    let (x, y) = (from.0 + (at.0 - from.0) * k / n, from.1 + (at.1 - from.1) * k / n);
                    self.dab(e, (x, y));
                }
            }

            1 => {
                let s = p.start;
                self.dragging = Some([s.0.min(at.0), s.1.min(at.1), s.0.max(at.0), s.1.max(at.1)]);
            }

            _ => {}
        }
    }

    /// The button released: the rectangle painted, the stroke onto the history. What happened, for the status line.
    pub fn release(&mut self, e: &mut Editor) -> Option<String> {
        if let (1, Some(r)) = (self.mode, self.dragging.take()) {
            self.apply_in(e, [r[0], r[1], r[2] + 1, r[3] + 1], |_, _| true);
        }

        let p = self.painting.take()?;
        let d = e.docs.find_as_mut::<MapDocument>(p.doc)?;
        let role = d.model().and_then(|m| m.layers.get(p.layer)).map(|(r, _)| role_name(r)).unwrap_or_default();
        let record = p.stroke.finish(d.cell_layer(p.layer)?)?;
        let (rect, kb) = (record.rect, record.bytes() / 1024);
        let watch = d.cells.clone();
        d.push_cells(CellStrokeCommand { layer: p.layer, name: format!("paint {role}"), record: Arc::new(record), watch });
        Some(format!("{role}: cells {} .. {} x {} .. {} painted, the record keeps {kb} KB", rect[0], rect[2], rect[1], rect[3]))
    }

    /// The brush at a cell.
    fn dab(&mut self, e: &mut Editor, at: Cell) {
        let (r, round) = (self.radius.max(0), self.round);
        let area = [at.0, at.1].map(|c| c - i64::from(r));
        let side = i64::from(2 * r + 1);
        self.apply_in(e, [area[0], area[1], area[0] + side, area[1] + side], |x, y| {
            !round || wce_terrain::cell_edit::in_round_brush(r as u32, x - at.0, y - at.1)
        });
    }

    /// Paints the cells of `area` (end exclusive) where `inside` says, those that may be ([`Self::takes`]).
    fn apply_in(&mut self, e: &mut Editor, area: [i64; 4], inside: impl Fn(i64, i64) -> bool) {
        let Some(d) = self.painting.as_ref().and_then(|p| e.docs.find_as::<MapDocument>(p.doc)) else { return };
        let takes = self.takes(d, self.layer);
        let Some(l) = d.cell_layer(self.layer) else { return };
        // Decided before the first of them is painted.
        let cells: HashSet<Cell> = if self.slopes.on {
            let (x1, y1) = (area[2].min(i64::from(l.width())), area[3].min(i64::from(l.height())));
            let all = (area[1].max(0)..y1).flat_map(|y| (area[0].max(0)..x1).map(move |x| (x, y)));
            all.filter(|&(x, y)| inside(x, y) && takes(l, x, y)).collect()
        } else {
            HashSet::new()
        };
        let slopes = self.slopes.on;
        self.apply(e, |s, l, c| s.paint_where(l, area, c, |x, y| if slopes { cells.contains(&(x, y)) } else { inside(x, y) }));
    }

    /// An edit of the stroke's layer with the current colour; what it changed goes to the document's watch.
    fn apply(&mut self, e: &mut Editor, f: impl FnOnce(&mut CellStroke, &mut wce_terrain::cells::CellLayer, Rgba) -> Option<[u32; 4]>) {
        let colour = self.colour;
        let Some(p) = self.painting.as_mut() else { return };
        let Some(d) = e.docs.find_as_mut::<MapDocument>(p.doc) else { return };
        let watch = d.cells.clone();
        let Some(l) = d.cell_layer_mut(p.layer) else { return };
        if let Some(rect) = f(&mut p.stroke, l, colour) {
            watch.note(p.layer, rect);
        }
    }

    pub fn painting(&self) -> bool {
        self.painting.is_some()
    }
}
