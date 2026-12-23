//! The scene's edits written into a Three Kingdoms tile's carried object files ([`super::carried_objects`]): the buildings, props and decals
//! the scene moved, turned, scaled, gave another model, removed or added (`wce_bmd_ref` ties them to their nodes). A prefab instance
//! stays one: it is moved when all its objects moved together, removed when they all went, and an edit inside it is not written (noted):
//! only the prefab's own file has its lights, sounds, trees and other variants.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};
use wce_foundation::math::{Double3, Double3x3};
use wce_tile::project_files::{BMD_REF_ATTR, DISTRICT_REF_ATTR};
use wce_tile::world_transform::{euler_from_matrix, euler_matrix};
use wce_tile_model::{Node, Tile, Value};

use super::carried_objects::{CARRIED_DIR, put};
use crate::attila::decompile::rows_euler;

pub use wce_tile::project_files::{TK_VARIANT_FILE as VARIANT_FILE, three_kingdoms_variant as variant_of};

/// The tile's own objects' file; an object added in the editor goes there.
const MAIN: &str = "bmd_data.bin";

/// Carries what the edits are written by, besides the tile's own files: where the scene's objects stand as decompiled, the `template` of a
/// building to add, and the settlement `variant` they were extracted in ([`VARIANT_FILE`]).
pub fn carry(out: &mut Tile, template: Option<&BmdNode>, variant: &[String]) {
    if !variant.is_empty() {
        put(out, VARIANT_FILE, variant.iter().map(|v| format!("{v}\n")).collect::<String>().into_bytes());
    }

    if let Some(json) = template.and_then(|t| serde_json::to_vec(t).ok()) {
        put(out, TEMPLATE_FILE, json);
    }

    let placed = out.scene.as_ref().map(|s| placements(s, tile_reference)).unwrap_or_default();
    put(out, REFS_FILE, placements_text(&placed).into_bytes());
    let planted = out.scene.as_ref().map(trees).unwrap_or_default();
    if !planted.is_empty() {
        put(out, TREES_FILE, placements_text(&planted).into_bytes());
    }
}

/// The carried list of the objects the decompile put in the scene, a line each: `<file>#<reference>`, key, position, euler, scale ("-"
/// for none). What is missing from the scene at the compile was removed.
const REFS_FILE: &str = "objects.txt";

/// The carried list of the trees the decompile put in the scene ([`trees`]), lines as [`REFS_FILE`]'s; no file for none.
const TREES_FILE: &str = "trees.txt";

/// The carried template of a building the compile adds (the first the decompile met, the tile's or a prefab's), as JSON.
const TEMPLATE_FILE: &str = "building_template.json";

/// An object as the scene places it; `scale`: none when its element has none (a building's at 1, or cut for TEd).
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub key: String,
    pub position: [f64; 3],
    pub euler: [f64; 3],
    pub scale: Option<[f64; 3]>,
}

/// Placements by reference.
pub type Placements = BTreeMap<String, Placement>;

fn placements_text(placed: &Placements) -> String {
    let v = |a: &[f64; 3]| format!("{} {} {}", a[0], a[1], a[2]);
    placed
        .iter()
        .map(|(r, p)| format!("{r}\t{}\t{}\t{}\t{}\n", p.key, v(&p.position), v(&p.euler), p.scale.as_ref().map_or("-".to_owned(), v)))
        .collect()
}

/// [`placements_text`] read back, none when a line is not one of it.
fn parse_placements(text: &str) -> Option<Placements> {
    let v = |s: &str| -> Option<[f64; 3]> { s.split(' ').map(|x| x.parse().ok()).collect::<Option<Vec<f64>>>()?.try_into().ok() };
    let line = |l: &str| {
        let [reference, key, position, euler, scale] = l.split('\t').collect::<Vec<_>>().try_into().ok()?;
        Some((reference.to_owned(), Placement { key: key.to_owned(), position: v(position)?, euler: v(euler)?, scale: v(scale) }))
    };
    text.lines().map(line).collect()
}

/// The scene attribute that ties a decompiled object to its node of the tile's `bmd_data.bin` (`attila::decompile`'s 3K objects): `B<n>`
/// the n-th BUILDING, `P<l>:<i>` prop i of PROP_LIST l, `I<k>:<n>` object n, of the k-th PREFAB_INSTANCE.
pub const REF_ATTR: &str = BMD_REF_ATTR;

/// The layer a tile's other object file holds, by its name `bmd_data.<layer>.bin`: `settlement_district_ea`, `override.buildings`.
pub fn layer_of(file: &str) -> Option<&str> {
    file.strip_prefix("bmd_data.")?.strip_suffix(".bin")
}

/// A tile's object's reference: `<file>#<reference>`, of its `bmd_data.bin` ([`REF_ATTR`]) or a layer's file ([`layer_of`]).
fn tile_reference(n: &Node) -> Option<String> {
    let text = |attr: &str| n.get(attr).and_then(Value::as_str);
    text(REF_ATTR).map(|r| format!("{MAIN}#{r}")).or_else(|| text(DISTRICT_REF_ATTR).map(str::to_owned))
}

const BUILDING: &str = "BUILDING_INSTANCE";
const DECAL: &str = "ProjectedDecalInstance";
const TREE: &str = "VEGETATION_INSTANCE";

/// Whether a node is a layer that is left out of the export.
fn off(n: &Node) -> bool {
    n.class == "LayerInstance" && n.get("export_type").and_then(Value::as_str) == Some("LayerExportType_Off")
}

/// A building, prop, decal or tree of the scene.
struct SceneObject<'a> {
    class: &'a str,
    reference: Option<String>,
    at: Placement,

    /// Not in a layer that is left out of the export (the decompile's of the tile's other files, whose objects are tied to those).
    exported: bool,
}

/// The buildings, props, decals and trees below `n`, where they are in the scene: `parent` is what the groups and layers around them add up to
/// (none: nothing, and an object keeps its own numbers).
fn scene_objects<'a>(
    n: &'a Node,
    reference: &dyn Fn(&Node) -> Option<String>,
    parent: Option<(Double3, Double3x3)>,
    exported: bool,
    out: &mut Vec<SceneObject<'a>>,
) {
    for c in &n.children {
        let v3 = |k: &str| match c.get(k) {
            Some(Value::Vec3(v) | Value::Euler(v)) => Some(*v),
            _ => None,
        };
        let class = c.class.as_str();
        let (position, euler) = (v3("position"), v3("orientation"));
        let (own_position, own_euler) = (position.unwrap_or_default(), euler.unwrap_or_default());
        let world = || {
            let (at, turn) = parent.unwrap_or_default();
            (at + turn * Double3::from(own_position), turn * euler_matrix(own_euler.into()))
        };
        if matches!(class, BUILDING | "SIMPLE_MESH_INSTANCE" | DECAL | TREE) {
            let key = c.get("key").and_then(Value::as_str).unwrap_or_default().to_owned();
            let (Some(own_position), Some(own_euler), false) = (position, euler, key.is_empty()) else { continue };
            let (position, euler) = match parent {
                None => (own_position, own_euler),
                Some(_) => {
                    let (at, turn) = world();
                    (at.into(), euler_from_matrix(&turn).into())
                }
            };
            // a tree's is one number
            let scale = v3("scale").or_else(|| c.get("scale").and_then(Value::as_f64).map(|s| [s; 3]));
            let at = Placement { key, position, euler, scale };
            out.push(SceneObject { class, reference: reference(c), at, exported });
            continue;
        }

        let still = own_position == [0.0; 3] && own_euler == [0.0; 3];
        scene_objects(c, reference, if still { parent } else { Some(world()) }, exported && !off(c), out);
    }
}

