//! The brush that gives a campaign map's hexes to a region: the selected settlement's, or a sea's. What a stroke would give is marked
//! while it is drawn; a stroke is one step of the map's history (`wce_terrain_io::attila::map_source::edits::give`).

use std::collections::HashSet;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Filters, Item};
use wce_editor::tool::{ViewportEvent, ViewportEventKind};
use wce_editor::{gui, icons, styled};
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, Overlay, OverlayVertex, Payload, SourceRef};
use wce_terrain::hex_grid::Grid;
use wce_terrain::map_hex::MapHex;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::lands::Lands;
use wce_terrain_io::attila::map_source::edits;
use wce_terrain_io::attila::places::Places;
use wce_tile_editor::tile_document::context::Frame;

use crate::armies::{Cell, FITS, SELECTED, hex_edge};
use crate::armies_ui::picker;
use crate::rows;

const MOST: i32 = 24;

/// What is marked is laid on the ground again this often: its tiles come in while it is shown.
const AGAIN: std::time::Duration = std::time::Duration::from_millis(500);

struct Stroke {
    region: String,
    hexes: HashSet<usize>,
    last: Cell,
}

/// What the marks are of: the map's document and state, the region, the hex under the cursor, the stroke's hexes, the radius.
type Of = (DocumentId, u64, String, Option<Cell>, usize, i32);

/// Hexes' outer edges: the hex and the side of each.
type Outline = Vec<(Cell, usize)>;

pub struct Borders {
    /// The left button paints.
    pub on: bool,
    pub radius: i32,

    /// The region that gets the hexes; none: the selected settlement's.
    to: Option<String>,
    stroke: Option<Stroke>,

    /// The region's outline, of a state of the map.
    outline: Option<((DocumentId, u64, String), Arc<Outline>)>,
    drawn: Option<(Of, std::time::Instant)>,
    marks: (LayerId, EntityId),
}

impl Default for Borders {
    fn default() -> Self {
        Self { on: false, radius: 3, to: None, stroke: None, outline: None, drawn: None, marks: (0, 0) }
    }
}

fn grid(m: &MapHex) -> Grid {
    Grid { width: m.width, height: m.height }
}

/// The hexes within `radius` steps of one.
pub fn disc(g: Grid, at: Cell, radius: u32) -> impl Iterator<Item = usize> {
    let middle = g.at(at.0, at.1);
    let columns = at.0.saturating_sub(radius)..=(at.0 + radius).min(g.width - 1);
    let rows = move || at.1.saturating_sub(radius + 1)..=(at.1 + radius + 1).min(g.height - 1);
    columns.flat_map(move |c| rows().map(move |r| g.at(c, r))).filter(move |&h| g.distance(h, middle) <= radius)
}

/// The sides of a set of hexes that face hexes out of it.
fn outline(g: Grid, hexes: impl Iterator<Item = usize>, inside: impl Fn(usize) -> bool) -> Outline {
    let sides = |h: usize| g.around(h).into_iter().enumerate().filter(|(_, n)| n.is_none_or(|n| !inside(n))).map(|(d, _)| d);
    hexes.flat_map(|h| sides(h).map(|d| ((g.column(h), g.row(h)), d)).collect::<Vec<_>>()).collect()
}

impl Borders {
    pub fn stop(&mut self) {
        (self.on, self.stroke) = (false, None);
    }

    pub fn painting(&self) -> bool {
        self.stroke.is_some()
    }

    fn region<'a>(&'a self, selected: Option<&'a str>) -> Option<&'a str> {
        self.to.as_deref().or(selected)
    }

    /// The brush's button and settings, in the selected settlement's page.
    pub fn draw(&mut self, e: &Editor, doc: DocumentId, filters: &mut Filters, lands: &Lands, selected: &str) {
        let Some(m) = e.docs.find_as::<MapDocument>(doc).and_then(|d| d.hexes()) else { return };
        let tip =
            "Drag on the map to give its hexes to this region, whoever has them now. Towns keep the land they stand on. Esc leaves it";
        let width = gui::content_region_avail().x;
        if styled::toggle_button("paint_borders", &format!("{}  Paint its borders", icons::BRUSH), self.on, width, tip) {
            self.on = !self.on;
            (self.to, self.stroke) = (None, None);
        }
        if !self.on {
            return;
        }
        rows::int("Radius", "The brush's, in hexes", &mut self.radius, 0, MOST);
        let row = styled::inspector_row("Give to", "This region, or a sea: seas have no settlement to select");
        let name = |key: &str| format!("{}  {key}", lands.region(key));
        let items = || {
            let seas = m.sea_regions.iter().map(String::as_str);
            std::iter::once(selected).chain(seas).map(|k| Item { key: k.to_owned(), name: name(k) }).collect()
        };
        if let Some(to) = picker(filters, "borders_to", &name(self.region(Some(selected)).unwrap_or(selected)), items, row.width) {
            self.to = Some(to).filter(|t| t != selected);
        }
    }

    /// The left button's events while the brush is on, over `hex`. What was done, when a stroke ends.
    pub fn input(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        ev: &ViewportEvent,
        hex: Option<Cell>,
        selected: Option<&str>,
        lands: &Lands,
    ) -> Option<Result<String, String>> {
        use ViewportEventKind as K;
        match ev.kind {
            K::Press => {
                let (region, at) = (self.region(selected)?.to_owned(), hex?);
                self.stroke = Some(Stroke { region, hexes: HashSet::new(), last: at });
                self.stroke_to(e, doc, at)
            }
            K::Drag => self.stroke_to(e, doc, hex?),
            K::Release => {
                let s = self.stroke.take()?;
                Some(Self::give(e, doc, &s.region, &s.hexes.into_iter().collect::<Vec<_>>(), lands)).filter(|s| *s != Ok(String::new()))
            }
            _ => None,
        }
    }

