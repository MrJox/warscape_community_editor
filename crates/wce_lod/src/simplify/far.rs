//! The last way down of a far LOD of what stands in the landscape, by what it looks like: the next step is the one that changes the
//! pictures least for each triangle it saves. So hidden faces go first, for nothing, and of a hundred loose parts those that show least.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::Simplifier;
use crate::geom::Mesh;
use crate::pictures::{Pictures, Pose};

/// What the quadrics' cost counts beside the pictures: it decides between steps that look the same.
const SHAPE: f64 = 0.3;

/// Parts of more triangles never go as one: they would be looked at again and again, whole.
const LARGE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    /// A class onto another.
    Collapse(u32, u32),
    Face(u32),
    Part(u32),
}

/// A step's cost for each triangle it saves, the vertices it moves, and the triangles that change or go.
type Priced = (f64, Vec<(u32, u32)>, Vec<u32>);

pub(crate) struct Far {
    simplifier: Simplifier,
    pictures: Pictures,

    /// Priced when they were pushed: looked at again when their turn comes.
    heap: BinaryHeap<Reverse<(u64, Step)>>,
    parts: Vec<Vec<u32>>,
}

/// Costs in order, as integers; a step may also mend something.
fn key(cost: f64) -> u64 {
    (cost + 1.0).max(0.0).to_bits()
}

impl Far {
    /// Goes on from where the simplifier is. `whole` is what the LOD should look like, `still` its triangles that stay as they are.
    pub fn new(mut simplifier: Simplifier, whole: &Mesh, still: &[[u32; 3]], poses: &[Pose]) -> Self {
        simplifier.loose = true;
        simplifier.free = true;
        let count = simplifier.t.len();
        let mut pictures = Pictures::new(whole, poses, count + 1);
        for t in still {
            pictures.put(count as u32, *t);
        }

        for t in (0..count).filter(|t| simplifier.alive[*t]) {
            pictures.put(t as u32, simplifier.t[t]);
        }

        let parts = simplifier.connected().0;
        let mut out = Self { simplifier, pictures, heap: BinaryHeap::new(), parts };
        for a in 0..out.simplifier.p.len() as u32 {
            for b in out.simplifier.neighbours(a) {
                out.push(Step::Collapse(a, b));
            }
        }

        for t in (0..count).filter(|t| out.simplifier.alive[*t]).collect::<Vec<_>>() {
            out.push(Step::Face(t as u32));
        }

        for i in (0..out.parts.len()).filter(|i| out.parts[*i].len() <= LARGE).collect::<Vec<_>>() {
            out.push(Step::Part(i as u32));
        }

        out
    }

    fn push(&mut self, step: Step) {
        if let Some((cost, ..)) = self.price(step) {
            self.heap.push(Reverse((key(cost), step)));
        }
    }

    fn price(&self, step: Step) -> Option<Priced> {
        let s = &self.simplifier;
        let as_they_are = |t: &[u32]| t.iter().map(|t| (*t, s.t[*t as usize])).collect::<Vec<_>>();
        let gone = |t: Vec<u32>| {
            let t: Vec<u32> = t.into_iter().filter(|t| s.alive[*t as usize]).collect();
            (!t.is_empty()).then(|| (self.pictures.change(&as_they_are(&t), &[]) / t.len() as f64, vec![], t))
        };
        match step {
            Step::Face(t) => gone(vec![t]),
            Step::Part(i) => gone(self.parts[i as usize].clone()),
            Step::Collapse(a, b) => {
                let (shape, map) = s.price(a, b)?;
                let t: Vec<u32> = s.living(a).collect();
                let moved = |x: u32| map.iter().find(|m| m.0 == x).map_or(x, |m| m.1);
                let come: Vec<[u32; 3]> =
                    t.iter().filter(|t| !s.classes(**t as usize).contains(&b)).map(|t| s.t[*t as usize].map(moved)).collect();
                let saved = (t.len() - come.len()).max(1) as f64;
                Some(((self.pictures.change(&as_they_are(&t), &come) + SHAPE * shape) / saved, map, t))
            }
        }
    }

    /// Goes down to `target` triangles, or as near as it gets; as [`Simplifier::run`], also in steps.
    pub fn run(&mut self, target: usize) {
        while self.simplifier.live > target {
            let Some(Reverse((was, step))) = self.heap.pop() else { return };
            let Some((cost, map, t)) = self.price(step) else { continue };
            let now = key(cost);
            if now > was && self.heap.peek().is_some_and(|next| now > next.0.0) {
                self.heap.push(Reverse((now, step)));
                continue;
            }

            for x in &t {
                self.pictures.take(*x, self.simplifier.t[*x as usize]);
            }

            let touched = match step {
                Step::Collapse(a, b) => {
                    self.simplifier.collapse(a, b, &map);
                    for x in t.into_iter().filter(|x| self.simplifier.alive[*x as usize]).collect::<Vec<_>>() {
                        self.pictures.put(x, self.simplifier.t[x as usize]);
                        self.push(Step::Face(x));
                    }

                    vec![b]
                }

                Step::Face(x) => {
                    self.simplifier.kill(x);

                    // A hidden face changes nothing for the steps around it.
                    if cost > 0.0 { self.simplifier.classes(x as usize).to_vec() } else { vec![] }
                }

                Step::Part(_) => {
                    t.into_iter().for_each(|x| self.simplifier.kill(x));
                    vec![]
                }
            };
            for b in touched {
                for a in self.simplifier.neighbours(b) {
                    self.push(Step::Collapse(a, b));
                    self.push(Step::Collapse(b, a));
                }
            }
        }
    }

    /// How wrong it looks as it stands (a share, 0 to 1).
    pub fn wrong(&self) -> f64 {
        self.pictures.wrong()
    }

    /// How wrong another LOD of the model looks.
    pub fn judge(&self, m: &Mesh) -> f64 {
        self.pictures.judge(&m.t)
    }

    pub fn triangles(&self) -> Vec<[u32; 3]> {
        self.simplifier.triangles()
    }
}
