//! What the tiles' chips' button would take, outlined on the ground before it is pressed: the cells of the brush, the rectangle or the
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

/// A mark as lines on the ground (`ground`: the height at a point of the frame).
fn lines((shape, rgba): &Mark, frame: &Frame, ground: &dyn Fn(f64, f64) -> f32) -> Vec<OverlayVertex> {
    let at = |x: f64, y: f64| {
        let (fx, fz) = frame.from_map.apply(x, y);
        Float3::new(fx as f32, ground(fx, fz) + 1.0, fz as f32)
    };
    let mut out = vec![];
    for (a, b) in shape.edges() {
        // Halfway too, for the ground's relief.
        let (a, b) = ((a.0 as f64, a.1 as f64), (b.0 as f64, b.1 as f64));
        let points = [at(a.0, a.1), at((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5), at(b.0, b.1)];
        out.extend([points[0], points[1], points[1], points[2]].map(|p| OverlayVertex { p, rgba: *rgba }));
    }
    out
}

/// Marks laid on the ground: each with its lines, and how far the round that lays them again is. A round takes [`AGAIN`], its marks
/// spread over its frames: the settlements' outlines near the camera, all at once, took 13 ms of a frame.
struct Laid {
    marks: Vec<(Mark, Vec<OverlayVertex>)>,
    round: std::time::Instant,
    next: usize,
}

impl Laid {
    fn new() -> Self {
        Self { marks: vec![], round: std::time::Instant::now(), next: 0 }
    }

    /// Takes these marks in: those there already keep their lines. Whether anything changed.
    fn follow(&mut self, marks: Vec<Mark>, lay: &dyn Fn(&Mark) -> Vec<OverlayVertex>) -> bool {
        if self.marks.len() == marks.len() && self.marks.iter().zip(&marks).all(|(was, m)| was.0 == *m) {
            return false;
        }

        let mut had = std::mem::take(&mut self.marks);
        let of = |m: Mark| match had.iter().position(|(was, _)| *was == m) {
            Some(i) => had.swap_remove(i),
            None => {
                let l = lay(&m);
                (m, l)
            }
        };
        self.marks = marks.into_iter().map(of).collect();
        self.next = self.next.min(self.marks.len());
        true
    }

    /// Lays again the marks that are due `elapsed` into the round. Whether any came out otherwise.
    fn again(&mut self, elapsed: std::time::Duration, lay: &dyn Fn(&Mark) -> Vec<OverlayVertex>) -> bool {
        let n = self.marks.len();
        let due = ((elapsed.as_secs_f64() / AGAIN.as_secs_f64()) * n as f64) as usize;
        let mut changed = false;
        while self.next < due.min(n) {
            let (mark, was) = &mut self.marks[self.next];
            let l = lay(mark);
            changed |= l.len() != was.len() || l.iter().zip(was.iter()).any(|(a, b)| a.p != b.p);
            *was = l;
            self.next += 1;
        }

        if self.next >= n {
            (self.round, self.next) = (std::time::Instant::now(), 0);
        }
        changed
    }
}

#[derive(Default)]
pub struct CellMarks {
    drawn: Option<(DocumentId, Laid)>,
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

        let lay = |m: &Mark| lines(m, frame, ground);
        let mut laid = self.drawn.take().filter(|(d, _)| *d == doc).map_or_else(Laid::new, |(_, l)| l);
        let elapsed = laid.round.elapsed();
        let changed = laid.follow(marks, &lay) | laid.again(elapsed, &lay);
        if changed || !there {
            let all = laid.marks.iter().flat_map(|(_, l)| l.iter().copied()).collect();
            let overlay = Payload::Overlay(Overlay { lines: all, depth_test: false, ..Default::default() });
            if there {
                e.scene.update_payload(self.layer.1, overlay);
            } else {
                let layer = e.scene.add_layer(doc, "cells marked");
                self.layer = (layer, e.scene.add(layer, Float4x4::IDENTITY, overlay, SourceRef { doc, item: u64::MAX }));
            }
        }
        self.drawn = Some((doc, laid));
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

    #[test]
    fn marks_are_laid_again_a_few_at_a_time() {
        use std::cell::Cell as Count;
        let (count, height) = (Count::new(0), Count::new(0.0));
        let lay = |_: &Mark| {
            count.set(count.get() + 1);
            vec![OverlayVertex { p: Float3::new(0.0, height.get(), 0.0), rgba: 0 }]
        };
        let laid_in = |f: &mut dyn FnMut() -> bool| {
            count.set(0);
            (f(), count.get())
        };
        let marks = |r: std::ops::Range<i64>| r.map(|k| (Shape::Rect([k, 0, k + 1, 1]), 0)).collect::<Vec<Mark>>();
        let mut l = Laid::new();
        assert_eq!(laid_in(&mut || l.follow(marks(0..10), &lay)), (true, 10));
        assert_eq!(laid_in(&mut || l.follow(marks(0..10), &lay)), (false, 0));
        // One leaves and one comes: that one alone is laid.
        assert_eq!(laid_in(&mut || l.follow(marks(1..11), &lay)), (true, 1));

        // A fifth of the round, a fifth of them; the ground raised under them shows by the round's end.
        assert_eq!(laid_in(&mut || l.again(AGAIN / 5, &lay)), (false, 2));
        height.set(3.0);
        assert_eq!(laid_in(&mut || l.again(AGAIN, &lay)), (true, 8));
        assert_eq!(laid_in(&mut || l.again(AGAIN, &lay)), (true, 10));
        assert!(l.marks.iter().all(|(_, v)| v[0].p.y == 3.0));
    }
}
