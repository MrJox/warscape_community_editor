//! Where a scene's nodes are at a moment, worked out as BOB does, to the last bit: the order of every sum is part of it, as a `.anim` has
//! the results in single precision (docs/re/bob_assets.md, "Clips").

use wce_formats::cas2::{Cas2Node, Track};

use crate::geometry::{self, Matrix};

/// A move and a turn (x y z w): the turn first.
pub type Place = ([f32; 3], [f32; 4]);

/// The keys around a moment, and how far it is between them. On a key it is all the way from the one before.
pub fn between<T>(track: &Track<T>, t: f32) -> Option<(&T, &T, f32)> {
    let last = track.keys.len().min(track.values.len()).checked_sub(1)?;
    let next = track.keys[..=last].partition_point(|&k| k < t);
    if next == 0 {
        return Some((&track.values[0], &track.values[0], 0.0));
    }

    if next > last {
        return Some((&track.values[last], &track.values[last], 0.0));
    }

    let (a, b) = (track.keys[next - 1], track.keys[next]);
    Some((&track.values[next - 1], &track.values[next], (t - a) / (b - a)))
}

pub fn moved(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
}

/// Between two turns, the short way round. Close ones are blended straight, and the result is a little shorter than 1: BOB leaves it so.
pub fn turned(a: [f32; 4], b: [f32; 4], f: f32) -> [f32; 4] {
    let mut cos: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let mut b = b;
    if cos < 0.0 {
        b = b.map(|v| -v);
        cos = -cos;
    }

    if 1.0 - cos <= 0.01 {
        return std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f);
    }

    let angle = f64::from(cos).acos();
    let part = |f: f64| ((f * angle).sin() / angle.sin()) as f32;
    let (p, q) = (part(1.0 - f64::from(f)), part(f64::from(f)));
    std::array::from_fn(|i| a[i] * p + b[i] * q)
}

/// Where a node is on its parent.
pub fn at(node: &Cas2Node, t: f32) -> Place {
    if let Some(m) = &node.matrix {
        return place_of(&geometry::unscaled(&std::array::from_fn(|r| std::array::from_fn(|c| f64::from(m[r * 4 + c])))));
    }

    let place = node.position.as_ref().and_then(|p| between(p, t)).map_or([0.0; 3], |(a, b, f)| moved(*a, *b, f));
    let turn = node.rotation.as_ref().and_then(|r| between(r, t)).map_or([0.0, 0.0, 0.0, 1.0], |(a, b, f)| turned(*a, *b, f));
    (place, turn)
}

/// The turn `b`, then the turn `a`.
fn turns(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] + a[1] * b[3] + a[2] * b[0] - a[0] * b[2],
        a[3] * b[2] + a[2] * b[3] + a[0] * b[1] - a[1] * b[0],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn matrix(q: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * y * y - 2.0 * z * z, 2.0 * x * y + 2.0 * z * w, 2.0 * x * z - 2.0 * y * w],
        [2.0 * x * y - 2.0 * z * w, 1.0 - 2.0 * x * x - 2.0 * z * z, 2.0 * y * z + 2.0 * x * w],
        [2.0 * x * z + 2.0 * y * w, 2.0 * y * z - 2.0 * x * w, 1.0 - 2.0 * x * x - 2.0 * y * y],
    ]
}

fn turn(v: [f32; 3], q: [f32; 4], then: [f32; 3]) -> [f32; 3] {
    let m = matrix(q);
    std::array::from_fn(|c| v[0] * m[0][c] + v[1] * m[1][c] + v[2] * m[2][c] + then[c])
}

/// What is at `child` on something that is at `parent`: where it is on what that is on.
pub fn onto(child: Place, parent: Place) -> Place {
    (turn(child.0, parent.1, parent.0), turns(parent.1, child.1))
}

/// Where something is on `base`, both told from the same place.
pub fn from(place: Place, base: Place) -> Place {
    let back = [-base.1[0], -base.1[1], -base.1[2], base.1[3]];
    (turn(geometry::minus(place.0, base.0), back, [0.0; 3]), turns(back, place.1))
}

