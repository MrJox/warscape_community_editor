//! The parts that need no game files; `examples/lod_check.rs` runs the whole over the game's models.

use crate::geom::{Mesh, V3, Vert, cross, len, norm, sub};
use crate::pictures::poses;
use crate::simplify::{Far, Simplifier};
use crate::view::Reference;
use crate::{InnerFaces, Kind, Request, Settings, groups, without_inner_faces};

fn vert(p: V3, n: V3, uv: [f32; 2]) -> Vert {
    Vert { p, n, uv, bones: [0; 4], w: [1.0, 0.0, 0.0, 0.0], block: 0, src: 0 }
}

/// A ball of `n` rings and twice as many segments, with a uv seam.
fn ball(n: usize, radius: f32) -> Mesh {
    let mut m = Mesh::default();
    let round = n * 2;
    for i in 0..=n {
        for j in 0..=round {
            let (a, b) = (i as f32 / n as f32 * std::f32::consts::PI, (j % round) as f32 / round as f32 * std::f32::consts::TAU);
            let d = [a.sin() * b.cos(), a.cos(), a.sin() * b.sin()];
            m.v.push(vert(d.map(|x| x * radius), d, [j as f32 / round as f32, i as f32 / n as f32]));
        }
    }

    let at = |i: usize, j: usize| (i * (round + 1) + j) as u32;
    for i in 0..n {
        for j in 0..round {
            m.t.push([at(i, j), at(i, j + 1), at(i + 1, j)]);
            m.t.push([at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }

    m
}

/// An upright tube, open at both ends, its wall `outside` or a lining.
fn tube(radius: f32, outside: bool, m: &mut Mesh) {
    const ROUND: usize = 24;
    let base = m.v.len() as u32;
    let side = if outside { 1.0 } else { -1.0 };
    for i in 0..=ROUND {
        let a = (i % ROUND) as f32 / ROUND as f32 * std::f32::consts::TAU;
        for y in [0.0, 2.0] {
            m.v.push(vert([a.cos() * radius, y, a.sin() * radius], [a.cos() * side, 0.0, a.sin() * side], [i as f32 / ROUND as f32, y]));
        }
    }

    for i in 0..ROUND as u32 {
        let (a, b, c, d) = (base + i * 2, base + i * 2 + 1, base + i * 2 + 2, base + i * 2 + 3);
        for t in [[a, b, c], [c, b, d]] {
            m.t.push(if outside { t } else { [t[0], t[2], t[1]] });
        }
    }
}

/// A disc at a height, facing up.
fn floor(radius: f32, y: f32, m: &mut Mesh) {
    const ROUND: u32 = 24;
    let base = m.v.len() as u32;
    m.v.push(vert([0.0, y, 0.0], [0.0, 1.0, 0.0], [0.5, 0.5]));
    for i in 0..ROUND {
        let a = i as f32 / ROUND as f32 * std::f32::consts::TAU;
        m.v.push(vert([a.cos() * radius, y, a.sin() * radius], [0.0, 1.0, 0.0], [a.cos(), a.sin()]));
    }

    for i in 0..ROUND {
        m.t.push([base, base + 1 + (i + 1) % ROUND, base + 1 + i]);
    }
}

#[test]
fn a_ball_keeps_its_outline_and_closes_its_seam() {
    let m = ball(24, 3.0);
    let reference = Reference::new(&m);
    let mut s = Simplifier::new(&m, &reference);
    s.run(400);
    let lod = Mesh { v: m.v.clone(), t: s.triangles() };
    assert!(lod.t.len() <= 400 && lod.t.len() > 380, "{} triangles", lod.t.len());
    let d = reference.compare(&lod);
    assert!(d.outline < 2.0 && d.holes == 0.0, "{d:?}");

    // Watertight: every edge between positions has two faces.
    let (class, _) = lod.weld();
    let mut edges = std::collections::HashMap::new();
    for t in &lod.t {
        for k in 0..3 {
            let (a, b) = (class[t[k] as usize], class[t[(k + 1) % 3] as usize]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }

    assert!(edges.values().all(|n| *n == 2));
}

#[test]
fn going_down_in_steps_arrives_where_one_step_does() {
    let m = ball(16, 1.0);
    let reference = Reference::new(&m);
    let (mut steps, mut once) = (Simplifier::new(&m, &reference), Simplifier::new(&m, &reference));
    for n in [500, 300, 120] {
        steps.run(n);
    }

    once.run(120);
    assert_eq!(steps.triangles(), once.triangles());
}

#[test]
fn a_small_loose_part_goes_before_the_shape_does() {
    let mut m = ball(16, 1.0);
    let main = m.t.len();
    let mut bit = ball(4, 0.01);
    let base = m.v.len() as u32;
    bit.v.iter_mut().for_each(|v| v.p[0] += 0.5);
    m.v.append(&mut bit.v);
    m.t.extend(bit.t.iter().map(|t| t.map(|i| i + base)));
    let reference = Reference::new(&m);
    let mut s = Simplifier::new(&m, &reference);
    s.run(main - 200);
    assert!(s.triangles().iter().flatten().all(|i| *i < base), "the speck inside the ball is gone");
}

#[test]
fn linings_go_and_the_outside_stays() {
    let mut m = Mesh::default();
    tube(1.0, true, &mut m);
    let outside = m.t.len();
    tube(0.97, false, &mut m);
    let lined = m.t.len();
    floor(0.97, 1.7, &mut m);
    assert_eq!(m.facing(), without_inner_faces(m.clone(), Kind::Clothes, false).facing());
    let linings = without_inner_faces(m.clone(), Kind::Clothes, false);
    assert!(linings.t.len() >= outside && linings.t[..outside] == m.t[..outside], "the outside is whole");
    let caps = without_inner_faces(m.clone(), Kind::Clothes, true);
    assert!(caps.t[..outside] == m.t[..outside], "the outside is whole");
    assert!(!caps.t.iter().any(|t| m.t[lined..].contains(t)), "the cap is gone");
}

#[test]
fn an_outer_wall_is_never_an_inner_face() {
    // A single sheet seen from one side only, in a narrow yard: hardly open, but a side view would miss it.
    let mut m = Mesh::default();
    tube(1.0, false, &mut m);
    assert_eq!(without_inner_faces(m.clone(), Kind::Clothes, true).t, m.t, "nothing else is left of it");
}

#[test]
fn a_building_loses_no_wall_that_can_be_seen() {
    // An open shaft in a tower: its inside shows from above, so it stays; a closed one inside goes.
    let mut m = Mesh::default();
    tube(1.0, true, &mut m);
    tube(0.8, false, &mut m);
    assert_eq!(without_inner_faces(m.clone(), Kind::Building, false).t, m.t);
    let (mut sealed, inside) = (ball(16, 3.0), ball(8, 1.0));
    let base = sealed.v.len() as u32;
    sealed.v.extend(inside.v);
    sealed.t.extend(inside.t.iter().map(|t| t.map(|i| i + base)));

    // But for the empty triangles at the poles.
    let area = |[a, b, c]: [V3; 3]| len(cross(sub(b, a), sub(c, a)));
    let faces = |m: &Mesh, outer: bool| (0..m.t.len()).filter(|&t| area(m.corners(t)) > 1e-6 && (m.t[t][0] < base) == outer).count();
    let left = without_inner_faces(sealed.clone(), Kind::Building, false);
    assert_eq!((faces(&left, true), faces(&left, false)), (faces(&sealed, true), 0));
}

#[test]
fn paths_give_kinds() {
    for (path, kind) in [
        ("variantmeshes/_variantmodels/man/trousers/a.rigid_model_v2", Kind::Clothes),
        ("variantmeshes\\_variantmodels\\man\\helmets\\a.rigid_model_v2", Kind::Helmet),
        ("variantmeshes/_variantmodels/ships/attila_dromon/hull.rigid_model_v2", Kind::ShipPart),
        ("variantmeshes/_variantmodels/horse/armour/a.rigid_model_v2", Kind::Animal),
        ("rigidmodels/buildings/roman_fort_wall/a.rigid_model_v2", Kind::Building),
        ("rigidmodels/buildings/siege_tower_8m/a.rigid_model_v2", Kind::Siege),
        ("rigidmodels/props/cart.rigid_model_v2", Kind::Other),
    ] {
        assert_eq!(Kind::of(path), kind, "{path}");
    }
}

#[test]
fn lods_with_the_same_faces_are_made_together() {
    let r = |level| Request { level, share: 0.5, distance: 100.0 };
    let all = [r(1), r(2), r(3)];
    let sizes = |s: &Settings, moves| groups(&all, s, moves).iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(sizes(&Settings { kind: Kind::Clothes, ..Default::default() }, true), [1, 2]);
    assert_eq!(sizes(&Settings { kind: Kind::Building, ..Default::default() }, false), [1, 2]);
    assert_eq!(sizes(&Settings { kind: Kind::Building, ..Default::default() }, true), [1, 1, 1]);
    assert_eq!(sizes(&Settings { inner_faces: InnerFaces::Keep, ..Default::default() }, false), [3]);
    assert_eq!(norm([0.0, 2.0, 0.0]), [0.0, 1.0, 0.0]);
}

/// A box with its own corners for each side.
fn block(lo: V3, hi: V3, bone: u8, m: &mut Mesh) {
    for axis in 0..3 {
        for side in [0, 1] {
            let base = m.v.len() as u32;
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let mut p = [0.0; 3];
                p[axis] = [lo, hi][side][axis];
                p[u] = [lo, hi][a][u];
                p[w] = [lo, hi][b][w];
                let mut n = [0.0; 3];
                n[axis] = side as f32 * 2.0 - 1.0;
                m.v.push(Vert { bones: [bone, 0, 0, 0], ..vert(p, n, [a as f32, b as f32]) });
            }

            let (b, c) = if side == 1 { (1, 2) } else { (2, 1) };
            m.t.push([base, base + b, base + c]);
            m.t.push([base + 3, base + c, base + b]);
        }
    }
}

fn far(m: &Mesh, moves: bool) -> Far {
    Far::new(Simplifier::new(m, &Reference::new(m)), m, &[], &poses(m, moves).expect("it does not bend"))
}

#[test]
fn what_does_not_show_goes_first_and_leaves_the_pictures_as_they_were() {
    let mut m = Mesh::default();
    block([-1.0, 0.0, -1.0], [1.0, 2.0, 1.0], 0, &mut m);
    for i in 0..10 {
        let x = i as f32 * 0.15 - 0.7;
        block([x, 0.5, -0.5], [x + 0.1, 1.5, 0.5], 0, &mut m);
    }

    // Twelve triangles of the house, two of them under it.
    let mut f = far(&m, false);
    f.run(10);
    let lod = Mesh { v: m.v.clone(), t: f.triangles() };
    assert_eq!(lod.t.len(), 10);
    assert!(lod.t.iter().flatten().all(|i| *i < 24), "only the house is left");
    let d = Reference::new(&m).compare_from_above(&lod);

    // Level views see a sliver of its underside.
    assert!(d.outline == 0.0 && d.holes < 1.5, "{d:?}");
}

#[test]
fn the_faces_between_falling_pieces_stay() {
    let mut m = Mesh::default();
    block([-1.0, 0.0, -1.0], [0.0, 1.0, 1.0], 1, &mut m);
    block([0.0, 0.0, -1.0], [1.0, 1.0, 1.0], 2, &mut m);

    // Inside the first piece, where nobody ever looks: twelve triangles that cost nothing.
    block([-0.8, 0.2, -0.5], [-0.2, 0.8, 0.5], 1, &mut m);
    let between = |f: &Far| f.triangles().iter().filter(|t| t.iter().all(|i| m.v[*i as usize].p[0] == 0.0)).count();
    let (mut still, mut falling) = (far(&m, false), far(&m, true));
    assert_eq!(between(&falling), 4);
    falling.run(24);
    assert_eq!(between(&falling), 4, "they come to light when the pieces part");

    // At rest they and the undersides are as good as gone.
    still.run(16);
    assert_eq!(between(&still), 0);
}

#[test]
fn rubble_full_of_hard_edges_does_not_cost_the_wall_its_shape() {
    let mut m = Mesh::default();
    tube(1.0, true, &mut m);
    let wall = m.v.len() as u32;

    // One piece: every block shares edges with the next ones.
    for i in 0..64 {
        let (x, z) = ((i % 8) as f32 * 0.2 - 0.8, (i / 8) as f32 * 0.2 - 0.8);
        let y = 2.0 + ((i % 8 + i / 8) % 2) as f32 * 0.2;
        block([x, y, z], [x + 0.2, y + 0.2, z + 0.2], 0, &mut m);
    }

    let reference = Reference::new(&m);
    let mut s = Simplifier::new(&m, &reference);
    s.run(m.t.len() * 5 / 10);
    let wall_left = Mesh { v: m.v.clone(), t: s.triangles().into_iter().filter(|t| t[0] < wall).collect() };
    let mut alone = Mesh { v: m.v.clone(), t: m.t.clone() };
    alone.t.retain(|t| t[0] < wall);
    let d = Reference::new(&alone).compare(&wall_left);
    assert!(d.outline < 4.0, "{d:?}");
}

#[test]
fn a_roof_on_thin_columns_keeps_them_and_far_pictures_judge_what_is_missing() {
    // A tower ten times as high as wide, whose columns are a hundredth of its height thick.
    let mut m = Mesh::default();
    block([-1.0, 0.0, -1.0], [1.0, 16.0, 1.0], 0, &mut m);
    let columns = m.v.len() as u32;
    for (x, z) in [(-0.9, -0.9), (0.7, -0.9), (-0.9, 0.7), (0.7, 0.7)] {
        block([x, 16.0, z], [x + 0.2, 19.0, z + 0.2], 0, &mut m);
    }

    let roof = m.v.len() as u32;
    block([-1.0, 19.0, -1.0], [1.0, 20.0, 1.0], 0, &mut m);
    for i in 0..40 {
        let y = i as f32 * 0.4;
        block([1.0, y, -1.0], [1.02, y + 0.1, 1.0], 0, &mut m);
    }

    let mut f = far(&m, false);
    assert!(f.judge(&m) < 1e-6);
    f.run(90);
    let t = f.triangles();
    let left = t.iter().filter(|t| (columns..roof).contains(&t[0])).count();
    assert!(left >= 16, "{left} triangles of the columns are left");
    let bare = Mesh { v: m.v.clone(), t: t.iter().copied().filter(|t| !(columns..roof).contains(&t[0])).collect() };
    assert!(f.judge(&bare) > f.judge(&Mesh { v: m.v.clone(), t }) + 0.01, "a floating roof looks wrong");
}