/// The scene's objects that have a reference, by it.
fn placements(scene: &Node, reference: fn(&Node) -> Option<String>) -> Placements {
    let mut objects = vec![];
    scene_objects(scene, &reference, None, true, &mut objects);
    objects.into_iter().filter_map(|o| Some((o.reference?, o.at))).collect()
}

/// The trees of a scene's exported layers, numbered in its order.
fn trees(scene: &Node) -> Placements {
    let mut objects = vec![];
    scene_objects(scene, &|_| None, None, true, &mut objects);
    let trees = objects.into_iter().filter(|o| o.class == TREE && o.exported);
    trees.enumerate().map(|(i, o)| (i.to_string(), o.at)).collect()
}

/// An object to add.
struct Added<'a> {
    class: &'a str,
    at: Placement,

    /// The reference of the decompiled object it is a copy of, with the same model.
    original: Option<&'a str>,
}

/// The scene's objects against the decompiled ones.
struct Sorted<'a> {
    /// The object each reference names.
    now: HashMap<&'a str, &'a Placement>,
    added: Vec<Added<'a>>,

    /// Added in a layer that isn't exported.
    left: usize,
}

/// Which object of the scene is which decompiled one. An object copied in the editor (Duplicate, Paste, a building added as a copy of
/// another) has its original's reference: of several holders the one that stands as it was decompiled is the original, else the first, and
/// the others are added ones.
fn sort_objects<'a>(objects: &'a [SceneObject<'a>], decompiled: &Placements) -> Sorted<'a> {
    let was = |o: &SceneObject| o.reference.as_ref().and_then(|r| decompiled.get(r));
    let mut original: HashMap<&str, usize> = HashMap::new();
    for (i, o) in objects.iter().enumerate() {
        if let (Some(r), Some(was)) = (&o.reference, was(o)) {
            let first = *original.entry(r).or_insert(i);
            if unmoved(was, &o.at) && !unmoved(was, &objects[first].at) {
                original.insert(r, i);
            }
        }
    }

    let (mut added, mut left) = (vec![], 0);
    for (i, o) in objects.iter().enumerate() {
        if o.reference.as_ref().is_some_and(|r| original.get(r.as_str()) == Some(&i)) {
            continue;
        }

        if o.exported {
            // a copy whose element says no scale has its original's
            let at = Placement { scale: o.at.scale.or(was(o).and_then(|w| w.scale)), ..o.at.clone() };
            let original = o.reference.as_deref().filter(|_| was(o).is_some_and(|w| w.key == at.key));
            added.push(Added { class: o.class, at, original });
        } else {
            left += 1;
        }
    }

    Sorted { now: original.into_iter().map(|(r, i)| (r, &objects[i].at)).collect(), added, left }
}

/// The child-index paths of a tree's nodes of a tag, depth first (the order `BmdNode::descendants` gives).
fn paths(n: &BmdNode, tag: &str) -> Vec<Vec<usize>> {
    fn walk(n: &BmdNode, tag: &str, at: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if n.tag() == tag {
            out.push(at.clone());
        }

        for (k, c) in n.children().iter().enumerate() {
            at.push(k);
            walk(c, tag, at, out);
            at.pop();
        }
    }

    let mut out = vec![];
    walk(n, tag, &mut vec![], &mut out);
    out
}

fn node_at<'a>(n: &'a mut BmdNode, path: &[usize]) -> Option<&'a mut BmdNode> {
    match path.split_first() {
        None => Some(n),
        Some((k, rest)) => n.children_mut().get_mut(*k).and_then(|c| node_at(c, rest)),
    }
}

/// The scene frame of a 3K tile (as `attila::decompile` places its objects): the BMD's axes, x east and z north on an unturned tile
/// (docs/formats/three_kingdoms_tiles.md, "Frames").
pub(crate) struct Frame {
    /// Scene units a BMD unit horizontally.
    k: f64,
}

impl Frame {
    /// A tile's (as `attila::decompile` places its objects).
    fn of(raw: &Tile) -> Option<Self> {
        let e = raw.entry.as_ref()?;
        let location = e.root.get("location").and_then(Value::as_str).unwrap_or_default().replace('\\', "/");
        Some(Self::new(wce_tile::tile_project::height_unit(std::path::Path::new(&format!("/{location}")))))
    }

    /// The frame of a tile whose scene has `unit` units a metre.
    pub(crate) fn new(unit: f64) -> Self {
        Self { k: unit / 2.0 }
    }

    /// A prefab's own (`decompile::three_kingdoms_prefab_group`): the BMD's units.
    pub(crate) const PREFAB: Self = Self { k: 1.0 };

    /// A BMD transform's scene placement: position, euler, scale.
    pub(crate) fn place(&self, m: &crate::bmd3k::Matrix) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let m = m.map(|r| r.map(f64::from));
        let scale: [f64; 3] = std::array::from_fn(|c| (m[0][c] * m[0][c] + m[1][c] * m[1][c] + m[2][c] * m[2][c]).sqrt().max(1e-12));
        let rot: [[f64; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| m[r][c] / scale[c]));
        ([self.k * m[0][3], m[1][3], self.k * m[2][3]], rows_euler(rot), scale)
    }

    /// A scene placement as a BMD transform (the inverse of [`Self::place`]).
    fn matrix(&self, p: &Placement, scale: [f64; 3]) -> [[f64; 4]; 3] {
        let r = euler_matrix(p.euler.into()).m;
        let t = [p.position[0] / self.k, p.position[1], p.position[2] / self.k];
        std::array::from_fn(|row| std::array::from_fn(|c| if c == 3 { t[row] } else { r[row][c] * scale[c] }))
    }
}

fn near(x: &[f64; 3], y: &[f64; 3], tol: f64) -> bool {
    x.iter().zip(y).all(|(p, q)| (p - q).abs() <= tol)
}

/// The tolerances the scene keeps a placement to (TEd's numbers, f32 written with 6 decimals): scene units, a rotation's elements.
const POSITION: f64 = 1e-2;
const ROTATION: f64 = 1e-4;

/// Whether an object stands as it was: (its position, its rotation, its scale). One without a scale has the one it had; the euler is
/// compared as the rotation it gives (two eulers can be one rotation).
fn same(was: &Placement, now: &Placement) -> (bool, bool, bool) {
    let (a, b) = (euler_matrix(was.euler.into()).m, euler_matrix(now.euler.into()).m);
    let scaled = was.scale.unwrap_or([1.0; 3]);
    (
        near(&was.position, &now.position, POSITION),
        (0..3).all(|i| near(&a[i], &b[i], ROTATION)),
        now.scale.is_none_or(|s| scaled.iter().zip(s).all(|(p, q)| (p - q).abs() <= 1e-4 * p.abs().max(1.0))),
    )
}

