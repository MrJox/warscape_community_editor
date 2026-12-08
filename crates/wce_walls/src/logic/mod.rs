//! A piece's logic file (`<key>_tech.cs2.parsed`) under a warp, read and edited through rpfm_lib's `Cs2Parsed` and its parts (their
//! getters, mutable getters and setters).
//!
//! Per piece and destruction level:
//! - **platforms** (the walkable surfaces) are cut into strips along x, warped, and get their normal back from their new outline;
//! - **firing lines** (`ef_lines`) are moved and turned; their `parent_index` (the platform they stand on) follows the strip under them;
//! - **collision outlines**, the **footprint** (`footprints`, x / z) and **docking lines** get points along their long edges first;
//! - **pipes** (door and ladder links) are moved point by point;
//! - every **transform** (attached buildings, emitters, the map flag) is moved and turned; the pieces' own `node_transform` is not;
//! - **boxes** are recomputed around the warped box.

use std::collections::HashMap;
use std::io::Cursor;

use rpfm_lib::files::bmd::common::{Cube, Matrix, Outline3d, Point2d, Point3d, Transform4x4};
use rpfm_lib::files::cs2_collision::{Collision3d, CollisionTriangle};
use rpfm_lib::files::cs2_parsed::{Cs2Parsed, Destruct, EFLine, FootprintCorner, Platform};
use rpfm_lib::files::{Decodeable, Encodeable};

use crate::warp::{CornerFace, Cuts, Warp, clip_to, inside, newell, normalised, slice_along_x, subdivide, transform, turn};

mod collision;
mod piece_ends;
mod platforms;
pub mod weld;

use collision::*;
pub use piece_ends::PieceEnd;
pub use piece_ends::ends;
pub(crate) use platforms::wind_as_the_game;
use platforms::*;

/// What warping a logic file did.
#[derive(Clone, Debug, Default)]
pub struct LogicNotes {
    /// Platforms before and after cutting.
    pub platforms: (usize, usize),

    /// Firing lines whose platform was not found among the strips (kept on the strip nearest them).
    pub orphan_lines: usize,

    /// What the warp does not handle and was left as it was.
    pub warnings: Vec<String>,
}

/// Another building's part brought into a piece (a step section): its logic file's platforms and firing lines over `x` of its frame
/// (and inside `zy`, z then y, when given), warped by its own `warp`, added to the first piece's levels that the part has (the part's
/// level of the same number). A level the part lacks (a step piece has no rubble) gets nothing of it, and keeps the base whole.
pub struct Splice<'a> {
    pub logic: &'a [u8],
    pub warp: &'a dyn Warp,
    pub x: (f32, f32),
    pub zy: Option<((f32, f32), (f32, f32))>,
    pub band: Option<(f32, f32, f32)>,

    /// The base's x range (its frame) it replaces where it is brought: the base's platforms and firing lines there (inside the
    /// `drop_zy` box) are left out.
    pub replaces: Option<(f32, f32)>,

    /// Each of the part's pieces into the piece of the same number (a copy of the base itself), not only its first into the first.
    pub per_piece: bool,

    /// Its collision outlines and footprints too (a copy of the base filling a mitred corner's outer side: without them the corner had
    /// walkway but no footprint nor hard outline; user 2026-11-04).
    pub shapes_too: bool,

    /// Platforms of its own instead of its logic file's (its frame): a stair's, following its treads.
    pub platforms: Option<Vec<Platform>>,

    /// The base's collision hull at these heights (its frame: the walkway's) is lowered under the part, inside `replaces` and `drop_zy`'s
    /// z: the stair's platforms lie on its treads, above the hull.
    pub sink: Option<(f32, f32)>,
}

/// How far a base's collision hull is lowered under a stair (more than a tread's rise over the walkway's slope), and how far in from
/// the step's ends it starts going down.
const SINK: f32 = 0.35;
const SINK_IN: f32 = 0.3;

impl Splice<'_> {
    /// If a point of the part's frame is in what is brought.
    pub fn holds(&self, p: [f32; 3]) -> bool {
        crate::mesh::splice_holds(p, self.x, self.zy, self.band)
    }
}

/// A logic file warped; platforms are cut along x at `cuts`, long outlines get a point at least every `cuts.step`.
///
/// # Errors
///
/// The file doesn't read, or doesn't write back.
pub fn warp_logic(bytes: &[u8], warp: &dyn Warp, cuts: &Cuts) -> Result<(Vec<u8>, LogicNotes), String> {
    warp_logic_with(bytes, warp, cuts, None, &[])
}

/// [`warp_logic`] with step sections: per level, the splices' platforms and firing lines added, the base's over what they replace (inside
/// `drop_zy` when given) left out.
///
/// # Errors
///
/// A file doesn't read, or the result doesn't write back.
pub fn warp_logic_with(
    bytes: &[u8],
    warp: &dyn Warp,
    cuts: &Cuts,
    drop_zy: Option<((f32, f32), (f32, f32))>,
    splices: &[Splice],
) -> Result<(Vec<u8>, LogicNotes), String> {
    warp_logic_framed(bytes, warp, cuts, drop_zy, splices, None)
}

