//! An edit to a single height at a snapped river centre. Several of the original model's samples can be one vertex in
//! space. Rebuilding the strip from those samples as a path would double back across the banks and skip the height.

use super::{RiverSegment, VERTEX, encode_normal, encode_unit, f16, model_parts};
use crate::attila::river::ca_parse_f32;
use wce_formats::c_num::printf_g;
use wce_tile_model::Node;

struct Edit {
    from: [f32; 3],
    to: f32,
}

/// Match the two representations of an untouched point. The extracted XML rounds the absolute coordinates once.
/// Saving the scene adds the rounded local point to the instance origin, then rounds the result in file units.
fn height_edit(instance: &Node, old: &[RiverSegment], new: &[RiverSegment]) -> Option<Edit> {
    let origin = instance.get("position")?.as_vec3()?;
    let points = instance.wrapped("points");
    if old.len() != new.len() || points.len() != old.len() + 1 {
        return None;
    }

    // Exactly one shared anchor split in height. Leave genuinely vertical segments and changes of course to the
    // regular builder. Adjacent collapsed intervals may both refer to the same edited point.
    let mut changed = None;
    for (i, (a, b)) in old.iter().zip(new).enumerate() {
        if a.points.iter().all(|&p| p == a.points[0]) && b.points[0][1] != b.points[3][1] {
            let end = match (a.points[0][1] != b.points[0][1], a.points[3][1] != b.points[3][1]) {
                (true, false) => 0,
                (false, true) => 1,
                _ => return None,
            };
            let key = (i + end, a.points[0], b.points[3 * end][1]);
            if changed.replace(key).is_some_and(|prev| prev != key) {
                return None;
            }
        }
    }
    let (index, from, to) = changed?;
    let dy = f64::from(to) - origin[1] - points[index].get("position")?.as_vec3()?[1];
    for (i, (a, b)) in old.iter().zip(new).enumerate() {
        if a.width != b.width || a.alpha != b.alpha || a.flow != b.flow || a.foam != b.foam {
            return None;
        }
        for (j, attr) in ["position", "controlOut", "controlIn", "position"].into_iter().enumerate() {
            let k = i + j / 2;
            let local = points[k].get(attr)?.as_vec3()?;
            let mut expected = local;
            if k == index {
                if attr == "position" {
                    if a.points[j] != from || b.points[j][1] != to {
                        return None;
                    }
                } else if local != [0.0; 3] {
                    expected[1] += dy;
                }
            }
            for (axis, scale) in [2.0, 1.0, 2.0].into_iter().enumerate() {
                if k == index && axis == 1 && attr == "position" {
                    continue;
                }
                let value = b.points[j][axis];
                if value == a.points[j][axis] && local[axis] == expected[axis] {
                    continue;
                }
                if value != ca_parse_f32(&printf_g((origin[axis] + expected[axis]) / scale))? {
                    return None;
                }
            }
        }
    }
    let to = f16(super::super::terrain::half_bits(to));
    (to.is_finite() && to != from[1]).then_some(Edit { from, to })
}

fn cross([x, y, z]: [f32; 3], [u, v, w]: [f32; 3]) -> [f32; 3] {
    [y * w - z * v, z * u - x * w, x * v - y * u]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len > 0.0 { v.map(|x| x / len) } else { [0.0; 3] }
}

