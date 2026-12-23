//! A battle tile's terrain no-go outlines (`bmd_nogo_data.bin`'s `TERRAIN_OUTLINES`: empireutility `no_go_outlines_from_heights`): made from
//! the tile's height field as Attila's are ([`crate::attila::terrain_outlines`]), and an edit of the heights brought into those a file has.
//!
//! Gate: `tk_battle_terrain_parity`.

use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};

use crate::attila::terrain_outlines::{blur, no_go, outlines_of};
use crate::conventions::Bob;

pub type Outline = Vec<(f32, f32)>;

/// `maximum_passable_slope_angle_degrees`.
const MAX_PASSABLE_SLOPE: f32 = 30.0;

/// The outlines of a height field (`w * h`, row-major), `cell` world units a sample (an 8 x 8 tile's 1025 samples: 2). `ground` says
/// which samples a mask leaves in (`terrain::Field::ground`): the step down at its edge is no slope.
pub fn outlines(field: &[f32], ground: &[bool], w: usize, h: usize, cell: f32) -> Vec<Outline> {
    traced(&no_go(field, w, h, cell, MAX_PASSABLE_SLOPE, ground), w, h, cell)
}

/// The outlines of the no-go samples, blurred before: all but the last column and row, which stay as they are.
fn traced(no_go: &[bool], w: usize, h: usize, cell: f32) -> Vec<Outline> {
    let inner: Vec<bool> = no_go.chunks_exact(w).take(h - 1).flat_map(|row| &row[..w - 1]).copied().collect();
    let mut field = no_go.to_vec();
    for (row, blurred) in field.chunks_exact_mut(w).zip(blur(&inner, w - 1, h - 1).chunks_exact(w - 1)) {
        row[..w - 1].copy_from_slice(blurred);
    }

    outlines_of(&field, w, h, cell, Bob::ThreeKingdoms)
}

/// The outlines a file has after an edit of the heights ([`outlines`]' field before and after), `carried` those it came with.
///
/// The file need not have what the heights give: `settlement_city_han_a/small_walled` has no outline round its palace's plateau. The
/// samples of an outline it leaves out are passable then, before and after, and only what differs between the two goes into the file.
pub fn edited(carried: &[Outline], heights: [&[f32]; 2], ground: &[bool], (w, h): (usize, usize), cell: f32) -> Vec<Outline> {
    // two outlines of one place: apart by the simplification at most
    let near = 3.0 * cell;
    let [mut before, mut after] = heights.map(|field| no_go(field, w, h, cell, MAX_PASSABLE_SLOPE, ground));
    let old = traced(&before, w, h, cell);
    let left_out: Vec<&Outline> = old.iter().filter(|o| !carried.iter().any(|c| together(c, o, near))).collect();
    if !left_out.is_empty() {
        for i in (0..w * h).filter(|&i| ground[i]) {
            let at = ((i % w) as f32 * cell, (i / w) as f32 * cell);
            if before[i] && left_out.iter().any(|o| covers(o, at, near)) {
                (before[i], after[i]) = (false, false);
            }
        }
    }
    changed(carried, &traced(&before, w, h, cell), &traced(&after, w, h, cell), near)
}

/// `carried` with what differs from `old` to `new`: without the outlines that are gone, with those that are new.
fn changed(carried: &[Outline], old: &[Outline], new: &[Outline], near: f32) -> Vec<Outline> {
    let gone: Vec<&Outline> = old.iter().filter(|o| !new.contains(o)).collect();
    let stays = |c: &&Outline| !gone.iter().any(|o| together(c, o, near));
    carried.iter().filter(stays).chain(new.iter().filter(|n| !old.contains(n))).cloned().collect()
}

/// Whether two outlines are of the same place: at least half of the points of one within `near` of the other.
fn together(a: &Outline, b: &Outline, near: f32) -> bool {
    let follows = |a: &Outline, b: &Outline| 2 * a.iter().filter(|p| beside(b, **p, near)).count() >= a.len();
    follows(a, b) || follows(b, a)
}

