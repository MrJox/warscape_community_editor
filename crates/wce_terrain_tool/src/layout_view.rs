//! A campaign map's layout guide in the 3D view (Terry's `CampaignLayoutDrawer`, docs/re/terry.md): the cells of `layout_map.png` whose
//! colour `layout_map_legend.xml` lists (Terry places a guide model on each) outlined on the ground in their colour, within a radius of
//! the camera's target, square by square: the camera brings and takes squares, an edit of the layer or of the land under it draws the
//! squares it touched again. The layer itself is painted in the Map panel.
//! DEVIATION: outlines, not Terry's guide models (101 251 cells of `main_attila_map` hold the purple one).

use std::collections::HashMap;

use crate::rows;
use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, Overlay, OverlayVertex, Payload, SourceRef, overlay_colour};
use wce_terrain::LayerRole;
use wce_terrain_editor::MapDocument;
use wce_tile_editor::tile_document::context::Frame;

/// The legend: a colour and its guide model.
pub type Legend = Vec<([u8; 3], String)>;

/// `layout_map_legend.xml`: `<layout_map_entry color="r;g;b">model</layout_map_entry>` lines.
pub fn parse_legend(text: &str) -> Legend {
    let mut out = vec![];
    for part in text.split("<layout_map_entry").skip(1) {
        let Some(c) = part.split("color=\"").nth(1).and_then(|r| r.split('"').next()) else { continue };
        let rgb: Vec<u8> = c.split(';').filter_map(|v| v.trim().parse().ok()).collect();
        let model = part.split('>').nth(1).and_then(|r| r.split('<').next()).unwrap_or("").trim().to_owned();
        if let [r, g, b] = rgb[..] {
            out.push(([r, g, b], model));
        }
    }

    out
}

/// The side of a square (cells).
const SQUARE: i64 = 16;

/// A square's outlines (none: it has no guide cell) and its guide cells.
type Square = (Option<EntityId>, usize);

pub struct LayoutView {
    pub on: bool,

    /// Cells within this of the camera's target are outlined.
    pub radius_cells: u32,
    legend: Option<Legend>,
    layer: LayerId,
    doc: DocumentId,
    squares: HashMap<(i64, i64), Square>,

    /// The cells changed since (x0, y0, x1, y1; end exclusive).
    changed: Vec<[i64; 4]>,
    pub cells_drawn: usize,
}

impl Default for LayoutView {
    fn default() -> Self {
        Self { on: true, radius_cells: 96, legend: None, layer: 0, doc: 0, squares: HashMap::new(), changed: vec![], cells_drawn: 0 }
    }
}

impl LayoutView {
    /// The legend from the projects' kit layout, then the Assembly Kits (`editor_working_data/Terry/layout_map_legend.xml`); none found:
    /// empty.
    fn legend(&mut self, e: &Editor) -> &Legend {
        self.legend.get_or_insert_with(|| {
            crate::tool::kit_roots(e)
                .iter()
                .filter_map(|r| r.parent())
                .map(|k| k.join("editor_working_data/Terry/layout_map_legend.xml"))
                .find_map(|p| std::fs::read(p).ok())
                .map(|b| parse_legend(&String::from_utf8_lossy(&b)))
                .unwrap_or_default()
        })
    }

    /// The layer or the land changed on these cells.
    pub fn cells_changed(&mut self, cells: [i32; 4]) {
        if !self.squares.is_empty() {
            self.changed.push(cells.map(i64::from));
        }
    }

    pub fn update(&mut self, e: &mut Editor, doc: DocumentId, frame: Option<std::sync::Arc<Frame>>) {
        let Some(frame) = frame.filter(|_| self.on) else { return self.clear(e) };
        if self.doc != doc || self.layer != 0 && e.scene.layer(self.layer).is_none() {
            self.clear(e);
            self.doc = doc;
        }
        if self.legend(e).is_empty() {
            return;
        }
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return self.clear(e) };
        let Some(layout) = d.model().and_then(|m| m.layer(&LayerRole::Layout)).map(|l| l.get()) else { return self.clear(e) };
        let tf = d.terry_frame;
        let (w, h) = (layout.width(), layout.height());
        let target = e.viewport.camera().target;
        let (tx, tz) = tf.from_frame(f64::from(target.x), f64::from(target.z));
        let (cx, cy) = tf.cell_of(tx, tz, w, h);
        let square = |c: i64| c.div_euclid(SQUARE);
        let r = i64::from(self.radius_cells);
        let around = |c: f64, size: u32| {
            let c = square(c.floor() as i64) * SQUARE;
            square((c - r).max(0))..square((c + r).min(i64::from(size)) + SQUARE - 1)
        };
        let (across, down) = (around(cx, w), around(cy, h));
        let near = |s: &(i64, i64)| across.contains(&s.0) && down.contains(&s.1);
        let mut gone: Vec<EntityId> = self.squares.extract_if(|s, _| !near(s)).filter_map(|(_, s)| s.0).collect();
        // A cell's outline has its neighbours' colours.
        for [x0, y0, x1, y1] in self.changed.drain(..) {
            for y in square(y0 - 1)..=square(y1) {
                for x in square(x0 - 1)..=square(x1) {
                    gone.extend(self.squares.remove(&(x, y)).and_then(|s| s.0));
                }
            }
        }
        e.scene.remove_ids(&gone);
        let missing: Vec<(i64, i64)> =
            down.clone().flat_map(|y| across.clone().map(move |x| (x, y))).filter(|s| !self.squares.contains_key(s)).collect();
        if missing.is_empty() && gone.is_empty() {
            return;
        }

