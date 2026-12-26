//! Points and transforms of a CS2 scene. A matrix takes a row vector, as the files store them: the translation is its last row.

use wce_formats::cas2::Cas2Node;

pub type Matrix = [[f64; 4]; 4];

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// The transform `a`, then `b`.
pub fn times(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

/// A node's transform in its parent's frame, at the first key.
fn local(node: &Cas2Node) -> Matrix {
    if let Some(m) = &node.matrix {
        return std::array::from_fn(|r| std::array::from_fn(|c| f64::from(m[r * 4 + c])));
    }

    let (p, q, s) = node.first_transform();
    transform(p, q, s)
}

/// A scale, then a turn (x y z w), then a move.
pub fn transform(p: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Matrix {
    let [x, y, z, w] = q.map(f64::from);
    let turn = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
        [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
        [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let mut m = IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = turn[r][c] * f64::from(s[r]);
        }

        m[3][r] = f64::from(p[r]);
    }

    m
}

/// What undoes a transform that has no scale.
pub fn undone(m: &Matrix) -> Matrix {
    let mut out = IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = m[c][r];
        }

        out[3][r] = -(0..3).map(|k| m[3][k] * m[r][k]).sum::<f64>();
    }

    out
}

/// A transform without its scale.
pub fn unscaled(m: &Matrix) -> Matrix {
    let mut out = *m;
    for row in &mut out[..3] {
        let length = row[..3].iter().map(|v| v * v).sum::<f64>().sqrt();
        if length > 1e-12 {
            row[..3].iter_mut().for_each(|v| *v /= length);
        }
    }

    out
}

/// A node's transform in the scene, below the scene's root.
pub fn world(nodes: &[Cas2Node], index: usize) -> Matrix {
    below(nodes, index, |_| false).0
}

/// A node's transform below the nearest of its parents that is `one`, and that parent; else in the scene.
pub fn below(nodes: &[Cas2Node], index: usize, one: impl Fn(usize) -> bool) -> (Matrix, Option<usize>) {
    let mut m = IDENTITY;
    let mut at = index;

    // Parents come before their children, so this ends.
    while at > 0 && at < nodes.len() {
        m = times(&m, &local(&nodes[at]));
        match usize::try_from(nodes[at].parent) {
            Ok(p) if one(p) => return (m, Some(p)),
            Ok(p) if p < at => at = p,
            _ => break,
        }
    }

    (m, None)
}

pub fn point(m: &Matrix, p: [f32; 3]) -> [f32; 3] {
    let p = p.map(f64::from);
    std::array::from_fn(|c| ((0..3).map(|k| p[k] * m[k][c]).sum::<f64>() + m[3][c]) as f32)
}

/// A direction turned, of length 1. (Right for turns, and for scales that are the same along every axis.)
pub fn direction(m: &Matrix, d: [f32; 3]) -> [f32; 3] {
    let d = d.map(f64::from);
    unit(std::array::from_fn(|c| (0..3).map(|k| d[k] * m[k][c]).sum::<f64>() as f32))
}

pub fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

/// A vector of length 1, or 0 for one without a direction.
pub fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = length(a);
    if l > 1e-20 { a.map(|v| v / l) } else { [0.0; 3] }
}

/// The box around some points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Bounds {
    pub const EMPTY: Self = Self { min: [f32::MAX; 3], max: [f32::MIN; 3] };

    pub fn of(points: impl IntoIterator<Item = [f32; 3]>) -> Self {
        let mut b = Self::EMPTY;
        points.into_iter().for_each(|p| b.add(p));
        b
    }

    pub fn add(&mut self, p: [f32; 3]) {
        for i in 0..3 {
            self.min[i] = self.min[i].min(p[i]);
            self.max[i] = self.max[i].max(p[i]);
        }
    }

    pub fn join(&mut self, other: &Self) {
        if !other.is_empty() {
            self.add(other.min);
            self.add(other.max);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }

    pub fn centre(&self) -> [f32; 3] {
        std::array::from_fn(|i| f32::midpoint(self.min[i], self.max[i]))
    }

    pub fn size(&self) -> [f32; 3] {
        minus(self.max, self.min)
    }
}
