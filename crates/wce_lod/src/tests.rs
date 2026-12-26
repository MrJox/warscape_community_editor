//! The parts that need no game files; `examples/lod_check.rs` runs the whole over the game's models.

use crate::geom::{Mesh, V3, Vert, cross, len, norm, sub};
use crate::simplify::Simplifier;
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
    let sizes = |s: &Settings| groups(&all, s).iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(sizes(&Settings { kind: Kind::Clothes, ..Default::default() }), [1, 2]);
    assert_eq!(sizes(&Settings { kind: Kind::Building, ..Default::default() }), [2, 1]);
    assert_eq!(sizes(&Settings { inner_faces: InnerFaces::Keep, ..Default::default() }), [3]);
    assert_eq!(norm([0.0, 2.0, 0.0]), [0.0, 1.0, 0.0]);
}