/// What takes a place back to where it is on something at `place`: four rows, the move last.
pub fn inverse(place: Place) -> [[f32; 3]; 4] {
    let m = matrix(place.1);
    let back = |c: usize| -(place.0[0] * m[c][0] + place.0[1] * m[c][1] + place.0[2] * m[c][2]);
    std::array::from_fn(|r| std::array::from_fn(|c| if r < 3 { m[c][r] } else { back(c) }))
}

/// A matrix without scale as a move and a turn.
fn place_of(m: &Matrix) -> Place {
    let four = |v: f64| (1.0 + v).max(0.0).sqrt() / 2.0;
    let mut q = [
        four(m[0][0] - m[1][1] - m[2][2]),
        four(m[1][1] - m[0][0] - m[2][2]),
        four(m[2][2] - m[0][0] - m[1][1]),
        four(m[0][0] + m[1][1] + m[2][2]),
    ];
    let most = (0..4).max_by(|&a, &b| q[a].total_cmp(&q[b])).unwrap_or(3);

    // 4 times the product of any two of the numbers.
    let product = |i: usize, j: usize| match (i.min(j), i.max(j)) {
        (0, 1) => m[0][1] + m[1][0],
        (0, 2) => m[0][2] + m[2][0],
        (1, 2) => m[1][2] + m[2][1],
        (0, _) => m[1][2] - m[2][1],
        (1, _) => m[2][0] - m[0][2],
        _ => m[0][1] - m[1][0],
    };
    let by = q[most];
    for (i, v) in q.iter_mut().enumerate().filter(|(i, _)| *i != most) {
        *v = product(i, most) / (4.0 * by);
    }

    ([0, 1, 2].map(|c| m[3][c] as f32), q.map(|v| v as f32))
}

/// A turn as a `.anim` stores it.
pub fn packed(q: [f32; 4]) -> [i16; 4] {
    q.map(|v| (v * 32767.5).round_ties_even().clamp(-32768.0, 32767.0) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_keys_and_past_the_ends() {
        let track = Track { keys: vec![1.0, 2.0, 4.0], values: vec![10.0, 20.0, 40.0], ..Track::default() };
        let at = |t: f32| between(&track, t).map(|(a, b, f)| a + (b - a) * f);
        assert_eq!([0.0, 1.0, 1.5, 3.0, 4.0, 9.0].map(at), [10.0, 10.0, 15.0, 30.0, 40.0, 40.0].map(Some));
        assert_eq!(between(&Track::<f32>::default(), 1.0), None);
        let half = turned([0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0], 0.5);
        assert!((half[1] - 0.5f32.sqrt()).abs() < 1e-6 && (half[3] - 0.5f32.sqrt()).abs() < 1e-6);
        assert_eq!(turned([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, -1.0], 0.5), [0.0, 0.0, 0.0, 1.0], "the short way");
    }

    #[test]
    fn a_place_on_another_and_back() {
        for q in [[0.5, 0.5, 0.5, 0.5], [0.8, 0.0, -0.6, 0.0], [0.0, 0.0, 0.6, 0.8], [0.1, 0.7, 0.1, 0.7]] {
            let (child, parent): (Place, Place) = (([1.0, 2.0, 3.0], [0.0, 0.6, 0.0, 0.8]), ([4.0, 5.0, 6.0], q));
            let world = onto(child, parent);
            let there = geometry::times(&geometry::transform(child.0, child.1, [1.0; 3]), &geometry::transform(parent.0, q, [1.0; 3]));
            let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
            let same = |a: Place, b: Place| near(&a.0, &b.0) && (near(&a.1, &b.1) || near(&a.1, &b.1.map(|v| -v)));
            assert!(same(place_of(&there), world), "{world:?} {:?}", place_of(&there));
            assert!(same(from(world, parent), child), "{:?}", from(world, parent));
        }
    }

    #[test]
    fn turns_are_stored_as_bob_does() {
        assert_eq!(packed([1.0, -1.0, 0.5, 0.0]), [32767, -32768, 16384, 0]);
    }
}