/// [`warp_logic_with`], the base's platforms cut to its frame's x (`frame`): a piece's walkway ends on its joints exactly (some bases'
/// run a little past theirs, and the next piece's edges were 4 or 5 cm off: not one edge for units to cross; user 2026-11-05).
///
/// # Errors
///
/// The file doesn't read, or doesn't write back.
pub fn warp_logic_framed(
    bytes: &[u8],
    warp: &dyn Warp,
    cuts: &Cuts,
    drop_zy: Option<((f32, f32), (f32, f32))>,
    splices: &[Splice],
    frame: Option<(f32, f32)>,
) -> Result<(Vec<u8>, LogicNotes), String> {
    let step = cuts.step;
    let mut v = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    let mut notes = LogicNotes::default();
    let in_box = |p: [f32; 3]| drop_zy.is_none_or(|((z0, z1), (y0, y1))| p[2] >= z0 && p[2] <= z1 && p[1] >= y0 && p[1] <= y1);
    let planes = warp.clip_planes();

    // The splices' levels (their first piece's destructs).
    let mut parts = vec![];
    for sp in splices {
        let parsed = Cs2Parsed::decode(&mut Cursor::new(sp.logic), &None).map_err(|e| format!("cs2.parsed (step section): {e}"))?;
        parts.push(parsed.pieces().iter().map(|p| p.destructs().clone()).collect::<Vec<_>>());
    }

    for (piece_index, piece) in v.pieces_mut().iter_mut().enumerate() {
        for (k, d) in piece.destructs_mut().iter_mut().enumerate() {
            let name = d.name().clone();
            // The splices brought into this level: the ones that have it.
            let here = splices
                .iter()
                .zip(&parts)
                .filter_map(|(sp, pieces)| {
                    let levels = match (sp.per_piece, piece_index) {
                        (true, i) => pieces.get(i),
                        (false, 0) => pieces.first(),
                        _ => None,
                    };

                    levels.and_then(|l| l.get(k)).map(|sd| (sp, sd))
                })
                .collect::<Vec<_>>();
            // What a step replaces goes from every piece of the base (its end caps' platforms are pieces of their own), not only from the
            // one its own platforms go into; at the levels the step has (a level it lacks keeps the base whole).
            let drop = splices
                .iter()
                .zip(&parts)
                .filter(|(sp, pieces)| !sp.per_piece && pieces.first().is_some_and(|l| l.get(k).is_some()))
                .filter_map(|(sp, _)| sp.replaces)
                .collect::<Vec<_>>();
            let kept = |p: [f32; 3]| inside(&planes, p) && !(in_box(p) && drop.iter().any(|&(a, b)| p[0] > a + 1e-3 && p[0] < b - 1e-3));
            // The base's platforms less what the steps replace: cut out of them (a platform wider than the step's cross-section keeps the
            // rest of its width), so the walkway and a step never lie one over the other.
            // Grouped by the platform they come from: the firing lines' `parent_index` counts the platforms as they were.
            let mut old = carve_platforms(d.platforms(), &drop, drop_zy);
            if let Some((x0, x1)) = frame {
                for group in &mut old {
                    for p in group.iter_mut() {
                        let o = half_plane(&half_plane(&outline(p.vertices()), 0, x0, false), 0, x1, true);
                        set_outline(p.vertices_mut(), o);
                    }

                    group.retain(|p| p.vertices().outline().len() >= 3);
                }
            }
            let on_planes = |p: [f32; 3]| inside(&planes, p);
            let (mut platforms, strips) = platform_strips(&old, warp, cuts, &on_planes, 0, &mut notes);
            let mut ef = place_lines(d.ef_lines(), warp, cuts, &strips, &kept, &mut notes);
            let mut shapes = vec![];
            for (sp, sd) in here {
                if sp.shapes_too {
                    shapes.push((sp, sd.clone()));
                }

                let part_cuts = Cuts { step, at: vec![sp.x.0, sp.x.1] };
                let part_planes = sp.warp.clip_planes();
                let holds = |p: [f32; 3]| sp.holds(p) && inside(&part_planes, p);
                let theirs = sp.platforms.as_deref().unwrap_or(sd.platforms()).iter().map(|p| vec![p.clone()]).collect::<Vec<_>>();
                let (more, s2) = platform_strips(&theirs, sp.warp, &part_cuts, &holds, platforms.len(), &mut notes);
                platforms.extend(more);
                ef.extend(place_lines(sd.ef_lines(), sp.warp, &part_cuts, &s2, &holds, &mut notes));
            }

            d.set_platforms(platforms);
            d.set_ef_lines(ef);
            for o in d.collision_outlines_mut() {
                warp_outline(o.vertices_mut(), warp, step, &planes);
            }

            for ring in d.footprints_mut() {
                warp_footprint(ring, warp, step, &planes);
            }

            // What the cleaning left of nothing (an outline cut to a sliver by a mitre) goes: the game's ground triangulation takes every
            // outline as it is.
            d.collision_outlines_mut().retain(|o| o.vertices().outline().len() >= 2);
            d.footprints_mut().retain(|r| r.len() >= 3);

            // The collision hull bent with the piece (and the corner's copies' hulls with them): it stayed the base's, straight and
            // flat over steps and half a piece off (user 2026-11-04: the stairs showed as not walkable, the hull over their platform).
            let sinks = splices.iter().filter_map(|sp| Some((sp.replaces?, sp.sink?))).collect::<Vec<_>>();
            // `influence_map_1` groups the hull's triangles by their indices (the straight wall's 7 groups cover its 104 triangles once each;
            // a piece's single group, all of them): each new triangle goes into the groups of the triangle it was cut from (user
            // 2026-11-05: the remade hull kept the base's groups, 440 of 544 triangles in none, the 104 named others).
            let groups_of = |bins: &[Vec<i16>]| {
                let mut of: HashMap<usize, Vec<usize>> = HashMap::new();
                for (g, list) in bins.iter().enumerate() {
                    for t in list.iter().filter_map(|&t| usize::try_from(t).ok()) {
                        of.entry(t).or_default().push(g);
                    }
                }

                of
            };
            let mut groups = d.influence_map_1().len();
            let base_of = groups_of(d.influence_map_1());
            let (mut hull, mut hull_groups) = (vec![], vec![]);
            for (t, poly) in collision_polygons(d.collision_3d(), warp, cuts, &planes, &sinks, drop_zy.map(|(z, _)| z)) {
                hull_groups.push(base_of.get(&t).cloned().unwrap_or_default());
                hull.push(poly);
            }

            for (sp, sd) in &shapes {
                let of = groups_of(sd.influence_map_1());
                groups = groups.max(sd.influence_map_1().len());
                for (t, poly) in collision_polygons(sd.collision_3d(), sp.warp, cuts, &sp.warp.clip_planes(), &[], None) {
                    hull_groups.push(of.get(&t).cloned().unwrap_or_default());
                    hull.push(poly);
                }
            }

            let from = write_collision(d.collision_3d_mut(), &hull);
            if groups > 0 {
                let mut bins = vec![vec![]; groups];
                for (t, &p) in from.iter().enumerate() {
                    for &g in &hull_groups[p] {
                        bins[g].push(t);
                    }
                }

                let bins = bins
                    .into_iter()
                    .map(|b| {
                        b.into_iter().map(|t| i16::try_from(t).map_err(|_| format!("{name}: hull triangle {t} past an i16"))).collect()
                    })
                    .collect::<Result<Vec<Vec<i16>>, String>>()?;
                d.set_influence_map_1(bins);
            }

            for (sp, mut sd) in shapes {
                let part_planes = sp.warp.clip_planes();
                for o in sd.collision_outlines_mut() {
                    warp_outline(o.vertices_mut(), sp.warp, step, &part_planes);
                }

                for ring in sd.footprints_mut() {
                    warp_footprint(ring, sp.warp, step, &part_planes);
                }

                d.collision_outlines_mut().extend(sd.collision_outlines().iter().filter(|o| o.vertices().outline().len() >= 2).cloned());
                d.footprints_mut().extend(sd.footprints().iter().filter(|r| r.len() >= 3).cloned());
            }

            // Pipes cut off by a corner are left out.
            d.pipes_mut().retain(|pipe| pipe.line().outline().iter().all(|q| inside(&planes, p3(q))));

            // A pipe's points at the ground (a door's or a ladder's foot, under 1 unit up) go onto the terrain.
            for pipe in d.pipes_mut() {
                for p in pipe.line_mut().outline_mut() {
                    let q = p3(p);
                    *p = point3(if q[1] < 1.0 { warp.ground_point(q) } else { warp.point(q) });
                }
            }

            for l in d.docking_lines_mut() {
                let (s, e) = (p2(l.start()), p2(l.end()));
                let mid = [(s[0] + e[0]) / 2.0, 0.0, (s[1] + e[1]) / 2.0];
                let a = warp.yaw(mid);
                let q = warp.point([s[0], 0.0, s[1]]);
                l.set_start(point2(q[0], q[2]));
                let q = warp.point([e[0], 0.0, e[1]]);
                l.set_end(point2(q[0], q[2]));
                let t = turn(p2(l.direction()), a);
                l.set_direction(point2(t[0], t[1]));
            }

            if !d.gates().is_empty() {
                notes.warnings.push(format!("{name}: gates kept as they are"));
            }

            warp_box(d.extents_mut(), warp, step);

            // The level's box holds all of it (the game's is its hull's extent): a corner's copies, merged in from a length away, were
            // outside it by up to a whole piece.
            let mut pts = d.collision_3d().vertices().iter().map(p3).collect::<Vec<_>>();
            pts.extend(d.platforms().iter().flat_map(|p| outline(p.vertices())));
            grow_box(d.extents_mut(), &pts);
        }
    }

    // Each level's platforms, of all the pieces, welded together (an end cap's platforms are a piece of their own).
    let levels = v.pieces().iter().map(|p| p.destructs().len()).max().unwrap_or(0);
    for k in 0..levels {
        let mut all = vec![];
        let mut counts = vec![];
        for piece in v.pieces() {
            let ps = piece.destructs().get(k).map(|d| d.platforms().clone()).unwrap_or_default();
            counts.push(ps.len());
            all.extend(ps);
        }

        weld_platforms(&mut all);
        let mut rest = all.into_iter();
        for (piece, n) in v.pieces_mut().iter_mut().zip(counts) {
            let mine = rest.by_ref().take(n).collect::<Vec<_>>();
            if let Some(d) = piece.destructs_mut().get_mut(k) {
                d.set_platforms(mine);
                drop_folded(d);
                for p in d.platforms_mut() {
                    wind_as_the_game(p);
                }

                merge_platforms(d);
            }
        }

        // Then the corners they only pass straight through, over every piece of the level (their shared edges are shared across pieces).
        let mut all = vec![];
        let mut counts = vec![];
        for piece in v.pieces() {
            let ps = piece.destructs().get(k).map(|d| d.platforms().clone()).unwrap_or_default();
            counts.push(ps.len());
            all.extend(ps);
        }

        simplify_platforms(&mut all);
        let mut rest = all.into_iter();
        for (piece, n) in v.pieces_mut().iter_mut().zip(counts) {
            let mine = rest.by_ref().take(n).collect::<Vec<_>>();
            if let Some(d) = piece.destructs_mut().get_mut(k) {
                d.set_platforms(mine);
            }
        }
    }

    warp_box(v.bounding_box_mut(), warp, step);
    let corners = v
        .pieces()
        .iter()
        .flat_map(|p| p.destructs())
        .flat_map(|d| {
            let b = d.extents();
            [[*b.min_x(), *b.min_y(), *b.min_z()], [*b.max_x(), *b.max_y(), *b.max_z()]]
        })
        .collect::<Vec<_>>();
    grow_box(v.bounding_box_mut(), &corners);
    warp_transforms(&mut v, warp);

    let mut out = vec![];
    v.encode(&mut out, &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    Ok((out, notes))
}

/// The x range of a logic file's box (where the piece starts and ends along the wall).
///
/// # Errors
///
/// The file doesn't read.
pub fn extent_x(bytes: &[u8]) -> Result<(f32, f32), String> {
    let v = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    let b = v.bounding_box();
    Ok((*b.min_x(), *b.max_x()))
}

/// The x and z ranges of a logic file's box (its footprint on the ground).
///
/// # Errors
///
/// The file doesn't read.
pub fn extent_xz(bytes: &[u8]) -> Result<[(f32, f32); 2], String> {
    let v = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    let b = v.bounding_box();
    Ok([(*b.min_x(), *b.max_x()), (*b.min_z(), *b.max_z())])
}

/// The z extent of a piece's walkway: its intact platforms lying at `height` (within a few centimetres). None without any.
pub fn walkway_z(bytes: &[u8], height: f32) -> Option<(f32, f32)> {
    let v = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).ok()?;
    let zs = v
        .pieces()
        .iter()
        .filter_map(|p| p.destructs().first())
        .flat_map(|d| d.platforms().iter().map(|q| outline(q.vertices())))
        .filter(|o| !o.is_empty() && o.iter().all(|q| (q[1] - height).abs() < 0.05))
        .flat_map(|o| o.into_iter().map(|q| q[2]))
        .collect::<Vec<_>>();
    (!zs.is_empty()).then(|| zs.iter().fold((f32::MAX, f32::MIN), |(a, b), &z| (a.min(z), b.max(z))))
}