fn unmoved(was: &Placement, now: &Placement) -> bool {
    was.key == now.key && same(was, now) == (true, true, true)
}

/// What the editor can add and this export does not write yet: its element type, and its name in the note. The decompile makes none (but
/// of the trees, see [`trees`]).
const NOT_WRITTEN: [(&str, &str); 14] = [
    ("POINT_LIGHT_INSTANCE", "light(s)"),
    ("VFXInstance", "effect(s)"),
    ("DeploymentZonePolygonInstanceGroup", "deployment zone(s)"),
    ("CaptureLocationInstance", "capture location(s)"),
    ("ZONE_POLYGON_INSTANCE", "zone(s)"),
    ("GO_REGION_POLYGON_INSTANCE", "go region(s)"),
    ("NOGO_REGION_POLYGON_INSTANCE", "no-go region(s)"),
    ("AI_HINT_POLYGON_INSTANCE", "AI hint(s)"),
    ("AISeparatorInstance", "AI separator(s)"),
    ("SiegeAINodeInstance", "siege AI node(s)"),
    ("SiegeAIEdgeInstance", "siege AI edge(s)"),
    ("CivilianDeploymentZone", "civilian deployment zone(s)"),
    ("LiteBuildingZone", "lite building zone(s)"),
    ("VegetationExclusionPolygonInstance", "vegetation exclusion polygon(s)"),
];

/// How many a scene's exported layers have of each of [`NOT_WRITTEN`], for the note.
fn not_written(scene: &Node) -> Vec<String> {
    fn count(n: &Node, class: &str) -> usize {
        n.children.iter().filter(|c| !off(c)).map(|c| usize::from(c.class == class) + count(c, class)).sum()
    }

    NOT_WRITTEN
        .iter()
        .map(|(class, name)| (count(scene, class), name))
        .filter(|(n, _)| *n > 0)
        .map(|(n, name)| format!("{n} {name}"))
        .collect()
}

/// Whether the trees `now` are others than they `were`, or stand elsewhere.
fn replanted(were: &Placements, now: &Placements) -> bool {
    were.len() != now.len() || were.values().zip(now.values()).any(|(was, now)| !unmoved(was, now))
}

/// The scene's edits written into the carried `files` ([`super::carried_objects::files`]), and a note of what was written and what was not.
///
/// # Errors
///
/// What [`carry`] put there is missing or damaged, or a file is not the BMD it was.
pub fn write_scene(raw: &Tile, files: &mut [(String, Vec<u8>)]) -> Result<Option<String>, String> {
    let carried = |name: &str| {
        let path = format!("{CARRIED_DIR}/{name}");
        raw.files.iter().find(|f| f.path == path).and_then(|f| f.data.bytes().ok())
    };
    let decompiled = carried(REFS_FILE).and_then(|b| parse_placements(&String::from_utf8_lossy(&b)));
    let decompiled = decompiled.ok_or_else(|| format!("{CARRIED_DIR}/{REFS_FILE} is missing or damaged: extract the tile again"))?;
    let template = carried(TEMPLATE_FILE).and_then(|b| serde_json::from_slice::<BmdNode>(&b).ok());
    let mut objects = vec![];
    if let Some(scene) = &raw.scene {
        scene_objects(scene, &tile_reference, None, true, &mut objects);
        objects.retain(|o| o.class != TREE);
    }

    let sorted = sort_objects(&objects, &decompiled);
    let frame = Frame::of(raw).ok_or("no tile entry to place the objects by")?;
    let mut notes = vec![];
    for (name, bytes) in files.iter_mut().filter(|(n, _)| n == MAIN || layer_of(n).is_some()) {
        let prefix = format!("{name}#");
        let was: Placements = decompiled.iter().filter_map(|(r, p)| Some((r.strip_prefix(&prefix)?.to_owned(), p.clone()))).collect();
        let now = sorted.now.iter().filter_map(|(r, p)| Some((r.strip_prefix(&prefix)?, *p))).collect();
        let added = if name == MAIN { &sorted.added[..] } else { &[] };
        let said = write_edits(bytes, &frame, &was, &now, added, template.as_ref()).map_err(|e| format!("{name}: {e}"))?;
        if !said.is_empty() {
            notes.push(format!("{name}: {}", said.join("; ")));
        }
    }

    if sorted.left > 0 {
        notes.push(format!("{} objects added in layers that are not exported NOT written", sorted.left));
    }

    let mut left_out = raw.scene.as_ref().map(not_written).unwrap_or_default();
    let planted = carried(TREES_FILE).and_then(|b| parse_placements(&String::from_utf8_lossy(&b))).unwrap_or_default();
    if raw.scene.as_ref().is_some_and(|s| replanted(&planted, &trees(s))) {
        left_out.push("edits of the trees".to_owned());
    }

    if !left_out.is_empty() {
        notes.push(format!("NOT in the export, which does not write them for this game yet: {}", left_out.join(", ")));
    }

    Ok((!notes.is_empty()).then(|| format!("Three Kingdoms objects: {}", notes.join(". "))))
}

/// A transform node's position and rotation (with its scale) set from a matrix, each only when asked: an object that was only moved keeps
/// its rotation's elements (made again from the euler they would differ in the last bits).
fn set_transform(node: &mut BmdNode, m: &[[f64; 4]; 3], position: bool, rotation: bool) {
    let Some(t) = node.children_mut().iter_mut().find(|c| c.tag() == "transform") else { return };
    // m{r}{c}: row r (the basis vectors, then the translation), component c; a 4 x 4 one's last column stays
    for (r, c) in (0..4).flat_map(|r| (0..3).map(move |c| (r, c))) {
        let set = if r == 3 { position } else { rotation };
        if set {
            set_attr(t, &format!("m{r}{c}"), BmdValue::F32(m[c][r] as f32));
        }
    }
}

/// An attribute of a node set, when it has it.
fn set_attr(n: &mut BmdNode, name: &str, value: BmdValue) {
    if let Some((_, v)) = n.attributes_mut().iter_mut().find(|(k, _)| k == name) {
        *v = value;
    }
}