        // The legend's colour of a cell (its index), none for the others and outside the map.
        let legend = self.legend.as_deref().unwrap_or_default();
        let wanted = |x: i64, y: i64| -> Option<usize> {
            if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
                return None;
            }

            let c = layout.colour(x as u32, y as u32);
            legend.iter().position(|(rgb, _)| rgb[..] == c[..3])
        };
        let corner = |x: i64, y: i64| {
            let (px, pz) = tf.of_cell(x as f64, y as f64, w, h);
            let (fx, fz) = tf.to_frame(px, pz);
            wce_foundation::math::Float3::new(fx as f32, frame.lift(fx, fz) + 1.5, fz as f32)
        };
        let outlines = |(sx, sy): (i64, i64)| {
            let (mut lines, mut cells) = (vec![], 0);
            for (x, y) in (0..SQUARE * SQUARE).map(|i| (sx * SQUARE + i % SQUARE, sy * SQUARE + i / SQUARE)) {
                let Some(k) = wanted(x, y) else { continue };
                cells += 1;
                let c = legend[k].0;
                let colour = overlay_colour(f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0);
                // The sides facing a cell of another colour.
                for (nx, ny, a, b) in [
                    (x, y - 1, (x, y), (x + 1, y)),
                    (x, y + 1, (x, y + 1), (x + 1, y + 1)),
                    (x - 1, y, (x, y), (x, y + 1)),
                    (x + 1, y, (x + 1, y), (x + 1, y + 1)),
                ] {
                    if wanted(nx, ny) != Some(k) {
                        lines.push(OverlayVertex { p: corner(a.0, a.1), rgba: colour });
                        lines.push(OverlayVertex { p: corner(b.0, b.1), rgba: colour });
                    }
                }
            }
            (lines, cells)
        };
        let drawn: Vec<_> = missing.into_iter().map(|s| (s, outlines(s))).collect();

        if self.layer == 0 {
            self.layer = e.scene.add_layer(doc, "layout guide");
        }
        for (s, (lines, cells)) in drawn {
            let id = (!lines.is_empty()).then(|| {
                let o = Overlay { lines, depth_test: false, pickable: false, ..Default::default() };
                e.scene.add(self.layer, Float4x4::IDENTITY, Payload::Overlay(o), SourceRef { doc, item: u64::MAX })
            });
            self.squares.insert(s, (id, cells));
        }
        self.cells_drawn = self.squares.values().map(|s| s.1).sum();
    }

    pub fn clear(&mut self, e: &mut Editor) {
        if self.layer != 0 {
            e.scene.remove_layer(self.layer);
        }

        (self.layer, self.cells_drawn) = (0, 0);
        self.squares.clear();
        self.changed.clear();
    }

    /// The section's lines (in the Terry entities section of a campaign map).
    /// Whether a map has the layer.
    pub fn has(e: &Editor, doc: DocumentId) -> bool {
        e.docs.find_as::<MapDocument>(doc).and_then(|d| d.model()).is_some_and(|m| m.layer(&LayerRole::Layout).is_some())
    }

    pub fn draw_controls(&mut self) {
        let tip = "layout_map.png's legend colours (layout_map_legend.xml) outlined on the ground; the layer is painted with the Layout chip, on the left";
        rows::switch("Layout guide", tip, &mut self.on);
        if self.on {
            let mut r = self.radius_cells as f32;
            if rows::float("Guide within", "How far from the camera, in cells", &mut r, 16.0, 512.0, "%.0f") {
                self.radius_cells = r as u32;
            }

            gui::text_disabled(&format!(
                "{} guide cells drawn; legend: {} colours",
                self.cells_drawn,
                self.legend.as_ref().map_or(0, Vec::len)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn legend() {
        let l = super::parse_legend(
            "<layout_map>\n\t<layout_map_entry color=\"0;0;255\">a/blue.rigid_model_v2</layout_map_entry>\n\t<layout_map_entry color=\"150;0;255\">b</layout_map_entry>\n</layout_map>",
        );
        assert_eq!(l, vec![([0, 0, 255], "a/blue.rigid_model_v2".to_owned()), ([150, 0, 255], "b".to_owned())]);
    }
}