/// The x extent a wall attaches to on a fort piece: where its walkway ends (its platforms' x extent, every piece's intact level), else
/// its box (`extent_x`) when the two differ by more than half a metre. TDD's gondor pieces' box is -10.53..10.76 while their walkways end
/// at -10.5 and 10.5: a wall on the box's end left a gap of a quarter of a metre (user, 2026-11-04). A side with a joint facing along x
/// ([`ends`]) is that joint: TDD's gondorean tower ends have their walkway's end at 10 and their box at 10.53, just over the half metre,
/// and a wall on them stood 0.53 off (2026-12-07, `wall_joint_check` on gondorianfieldcity's caps).
///
/// # Errors
///
/// The file doesn't read.
pub fn joint_extent_x(bytes: &[u8]) -> Result<(f32, f32), String> {
    let (lo, hi) = extent_x(bytes)?;
    let v = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    let xs = v
        .pieces()
        .iter()
        .filter_map(|p| p.destructs().first())
        .flat_map(|d| d.platforms().iter().flat_map(|q| q.vertices().outline().iter().map(|p| *p.x())))
        .collect::<Vec<_>>();
    let (wlo, whi) = xs.iter().fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
    let near = |w: f32, b: f32| (w - b).abs() <= 0.5;
    let (mut lo, mut hi) = (if near(wlo, lo) { wlo } else { lo }, if near(whi, hi) { whi } else { hi });
    for j in ends(bytes).unwrap_or_default() {
        if j.out[0] >= ALONG_X {
            hi = j.at[0];
        } else if j.out[0] <= -ALONG_X {
            lo = j.at[0];
        }
    }

    Ok((lo, hi))
}

/// A joint faces along x when its way out's x is at least this (the cosine of about 8 degrees; `scene::anchors` uses the same).
const ALONG_X: f32 = 0.99;

/// If a logic file writes back to the same bytes unchanged.
///
/// # Errors
///
/// The file doesn't read or doesn't write back.
pub fn round_trips(bytes: &[u8]) -> Result<bool, String> {
    let mut back = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    let mut out = vec![];
    back.encode(&mut out, &None).map_err(|e| format!("cs2.parsed: {e}"))?;
    Ok(out == bytes)
}

/// A box (`min_x` .. `max_z`) around the warp of the old one (its edges sampled every `step` metres along x).
fn warp_box(b: &mut Cube, warp: &dyn Warp, step: f32) {
    let (x0, x1, y0, y1, z0, z1) = (*b.min_x(), *b.max_x(), *b.min_y(), *b.max_y(), *b.min_z(), *b.max_z());
    if x0.is_nan() || x1.is_nan() || x0 > x1 {
        return;
    }

    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let parts = ((x1 - x0) / step).ceil().max(1.0) as usize;
    for k in 0..=parts {
        let x = x0 + (x1 - x0) * k as f32 / parts as f32;
        for y in [y0, y1] {
            for z in [z0, z1] {
                let q = warp.point([x, y, z]);
                for i in 0..3 {
                    lo[i] = lo[i].min(q[i]);
                    hi[i] = hi[i].max(q[i]);
                }
            }
        }
    }

    b.set_min_x(lo[0]);
    b.set_min_y(lo[1]);
    b.set_min_z(lo[2]);
    b.set_max_x(hi[0]);
    b.set_max_y(hi[1]);
    b.set_max_z(hi[2]);
}

/// Every transform of a logic file (the map flag's, and per level its soft collisions', emitters', attached buildings' and effects'),
/// moved and turned; not the pieces' `node_transform`.
fn warp_transforms(v: &mut Cs2Parsed, warp: &dyn Warp) {
    warp_matrix(v.ui_flag_mut().transform_mut(), warp);
    for piece in v.pieces_mut() {
        for d in piece.destructs_mut() {
            for s in d.soft_collisions_mut() {
                warp_matrix(s.transform_mut(), warp);
            }

            for e in d.arrow_emitters_mut() {
                warp_matrix(e.transform_mut(), warp);
            }

            for f in d.file_refs_mut() {
                warp_matrix(f.transform_mut(), warp);
            }

            for x in d.vfx_emitters_mut() {
                warp_matrix(x.matrix_1_mut(), warp);
            }

            for x in d.incendiary_points_1_mut() {
                warp_matrix(x.matrix_1_mut(), warp);
            }

            for x in d.incendiary_points_2_mut() {
                warp_matrix(x.matrix_1_mut(), warp);
            }
        }
    }
}

/// A transform (rows `m00` .. `m33`) moved and turned by the warp.
fn warp_matrix(t: &mut Transform4x4, warp: &dyn Warp) {
    let mut m = [
        [t.m00(), t.m01(), t.m02(), t.m03()],
        [t.m10(), t.m11(), t.m12(), t.m13()],
        [t.m20(), t.m21(), t.m22(), t.m23()],
        [t.m30(), t.m31(), t.m32(), t.m33()],
    ];
    transform(&mut m, warp);
    t.set_m00(m[0][0]);
    t.set_m01(m[0][1]);
    t.set_m02(m[0][2]);
    t.set_m03(m[0][3]);
    t.set_m10(m[1][0]);
    t.set_m11(m[1][1]);
    t.set_m12(m[1][2]);
    t.set_m13(m[1][3]);
    t.set_m20(m[2][0]);
    t.set_m21(m[2][1]);
    t.set_m22(m[2][2]);
    t.set_m23(m[2][3]);
    t.set_m30(m[3][0]);
    t.set_m31(m[3][1]);
    t.set_m32(m[3][2]);
    t.set_m33(m[3][3]);
}