/// The settings a new building, prop or `decal` has: those of nearly all of the game's, for the scene shows none (a building whose
/// `starting_damage_unary` is 1 stands in ruins). What a file has for all its objects or for none (`is_prop_in_outfield`,
/// `allow_in_outfield`) stays as it is. `n`: its record, or an element of that.
fn usual(n: &mut BmdNode, decal: bool) {
    let off = "on_fire start_disabled weak_point indestructible toggleable lite dont_merge_building tint_inherit_from_parent \
        destruction_is_linked decal_apply_to_gbuffer_objects decal_render_above_snow tile_alpha_channel";
    let settings = [
        (off, BmdValue::Bool(false)),
        ("ai_breachable dockable cast_shadows", BmdValue::Bool(true)),
        ("decal_apply_to_terrain decal_override_gbuffer_normal", BmdValue::Bool(decal)),
        ("starting_damage_unary decal_parallax_scale decal_tiling", BmdValue::F32(0.0)),
    ];
    for (names, value) in settings {
        names.split(' ').for_each(|name| set_attr(n, name, value.clone()));
    }

    if matches!(n.tag().as_str(), "tint" | "faction_colour") {
        n.attributes_mut().iter_mut().for_each(|(_, v)| *v = BmdValue::U8(255));
    }

    n.children_mut().iter_mut().for_each(|c| usual(c, decal));
}

/// A copied object's own fields reset: no tags (it shows in every variant), no parent building, no id.
fn fresh(n: &mut BmdNode) {
    set_attr(n, "building_id", BmdValue::Str(String::new()));
    for c in n.children_mut() {
        match c.tag().as_str() {
            "meta_tags" => {
                set_attr(c, "flags", BmdValue::U64(0));
                set_attr(c, "mask", BmdValue::U64(0));
            }
            "parent_building_reference" => set_attr(c, "building_index", BmdValue::I32(-1)),
            "properties" => set_attr(c, "building_id", BmdValue::Str(String::new())),
            _ => {}
        }
    }
}

/// A model's index among a PROP_LIST's keys, added when it has none.
fn key_index(list: &mut BmdNode, key: &str) -> Option<BmdValue> {
    let keys = list.children_mut().iter_mut().find(|c| c.tag() == "KEYS")?.children_mut();
    let has = keys.iter().position(|k| k.text().as_ref().and_then(BmdValue::as_str) == Some(key));
    let index = match has {
        Some(i) => i,
        None => {
            let mut k = keys.first()?.clone();
            k.set_text(Some(BmdValue::Str(key.to_owned())));
            keys.push(k);
            keys.len() - 1
        }
    };
    Some(BmdValue::I32(index as i32))
}

/// The path of prop `i` of the PROP_LIST at `list`.
fn prop_path(tree: &mut BmdNode, list: &[usize], i: usize) -> Option<Vec<usize>> {
    let props = node_at(tree, list)?.children().iter().position(|c| c.tag() == "PROPS")?;
    Some([list, &[props, i]].concat())
}

/// An added building, prop or decal written into the tree: a record like the file's first of its kind (so of a version the file has) with
/// the [`usual`] settings, or its `original`'s where it is a copied prop or decal.
/// `None`: the file has none to copy (for a building, nor is there a `carried` one).
fn write_added(
    tree: &mut BmdNode,
    frame: &Frame,
    Added { class, at, .. }: &Added,
    original: Option<BmdNode>,
    carried: Option<&BmdNode>,
) -> Option<()> {
    let (parent, mut new) = if *class == BUILDING {
        let first = paths(tree, "BUILDING").into_iter().next();
        let mut b = first.and_then(|p| node_at(tree, &p)).cloned().or_else(|| carried.cloned())?;
        fresh(&mut b);
        usual(&mut b, false);
        set_attr(&mut b, "building_key", BmdValue::Str(at.key.clone()));
        (paths(tree, "BUILDINGS").into_iter().next()?, b)
    } else {
        let mut path = paths(tree, "PROP_LIST").into_iter().next()?;
        let list = node_at(tree, &path)?;
        let props = list.children().iter().position(|c| c.tag() == "PROPS")?;
        let of = list.children()[props].children();
        let decal = BmdValue::Bool(*class == DECAL);
        let like_the_first = || {
            let mut p = of.iter().find(|p| p.attribute("decal") == Some(&decal)).or(of.first())?.clone();
            usual(&mut p, *class == DECAL);
            Some(p)
        };
        let mut p = original.or_else(like_the_first)?;
        fresh(&mut p);
        set_attr(&mut p, "key_index", key_index(list, &at.key)?);
        set_attr(&mut p, "decal", decal);
        path.push(props);
        (path, p)
    };
    set_transform(&mut new, &frame.matrix(at, at.scale.unwrap_or([1.0; 3])), true, true);
    node_at(tree, &parent)?.children_mut().push(new);
    Some(())
}

/// How the objects of a prefab instance were edited.
enum InstanceEdit {
    None,
    Removed,

    /// All moved and turned as one: the turn (none: only moved) about a point of the BMD, and where that point went.
    Moved {
        turn: Option<Double3x3>,
        from: Double3,
        to: Double3,
    },

    /// Otherwise: no edit of the instance does that.
    InPart,
}

fn instance_edit(frame: &Frame, objects: &[(&Placement, Option<&Placement>)]) -> InstanceEdit {
    if objects.iter().all(|(_, now)| now.is_none()) {
        return InstanceEdit::Removed;
    }

    let Some(pairs) = objects.iter().map(|(was, now)| now.map(|n| (*was, n))).collect::<Option<Vec<_>>>() else {
        return InstanceEdit::InPart;
    };
    if pairs.iter().all(|(was, now)| unmoved(was, now)) {
        return InstanceEdit::None;
    }

    // position and rotation in the BMD, before and after
    let split = |p: &Placement| {
        let m = frame.matrix(p, [1.0; 3]);
        (Double3::new(m[0][3], m[1][3], m[2][3]), Double3x3 { m: m.map(|r| [r[0], r[1], r[2]]) })
    };
    let ((from, a), (to, b)) = (split(pairs[0].0), split(pairs[0].1));
    let turned = !same(pairs[0].0, pairs[0].1).1;
    let turn = if turned { b * transposed(&a) } else { Double3x3::IDENTITY };
    let as_one = pairs.iter().all(|(was, now)| {
        let ((p, r), (q, s)) = (split(was), split(now));
        let arm = p - from;
        let tolerance = POSITION / frame.k.min(1.0) + ROTATION * (arm.x.abs() + arm.y.abs() + arm.z.abs());
        was.key == now.key
            && same(was, now).2
            && near(&(to + turn * arm).into(), &q.into(), tolerance)
            && (turn * r).m.iter().zip(&s.m).all(|(x, y)| near(x, y, 2.0 * ROTATION))
    });
    if as_one { InstanceEdit::Moved { turn: turned.then_some(turn), from, to } } else { InstanceEdit::InPart }
}

fn transposed(m: &Double3x3) -> Double3x3 {
    Double3x3 { m: std::array::from_fn(|r| std::array::from_fn(|c| m.m[c][r])) }
}

/// A prefab instance's node moved as its objects were.
fn move_instance(node: &mut BmdNode, turn: Option<Double3x3>, from: Double3, to: Double3) {
    let old = node.child("transform").map_or(crate::bmd3k::IDENTITY, crate::bmd3k::transform_matrix).map(|r| r.map(f64::from));
    let column = |c: usize| Double3::new(old[0][c], old[1][c], old[2][c]);
    let t = turn.unwrap_or_default();
    let columns: [[f64; 3]; 4] = std::array::from_fn(|c| if c == 3 { to + t * (column(3) - from) } else { t * column(c) }.into());
    set_transform(node, &std::array::from_fn(|r| std::array::from_fn(|c| columns[c][r])), true, turn.is_some());
}

