//! What the Tiles page's button would take, outlined on the ground before it is pressed: the cells of the brush, the rectangle or the
//! fill, the tile about to be placed and those placed already; and the big tiles a stroke would break (`big_tiles`).

use std::collections::HashSet;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, Overlay, OverlayVertex, Payload, SourceRef};
use wce_tile_editor::tile_document::context::Frame;

/// A cell of the map.
pub type Cell = (i64, i64);

/// The outlines are laid on the ground again this often: its tiles come in while they are shown.
const AGAIN: std::time::Duration = std::time::Duration::from_millis(500);

/// Cells outlined together.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// x0, y0, x1, y1; end exclusive.
    Rect([i64; 4]),
    Cells(Arc<HashSet<Cell>>),
}

impl Shape {
    /// Its outer edges, each a cell's side: from a corner to the next.
    fn edges(&self) -> Vec<(Cell, Cell)> {
        match self {
            Self::Rect([x0, y0, x1, y1]) => {
                let across = (*x0..*x1).flat_map(|x| [*y0, *y1].map(|y| ((x, y), (x + 1, y))));
                across.chain((*y0..*y1).flat_map(|y| [*x0, *x1].map(|x| ((x, y), (x, y + 1))))).collect()
            }
            Self::Cells(cells) => cells
                .iter()
                .flat_map(|&(x, y)| {
                    [
                        ((x, y - 1), (x, y), (x + 1, y)),
                        ((x, y + 1), (x, y + 1), (x + 1, y + 1)),
                        ((x - 1, y), (x, y), (x, y + 1)),
                        ((x + 1, y), (x + 1, y), (x + 1, y + 1)),
                    ]
                })
                .filter(|(beside, ..)| !cells.contains(beside))
                .map(|(_, a, b)| (a, b))
                .collect(),
        }
    }
}

/// A shape and its colour (an overlay's).
pub type Mark = (Shape, u32);

/// The marks as lines on the ground (`ground`: the height at a point of the frame).
fn lines(marks: &[Mark], frame: &Frame, ground: &dyn Fn(f64, f64) -> f32) -> Vec<OverlayVertex> {
    let at = |x: f64, y: f64| {
        let (fx, fz) = frame.from_map.apply(x, y);
        Float3::new(fx as f32, ground(fx, fz) + 1.0, fz as f32)
    };
    let mut out = vec![];
    for (shape, rgba) in marks {
        for (a, b) in shape.edges() {
            // Halfway too, for the ground's relief.
            let (a, b) = ((a.0 as f64, a.1 as f64), (b.0 as f64, b.1 as f64));
            let points = [at(a.0, a.1), at((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5), at(b.0, b.1)];
            out.extend([points[0], points[1], points[1], points[2]].map(|p| OverlayVertex { p, rgba: *rgba }));
        }
    }
    out
}

#[derive(Default)]
pub struct CellMarks {
    drawn: Option<(DocumentId, Vec<Mark>, std::time::Instant)>,
    layer: (LayerId, EntityId),
}

impl CellMarks {
    /// Shows these marks, none for none.
    pub fn show(&mut self, e: &mut Editor, doc: DocumentId, marks: Vec<Mark>, frame: Option<&Frame>, ground: &dyn Fn(f64, f64) -> f32) {
        let there = e.scene.layer(self.layer.0).is_some();
        let Some(frame) = frame.filter(|_| !marks.is_empty()) else {
            if there {
                e.scene.remove_layer(self.layer.0);
            }
            (self.layer, self.drawn) = ((0, 0), None);
            return;
        };
        if there && self.drawn.as_ref().is_some_and(|(d, was, at)| *d == doc && *was == marks && at.elapsed() < AGAIN) {
            return;
        }

        let overlay = Payload::Overlay(Overlay { lines: lines(&marks, frame, ground), depth_test: false, ..Default::default() });
        if there {
            e.scene.update_payload(self.layer.1, overlay);
        } else {
            let layer = e.scene.add_layer(doc, "cells marked");
            self.layer = (layer, e.scene.add(layer, Float4x4::IDENTITY, overlay, SourceRef { doc, item: u64::MAX }));
        }
        self.drawn = Some((doc, marks, std::time::Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_is_outlined_by_its_outer_edges() {
        let rect = Shape::Rect([2, 3, 5, 5]);
        let cells = Shape::Cells(Arc::new((3..5).flat_map(|y| (2..5).map(move |x| (x, y))).collect()));
        let set = |s: &Shape| s.edges().into_iter().collect::<HashSet<_>>();
        assert_eq!((rect.edges().len(), set(&rect)), (10, set(&cells)));

        // A hole has edges too.
        let ring = Shape::Cells(Arc::new((0..9).map(|k| (k % 3, k / 3)).filter(|c| *c != (1, 1)).collect()));
        assert_eq!(ring.edges().len(), 16);
    }
}