/// A platform: its normal, its corners in order, and its three flags.
pub(crate) fn platform(
    normal: [f32; 3],
    corners: impl IntoIterator<Item = [f32; 3]>,
    [no_teleport, is_ground, disabled]: [bool; 3],
) -> Platform {
    let mut p = Platform::default();
    p.set_normal(point3(normal));
    set_outline(p.vertices_mut(), corners);
    p.set_no_teleport(no_teleport).set_is_ground(is_ground).set_disabled(disabled);
    p
}

fn outline(o: &Outline3d) -> Vec<[f32; 3]> {
    o.outline().iter().map(p3).collect()
}

fn set_outline(o: &mut Outline3d, points: impl IntoIterator<Item = [f32; 3]>) {
    o.set_outline(points.into_iter().map(point3).collect());
}

fn p3(p: &Point3d) -> [f32; 3] {
    [*p.x(), *p.y(), *p.z()]
}

fn p2(p: &Point2d) -> [f32; 2] {
    [*p.x(), *p.y()]
}

fn point3([x, y, z]: [f32; 3]) -> Point3d {
    Point3d::new(x, y, z)
}

fn point2(x: f32, y: f32) -> Point2d {
    let mut p = Point2d::default();
    p.set_x(x);
    p.set_y(y);
    p
}

#[cfg(test)]
mod tests {
    use super::piece_ends::cap_end;
    use super::*;

    /// A platform over these corners, facing up, no flags set.
    fn plat(pts: &[[f32; 3]]) -> Platform {
        platform([0.0, 1.0, 0.0], pts.iter().copied(), [false; 3])
    }

    /// A flat platform over x and z at height y.
    fn quad(x0: f32, x1: f32, z0: f32, z1: f32, y: f32) -> Platform {
        plat(&[[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]])
    }

    /// A firing line on platform `parent`.
    fn ef_line(start: [f32; 3], end: [f32; 3], direction: [f32; 3], parent: u32) -> EFLine {
        let mut l = EFLine::default();
        l.set_start(point3(start)).set_end(point3(end)).set_direction(point3(direction)).set_platform_id(parent);
        l
    }

    /// A collision hull of these points and triangles (only their corners set), its box empty.
    fn hull_of(verts: &[[f32; 3]], faces: &[[usize; 3]]) -> Collision3d {
        let mut c = Collision3d::default();
        c.set_vertices(verts.iter().map(|&p| point3(p)).collect());
        c.set_triangles(
            faces
                .iter()
                .map(|f| {
                    let mut t = CollisionTriangle::default();
                    t.set_vertex_1(f[0] as i32).set_vertex_2(f[1] as i32).set_vertex_3(f[2] as i32);
                    t
                })
                .collect(),
        );
        c
    }

    /// A hull triangle's corners, and its edges' ends and the triangles across them.
    fn corners_of(t: &CollisionTriangle) -> [usize; 3] {
        [*t.vertex_1(), *t.vertex_2(), *t.vertex_3()].map(|v| v as usize)
    }

    fn edges_of(t: &CollisionTriangle) -> [(usize, usize, i32); 3] {
        [
            (*t.edge_1_vertex_1() as usize, *t.edge_1_vertex_2() as usize, *t.across_face_index_1()),
            (*t.edge_2_vertex_1() as usize, *t.edge_2_vertex_2() as usize, *t.across_face_index_2()),
            (*t.edge_3_vertex_1() as usize, *t.edge_3_vertex_2() as usize, *t.across_face_index_3()),
        ]
    }

    /// A walkway (x 0..20, z 3..9 at y 15) under a step over x 5..10 whose cross-section is z 5.1..8.9: the step's box goes, the walkway
    /// keeps its outer and inner edges there and all of itself elsewhere; a platform under the box's heights is left whole.
    #[test]
    fn a_step_cuts_its_box_out_of_the_walkway() {
        let out = carve_platforms(
            &[quad(0.0, 20.0, 3.0, 9.0, 15.0), quad(0.0, 20.0, 3.0, 9.0, 2.0)],
            &[(5.0, 10.0)],
            Some(((5.1, 8.9), (14.0, 26.5))),
        )
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        let area = |ps: &[Platform]| ps.iter().map(|p| area_xz(&outline(p.vertices()))).sum::<f32>();
        let (walkway, low): (Vec<Platform>, Vec<Platform>) = out.into_iter().partition(|p| outline(p.vertices())[0][1] > 10.0);
        assert!((area(&walkway) - (120.0 - 5.0 * 3.8)).abs() < 1e-3, "{}", area(&walkway));
        assert!((area(&low) - 120.0).abs() < 1e-3);
        let inside_box = |q: &[f32; 3]| q[0] > 5.01 && q[0] < 9.99 && q[2] > 5.11 && q[2] < 8.89;
        assert!(!walkway.iter().any(|p| outline(p.vertices()).iter().any(inside_box)));
    }

    /// A step carves the walkway (platform 0) into pieces; the parapet's platform (1) and a firing line on it (parent 1) come after it:
    /// the line stays on the parapet's strip, and lines on the walkway's sides by the step on their own side's piece.
    #[test]
    fn firing_lines_keep_their_platform_when_one_before_is_carved() {
        let line = |x: f32, z: f32, parent: u32| ef_line([x - 0.25, 15.0, z], [x + 0.25, 15.0, z], [0.0, 0.0, -1.0], parent);
        let carved = carve_platforms(
            &[quad(0.0, 20.0, 3.0, 9.0, 15.0), quad(0.0, 20.0, 1.0, 3.0, 15.0)],
            &[(5.0, 10.0)],
            Some(((5.1, 8.9), (14.0, 26.5))),
        );
        let mut notes = LogicNotes::default();
        let cuts = Cuts { step: 100.0, at: vec![] };
        let (platforms, strips) = platform_strips(&carved, &crate::warp::Identity, &cuts, &|_| true, 0, &mut notes);
        let lines = place_lines(
            &[line(15.0, 2.0, 1), line(7.0, 4.0, 0), line(7.0, 8.95, 0)],
            &crate::warp::Identity,
            &cuts,
            &strips,
            &|_| true,
            &mut notes,
        );
        let under = |l: &EFLine| outline(platforms[*l.platform_id() as usize].vertices());
        let parapet = under(&lines[0]);
        assert!(parapet.iter().all(|q| q[2] <= 3.0 + 1e-3), "the parapet's line on {parapet:?}");
        let outer = under(&lines[1]);
        assert!(outer.iter().all(|q| q[2] <= 5.1 + 1e-3 && q[0] >= 5.0 - 1e-3 && q[0] <= 10.0 + 1e-3), "the walkway's line on {outer:?}");
        let inner = under(&lines[2]);
        assert!(inner.iter().all(|q| q[2] >= 8.9 - 1e-3), "the walkway's inner line on {inner:?}");
        assert_eq!(notes.orphan_lines, 0);
    }

