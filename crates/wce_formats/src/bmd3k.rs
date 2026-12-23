//! What a Three Kingdoms battle map definition (BMD 35, rpfm_lib's layout-table tree) places, as models and matrices: the props of its
//! `PROP_LIST`, its buildings (`BATTLEFIELD_BUILDING_LIST`, each resolved to its own models), its prefab instances. 3K's buildings
//! are composites: `rigidmodels/buildings/<key>/` holds either the pieces' models
//! (`*_destruct01.rigid_model_v2`) or the pieces' own BMDs (`*_destruct01.bmd`), which place set pieces (other building keys) and props
//! in their turn. Pure: the caller reads and lists the packs' files.

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};

/// A row-major 4 x 4 matrix for column vectors (translation in the last column), as `wce_foundation::math::Float4x4::m`.
pub type Matrix = [[f32; 4]; 4];

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    let mut r = [[0.0; 4]; 4];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }

    r
}

/// A placed model.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub model: String,
    pub world: Matrix,
}

/// The variant a settlement is read in when none is given: medium density, building and tower levels at their highest, intact, the first
/// siege escalation, summer, temperate (tag values of the BMDs' `META_TAG_KEYS`).
pub const DEFAULT_VARIANT: [&str; 7] = [
    "settlement_density_medium",
    "building_level_5",
    "settlement_tower_level_3",
    "settlement_state_intact",
    "settlement_escalation_level_1",
    "su",
    "temperate",
];

/// What a BMD and the buildings it names place; what could not be followed.
#[derive(Clone, Debug, Default)]
pub struct Parts {
    pub parts: Vec<Part>,
    pub missing: Vec<String>,
}

/// The packs, as the resolver needs them.
pub struct Source<'a> {
    pub read: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    /// The files under a folder (`rigidmodels/buildings/<key>/`), lower case.
    pub list: &'a dyn Fn(&str) -> Vec<String>,
    /// The variant the parts are for (tag values, [`shows`]): a composite building holds a set of pieces per building level (`s_building11_nf`:
    /// set01 at levels 1 and 2, set02 at 3 and 4, set03 at 5), of which one shows. Empty: every part.
    pub variant: &'a [String],
    /// The building's own values, in place of the variant's ([`with_own`]): its settlement district, what its layer gives.
    pub own: &'a [String],
}

/// A version 35 BMD's tag table (`META_TAG_KEYS`): (category, value) per bit of its objects' `meta_tags`.
pub fn tag_table(tree: &BmdNode) -> Vec<(String, String)> {
    let mut out = vec![];
    let Some(keys) = tree.child("META_TAG_KEYS") else { return out };
    let mut entries = vec![];
    keys.descendants("meta_data_entry", &mut entries);
    for e in entries {
        let category = e.attribute("name").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
        let mut values = vec![];
        e.descendants("value", &mut values);
        for v in values {
            out.push((category.clone(), v.text().as_ref().and_then(|t| t.as_str()).unwrap_or_default().to_owned()));
        }
    }

    out
}

/// Whether an object shows in the variant: for every category its `meta_tags` mask covers that the variant has a value of (in this
/// file's table), its flags hold that value; the categories the variant says nothing of pass (a settlement's districts, its owner).
pub fn shows(n: &BmdNode, table: &[(String, String)], variant: &[String]) -> bool {
    let Some(tags) = n.child("meta_tags") else { return true };
    let (flags, mask) =
        (tags.attribute("flags").and_then(|v| v.as_u64()).unwrap_or(0), tags.attribute("mask").and_then(|v| v.as_u64()).unwrap_or(0));
    if mask == 0 {
        return true;
    }

    let mut categories: Vec<&str> =
        table.iter().enumerate().filter(|(b, _)| *b < 64 && mask >> b & 1 == 1).map(|(_, (c, _))| c.as_str()).collect();
    categories.dedup();
    categories.into_iter().all(|c| {
        let chosen: Vec<usize> = table
            .iter()
            .enumerate()
            .filter(|(b, (cat, val))| *b < 64 && cat == c && variant.iter().any(|v| v == val))
            .map(|(b, _)| b)
            .collect();
        chosen.is_empty() || chosen.iter().any(|b| flags >> b & 1 == 1)
    })
}