/// The indices of a BMD's nodes among those of their kind (`attr`: the building links' `building_index` or `prefab_index`, -1 for none)
/// after those of `gone` were removed.
fn renumber(n: &mut BmdNode, attr: &str, gone: &[usize]) {
    if let Some((_, BmdValue::I32(v))) = n.attributes_mut().iter_mut().find(|(k, _)| k == attr)
        && let Ok(i) = usize::try_from(*v)
    {
        *v = if gone.contains(&i) { -1 } else { (i - gone.iter().filter(|g| **g < i).count()) as i32 };
    }

    for c in n.children_mut() {
        renumber(c, attr, gone);
    }
}

/// The scene's edits written into a BMD's `bytes`, which stay as they are when there are none: `was` the placements its objects were
/// decompiled with, by their references in this file, `now` those the scene has. Returns what was written and what was not, as notes.
fn write_edits(
    bytes: &mut Vec<u8>,
    frame: &Frame,
    was: &Placements,
    now: &HashMap<&str, &Placement>,
    added: &[Added],
    template: Option<&BmdNode>,
) -> Result<Vec<String>, String> {
    use rpfm_lib::files::{Decodeable, Encodeable};
    if added.is_empty() && was.iter().all(|(r, p)| now.get(r.as_str()).is_some_and(|n| unmoved(p, n))) {
        return Ok(vec![]);
    }

    let mut bmd = Bmd::decode(&mut std::io::Cursor::new(&bytes[..]), &None).map_err(|e| e.to_string())?;
    let tree = bmd.tree_mut().as_mut().ok_or("not a version 35 BMD")?;
    let (changed, notes) = edit_tree(tree, frame, was, now, added, template);
    if changed {
        bytes.clear();
        bmd.encode(bytes, &None).map_err(|e| e.to_string())?;
    }

    Ok(notes)
}