    /// A firing line the length of the piece, along a bent wall: cut where the platform is (every 5), each part's ends on the bend (not a
    /// chord across it), in the line's order.
    #[test]
    fn a_long_firing_line_follows_the_bend() {
        let quad = quad(-10.0, 10.0, 3.0, 9.0, 15.0);
        let line = ef_line([9.84, 15.0, 8.5], [-9.84, 15.0, 8.5], [0.0, 0.0, 0.38], 0);
        let bend = crate::warp::Bend::turning(-10.0, 10.0, 0.6);
        let cuts = Cuts { step: 5.0, at: vec![] };
        let mut notes = LogicNotes::default();
        let (_, strips) = platform_strips(&[vec![quad]], &bend, &cuts, &|_| true, 0, &mut notes);
        let lines = place_lines(&[line], &bend, &cuts, &strips, &|_| true, &mut notes);
        assert_eq!(lines.len(), 4);
        assert_eq!(p3(lines[0].start()), bend.point([9.84, 15.0, 8.5]));
        assert_eq!(p3(lines[3].end()), bend.point([-9.84, 15.0, 8.5]));
        for (k, w) in [(0, 5.0), (1, 0.0), (2, -5.0)] {
            let at = bend.point([w, 15.0, 8.5]);
            let (a, b) = (p3(lines[k].end()), p3(lines[k + 1].start()));
            assert!((a[0] - at[0]).abs() < 1e-4 && (a[2] - at[2]).abs() < 1e-4 && a == b, "{a:?} {b:?} {at:?}");
        }

        assert_eq!(notes.orphan_lines, 0);
    }

    /// A wall's collision hull (a closed box) bent with the wall: cut where the platforms are, closed still (every edge between two
    /// triangles, each naming the other), its points where the bend puts them (the middle of its top on the bend, not on a chord).
    #[test]
    fn a_collision_hull_is_bent_and_stays_closed() {
        let corners = [
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 0.0, 9.0],
            [-10.0, 0.0, 9.0],
            [-10.0, 15.0, 0.0],
            [10.0, 15.0, 0.0],
            [10.0, 15.0, 9.0],
            [-10.0, 15.0, 9.0],
        ];
        let faces = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let mut hull = hull_of(&corners, &faces);
        hull.set_name("piece01_destruct01_collision3d".to_owned()).set_matrix_index(1);
        let bend = crate::warp::Bend::turning(-10.0, 10.0, 0.6);
        let flat = hull.clone();
        let polys =
            collision_polygons(&hull, &bend, &Cuts { step: 5.0, at: vec![] }, &[], &[], None).into_iter().map(|p| p.1).collect::<Vec<_>>();
        write_collision(&mut hull, &polys);

        let tris = hull.triangles();
        assert!(tris.len() >= 12 * 3, "{} triangles", tris.len());
        for (f, t) in tris.iter().enumerate() {
            for (k, (a, b, across)) in edges_of(t).into_iter().enumerate() {
                assert!(across >= 0, "triangle {f} edge {k} open");
                let theirs = corners_of(&tris[across as usize]);
                assert!(theirs.contains(&a) && theirs.contains(&b), "triangle {f} edge {k}: {across} does not share it");
            }
        }

        let verts = hull.vertices().iter().map(p3).collect::<Vec<_>>();
        for z in [0.0, 9.0] {
            let want = bend.point([0.0, 15.0, z]);
            assert!(verts.iter().any(|v| (0..3).all(|i| (v[i] - want[i]).abs() < 1e-3)), "no point at the top's middle, z {z}: {want:?}");
        }

        assert_eq!(*hull.bounding_box().max_x(), 0.0, "an empty box stays empty");