    /// The brush along the way from where it was to `to`.
    fn stroke_to(&mut self, e: &Editor, doc: DocumentId, to: Cell) -> Option<Result<String, String>> {
        let m = e.docs.find_as::<MapDocument>(doc)?.hexes()?;
        let s = self.stroke.as_mut()?;
        let index = match edits::region_index(m, &s.region) {
            Ok(i) => i,
            Err(why) => {
                self.stroke = None;
                return Some(Err(why));
            }
        };
        let (g, from) = (grid(m), s.last);
        let steps = from.0.abs_diff(to.0).max(from.1.abs_diff(to.1)).max(1);
        let along =
            |a: u32, b: u32, k: u32| (f64::from(a) + (f64::from(b) - f64::from(a)) * f64::from(k) / f64::from(steps)).round() as u32;
        for k in 0..=steps {
            let at = (along(from.0, to.0, k), along(from.1, to.1, k));
            s.hexes.extend(disc(g, at, self.radius.max(0) as u32).filter(|&h| edits::takes(m, index, h)));
        }
        s.last = to;
        None
    }

    /// Gives hexes to a region. What was done; empty for nothing.
    pub fn give(e: &mut Editor, doc: DocumentId, region: &str, hexes: &[usize], lands: &Lands) -> Result<String, String> {
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let name = lands.region(region);
        let given = d.edit_land(&format!("land for {name}"), |m, _| edits::give(m, region, hexes))?;
        Ok(if given == 0 { String::new() } else { format!("{given} hexes are {name}'s now") })
    }

    /// The marks on the ground: the region's outline, the brush's, and that of what the stroke gives.
    pub fn update(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        selected: Option<&str>,
        hover: Option<Cell>,
        places: Option<&Places>,
        frame: Option<&Frame>,
        ground: &dyn Fn(f64, f64) -> f32,
    ) {
        let found = e.docs.find_as::<MapDocument>(doc).filter(|_| self.on).and_then(|d| Some((d.hexes()?.clone(), d.hexes_revision())));
        let region = self.stroke.as_ref().map(|s| s.region.clone()).or_else(|| self.region(selected).map(str::to_owned));
        let ((Some((m, revision)), Some(region)), (Some(places), Some(frame))) = ((found, region), (places, frame)) else {
            return self.clear(e);
        };
        let of: Of = (doc, revision, region, hover, self.stroke.as_ref().map_or(0, |s| s.hexes.len()), self.radius);
        if self.drawn.as_ref().is_some_and(|(was, at)| *was == of && at.elapsed() < AGAIN) && e.scene.layer(self.marks.0).is_some() {
            return;
        }

        let g = grid(&m);
        let key = (doc, revision, of.2.clone());
        if self.outline.as_ref().is_none_or(|(k, _)| *k != key) {
            let index = edits::region_index(&m, &key.2).ok();
            let mine = |h: usize| m.cells[h].region() == index;
            self.outline = Some((key, Arc::new(outline(g, (0..m.cells.len()).filter(|&h| mine(h)), mine))));
        }
        let brush: HashSet<usize> = hover.map(|at| disc(g, at, self.radius.max(0) as u32).collect()).unwrap_or_default();
        let round = outline(g, brush.iter().copied(), |h| brush.contains(&h));
        let given = self.stroke.as_ref().map(|s| outline(g, s.hexes.iter().copied(), |h| s.hexes.contains(&h))).unwrap_or_default();

        let mut out = Overlay { depth_test: false, ..Default::default() };
        let own = self.outline.as_ref().map(|(_, o)| o.clone()).unwrap_or_default();
        for (edges, rgba) in [(&*own, SELECTED), (&round, SELECTED), (&given, FITS)] {
            let points = edges.iter().flat_map(|&(cell, side)| hex_edge(places, frame, ground, cell, side));
            out.lines.extend(points.map(|p: Float3| OverlayVertex { p, rgba }));
        }
        if e.scene.layer(self.marks.0).is_none() {
            let layer = e.scene.add_layer(doc, "campaign borders' brush");
            let source = SourceRef { doc, item: u64::MAX };
            self.marks = (layer, e.scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(out), source));
        } else {
            e.scene.update_payload(self.marks.1, Payload::Overlay(out));
        }
        self.drawn = Some((of, std::time::Instant::now()));
    }

    fn clear(&mut self, e: &mut Editor) {
        if self.marks.0 != 0 {
            e.scene.remove_layer(self.marks.0);
            (self.marks, self.drawn, self.outline) = ((0, 0), None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disc_of_hexes_and_its_outline() {
        let g = Grid { width: 20, height: 20 };
        for (radius, hexes, sides) in [(0, 1, 6), (1, 7, 18), (3, 37, 42)] {
            for at in [(9, 9), (10, 9)] {
                let d: HashSet<usize> = disc(g, at, radius).collect();
                assert_eq!((d.len(), outline(g, d.iter().copied(), |h| d.contains(&h)).len()), (hexes, sides));
            }
        }
        assert_eq!(disc(g, (0, 0), 1).count(), 3);
    }
}