fn beside(o: &Outline, p: (f32, f32), near: f32) -> bool {
    (0..o.len()).any(|i| {
        let (s, e) = (o[i], o[(i + 1) % o.len()]);
        let (dx, dz) = (e.0 - s.0, e.1 - s.1);
        let t = (((p.0 - s.0) * dx + (p.1 - s.1) * dz) / (dx * dx + dz * dz).max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
        (p.0 - s.0 - dx * t).hypot(p.1 - s.1 - dz * t) <= near
    })
}

/// Whether a point is in an outline or within `near` of it.
fn covers(o: &Outline, p: (f32, f32), near: f32) -> bool {
    let crossed = |i: usize| {
        let (s, e) = (o[i], o[(i + 1) % o.len()]);
        (s.1 > p.1) != (e.1 > p.1) && p.0 < s.0 + (p.1 - s.1) / (e.1 - s.1) * (e.0 - s.0)
    };
    (0..o.len()).filter(|&i| crossed(i)).count() % 2 == 1 || beside(o, p, near)
}

/// The `TERRAIN_OUTLINES` of a BMD 35 file.
///
/// # Errors
///
/// The bytes are not a version-35 BMD.
pub fn terrain_outlines(bmd: &[u8]) -> Result<Vec<Outline>, String> {
    use rpfm_lib::files::Decodeable;
    let file = Bmd::decode(&mut std::io::Cursor::new(bmd), &None).map_err(|e| e.to_string())?;
    let Some(tree) = file.tree() else { return Err("not a version 35 BMD".into()) };
    let list = tree.children().iter().find(|c| c.tag() == "TERRAIN_OUTLINES").ok_or("no TERRAIN_OUTLINES")?;
    let point = |p: &BmdNode| {
        let at =
            |k: &str| p.attributes().iter().find_map(|(n, v)| if let (true, BmdValue::F32(v)) = (n == k, v) { Some(*v) } else { None });
        Some((at("x")?, at("y")?))
    };
    Ok(list.children().iter().map(|o| o.children().iter().flat_map(|o| o.children()).filter_map(point).collect()).collect())
}

/// A BMD 35 file with its `TERRAIN_OUTLINES` replaced by these outlines (`EMPIRE_OUTLINE` > `OUTLINE` > `position` x, y).
///
/// # Errors
///
/// The bytes are not a version-35 BMD, or the BMD does not encode.
pub fn with_terrain_outlines(bmd: &[u8], outlines: &[Outline]) -> Result<Vec<u8>, String> {
    use rpfm_lib::files::{Decodeable, Encodeable};
    let mut file = Bmd::decode(&mut std::io::Cursor::new(bmd), &None).map_err(|e| e.to_string())?;
    let Some(tree) = file.tree_mut().as_mut() else { return Err("not a version 35 BMD".into()) };
    let Some(list) = tree.children_mut().iter_mut().find(|c| c.tag() == "TERRAIN_OUTLINES") else {
        return Err("no TERRAIN_OUTLINES".into());
    };
    let node = |tag: &str| {
        let mut n = BmdNode::default();
        n.set_tag(tag.to_owned());
        n
    };
    let made: Vec<BmdNode> = outlines
        .iter()
        .map(|o| {
            let mut outline = node("OUTLINE");
            for &(x, y) in o {
                let mut p = node("position");
                p.set_attributes(vec![("x".to_owned(), BmdValue::F32(x)), ("y".to_owned(), BmdValue::F32(y))]);
                outline.children_mut().push(p);
            }
            let mut empire = node("EMPIRE_OUTLINE");
            empire.children_mut().push(outline);
            empire
        })
        .collect();
    list.set_children(made);
    let mut out = vec![];
    file.encode(&mut out, &None).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_changes_its_own_outlines_only() {
        // flat ground of 200 x 200 samples with blocks of 10 m on it
        let (w, h) = (200, 200);
        let blocks = |list: &[(usize, usize, usize)]| {
            let mut field = vec![0f32; w * h];
            for &(x, z, side) in list {
                (z..z + side).for_each(|z| field[z * w + x..][..side].fill(10.0));
            }
            field
        };
        let ground = vec![true; w * h];
        let of = |list: &[(usize, usize, usize)]| outlines(&blocks(list), &ground, w, h, 2.0);
        // the file has the first block's outline and one the heights don't give, but none round the second, the plateau
        let (hill, plateau) = ((20, 20, 20), (100, 100, 40));
        let painted: Outline = vec![(300.0, 20.0), (330.0, 20.0), (330.0, 60.0)];
        let carried = [of(&[hill])[0].clone(), painted.clone()];
        let edit = |list: &[(usize, usize, usize)]| edited(&carried, [&blocks(&[hill, plateau]), &blocks(list)], &ground, (w, h), 2.0);
        assert_eq!(edit(&[hill, plateau]), carried);

        // a new block far off, and one that touches the plateau
        let far = (20, 150, 12);
        assert_eq!(edit(&[hill, plateau, far]), [&carried[..], &of(&[far])].concat());
        let with_one_beside = edit(&[hill, plateau, (80, 110, 20)]);
        assert_eq!((with_one_beside.len(), &with_one_beside[..2]), (3, &carried[..]));
        assert!(with_one_beside[2].iter().all(|p| (150.0..=210.0).contains(&p.0)), "{:?}", with_one_beside[2]);

        // the hill made larger, then levelled; the plateau levelled
        let larger = (18, 18, 24);
        assert_eq!(edit(&[larger, plateau]), [&carried[1..], &of(&[larger])].concat());
        assert_eq!(edit(&[plateau]), carried[1..]);
        assert_eq!(edit(&[hill]), carried);
    }
}