        // Under a stair over x 2..6 the top goes down, from SINK_IN in from its ends; the bottom and the top elsewhere stay (the sides'
        // points at the cuts are in between).
        let polys = collision_polygons(
            &flat,
            &crate::warp::Identity,
            &Cuts { step: 5.0, at: vec![] },
            &[],
            &[((2.0, 6.0), (14.5, 15.5))],
            Some((0.0, 9.0)),
        );
        let pts = polys.iter().flat_map(|p| p.1.iter().copied()).collect::<Vec<_>>();
        assert!(pts.iter().any(|p| (p[0] - 4.0).abs() < 1.8 && (p[1] - (15.0 - SINK)).abs() < 1e-4), "nothing sunk");
        let wrong = pts
            .iter()
            .filter(|p| p[1] > 14.0)
            .filter(|p| {
                !(if p[0] > 2.0 + SINK_IN - 1e-3 && p[0] < 6.0 - SINK_IN + 1e-3 {
                    (p[1] - (15.0 - SINK)).abs() < 1e-4
                } else {
                    (p[1] - 15.0).abs() < 1e-4
                })
            })
            .collect::<Vec<_>>();
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(pts.iter().filter(|p| p[1] < 1.0).all(|p| p[1] == 0.0));
    }

    /// Platforms meet edge to edge: a corner of one on the other's edge becomes a corner there too, corners a few millimetres apart
    /// become one (a stair's end against the walkway's pieces).
    #[test]
    fn platforms_are_welded_edge_to_edge() {
        let quad = |pts: [[f32; 3]; 4]| plat(&pts);
        let mut ps = vec![
            quad([[0.0, 15.0, 0.0], [1.0, 15.0, 0.0], [1.0, 15.0, 2.0], [0.0, 15.0, 2.0]]),
            quad([[1.0, 15.0, 0.0], [2.0, 15.0, 0.0], [2.0, 15.0, 0.7], [1.0, 15.0, 0.7]]),
            quad([[1.0, 15.0, 0.7], [2.0, 15.0, 0.7], [2.0, 15.0, 2.003], [1.0, 15.0, 2.003]]),
        ];
        weld_platforms(&mut ps);
        let a = outline(ps[0].vertices());
        assert_eq!(a, vec![[0.0, 15.0, 0.0], [1.0, 15.0, 0.0], [1.0, 15.0, 0.7], [1.0, 15.0, 2.0], [0.0, 15.0, 2.0]]);
        assert_eq!(outline(ps[2].vertices())[3], [1.0, 15.0, 2.0], "the corner 3 mm off is the other's");
        assert_eq!(outline(ps[1].vertices()).len(), 4);
    }

    /// Platforms go round the game's way (clockwise from above: a negative area over x, z): one made the other way is turned round, one
    /// made the game's way is kept.
    #[test]
    fn platforms_go_round_the_games_way() {
        let quad = |pts: [[f32; 3]; 4]| {
            let mut p = Platform::default();
            set_outline(p.vertices_mut(), pts);
            p
        };
        let area = |p: &Platform| {
            let o = outline(p.vertices());
            (0..o.len())
                .map(|i| {
                    let (a, b) = (o[(i + o.len() - 1) % o.len()], o[i]);
                    a[0] * b[2] - b[0] * a[2]
                })
                .sum::<f32>()
        };
        // The stepped bastion's stair, as the game has it.
        let mut game = quad([[5.8, 15.0, 9.0], [5.8, 15.0, 5.0], [-6.2, 25.0, 5.0], [-6.2, 25.0, 9.0]]);
        let before = game.clone();
        wind_as_the_game(&mut game);
        assert_eq!(game, before);
        assert!(area(&game) < 0.0);

        let mut ours = quad([[0.0, 15.0, 5.0], [3.0, 14.0, 5.0], [3.0, 14.0, 9.0], [0.0, 15.0, 9.0]]);
        wind_as_the_game(&mut ours);
        assert!(area(&ours) < 0.0);
        assert_eq!(outline(ours.vertices())[0], [0.0, 15.0, 9.0]);
    }

    /// At a sharp corner the two pieces' platforms meet edge to edge on the bisector (the gondor base, its slanted platform edge too, as
    /// Amon Calen's upper prow): every edge one has on the face, the other has as well.
    #[test]
    fn a_corners_two_sides_share_their_edges() {
        use crate::pieces::{PieceWarp, cuts_of, pieces};
        use crate::solver::{WallInput, solve};
        let ground = |_: f64, _: f64| 0.0;
        let p = crate::profile::test_profile("gondor_fort_straight").unwrap();
        let quad = plat;
        // gondor_fort_straight's walkway platforms (piece01, intact).
        let base = vec![
            vec![quad(&[[-10.5, 15.0, 8.5], [10.5, 15.0, 8.5], [10.5, 15.0, 3.25], [8.005, 15.0, 3.25]])],
            vec![quad(&[[8.005, 15.0, 3.25], [8.005, 15.0, 1.8], [-8.005, 15.0, 3.25], [-10.5, 15.0, 8.5]])],
            vec![quad(&[[8.005, 15.0, 1.8], [-8.005, 15.0, 1.8], [-8.005, 15.0, 3.25]])],
            vec![quad(&[[-8.005, 15.0, 3.25], [-10.5, 15.0, 3.25], [-10.5, 15.0, 8.5]])],
        ];
        for (tip, turn) in [([80.0, 40.0], "left"), ([80.0, -40.0], "right"), ([60.0, 70.0], "sharp")] {
            let input = WallInput {
                points: vec![[0.0, 0.0], tip, [160.0, 0.0]],
                sharp: vec![false, true, false],
                tolerance: 0.5,
                ..Default::default()
            };
            let plan = solve(&input, p, &ground);
            let s = plan.corners[0].0;
            let ps = pieces(&plan, p);
            let i = ps.iter().position(|q| (q.s.1 - s).abs() < 1e-6).unwrap();
            let edges = |k: usize| {
                let w = PieceWarp::new(&plan, p, ps[k], &ground);
                let mut notes = LogicNotes::default();
                let cuts = cuts_of(&plan, &ps[k], p);
                let (mut platforms, _) = platform_strips(&base, &w, &cuts, &|_| true, 0, &mut notes);
                // The copies of the base filling the corner's outer side, as `pieces::make_piece` brings them.
                for dx in w.overhangs() {
                    let copy = crate::warp::Shifted { inner: &w, dx };
                    platforms.extend(platform_strips(&base, &copy, &cuts, &|_| true, 0, &mut notes).0);
                }
                let (sn, cs) = ps[k].yaw.sin_cos();
                let scene = |q: [f32; 3]| {
                    let (x, z) = (f64::from(q[0]), f64::from(q[2]));
                    [ps[k].origin[0] + x * cs - z * sn, ps[k].origin[2] + x * sn + z * cs]
                };
                platforms
                    .iter()
                    .flat_map(|pl| {
                        let o = outline(pl.vertices()).into_iter().map(scene).collect::<Vec<_>>();
                        (0..o.len()).map(move |j| (o[j], o[(j + 1) % o.len()])).collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            };
            let (ea, eb) = (edges(i), edges(i + 1));
            let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 0.005;
            let on_b = |p: [f64; 2]| eb.iter().any(|&(x, y)| near(p, x) || near(p, y));
            let face = ea.iter().filter(|&&(x, y)| on_b(x) && on_b(y) && (x[0] - y[0]).hypot(x[1] - y[1]) > 0.05).collect::<Vec<_>>();
            assert!(face.len() >= 4, "{turn}: only {} edges on the face", face.len());
            for &&(x, y) in &face {
                assert!(
                    eb.iter().any(|&(u, v)| (near(x, u) && near(y, v)) || (near(x, v) && near(y, u))),
                    "{turn}: the edge {x:?} {y:?} is not the other side's"
                );
            }

            // The firing lines along the inner side (LowWall, Overflow: the length of the piece) stay on their own side of the bisector,
            // nothing reaching over the other side's walkway.
            let c = crate::pieces::sample_at(&plan, s).centre;
            let lines = [8.5f32, 7.5, 6.5].map(|z| ef_line([10.34, 15.0, z], [-10.34, 15.0, z], [0.0, 0.0, 0.38], 0));
            for (k, sign) in [(i, -1.0), (i + 1, 1.0)] {
                let w = PieceWarp::new(&plan, p, ps[k], &ground);
                let cuts = cuts_of(&plan, &ps[k], p);
                let mut notes = LogicNotes::default();
                let mut out = vec![];
                let (_, strips) = platform_strips(&base, &w, &cuts, &|_| true, 0, &mut notes);
                out.extend(place_lines(&lines, &w, &cuts, &strips, &|q| crate::warp::inside(&w.clip_planes(), q), &mut notes));
                for dx in w.overhangs() {
                    let copy = crate::warp::Shifted { inner: &w, dx };
                    let (_, strips) = platform_strips(&base, &copy, &cuts, &|_| true, 0, &mut notes);
                    out.extend(place_lines(&lines, &copy, &cuts, &strips, &|q| crate::warp::inside(&copy.clip_planes(), q), &mut notes));
                }

                let (sn, cs) = ps[k].yaw.sin_cos();
                let scene = |q: [f32; 3]| {
                    let (x, z) = (f64::from(q[0]), f64::from(q[2]));
                    [ps[k].origin[0] + x * cs - z * sn, ps[k].origin[2] + x * sn + z * cs]
                };
                let (da, db) = crate::pieces::section_end_dirs(&plan, s);
                let m = [da[0] + db[0], da[1] + db[1]];
                for l in &out {
                    for key in ["start", "end"] {
                        let q = scene(p3(if key == "start" { l.start() } else { l.end() }));
                        let side = ((q[0] - c[0]) * m[0] + (q[1] - c[1]) * m[1]) * sign;
                        assert!(side > -0.02, "{turn}: a line of piece {k} reaches {side:.3} past the bisector at {q:?}");
                    }
                }
            }

            // Every point one side has on the face, the other has too (no edge of one ends inside an edge of the other).
            let pts_a = face.iter().flat_map(|&&(x, y)| [x, y]).collect::<Vec<_>>();
            let pts_b = eb.iter().flat_map(|&(x, y)| [x, y]).collect::<Vec<_>>();
            assert!(pts_a.iter().all(|&q| pts_b.iter().any(|&r| near(q, r))), "{turn}");
        }
    }

    /// A hull cut by a corner's face (or an attached end's) is closed again: no open edge, its triangles facing out as the game's (a
    /// positive volume), the cut filled even where the cross-section is not convex.
    #[test]
    fn a_cut_hull_is_closed() {
        // A wall's cross-section with a parapet (an L, not convex), along x from -10 to 10, wound out as the game's hulls.
        let section = [[0.0f32, 0.0], [9.0, 0.0], [9.0, 15.0], [2.0, 15.0], [2.0, 17.0], [0.0, 17.0]];
        let (n, mut verts, mut faces) = (section.len(), vec![], vec![]);
        for x in [-10.0f32, 10.0] {
            verts.extend(section.iter().map(|&[z, y]| [x, y, z]));
        }

        for i in 0..n {
            let j = (i + 1) % n;
            faces.push([i, n + i, n + j]);
            faces.push([i, n + j, j]);
        }

        let flat = section.iter().map(|&[z, y]| [z, y]).collect::<Vec<_>>();
        for [a, b, c] in ear_clip_indices(&flat) {
            faces.push([a, c, b]);
            faces.push([n + a, n + b, n + c]);
        }

        let volume = |c: &Collision3d| {
            let v = c.vertices().iter().map(p3).collect::<Vec<_>>();
            c.triangles()
                .iter()
                .map(|t| {
                    let [a, b, d] = corners_of(t).map(|i| v[i]);
                    a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0]) + a[2] * (b[0] * d[1] - b[1] * d[0])
                })
                .sum::<f32>()
                / 6.0
        };
        let mut hull = hull_of(&verts, &faces);
        let flat_hull = hull.clone();
        write_collision(&mut hull, &faces.iter().map(|f| f.iter().map(|&i| verts[i]).collect::<Vec<_>>()).collect::<Vec<_>>());
        assert!(volume(&hull) > 0.0, "the test hull is wound out");

        for plane in [[1.0f32, 0.0, 2.0], [1.0, 0.6, 3.0], [-1.0, 0.8, 4.0]] {
            let polys = collision_polygons(&flat_hull, &crate::warp::Identity, &Cuts { step: 5.0, at: vec![] }, &[plane], &[], None)
                .into_iter()
                .map(|p| p.1)
                .collect::<Vec<_>>();
            let mut cut = flat_hull.clone();
            write_collision(&mut cut, &polys);
            let open = cut.triangles().iter().flat_map(|t| edges_of(t).map(|e| e.2)).filter(|&a| a < 0).count();
            assert_eq!(open, 0, "{plane:?}: open edges");
            assert!(volume(&cut) > 0.0 && volume(&cut) < volume(&hull), "{plane:?}: volume {} of {}", volume(&cut), volume(&hull));
        }
    }

    /// Neighbouring platforms become one where they stay flat together and convex, the firing lines following; a step in height or a
    /// concave result keeps them apart.
    #[test]
    fn platforms_lose_the_corners_they_pass_straight_through() {
        // Two strips across a walkway (z 0..9), as merging leaves them: each with the old bands' corners at z 3 and 6 on both sides,
        // clockwise from above. The shared side at x 1 has its two in-between corners in both; the outer sides (x 0 and x 2: a joint,
        // the next building's platforms link to them) have theirs in one platform each; a third platform beyond x 2 has (2, 3) as a
        // corner of its own, and its own corners on z 3.
        let a = plat(&[
            [1.0, 15.0, 0.0],
            [0.0, 15.0, 0.0],
            [0.0, 15.0, 3.0],
            [0.0, 15.0, 9.0],
            [1.0, 15.0, 9.0],
            [1.0, 15.0, 6.0],
            [1.0, 15.0, 3.0],
        ]);
        let b = plat(&[
            [2.0, 15.0, 0.0],
            [1.0, 15.0, 0.0],
            [1.0, 15.0, 3.0],
            [1.0, 15.0, 6.0],
            [1.0, 15.0, 9.0],
            [2.0, 15.0, 9.0],
            [2.0, 15.0, 3.0],
        ]);
        let c = plat(&[[3.0, 15.0, 0.0], [2.0, 15.0, 0.0], [2.0, 15.0, 3.0], [3.0, 15.0, 3.0]]);
        let mut ps = vec![a, b, c];
        simplify_platforms(&mut ps);
        let o = ps.iter().map(|p| outline(p.vertices())).collect::<Vec<_>>();

        // The shared side is one edge, the same in both, the other way round.
        assert!(!o[0].contains(&[1.0, 15.0, 3.0]) && !o[0].contains(&[1.0, 15.0, 6.0]), "{:?}", o[0]);
        assert!(!o[1].contains(&[1.0, 15.0, 3.0]) && !o[1].contains(&[1.0, 15.0, 6.0]), "{:?}", o[1]);
        let edges = |o: &[[f32; 3]]| (0..o.len()).map(|i| (o[i], o[(i + 1) % o.len()])).collect::<Vec<_>>();
        assert!(edges(&o[0]).contains(&([1.0, 15.0, 9.0], [1.0, 15.0, 0.0])), "{:?}", o[0]);
        assert!(edges(&o[1]).contains(&([1.0, 15.0, 0.0], [1.0, 15.0, 9.0])), "{:?}", o[1]);

        // A's outer corner (one platform's only) and B's corner the third platform shares stay; the third platform is as it was.
        assert!(o[0].contains(&[0.0, 15.0, 3.0]), "{:?}", o[0]);
        assert!(o[1].contains(&[2.0, 15.0, 3.0]), "{:?}", o[1]);
        assert_eq!(o[2].len(), 4);

        // A bend along a strip's shared side is a corner: kept.
        let a = plat(&[[1.0, 15.0, 0.0], [0.0, 15.0, 0.0], [0.0, 15.0, 9.0], [1.0, 15.0, 9.0], [1.1, 15.0, 4.5]]);
        let b = plat(&[[2.0, 15.0, 0.0], [1.0, 15.0, 0.0], [1.1, 15.0, 4.5], [1.0, 15.0, 9.0], [2.0, 15.0, 9.0]]);
        let mut ps = vec![a, b];
        simplify_platforms(&mut ps);
        assert!(ps.iter().all(|p| p.vertices().outline().len() == 5));
    }

    #[test]
    fn platforms_merge_where_they_stay_convex() {
        // Clockwise from above, as the game's: x back along z 0, x on along z 2.
        let strip = |x0: f32, x1: f32, y: f32| plat(&[[x1, y, 0.0], [x0, y, 0.0], [x0, y, 2.0], [x1, y, 2.0]]);
        let line = |parent: u32| ef_line([0.0, 15.0, 1.0], [1.0, 15.0, 1.0], [0.0, 0.0, 1.0], parent);
        let level = |platforms: Vec<Platform>, lines: Vec<EFLine>| {
            let mut d = Destruct::default();
            d.set_platforms(platforms).set_ef_lines(lines);
            d
        };

        // Three strips in a row, one higher beyond them: the three are one, its line on it, the higher one's on what it became.
        let mut d = level(
            vec![strip(0.0, 0.1, 15.0), strip(0.1, 3.0, 15.0), strip(3.0, 3.05, 15.0), strip(3.05, 5.0, 15.5)],
            vec![line(0), line(2), line(3)],
        );
        merge_platforms(&mut d);
        let ps = d.platforms();
        assert_eq!(ps.len(), 2, "{ps:?}");
        let parents = d.ef_lines().iter().map(|l| *l.platform_id() as usize).collect::<Vec<_>>();
        assert_eq!(parents[0], parents[1]);
        assert_ne!(parents[0], parents[2]);
        let flat = outline(ps[parents[0]].vertices());
        assert!(flat.iter().all(|q| q[1] == 15.0) && (area_xz(&flat) - 6.1).abs() < 1e-3, "{flat:?}");

        // An L: its two arms stay two platforms (no platform of the game's is concave).
        let mut d =
            level(vec![strip(0.0, 4.0, 15.0), plat(&[[1.0, 15.0, 2.0], [0.0, 15.0, 2.0], [0.0, 15.0, 5.0], [1.0, 15.0, 5.0]])], vec![]);
        merge_platforms(&mut d);
        assert_eq!(d.platforms().len(), 2);

        // A corner a third platform shares, in a straight line on the merged outline, stays.
        let mut d = level(
            vec![
                plat(&[[1.0, 15.0, 0.0], [0.0, 15.0, 0.0], [0.0, 15.0, 2.0], [1.0, 15.0, 2.0]]),
                plat(&[[2.0, 15.0, 0.0], [1.0, 15.0, 0.0], [1.0, 15.0, 2.0], [2.0, 15.0, 2.0]]),
            ],
            vec![],
        );
        merge_platforms(&mut d);
        let o = outline(d.platforms()[0].vertices());
        assert_eq!(d.platforms().len(), 1);
        assert!(o.contains(&[1.0, 15.0, 0.0]) && o.contains(&[1.0, 15.0, 2.0]), "{o:?}");
    }

    #[test]
    fn an_end_cap_gives_its_outer_side_and_the_way_out() {
        // roman_fort_straight's left cap (x -10..-8, z 0.5..3, 15 m up): the joint at x -10, the wall leaving along -x.
        let cap = [[-10.0, 15.0, 0.5], [-8.0, 15.0, 0.5], [-8.0, 15.0, 3.0], [-10.0, 15.0, 3.0]];
        let e = cap_end(&cap, [0.0, 5.0], &[], &[], &[], None).expect("a cap");
        assert_eq!(e.at, [-10.0, 15.0, 1.75]);
        assert_eq!(e.out, [-1.0, 0.0]);
        assert_eq!(e.side, [0.0, -1.0], "the outer face towards -z (the cap at z 0.5..3 of the walk's 0.5..9)");

        // roman_fort_internal_corner's other cap (x 0.5..3, z 0..2), the body towards +z: the wall leaves along -z.
        let cap = [[0.5, 15.0, 0.0], [3.0, 15.0, 0.0], [3.0, 15.0, 2.0], [0.5, 15.0, 2.0]];
        let e = cap_end(&cap, [-2.0, 18.0], &[], &[], &[], None).expect("a cap");
        assert_eq!(e.at, [1.75, 15.0, 0.0]);
        assert_eq!(e.out, [0.0, -1.0]);

        // The bastion's high cap, its inner side slanted: the joint at x 10, out along +x.
        let cap = [[8.0, 25.0, 0.5], [8.97, 25.0, 1.95], [10.0, 25.0, 3.0], [10.0, 25.0, 0.5]];
        let e = cap_end(&cap, [0.0, 4.0], &[], &[], &[], None).expect("a cap");
        assert_eq!(e.at, [10.0, 25.0, 1.75]);
        assert_eq!(e.out, [1.0, 0.0]);

        // Not a cap: a long platform.
        // The bastion's high end: the body's centre is beyond the cap (the tower juts out), the walk by the cap is not (z 1.95..9).
        let cap = [[8.0, 25.0, 0.5], [10.0, 25.0, 0.5], [10.0, 25.0, 3.0], [8.0, 25.0, 3.0]];
        let walk = [[6.2, 1.95], [10.0, 1.95], [10.0, 9.0], [6.2, 9.0], [-5.0, -5.0], [8.0, -5.0], [8.0, 4.5]];
        assert_eq!(cap_end(&cap, [0.0, -1.0], &walk, &[], &[], None).expect("a cap").side, [0.0, -1.0]);

        assert!(
            cap_end(&[[-10.0, 15.0, 3.0], [10.0, 15.0, 3.0], [10.0, 15.0, 9.0], [-10.0, 15.0, 9.0]], [0.0, 5.0], &[], &[], &[], None)
                .is_none()
        );
    }

    /// The name the synthetic logic file's ui flag has (its length places the pieces' count in the bytes).
    const UI_FLAG: &str = "ui_flag";

    /// A logic file made in code, written at `version`: one piece with one level holding a walkway, a hard outline, a footprint ring, a
    /// door link and a firing line on the walkway, in a box x -10..10, y 0..15, z 0..9.
    fn synthetic_logic(version: u32) -> (Cs2Parsed, Vec<u8>) {
        use rpfm_lib::files::cs2_parsed::{CollisionOutline, Piece, Pipe};

        let ring = |pts: &[[f32; 3]]| {
            let mut o = Outline3d::default();
            set_outline(&mut o, pts.iter().copied());
            o
        };
        let walk = [[-10.0, 15.0, 0.5], [10.0, 15.0, 0.5], [10.0, 15.0, 9.0], [-10.0, 15.0, 9.0]];
        let mut cube = Cube::default();
        cube.set_min_x(-10.0).set_min_y(0.0).set_min_z(0.0).set_max_x(10.0).set_max_y(15.0).set_max_z(9.0);

        let mut line = ef_line([-8.0, 15.0, 1.0], [8.0, 15.0, 1.0], [0.0, 0.0, -1.0], 0);
        line.set_name("ef_line_0".to_owned());

        let mut pipe = Pipe::default();
        pipe.set_name("door_0".to_owned()).set_line(ring(&[[0.0, 0.0, 10.0], [0.0, 15.0, 8.0]]));

        let mut outline_0 = CollisionOutline::default();
        outline_0
            .set_name("outline_0".to_owned())
            .set_vertices(ring(&[[-10.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 9.0], [-10.0, 0.0, 9.0]]))
            .set_uk_1(7);
        let corner = |x: f32, y: f32, kind: u32| {
            let mut c = FootprintCorner::default();
            c.set_vertex(point2(x, y)).set_vertex_type(kind);
            c
        };

        let mut d = Destruct::default();
        d.set_name("piece01_destruct01".to_owned())
            .set_extents(cube.clone())
            .set_platforms(vec![platform([0.0, 1.0, 0.0], walk, [true, false, true])])
            .set_collision_outlines(vec![outline_0])
            .set_footprints(vec![vec![corner(-10.0, 0.0, 1), corner(10.0, 0.0, 0), corner(10.0, 9.0, 0)]])
            .set_pipes(vec![pipe])
            .set_ef_lines(vec![line])
            .set_f_1(0.25);

        let mut piece = Piece::default();
        piece.set_name("piece01".to_owned()).set_node_name("piece01_node".to_owned()).set_destructs(vec![d]).set_f_6(1.5);

        let mut parsed = Cs2Parsed::default();
        parsed.set_version(version).set_bounding_box(cube).set_int_1(3).set_pieces(vec![piece]);
        parsed.ui_flag_mut().set_name(UI_FLAG.to_owned());
        let mut bytes = vec![];
        parsed.encode(&mut bytes, &None).unwrap();
        (parsed, bytes)
    }

    /// A logic file made in code (no game file) reads back to what was written and writes back to the same bytes, at every version the
    /// reader knows; and what the module reads of it is what was put in.
    #[test]
    fn a_synthetic_logic_file_round_trips_byte_for_byte() {
        for version in [0, 8, 9, 10, 11, 12, 13, 18, 20, 21] {
            let (built, bytes) = synthetic_logic(version);
            let mut once = Cs2Parsed::decode(&mut Cursor::new(&bytes), &None).unwrap_or_else(|e| panic!("v{version}: {e}"));
            let mut again = vec![];
            once.encode(&mut again, &None).unwrap();
            assert_eq!(again, bytes, "v{version}: written again, not the same bytes");
            let twice = Cs2Parsed::decode(&mut Cursor::new(&again), &None).unwrap();
            assert_eq!(once, twice, "v{version}");
            assert_eq!(round_trips(&bytes), Ok(true), "v{version}");

            // The file's box is in versions 8 to 18 (0, 20 and 21 have none).
            if (8..=18).contains(&version) {
                assert_eq!(extent_x(&bytes), Ok((-10.0, 10.0)), "v{version}");
                assert_eq!(extent_xz(&bytes), Ok([(-10.0, 10.0), (0.0, 9.0)]), "v{version}");
            }

            // Version 11 holds every field set here (13 has no level's `f_1`, and so on), so it reads back to what was built.
            if version == 11 {
                assert_eq!(once, built);
                assert_eq!(walkway_z(&bytes, 15.0), Some((0.5, 9.0)));
            }
        }
    }

    /// A logic file cut short anywhere, with a byte too many, of a version the reader does not know, or with a count far past its end is
    /// an error, never a panic.
    #[test]
    fn a_truncated_or_malformed_logic_file_is_an_error() {
        let (_, bytes) = synthetic_logic(13);
        for n in 0..bytes.len() {
            assert!(round_trips(&bytes[..n]).is_err(), "cut at {n} of {}", bytes.len());
            assert!(extent_x(&bytes[..n]).is_err(), "cut at {n}");
            assert!(ends(&bytes[..n]).is_err(), "cut at {n}");
            assert!(walkway_z(&bytes[..n], 15.0).is_none(), "cut at {n}");
        }

        let mut longer = bytes.clone();
        longer.push(0);
        assert!(round_trips(&longer).is_err());

        let mut unknown = bytes.clone();
        unknown[..4].copy_from_slice(&99u32.to_le_bytes());
        assert!(round_trips(&unknown).is_err());
        assert!(warp_logic(&unknown, &crate::warp::Bend::turning(-10.0, 10.0, 0.0), &Cuts { step: 5.0, at: vec![] }).is_err());

        // The pieces' count: after the version, the box (6 f32), the ui flag's name (u16 length, UTF-16) and transform (16 f32), and
        // `int_1`.
        let at = 4 + 24 + 2 + 2 * UI_FLAG.len() + 64 + 4;
        assert_eq!(bytes[at..at + 4], 1u32.to_le_bytes());
        let mut huge = bytes.clone();
        huge[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(round_trips(&huge).is_err());

        assert!(round_trips(&[]).is_err());
    }
}