/// `variant` with `own` values in place of its ones of the same categories (in the file's `table`).
pub fn with_own(variant: &[String], own: &[String], table: &[(String, String)]) -> Vec<String> {
    let category = |v: &String| table.iter().find(|(_, value)| value == v).map(|(c, _)| c);
    let replaced: Vec<&String> = own.iter().filter_map(category).collect();
    let kept = variant.iter().filter(|v| category(v).is_none_or(|c| !replaced.contains(&c)));
    kept.chain(own).cloned().collect()
}

fn attr_f32(n: &BmdNode, name: &str) -> f32 {
    n.attribute(name).and_then(BmdValue::as_f32).unwrap_or(0.0)
}

/// A BMD `transform` element: `m00..m32` (rows are the basis vectors, the last row the translation; a 4 x 4 one has `m03..m33` too)
/// as a matrix for column vectors.
pub fn transform_matrix(t: &BmdNode) -> Matrix {
    let m = |r: usize, c: usize| attr_f32(t, &format!("m{r}{c}"));
    let mut out = IDENTITY;
    for c in 0..3 {
        for r in 0..3 {
            out[r][c] = m(c, r);
        }

        out[c][3] = m(3, c);
    }

    out
}

/// The rigid model a `.wsmodel` names (`<geometry>`; its `<materials>` override the model's, not read yet), lower case.
pub fn wsmodel_geometry(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let start = text.find("<geometry>")? + "<geometry>".len();
    let end = start + text[start..].find("</geometry>")?;
    Some(text[start..end].trim().replace('\\', "/").to_lowercase())
}

/// The tree of a version 35 BMD; `None` for another version or an unreadable file.
pub fn bmd_tree(bytes: &[u8]) -> Option<BmdNode> {
    let bmd = Bmd::decode(&mut Cursor::new(bytes), &None).ok()?;
    bmd.tree().clone()
}