/// Move all copies of a shared centre as one. Keep the banks, indices, texture coordinates and authored flow direction.
/// The caller recomputes the common bounds and pivot together with the other parts.
pub(crate) fn move_snapped_height(
    model: &[u8],
    part: usize,
    instance: &Node,
    old: &[RiverSegment],
    new: &[RiverSegment],
) -> Option<Vec<u8>> {
    let edit = height_edit(instance, old, new)?;
    let parts = model_parts(model)?;
    let p = parts.get(part)?;
    if p.stride != VERTEX || !p.indices.len().is_multiple_of(3) {
        return None;
    }
    let vertices = p.vertices.chunks_exact(VERTEX);
    let mut positions: Vec<_> = vertices.clone().map(|v| p.position(v)).collect();
    let moved: Vec<_> = positions.iter().map(|&v| v == edit.from).collect();
    // Require several actual centre samples and an exactly representable change at the original pivot.
    let y = edit.to - p.pivot[1];
    if y + p.pivot[1] != edit.to || vertices.zip(&moved).filter(|(v, m)| **m && super::f32_at(v, 16) == Some(0.0)).count() < 2 {
        return None;
    }

    let mut touched = vec![false; positions.len()];
    let mut normals = vec![[0.0; 3]; positions.len()];
    for (q, &change) in positions.iter_mut().zip(&moved) {
        *q = [q[0] * 2.0, if change { edit.to } else { q[1] }, q[2] * 2.0];
    }
    // Same face average as build_raw, in river units, with the model's reversed index order.
    for t in p.indices.as_chunks::<3>().0 {
        let ids = t.map(|i| i as usize);
        let [a, b, c] = ids.map(|i| positions[i]);
        let edge = |v: [f32; 3]| std::array::from_fn(|k| v[k] - a[k]);
        let normal = unit(cross(edge(b), edge(c)));
        if normal[1] == 0.0 {
            continue;
        }
        let affected = ids.iter().any(|&i| moved[i]);
        for i in ids {
            touched[i] |= affected;
            for (sum, v) in normals[i].iter_mut().zip(normal) {
                *sum += v;
            }
        }
    }
    if !touched.iter().any(|&t| t) {
        return None;
    }
    let mut out = model.to_vec();
    let bytes = &mut out[p.vertex_start..p.vertex_start + p.vertices.len()];
    for (i, v) in bytes.chunks_exact_mut(VERTEX).enumerate() {
        if moved[i] {
            v[4..8].copy_from_slice(&y.to_le_bytes());
        }
        if touched[i] {
            let n = unit(normals[i]);
            let tangent = [38, 37, 36].map(|k| f32::from(v[k]) / 127.5 - 1.0);
            let across = cross(n, unit(tangent));
            for k in 0..3 {
                v[32 + k] = encode_normal(n[2 - k]);
                v[40 + k] = encode_unit(across[2 - k].clamp(-1.0, 1.0));
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::three_kingdoms::river::{RiverPart, model_bytes};
    use wce_tile_model::Value;

    fn samples() -> (Node, [RiverSegment; 2], [RiverSegment; 2]) {
        let mut river = Node::new("SplineRiverInstance");
        river.set("position", Value::Vec3([64.0, 4.0, 64.0]));
        for x in [0.0, 0.0, 16.0] {
            let mut p = Node::new("point");
            for attr in ["position", "controlIn", "controlOut"] {
                p.set(attr, Value::Vec3([x, 0.0, 0.0]));
            }
            river.wrapped_mut("points").push(p);
        }
        let a = [32.0, 4.0, 32.0];
        let b = [40.0, 4.0, 32.0];
        let repeated = RiverSegment { points: [a; 4], width: [10.0; 2], flow: [1.0; 2], alpha: [1.0; 2], foam: [0.1; 2] };
        let before = [repeated, RiverSegment { points: [a, a, b, b], ..repeated }];
        let mut after = before;
        after[0].points[3][1] = 2.0;
        after[1].points[0][1] = 2.0;
        (river, before, after)
    }

    #[test]
    fn editing_one_copy_moves_the_shared_centre_without_resampling_the_banks() {
        let (instance, a, b) = samples();
        let mut vertices = vec![0u8; 6 * VERTEX];
        for (i, v) in vertices.chunks_exact_mut(VERTEX).enumerate() {
            let x: f32 = if i % 3 == 1 { 40.0 } else { 32.0 };
            let z: f32 = if i == 2 {
                27.0
            } else if i == 5 {
                37.0
            } else {
                32.0
            };
            for (k, value) in [x, 4.0, z, 1.0, z - 32.0, i as f32].into_iter().enumerate() {
                v[4 * k..4 * k + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        let old = model_bytes(&[RiverPart { vertices, indices: vec![0, 1, 2, 3, 5, 4], pivot: [0.0; 3], bounds: ([0.0; 3], [80.0; 3]) }]);
        let new = move_snapped_height(&old, 0, &instance, &a, &b).unwrap();
        let (before, after) = (model_parts(&old).unwrap(), model_parts(&new).unwrap());
        assert_eq!(before[0].indices, after[0].indices);
        for (i, (src, dst)) in before[0].vertices.chunks_exact(VERTEX).zip(after[0].vertices.chunks_exact(VERTEX)).enumerate() {
            let mut expected = before[0].position(src);
            if i == 0 || i == 3 {
                expected[1] = 2.0;
            }
            assert_eq!(after[0].position(dst), expected);
            assert_eq!(&src[12..32], &dst[12..32]);
            assert!(dst[33] > 127);
        }
    }

    #[test]
    fn other_edits_do_not_take_the_shared_height_path() {
        let (instance, before, after) = samples();
        assert!(height_edit(&instance, &before, &before).is_none());
        assert!(height_edit(&instance, &before, &after[..1]).is_none());
        for (i, k, axis) in [(1, 2, 0), (0, 1, 1), (1, 0, 1), (1, 3, 1), (1, 1, 2)] {
            let mut other = after;
            other[i].points[k][axis] += 0.001;
            assert!(height_edit(&instance, &before, &other).is_none());
        }
        let mut other = after;
        other[1].width[0] += 1.0;
        assert!(height_edit(&instance, &before, &other).is_none());
        let mut prior = before;
        prior[0].points[0][1] += 1.0;
        assert!(height_edit(&instance, &prior, &after).is_none());
    }
}
