//! A battle tile's terrain no-go outlines (`bmd_nogo_data.bin`'s `TERRAIN_OUTLINES`: empireutility `no_go_outlines_from_heights`): made from
//! the tile's height field as Attila's are ([`crate::attila::terrain_outlines`]).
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