/// [`write_edits`] on the BMD's tree: whether it changed, and the notes.
fn edit_tree(
    tree: &mut BmdNode,
    frame: &Frame,
    was: &Placements,
    now: &HashMap<&str, &Placement>,
    added: &[Added],
    template: Option<&BmdNode>,
) -> (bool, Vec<String>) {
    let (buildings, lists, instances) = (paths(tree, "BUILDING"), paths(tree, "PROP_LIST"), paths(tree, "PREFAB_INSTANCE"));
    // the records of the props and decals that were copied, as they are before the edits; they are added to the file of `MAIN`
    let original = |a: &Added| {
        let reference = a.original?;
        let own = reference.strip_prefix(MAIN).and_then(|r| r.strip_prefix('#')).unwrap_or(reference);
        let (list, i) = own.strip_prefix('P')?.split_once(':')?;
        let path = prop_path(tree, lists.get(list.parse::<usize>().ok()?)?, i.parse().ok()?)?;
        node_at(tree, &path).cloned()
    };
    let originals: Vec<Option<BmdNode>> = added.iter().map(original).collect();
    let (mut moved, mut lost) = (0, 0);
    let mut slots = 0;
    let mut gone: BTreeSet<Vec<usize>> = BTreeSet::new();
    let mut of_instances: BTreeMap<usize, Vec<(&Placement, Option<&Placement>)>> = BTreeMap::new();
    for (reference, was) in was {
        let now = now.get(reference.as_str()).copied();
        let edited = now.is_none_or(|n| !unmoved(was, n));
        let (kind, numbers) = reference.split_at(1);
        let numbers: Vec<usize> = numbers.split(':').filter_map(|n| n.parse().ok()).collect();
        let path = match (kind, &numbers[..]) {
            ("I", [k, ..]) => {
                of_instances.entry(*k).or_default().push((was, now));
                continue;
            }
            ("S", _) => {
                slots += usize::from(edited);
                continue;
            }
            _ if !edited => continue,
            ("B", [n]) => buildings.get(*n).cloned(),
            ("P", [l, i]) => lists.get(*l).and_then(|list| prop_path(tree, list, *i)),
            _ => None,
        };
        let Some(path) = path.filter(|p| node_at(tree, p).is_some()) else {
            lost += 1;
            continue;
        };
        let Some(now) = now else {
            gone.insert(path);
            continue;
        };

        let key = match kind {
            _ if now.key == was.key => None,
            "B" => Some(("building_key", BmdValue::Str(now.key.clone()))),
            _ => node_at(tree, &path[..path.len() - 2]).and_then(|list| key_index(list, &now.key)).map(|k| ("key_index", k)),
        };
        if let Some(node) = node_at(tree, &path) {
            if let Some((name, value)) = key {
                set_attr(node, name, value);
            }

            let (position, rotation, scale) = same(was, now);
            let m = frame.matrix(now, now.scale.or(was.scale).unwrap_or([1.0; 3]));
            set_transform(node, &m, !position, !(rotation && scale));
        }

        moved += 1;
    }

    let removed = gone.len();
    let (mut instances_moved, mut in_part) = (0, 0);
    for (k, objects) in &of_instances {
        let edit = instance_edit(frame, objects);
        if matches!(edit, InstanceEdit::None) {
            continue;
        }

        let Some(node) = instances.get(*k).and_then(|p| node_at(tree, p)) else {
            lost += objects.len();
            continue;
        };
        match edit {
            InstanceEdit::None => {}
            InstanceEdit::Removed => {
                gone.insert(instances[*k].clone());
            }
            InstanceEdit::Moved { turn, from, to } => {
                move_instance(node, turn, from, to);
                instances_moved += 1;
            }
            InstanceEdit::InPart => in_part += 1,
        }
    }

    // the building links name buildings and prefab instances by their numbers (the instances' list, which has their tag, is none)
    for (attr, nodes) in [("building_index", &buildings), ("prefab_index", &instances)] {
        let real = nodes.iter().filter(|p| node_at(tree, p).is_some_and(|n| n.child("transform").is_some()));
        let numbers: Vec<usize> = real.enumerate().filter(|(_, p)| gone.contains(*p)).map(|(i, _)| i).collect();
        renumber(tree, attr, &numbers);
    }

    // the last first, so the other paths hold
    for p in gone.iter().rev() {
        if let Some((last, parent)) = p.split_last()
            && let Some(parent) = node_at(tree, parent)
        {
            parent.children_mut().remove(*last);
        }
    }

    let written = added.iter().zip(originals).filter_map(|(a, original)| write_added(tree, frame, a, original, template)).count();
    let instances_removed = gone.len() - removed;
    let notes = [
        (moved, "objects moved, turned, scaled or given another model"),
        (removed, "objects removed"),
        (
            written,
            "objects added (with the settings most of the game's have, a copied prop or decal with its original's; shown in every variant)",
        ),
        (instances_moved, "prefab instances moved"),
        (instances_removed, "prefab instances removed, with all their prefabs hold (lights, sounds, trees, other variants)"),
        (in_part, "prefab instances edited in part NOT written: move or remove all of an instance's objects, or edit its prefab"),
        (slots, "edited objects of building slots NOT written: the game places them from the settlement's buildings"),
        (added.len() - written, "added objects NOT written: the file has none of their kind to copy"),
        (lost, "edited objects NOT written: not found in the file"),
    ];
    let notes = notes.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    (moved + removed + written + instances_moved + instances_removed > 0, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(tag: &str, attrs: Vec<(&str, BmdValue)>, children: Vec<BmdNode>) -> BmdNode {
        let mut n = BmdNode::default();
        n.set_tag(tag.to_owned());
        n.set_attributes(attrs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
        n.set_children(children);
        n
    }

    fn transform(at: [f32; 3]) -> BmdNode {
        let mut t = el("transform", vec![], vec![]);
        for (r, c) in (0..4).flat_map(|r| (0..3).map(move |c| (r, c))) {
            t.attributes_mut().push((format!("m{r}{c}"), BmdValue::F32(if r == 3 { at[c] } else { f32::from(u8::from(r == c)) })));
        }

        t
    }

    /// Three buildings, two props of one model and a decal, two prefab instances (in a list of the same tag), a link to the last building
    /// and instance.
    fn bmd() -> BmdNode {
        let building = |key: &str, x: f32| {
            let tags = el("meta_tags", vec![("flags", BmdValue::U64(5)), ("mask", BmdValue::U64(7))], vec![]);
            el("BUILDING", vec![("building_key", BmdValue::Str(key.into()))], vec![transform([x, 0.0, 0.0]), tags])
        };
        let prop = |k: i32, decal: bool, x: f32| {
            el("PROP", vec![("key_index", BmdValue::I32(k)), ("decal", BmdValue::Bool(decal))], vec![transform([x, 0.0, 10.0])])
        };
        let key = |k: &str| {
            let mut n = el("KEY", vec![], vec![]);
            n.set_text(Some(BmdValue::Str(k.into())));
            n
        };
        let instance = |x: f32| el("PREFAB_INSTANCE", vec![("key", BmdValue::Str("well".into()))], vec![transform([x, 0.0, 20.0])]);
        let props = vec![prop(0, false, 0.0), prop(0, false, 5.0), prop(1, true, 9.0)];
        let children = vec![
            el("BUILDINGS", vec![], vec![building("a", 0.0), building("b", 10.0), building("c", 20.0)]),
            el("PROP_LIST", vec![], vec![el("KEYS", vec![], vec![key("p"), key("d")]), el("PROPS", vec![], props)]),
            el("PREFAB_INSTANCE", vec![], vec![instance(100.0), instance(200.0)]),
            el("LINK", vec![("building_index", BmdValue::I32(2)), ("prefab_index", BmdValue::I32(1))], vec![]),
        ];
        el("BMD", vec![], children)
    }

    const MESH: &str = "SIMPLE_MESH_INSTANCE";

    /// An object's reference in [`bmd`], the one file here.
    fn reference(n: &Node) -> Option<String> {
        n.get(REF_ATTR).and_then(Value::as_str).map(str::to_owned)
    }

    fn object(class: &str, reference: &str, key: &str, at: [f64; 3]) -> Node {
        let mut n = Node::new(class);
        n.set("key", Value::Str(key.into()));
        n.set("position", Value::Vec3(at));
        n.set("orientation", Value::Euler([0.0; 3]));
        n.set(REF_ATTR, Value::Str(reference.into()));
        n
    }

    /// The scene of [`bmd`]: each instance shows two objects.
    fn scene() -> Node {
        let mut g = Node::new("UserInstanceGroup");
        g.children = vec![
            object(BUILDING, "B0", "a", [0.0, 0.0, 0.0]),
            object(BUILDING, "B1", "b", [10.0, 0.0, 0.0]),
            object(BUILDING, "B2", "c", [20.0, 0.0, 0.0]),
            object(MESH, "P0:0", "p", [0.0, 0.0, 10.0]),
            object(MESH, "P0:1", "p", [5.0, 0.0, 10.0]),
            object(DECAL, "P0:2", "d", [9.0, 0.0, 10.0]),
            object(BUILDING, "I1:6", "w", [101.0, 0.0, 20.0]),
            object(MESH, "I1:7", "x", [100.0, 0.0, 21.0]),
            object(BUILDING, "I2:8", "w", [201.0, 0.0, 20.0]),
            object(MESH, "I2:9", "x", [200.0, 0.0, 21.0]),
        ];
        g
    }

    /// The tree after the scene's edit, and the notes.
    fn edited(edit: &dyn Fn(&mut Vec<Node>)) -> (BmdNode, String) {
        edited_on(&bmd(), scene(), edit)
    }

    /// The same for a supplied tree and its scene.
    fn edited_on(was: &BmdNode, mut group: Node, edit: &dyn Fn(&mut Vec<Node>)) -> (BmdNode, String) {
        let mut tree = was.clone();
        let decompiled = placements(&group, reference);
        edit(&mut group.children);
        let mut objects = vec![];
        scene_objects(&group, &reference, None, true, &mut objects);
        let sorted = sort_objects(&objects, &decompiled);
        let (changed, notes) = edit_tree(&mut tree, &Frame::PREFAB, &decompiled, &sorted.now, &sorted.added, None);
        assert_eq!(changed, tree != *was, "{notes:?}");
        (tree, notes.join("; "))
    }

    /// (key, x, z) of the tree's nodes of a tag, a prop's key its model's.
    fn listed(tree: &BmdNode, tag: &str) -> Vec<(String, f32, f32)> {
        let (mut keys, mut found) = (vec![], vec![]);
        tree.descendants("KEY", &mut keys);
        tree.descendants(tag, &mut found);
        let of = |n: &BmdNode| {
            let m = crate::bmd3k::transform_matrix(n.child("transform")?);
            let key = match n.attribute("key_index") {
                Some(BmdValue::I32(k)) => keys[*k as usize].text().as_ref()?.as_str()?,
                _ => n.attribute("building_key").or(n.attribute("key"))?.as_str()?,
            };
            Some((key.to_owned(), m[0][3], m[2][3]))
        };
        found.into_iter().filter_map(of).collect()
    }

    fn links(tree: &BmdNode) -> [Option<&BmdValue>; 2] {
        ["building_index", "prefab_index"].map(|k| tree.child("LINK").unwrap().attribute(k))
    }

    fn put(n: &mut Node, at: [f64; 3]) {
        n.set("position", Value::Vec3(at));
    }

    fn at(key: &str, x: f32, z: f32) -> (String, f32, f32) {
        (key.to_owned(), x, z)
    }

    #[test]
    fn an_unedited_scene_changes_nothing() {
        let (tree, notes) = edited(&|_| {});
        assert!(tree == bmd() && notes.is_empty(), "{notes}");
    }

    #[test]
    fn a_copy_that_kept_its_originals_reference_is_added() {
        let (tree, notes) = edited(&|c| {
            // before its original in the scene: the one that did not move is the original
            let mut copy = c[1].clone();
            put(&mut copy, [50.0, 0.0, 5.0]);
            c.insert(0, copy);
            let mut copy = c[9].clone();
            put(&mut copy, [60.0, 0.0, 0.0]);
            c.push(copy);
        });
        assert_eq!(listed(&tree, "BUILDING")[..3], listed(&bmd(), "BUILDING"));
        assert_eq!(listed(&tree, "BUILDING")[3..], [at("b", 50.0, 5.0), at("w", 60.0, 0.0)]);
        assert_eq!(listed(&tree, "PREFAB_INSTANCE"), listed(&bmd(), "PREFAB_INSTANCE"));
        assert!(notes.starts_with("2 objects added"), "{notes}");
    }

    #[test]
    fn a_removed_objects_links_are_renumbered() {
        let (tree, _) = edited(&|c| drop(c.remove(0)));
        assert_eq!(listed(&tree, "BUILDING"), [at("b", 10.0, 0.0), at("c", 20.0, 0.0)]);
        assert_eq!(links(&tree), [Some(&BmdValue::I32(1)), Some(&BmdValue::I32(1))]);
        let (tree, _) = edited(&|c| drop(c.remove(2)));
        assert_eq!(links(&tree), [Some(&BmdValue::I32(-1)), Some(&BmdValue::I32(1))]);
    }

    #[test]
    fn a_prefab_instance_is_moved_or_removed_whole() {
        let (tree, notes) = edited(&|c| {
            put(&mut c[8], [231.0, 4.0, 20.0]);
            put(&mut c[9], [230.0, 4.0, 21.0]);
            c.drain(6..8);
        });
        assert_eq!(listed(&tree, "PREFAB_INSTANCE"), [at("well", 230.0, 20.0)]);
        assert_eq!(links(&tree), [Some(&BmdValue::I32(2)), Some(&BmdValue::I32(0))]);
        assert_eq!(notes.split("; ").count(), 2, "{notes}");
    }

    #[test]
    fn a_prefab_instance_is_turned_whole() {
        // a quarter turn about its first object, which stands 1 in x from the prefab's origin
        let turn = [std::f64::consts::FRAC_PI_2, 0.0, 0.0];
        let (tree, notes) = edited(&|c| {
            let arm = euler_matrix(turn.into()) * Double3::new(-1.0, 0.0, 1.0);
            put(&mut c[9], [201.0 + arm.x, 0.0, 20.0 + arm.z]);
            for n in &mut c[8..10] {
                n.set("orientation", Value::Euler(turn));
            }
        });
        assert!(notes.starts_with("1 prefab instances moved"), "{notes}");
        let mut found = vec![];
        tree.descendants("PREFAB_INSTANCE", &mut found);
        let m = crate::bmd3k::transform_matrix(found[2].child("transform").unwrap());
        assert!((m[0][0]).abs() < 1e-6 && (m[2][0].abs() - 1.0).abs() < 1e-6, "{m:?}");
        let first = [m[0][0] + m[0][3], m[1][0] + m[1][3], m[2][0] + m[2][3]].map(f64::from);
        assert!(near(&first, &[201.0, 0.0, 20.0], 1e-3), "{first:?}");
    }

    #[test]
    fn a_prefab_instance_edited_in_part_stays_and_is_said() {
        let edits: [&dyn Fn(&mut Vec<Node>); 3] =
            [&|c| put(&mut c[8], [250.0, 0.0, 20.0]), &|c| drop(c.remove(8)), &|c| c[8].set("key", Value::Str("y".into()))];
        for edit in edits {
            let (tree, notes) = edited(edit);
            assert!(tree == bmd() && notes.contains("edited in part NOT written"), "{notes}");
        }
    }

    #[test]
    fn an_objects_new_model_is_written() {
        let (tree, notes) = edited(&|c| {
            c[1].set("key", Value::Str("z".into()));
            c[3].set("key", Value::Str("q".into()));
        });
        assert_eq!(listed(&tree, "BUILDING")[1], at("z", 10.0, 0.0));
        assert_eq!(listed(&tree, "PROP")[..2], [at("q", 0.0, 10.0), at("p", 5.0, 10.0)]);
        assert!(notes.starts_with("2 objects moved"), "{notes}");
    }

    #[test]
    fn added_decals_and_objects_in_groups_are_written() {
        let (tree, notes) = edited(&|c| {
            let mut group = Node::new("UserInstanceGroup");
            put(&mut group, [100.0, 0.0, 0.0]);
            for class in [DECAL, MESH, BUILDING] {
                let mut n = object(class, "", "new", [1.0, 0.0, 2.0]);
                n.remove(REF_ATTR);
                group.wrapped_mut("children").push(n);
            }
            c.push(group);
        });
        assert!(notes.starts_with("3 objects added"), "{notes}");
        assert_eq!(listed(&tree, "PROP")[3..], [at("new", 101.0, 2.0), at("new", 101.0, 2.0)]);
        assert_eq!(listed(&tree, "BUILDING")[3], at("new", 101.0, 2.0));
        let mut props = vec![];
        tree.descendants("PROP", &mut props);
        assert_eq!([3, 4].map(|i: usize| props[i].attribute("decal")), [Some(&BmdValue::Bool(true)), Some(&BmdValue::Bool(false))]);
        assert_eq!(props[4].attribute("key_index"), props[3].attribute("key_index"), "one key for the two");
    }

    #[test]
    fn an_added_object_has_the_usual_settings_and_a_copied_decal_its_originals() {
        // the file's first building is a ruin, its first prop is tinted, its decal is tiled
        let mut was = bmd();
        let mut give = |tag: &str, i: usize, attrs: Vec<(&str, BmdValue)>, child: BmdNode| {
            let path = paths(&was, tag).swap_remove(i);
            let n = node_at(&mut was, &path).unwrap();
            n.attributes_mut().extend(attrs.into_iter().map(|(k, v)| (k.to_owned(), v)));
            n.children_mut().push(child);
        };
        let settings = |damage: f32, dockable: bool| {
            let values = vec![("starting_damage_unary", BmdValue::F32(damage)), ("dockable", BmdValue::Bool(dockable))];
            el("properties", values, vec![])
        };
        let tint = |c: u8| el("tint", vec![("r", BmdValue::U8(c))], vec![]);
        let decal =
            |ground: bool, tiling: f32| vec![("decal_apply_to_terrain", BmdValue::Bool(ground)), ("decal_tiling", BmdValue::F32(tiling))];
        give("BUILDING", 0, vec![], settings(1.0, false));
        give("PROP", 0, decal(false, 0.0), tint(98));
        give("PROP", 2, decal(true, 0.2), tint(60));

        let new = |class: &str, key: &str| {
            let mut n = object(class, "", key, [40.0, 0.0, 0.0]);
            n.remove(REF_ATTR);
            n
        };
        // a new decal of a model the file has, a copy of the file's, and a copy that was given another model
        let (tree, notes) = edited_on(&was, scene(), &|c| {
            let copies = ["d", "e"].map(|key| object(DECAL, "P0:2", key, [50.0, 0.0, 10.0]));
            c.extend([new(BUILDING, "new"), new(DECAL, "d")].into_iter().chain(copies));
        });
        assert!(notes.starts_with("4 objects added"), "{notes}");
        let (mut buildings, mut props) = (vec![], vec![]);
        tree.descendants("BUILDING", &mut buildings);
        tree.descendants("PROP", &mut props);
        assert_eq!(buildings[3].child("properties"), Some(&settings(0.0, true)));
        let of = |n: &BmdNode| (n.attribute("decal_tiling").cloned(), n.child("tint").cloned());
        let [usual, own] = [(0.0, 255), (0.2, 60)].map(|(tiling, c)| (Some(BmdValue::F32(tiling)), Some(tint(c))));
        assert_eq!([3, 4, 5].map(|i: usize| of(props[i])), [usual.clone(), own, usual]);

        // a decal made from a prop's record lies on the ground
        let (tree, _) = edited_on(&was, scene(), &|c| {
            c.remove(5);
            c.push(new(DECAL, "d"));
        });
        let mut props = vec![];
        tree.descendants("PROP", &mut props);
        assert_eq!(props[2].attribute("decal_apply_to_terrain"), Some(&BmdValue::Bool(true)));
    }

    #[test]
    fn what_the_export_does_not_write_is_counted() {
        let mut scene = scene();
        assert_eq!(not_written(&scene), [""; 0], "a decompiled scene has none of it");
        scene.children.push(Node::new("POINT_LIGHT_INSTANCE"));
        let mut group = Node::new("UserInstanceGroup");
        group.children = vec![Node::new("CaptureLocationInstance"), Node::new("POINT_LIGHT_INSTANCE")];
        scene.children.push(group);
        assert_eq!(not_written(&scene), ["2 light(s)", "1 capture location(s)"]);
    }

    #[test]
    fn edited_trees_are_known_but_not_those_only_shown() {
        let scene = |shown: f64, own: &[f64]| {
            let layer = |export: &str, at: &[f64]| {
                let mut layer = Node::new("LayerInstance");
                layer.set("export_type", Value::Str(export.into()));
                layer.children = at.iter().map(|&x| object(TREE, "", "maple.maple_n", [x, 0.0, 0.0])).collect();
                layer.children.iter_mut().for_each(|t| t.set("scale", Value::Float(1.5)));
                layer
            };
            let mut scene = Node::new("scene");
            // the districts' prefabs hold their own trees
            scene.children = vec![layer("LayerExportType_Off", &[shown]), layer("LayerExportType_Normal", own)];
            scene
        };
        let were = parse_placements(&placements_text(&trees(&scene(5.0, &[1.0, 2.0])))).unwrap();
        assert_eq!((were.len(), were["1"].scale), (2, Some([1.5; 3])));
        assert!(!replanted(&were, &trees(&scene(9.0, &[1.0, 2.000_001]))), "a saved number's last digits");
        for own in [&[1.0][..], &[1.0, 2.0, 3.0], &[1.0, 2.5]] {
            assert!(replanted(&were, &trees(&scene(5.0, own))), "{own:?}");
        }
    }

    #[test]
    fn a_turned_object_without_a_scale_keeps_its_own() {
        let mut tree = bmd();
        let mut decompiled = placements(&scene(), reference);
        decompiled.get_mut("B0").unwrap().scale = Some([2.0; 3]);
        let now = Placement { scale: None, euler: [1.0, 0.0, 0.0], ..decompiled["B0"].clone() };
        let mut all: HashMap<&str, &Placement> = decompiled.iter().map(|(r, p)| (r.as_str(), p)).collect();
        all.insert("B0", &now);
        assert!(edit_tree(&mut tree, &Frame::PREFAB, &decompiled, &all, &[], None).0);
        let mut found = vec![];
        tree.descendants("BUILDING", &mut found);
        let scale = Frame::PREFAB.place(&crate::bmd3k::transform_matrix(found[0].child("transform").unwrap())).2;
        assert!(near(&scale, &[2.0; 3], 1e-5), "{scale:?}");
    }

    #[test]
    fn an_object_stands_as_its_transform_does() {
        // a quarter turn about y (its x axis along +z), scaled by 2, at (10, 3, 40)
        let m = [[0.0, 0.0, -2.0, 10.0], [0.0, 2.0, 0.0, 3.0], [2.0, 0.0, 0.0, 40.0], [0.0, 0.0, 0.0, 1.0]];
        let frame = Frame::new(2.0);
        let (position, euler, scale) = frame.place(&m);
        assert_eq!((position, scale), ([10.0, 3.0, 40.0], [2.0; 3]));
        let turned = euler_matrix(euler.into()) * Double3::new(1.0, 0.0, 0.0);
        assert!(near(&turned.into(), &[0.0, 0.0, 1.0], 1e-6), "{turned:?}");
        let back = frame.matrix(&Placement { key: String::new(), position, euler, scale: None }, scale);
        assert!(back.iter().zip(&m).all(|(b, r)| b.iter().zip(r).all(|(x, y)| (x - f64::from(*y)).abs() < 1e-6)), "{back:?}");
    }

    #[test]
    fn placements_read_back() {
        let mut placed = placements(&scene(), reference);
        placed.get_mut("P0:1").unwrap().scale = Some([1.0, 2.5, 0.1]);
        assert_eq!(parse_placements(&placements_text(&placed)), Some(placed));
        assert_eq!(parse_placements("B0\t1 2"), None);
    }

    #[test]
    fn the_tiles_other_files_by_their_names() {
        assert_eq!(layer_of("bmd_data.override.buildings.bin"), Some("override.buildings"));
        assert_eq!(layer_of("bmd_data.settlement_district_ea.bin"), Some("settlement_district_ea"));
        for other in [MAIN, "bmd_nogo_data.bin", "arid_procedural_bmd_data.bin", "bmd_data_escalation1.bin"] {
            assert_eq!(layer_of(other), None, "{other}");
        }
    }

    #[test]
    fn the_extracted_variant_reads_back_from_the_project() {
        let mut out = Tile::default();
        let variant = ["building_level_1".to_owned(), "su".to_owned()];
        carry(&mut out, None, &variant);
        let path = format!("{CARRIED_DIR}/{VARIANT_FILE}");
        let file = out.files.iter().find(|f| f.path == path).expect("the variant carried");

        let dir = std::env::temp_dir().join(format!("wce_tk_variant_{}", std::process::id()));
        std::fs::create_dir_all(dir.join(CARRIED_DIR)).unwrap();
        assert_eq!(variant_of(&dir), None, "no record: none");
        std::fs::write(dir.join(&path), file.data.bytes().unwrap()).unwrap();
        assert_eq!(variant_of(&dir), Some(variant.to_vec()));
        std::fs::remove_dir_all(&dir).unwrap();

        // no variant given (an extraction without one): no file, the default applies
        let mut none = Tile::default();
        carry(&mut none, None, &[]);
        assert!(none.files.iter().all(|f| !f.path.ends_with(VARIANT_FILE)), "an empty variant is not carried");
    }
}