/// The parts a BMD file places, in `base`'s frame. `depth`: the nesting so far (stopped past 8).
pub fn bmd_parts(src: &Source, path: &str, base: &Matrix, depth: usize, out: &mut Parts) {
    if depth > 8 {
        out.missing.push(format!("{path}: nested too deep"));
        return;
    }

    let Some(tree) = (src.read)(path).as_deref().and_then(bmd_tree) else {
        out.missing.push(format!("{path}: not a readable BMD 35"));
        return;
    };
    // the objects of the variant only ([`Source::variant`])
    let table = tag_table(&tree);
    let variant = with_own(src.variant, src.own, &table);
    let shown = |n: &BmdNode| shows(n, &table, &variant);

    // Props: the model paths are a list of keys the props index.
    let mut lists = vec![];
    tree.descendants("PROP_LIST", &mut lists);
    for list in lists {
        let keys = list
            .child("KEYS")
            .map(|k| {
                k.children().iter().map(|c| c.text().as_ref().and_then(BmdValue::as_str).unwrap_or_default().to_owned()).collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for prop in list.child("PROPS").map(|p| p.children().as_slice()).unwrap_or_default().iter().filter(|p| shown(p)) {
            let index = prop.attribute("key_index").and_then(BmdValue::as_u64).unwrap_or(u64::MAX) as usize;
            let (Some(model), Some(t)) = (keys.get(index), prop.child("transform")) else { continue };
            let model = model.replace('\\', "/").to_lowercase();
            let model = if model.ends_with(".wsmodel") {
                match (src.read)(&model).and_then(|b| wsmodel_geometry(&b)) {
                    Some(g) => g,
                    None => {
                        out.missing.push(format!("{model}: no geometry"));
                        continue;
                    }
                }
            } else {
                model
            };
            out.parts.push(Part { model, world: mul(base, &transform_matrix(t)) });
        }
    }

    // Buildings, near and far.
    let mut buildings = vec![];
    tree.descendants("BUILDING", &mut buildings);
    for b in buildings.into_iter().filter(|b| shown(b)) {
        let (Some(key), Some(t)) = (b.attribute("building_key").and_then(BmdValue::as_str), b.child("transform")) else { continue };
        building_parts(src, key, &mul(base, &transform_matrix(t)), depth + 1, out);
    }

    // Prefab instances (`prefabs/<key>.bmd`).
    let mut instances = vec![];
    tree.descendants("PREFAB_INSTANCE", &mut instances);
    for p in instances.into_iter().filter(|p| shown(p)) {
        let (Some(key), Some(t)) = (p.attribute("key").and_then(BmdValue::as_str), p.child("transform")) else { continue };
        let key = key.replace('\\', "/").to_lowercase();
        let file = if key.ends_with(".bmd") { key } else { format!("prefabs/{key}.bmd") };
        bmd_parts(src, &file, &mul(base, &transform_matrix(t)), depth + 1, out);
    }
}

/// The models of building `key` at `base`: its pieces' intact models, or what its pieces' BMDs place.
pub fn building_parts(src: &Source, key: &str, base: &Matrix, depth: usize, out: &mut Parts) {
    let folder = format!("rigidmodels/buildings/{}/", key.to_lowercase());
    let files = (src.list)(&folder);
    let models: Vec<&String> = files.iter().filter(|f| f.ends_with("_destruct01.rigid_model_v2")).collect();
    if !models.is_empty() {
        out.parts.extend(models.into_iter().map(|m| Part { model: m.clone(), world: *base }));
        return;
    }

    // Pieces given as `.wsmodel` (their geometry the model).
    let ws: Vec<String> = files
        .iter()
        .filter(|f| f.ends_with("_destruct01.wsmodel"))
        .filter_map(|f| (src.read)(f).and_then(|b| wsmodel_geometry(&b)))
        .collect();
    if !ws.is_empty() {
        out.parts.extend(ws.into_iter().map(|model| Part { model, world: *base }));
        return;
    }

    let bmds: Vec<&String> = files.iter().filter(|f| f.ends_with("_destruct01.bmd")).collect();
    if bmds.is_empty() {
        out.missing.push(format!("building {key}: no model"));
    }

    for b in bmds {
        bmd_parts(src, b, base, depth, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_values_replace_the_variants_of_their_categories() {
        let words = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let table: Vec<(String, String)> = [
            ("building_level", "building_level_3"),
            ("building_level", "building_level_5"),
            ("season", "su"),
            ("settlement_district", "settlement_district_ea"),
        ]
        .map(|(c, v)| (c.to_owned(), v.to_owned()))
        .to_vec();
        let variant = words("building_level_5 su unfortified");
        assert_eq!(with_own(&variant, &words("building_level_3"), &table), words("su unfortified building_level_3"));
        assert_eq!(
            with_own(&variant, &words("settlement_district_ea"), &table),
            words("building_level_5 su unfortified settlement_district_ea")
        );
        assert_eq!(with_own(&variant, &[], &table), variant);
    }

    #[test]
    fn transform_rows_are_basis_vectors() {
        // `ea_palace_building3` in its prefab (rotation 0 -90 0 in the kit's layer): rows (0, 0, 1), (0, 1, 0), (-1, 0, 0), then the
        // translation; x' = m00 x + m10 y + m20 z + m30.
        let mut t = BmdNode::default();
        let vals = [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 5.0, 0.0, 7.0];
        for (i, v) in vals.iter().enumerate() {
            t.attributes_mut().push((format!("m{}{}", i / 3, i % 3), BmdValue::F32(*v)));
        }

        let m = transform_matrix(&t);
        // the model's +x goes to the row 0 vector (0, 0, 1), plus the translation (5, 0, 7)
        assert_eq!([m[0][0], m[1][0], m[2][0]], [0.0, 0.0, 1.0]);
        assert_eq!([m[0][3], m[1][3], m[2][3]], [5.0, 0.0, 7.0]);
    }
}
