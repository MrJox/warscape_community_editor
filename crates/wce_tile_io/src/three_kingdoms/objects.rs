//! The scene's edits written into a Three Kingdoms tile's carried object files ([`super::carried_objects`]): the buildings, props and decals
//! the scene moved, turned, scaled, gave another model, removed or added (`wce_bmd_ref` ties them to their nodes). A prefab instance
//! stays one: it is moved when all its objects moved together, removed when they all went, and an edit inside it is not written (noted):
//! only the prefab's own file has its lights, sounds, trees and other variants. What the scene has on the landscape the game stands on the
//! ground, the rest at its own height (`height_mode`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rpfm_lib::files::bmd::Bmd;
use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};
use wce_foundation::math::{Double3, Double3x3};
use wce_tile::project_files::{BMD_REF_ATTR, DISTRICT_REF_ATTR};
use wce_tile::world_transform::{euler_from_matrix, euler_matrix};
use wce_tile_model::{MapKind, Node, Raster, Samples, Tile, Value};

use super::carried_objects::{CARRIED_DIR, put};
use crate::attila::bob_tile::HeightNumbers;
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

/// The carried list of the objects the decompile put in the scene, a line each: `<file>#<reference>`, key (none for a prefab instance's
/// group), position, euler, scale ("-" for none), "ground" for what stands on it ("-" for what has its own height). What is missing from
/// the scene at the compile was removed.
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

    /// On the landscape: it stands on the ground, whatever height its position has.
    pub on_ground: bool,
}

/// Placements by reference.
pub type Placements = BTreeMap<String, Placement>;

fn placements_text(placed: &Placements) -> String {
    let v = |a: &[f64; 3]| format!("{} {} {}", a[0], a[1], a[2]);
    let line = |(r, p): (&String, &Placement)| {
        let scale = p.scale.as_ref().map_or("-".to_owned(), v);
        format!("{r}\t{}\t{}\t{}\t{scale}\t{}\n", p.key, v(&p.position), v(&p.euler), if p.on_ground { "ground" } else { "-" })
    };
    placed.iter().map(line).collect()
}

/// [`placements_text`] read back, none when a line is not one of it.
fn parse_placements(text: &str) -> Option<Placements> {
    let v = |s: &str| -> Option<[f64; 3]> { s.split(' ').map(|x| x.parse().ok()).collect::<Option<Vec<f64>>>()?.try_into().ok() };
    let line = |l: &str| {
        let [reference, key, position, euler, scale, ground] = l.split('\t').collect::<Vec<_>>().try_into().ok()?;
        let (position, euler, on_ground) = (v(position)?, v(euler)?, ground == "ground");
        Some((reference.to_owned(), Placement { key: key.to_owned(), position, euler, scale: v(scale), on_ground }))
    };
    text.lines().map(line).collect()
}

/// The scene attribute that ties a decompiled object to its node of the tile's `bmd_data.bin` (`attila::decompile`'s 3K objects): `B<n>`
/// the n-th BUILDING, `P<l>:<i>` prop i of PROP_LIST l, `I<k>` the group of the k-th PREFAB_INSTANCE and `I<k>:<n>` object n, of it.
pub const REF_ATTR: &str = BMD_REF_ATTR;

/// The layer a tile's other object file holds, by its name `bmd_data.<layer>.bin`: `settlement_district_ea`, `override.buildings`.
pub fn layer_of(file: &str) -> Option<&str> {
    file.strip_prefix("bmd_data.")?.strip_suffix(".bin")
}

/// A tile's object's reference: `<file>#<reference>`, of its `bmd_data.bin` ([`REF_ATTR`]) or a layer's file ([`layer_of`]).
pub(crate) fn tile_reference(n: &Node) -> Option<String> {
    let text = |attr: &str| n.get(attr).and_then(Value::as_str);
    text(REF_ATTR).map(|r| format!("{MAIN}#{r}")).or_else(|| text(DISTRICT_REF_ATTR).map(str::to_owned))
}

const BUILDING: &str = "BUILDING_INSTANCE";
const DECAL: &str = "ProjectedDecalInstance";
const TREE: &str = "VEGETATION_INSTANCE";
const GROUP: &str = "UserInstanceGroup";

/// Whether a node is a layer that is left out of the export.
fn off(n: &Node) -> bool {
    n.class == "LayerInstance" && n.get("export_type").and_then(Value::as_str) == Some("LayerExportType_Off")
}

/// A building, prop, decal or tree of the scene, or a prefab instance's group.
struct SceneObject<'a> {
    class: &'a str,
    reference: Option<String>,
    at: Placement,

    /// Not in a layer that is left out of the export (the decompile's of the tile's other files, whose objects are tied to those).
    exported: bool,
}

/// The buildings, props, decals and trees below `n`, and the groups that have a reference, where they are in the scene: `parent` is what the
/// groups and layers around them add up to (none: nothing, and an object keeps its own numbers).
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
        let placed = |key: String, scale: Option<[f64; 3]>| {
            let (position, euler) = match parent {
                None => (own_position, own_euler),
                Some(_) => {
                    let (at, turn) = world();
                    (at.into(), euler_from_matrix(&turn).into())
                }
            };
            Placement { key, position, euler, scale, on_ground: c.get("surface_mode").and_then(Value::as_str) == Some("MSM_LANDSCAPE") }
        };
        if matches!(class, BUILDING | "SIMPLE_MESH_INSTANCE" | DECAL | TREE) {
            let key = c.get("key").and_then(Value::as_str).unwrap_or_default().to_owned();
            if position.is_some() && euler.is_some() && !key.is_empty() {
                // a tree's is one number
                let scale = v3("scale").or_else(|| c.get("scale").and_then(Value::as_f64).map(|s| [s; 3]));
                out.push(SceneObject { class, reference: reference(c), at: placed(key, scale), exported });
            }

            continue;
        }

        if class == GROUP
            && let Some(r) = reference(c)
        {
            out.push(SceneObject { class, reference: Some(r), at: placed(String::new(), None), exported });
        }

        let still = own_position == [0.0; 3] && own_euler == [0.0; 3];
        scene_objects(c, reference, if still { parent } else { Some(world()) }, exported && !off(c), out);
    }
}

/// The scene's objects that have a reference, by it.
pub(crate) fn placements(scene: &Node, reference: fn(&Node) -> Option<String>) -> Placements {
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
/// the others are added ones (a copied group: what is in it).
///
/// One of the tile's `bmd_data.bin` in a layer that isn't exported counts as removed. Those of its other files always count: the
/// decompile's own layers of them are not exported.
fn sort_objects<'a>(objects: &'a [SceneObject<'a>], decompiled: &Placements) -> Sorted<'a> {
    let was = |o: &SceneObject| o.reference.as_ref().and_then(|r| decompiled.get(r));
    let left_out = |o: &SceneObject| !o.exported && o.reference.as_ref().is_some_and(|r| r.split('#').next() == Some(MAIN));
    let mut original: HashMap<&str, usize> = HashMap::new();
    for (i, o) in objects.iter().enumerate().filter(|(_, o)| !left_out(o)) {
        if let (Some(r), Some(was)) = (&o.reference, was(o)) {
            let first = *original.entry(r).or_insert(i);
            if unmoved(was, &o.at) && !unmoved(was, &objects[first].at) {
                original.insert(r, i);
            }
        }
    }

    let (mut added, mut left) = (vec![], 0);
    for (i, o) in objects.iter().enumerate() {
        if o.class == GROUP || o.reference.as_ref().is_some_and(|r| original.get(r.as_str()) == Some(&i)) {
            continue;
        }

        if o.exported {
            // a copy whose element says no scale has its original's
            let at = Placement { scale: o.at.scale.or(was(o).and_then(|w| w.scale)), ..o.at.clone() };
            let original = o.reference.as_deref().filter(|_| was(o).is_some_and(|w| w.key == at.key));
            added.push(Added { class: o.class, at, original });
        } else {
            // not the original itself: that one is removed
            left += usize::from(!left_out(o) || o.reference.as_ref().is_some_and(|r| original.contains_key(r.as_str())));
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

    /// A scene placement as a BMD transform (the inverse of [`Self::place`]); the height of what stands on the ground is 0.
    fn matrix(&self, p: &Placement, scale: [f64; 3]) -> [[f64; 4]; 3] {
        let r = euler_matrix(p.euler.into()).m;
        let t = [p.position[0] / self.k, if p.on_ground { 0.0 } else { p.position[1] }, p.position[2] / self.k];
        std::array::from_fn(|row| std::array::from_fn(|c| if c == 3 { t[row] } else { r[row][c] * scale[c] }))
    }

    /// The height of the ground at a place of the BMD.
    pub(crate) fn ground(&self, ground: &Ground, x: f32, z: f32) -> f32 {
        ground.at(self.k * f64::from(x), self.k * f64::from(z)) as f32
    }
}

/// The ground of a tile's project, as the editor stands things on it (`TileProject::height_at`): its height map, or flat at 0 without one.
#[derive(Default)]
pub(crate) struct Ground<'a> {
    heights: &'a [u16],
    size: (usize, usize),
    min: f64,
    /// The height of a sample's step.
    step: f64,
    /// Samples a scene unit, and those of the border around the tile.
    density: f64,
    border: f64,
}

impl<'a> Ground<'a> {
    /// Of a height `map` with the border (a cell all round) of a tile of `cells`: its lowest height and their range, the scene's units a
    /// metre. `None`: another kind of map.
    pub(crate) fn new(map: &'a Raster, cells: (u32, u32), (min, range): (f32, f32), unit: f64) -> Option<Self> {
        let Samples::U16(heights) = &map.samples else { return None };
        let cell = map.width / (cells.0 + 2);
        let size = (map.width as usize, map.height as usize);
        if cell == 0 || (map.width, map.height) != ((cells.0 + 2) * cell, (cells.1 + 2) * cell) || heights.len() != size.0 * size.1 {
            return None;
        }

        let (border, density) = (f64::from(cell), f64::from(cell) / 128.0 / unit);
        Some(Self { heights, size, min: f64::from(min), step: f64::from(range) / 65535.0, density, border })
    }

    /// Of a project: its height map, by its entry's numbers.
    fn of(raw: &'a Tile, frame: &Frame) -> Option<Self> {
        let n = HeightNumbers::of(raw);
        let (w, h) = n.cells?;
        let cells = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
        Self::new(&raw.map(MapKind::Height, 0)?.raster, cells, (n.min_height, n.scale), 2.0 * frame.k)
    }

    /// Its height at a place of the scene, between the samples around it.
    pub(crate) fn at(&self, x: f64, z: f64) -> f64 {
        let (w, h) = self.size;
        if self.heights.is_empty() {
            return 0.0;
        }

        let sample = |v: f64, n: usize| (v * self.density + self.border).clamp(0.0, (n - 1) as f64);
        let (px, pz) = (sample(x, w), sample(z, h));
        let (x0, z0) = (px as usize, pz as usize);
        let row = |z: usize| {
            let raw = |x: usize| f64::from(self.heights[z.min(h - 1) * w + x.min(w - 1)]);
            raw(x0) * (1.0 - px.fract()) + raw(x0 + 1) * px.fract()
        };
        self.min + self.step * (row(z0) * (1.0 - pz.fract()) + row(z0 + 1) * pz.fract())
    }

    /// Whether a place of the scene is on it: as near as an edited height map keeps its heights when it is saved.
    fn holds(&self, [x, y, z]: [f64; 3]) -> bool {
        (y - self.at(x, z)).abs() <= 0.05 + 2.0 * self.step
    }
}

/// The height mode (`height_mode`) of what the game stands on the ground at its x and z: its own height is 0 in every record of the packs.
const ON_GROUND: &str = "BHM_TERRAIN";

/// The height mode of what has its own height. A prefab's objects have a third, `BHM_PARENT`: the height above their instance.
const AT_ITS_HEIGHT: &str = "BHM_ABSOLUTE";

/// Whether the game stands an object, or a prefab instance, on the ground.
pub(crate) fn on_ground(n: &BmdNode) -> bool {
    n.attribute("height_mode").and_then(BmdValue::as_str) == Some(ON_GROUND)
}

/// Has the game stand an object on the ground, or at its own height. A prop has a flag for it besides.
fn set_on_ground(n: &mut BmdNode, on: bool) {
    set_attr(n, "height_mode", BmdValue::Str(if on { ON_GROUND } else { AT_ITS_HEIGHT }.to_owned()));
    if let Some(flags) = n.children_mut().iter_mut().find(|c| c.tag() == "flags") {
        set_attr(flags, "clamp_to_surface", BmdValue::Bool(on));
    }
}

fn near(x: &[f64; 3], y: &[f64; 3], tol: f64) -> bool {
    x.iter().zip(y).all(|(p, q)| (p - q).abs() <= tol)
}

/// The tolerances the scene keeps a placement to (TEd's numbers, f32 written with 6 decimals): scene units, a rotation's elements.
const POSITION: f64 = 1e-2;
const ROTATION: f64 = 1e-4;

/// Whether an object stands as it was: (its position, its rotation, its scale). On the ground, its height does not count. One without a
/// scale has the one it had; the euler is compared as the rotation it gives (two eulers can be one rotation).
fn same(was: &Placement, now: &Placement) -> (bool, bool, bool) {
    let (a, b) = (euler_matrix(was.euler.into()).m, euler_matrix(now.euler.into()).m);
    let scaled = was.scale.unwrap_or([1.0; 3]);
    let place = |p: &Placement| [p.position[0], if p.on_ground { 0.0 } else { p.position[1] }, p.position[2]];
    (
        was.on_ground == now.on_ground && near(&place(was), &place(now), POSITION),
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

/// A building's properties that the game's files have a place for, as the decompile gives every building, whatever its file says (one it
/// leaves out means the same). This export does not write them yet.
const BUILDING_PROPERTIES: [(&str, Value); 8] = [
    ("burn", Value::Bool(false)),
    ("destruction_level", Value::Int(0)),
    ("indestructible", Value::Bool(false)),
    ("toggleable", Value::Bool(false)),
    ("weak_wall", Value::Bool(false)),
    ("ai_breachable", Value::Bool(true)),
    ("dockable", Value::Bool(true)),
    ("capture_location", Value::Str(String::new())),
];

/// How many a scene's exported layers have of each of [`NOT_WRITTEN`], and how many buildings have changed properties, those of the tile's
/// other files (in layers that are not exported) too, for the note.
fn not_written(scene: &Node) -> Vec<String> {
    fn count(n: &Node, exported: bool, what: &dyn Fn(&Node, bool) -> bool) -> usize {
        let below = |c: &Node| {
            let exported = exported && !off(c);
            usize::from(what(c, exported)) + count(c, exported, what)
        };
        n.children.iter().map(below).sum()
    }

    let changed = |n: &Node, exported: bool| {
        n.class == BUILDING
            && (exported || n.get(DISTRICT_REF_ATTR).is_some())
            && BUILDING_PROPERTIES.iter().any(|(k, v)| n.get(k).is_some_and(|own| own != v))
    };
    let properties = (count(scene, true, &changed), "building(s) with changed properties (burn, destruction_level and so on)");
    let added = NOT_WRITTEN.iter().map(|(class, name)| (count(scene, true, &|n, exported| exported && n.class == *class), *name));
    added.chain([properties]).filter(|(n, _)| *n > 0).map(|(n, name)| format!("{n} {name}")).collect()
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
    let ground = Ground::of(raw, &frame).unwrap_or_default();
    let mut notes = vec![];
    for (name, bytes) in files.iter_mut().filter(|(n, _)| n == MAIN || layer_of(n).is_some()) {
        let prefix = format!("{name}#");
        let was: Placements = decompiled.iter().filter_map(|(r, p)| Some((r.strip_prefix(&prefix)?.to_owned(), p.clone()))).collect();
        let now = sorted.now.iter().filter_map(|(r, p)| Some((r.strip_prefix(&prefix)?, *p))).collect();
        let added = if name == MAIN { &sorted.added[..] } else { &[] };
        let said = write_edits(bytes, (&frame, &ground), &was, &now, added, template.as_ref()).map_err(|e| format!("{name}: {e}"))?;
        if !said.is_empty() {
            notes.push(format!("{name}: {}", said.join("; ")));
        }
    }

    if !sorted.added.is_empty() && !files.iter().any(|(name, _)| name == MAIN) {
        notes.push(format!("{} objects added NOT written: the tile has no {MAIN}", sorted.added.len()));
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
    set_on_ground(&mut new, at.on_ground);
    set_transform(&mut new, &frame.matrix(at, at.scale.unwrap_or([1.0; 3])), true, true);
    node_at(tree, &parent)?.children_mut().push(new);
    Some(())
}

/// As something was decompiled and as the scene has it, none when it is gone.
type Edited<'a> = (&'a Placement, Option<&'a Placement>);

/// A prefab instance in the scene.
#[derive(Default)]
struct Instance<'a> {
    /// Its group, which stands where the instance does.
    group: Option<Edited<'a>>,
    objects: Vec<Edited<'a>>,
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

/// An object with where it is now, if it's still there.
fn there<'a>(&(was, now): &Edited<'a>) -> Option<(&'a Placement, &'a Placement)> {
    now.map(|n| (was, n))
}

fn instance_edit(frame: &Frame, instance: &Instance) -> InstanceEdit {
    if instance.objects.iter().all(|(_, now)| now.is_none()) {
        return InstanceEdit::Removed;
    }

    let Some(pairs) = instance.objects.iter().map(there).collect::<Option<Vec<_>>>() else {
        return InstanceEdit::InPart;
    };
    if pairs.iter().all(|(was, now)| unmoved(was, now)) {
        return InstanceEdit::None;
    }

    // position and rotation in the BMD, before and after
    let split = |p: &Placement| {
        let [x, y, z] = p.position;
        (Double3::new(x / frame.k, y, z / frame.k), euler_matrix(p.euler.into()))
    };
    // as the group went, or (its objects were taken out of it, or moved in it) as one of them did: one with a height of its own, if any has
    let group = instance.group.as_ref().and_then(there);
    let own_height = pairs.iter().find(|(was, _)| !was.on_ground).unwrap_or(&pairs[0]);
    for (was, now) in group.into_iter().chain([*own_height]) {
        let ((from, a), (mut to, b)) = (split(was), split(now));
        if was.on_ground {
            to.y = from.y;
        }

        let turned = !same(was, now).1;
        let turn = if turned { b * a.transpose() } else { Double3x3::IDENTITY };
        let as_one = pairs.iter().all(|(was, now)| {
            let ((p, r), (q, s)) = (split(was), split(now));
            let arm = p - from;
            let tolerance = POSITION / frame.k.min(1.0) + ROTATION * (arm.x.abs() + arm.y.abs() + arm.z.abs());
            let mut off = to + turn * arm - q;
            if now.on_ground {
                off.y = 0.0;
            }

            was.key == now.key
                && was.on_ground == now.on_ground
                && same(was, now).2
                && near(&off.into(), &[0.0; 3], tolerance)
                && (turn * r).m.iter().zip(&s.m).all(|(x, y)| near(x, y, 2.0 * ROTATION))
        });
        if as_one {
            return InstanceEdit::Moved { turn: turned.then_some(turn), from, to };
        }
    }

    InstanceEdit::InPart
}

/// A prefab instance's node moved as its objects were. One the game stands on the ground, shown at the height `shown` there, stays on it
/// where it is on the ground now too; elsewhere it gets the height it has.
fn move_instance(node: &mut BmdNode, (frame, ground): (&Frame, &Ground), shown: f64, turn: Option<Double3x3>, from: Double3, to: Double3) {
    let mut old = node.child("transform").map_or(crate::bmd3k::IDENTITY, crate::bmd3k::transform_matrix).map(|r| r.map(f64::from));
    let grounded = on_ground(node);
    if grounded {
        old[1][3] = shown;
    }

    let column = |c: usize| Double3::new(old[0][c], old[1][c], old[2][c]);
    let t = turn.unwrap_or_default();
    let mut columns: [[f64; 3]; 4] = std::array::from_fn(|c| if c == 3 { to + t * (column(3) - from) } else { t * column(c) }.into());
    if grounded {
        let [x, y, z] = columns[3];
        if ground.holds([frame.k * x, y, frame.k * z]) {
            columns[3][1] = 0.0;
        } else {
            set_on_ground(node, false);
        }
    }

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
    place: (&Frame, &Ground),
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
    let (changed, notes) = edit_tree(tree, place, was, now, added, template);
    if changed {
        bytes.clear();
        bmd.encode(bytes, &None).map_err(|e| e.to_string())?;
    }

    Ok(notes)
}

/// [`write_edits`] on the BMD's tree: whether it changed, and the notes.
fn edit_tree(
    tree: &mut BmdNode,
    (frame, ground): (&Frame, &Ground),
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
    let mut of_instances: BTreeMap<usize, Instance> = BTreeMap::new();
    for (reference, was) in was {
        let now = now.get(reference.as_str()).copied();
        let edited = now.is_none_or(|n| !unmoved(was, n));
        let (kind, numbers) = reference.split_at(1);
        let numbers: Vec<usize> = numbers.split(':').filter_map(|n| n.parse().ok()).collect();
        let path = match (kind, &numbers[..]) {
            ("I", [k]) => {
                of_instances.entry(*k).or_default().group = Some((was, now));
                continue;
            }
            ("I", [k, _]) => {
                of_instances.entry(*k).or_default().objects.push((was, now));
                continue;
            }
            ("S", of) => {
                slots += usize::from(edited && of.len() > 1);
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

            if was.on_ground != now.on_ground {
                set_on_ground(node, now.on_ground);
            }

            let (position, rotation, scale) = same(was, now);
            let m = frame.matrix(now, now.scale.or(was.scale).unwrap_or([1.0; 3]));
            set_transform(node, &m, !position, !(rotation && scale));
        }

        moved += 1;
    }

    let removed = gone.len();
    let (mut instances_moved, mut in_part) = (0, 0);
    for (k, instance) in of_instances.iter().filter(|(_, i)| !i.objects.is_empty()) {
        let edit = instance_edit(frame, instance);
        if matches!(edit, InstanceEdit::None) {
            continue;
        }

        let Some(node) = instances.get(*k).and_then(|p| node_at(tree, p)) else {
            lost += instance.objects.len();
            continue;
        };
        match edit {
            InstanceEdit::None => {}
            InstanceEdit::Removed => {
                gone.insert(instances[*k].clone());
            }
            InstanceEdit::Moved { turn, from, to } => {
                // one that went up or down with its ground stands there as it did
                let before = node.clone();
                let shown = instance.group.map_or(0.0, |(was, _)| was.position[1]);
                move_instance(node, (frame, ground), shown, turn, from, to);
                instances_moved += usize::from(*node != before);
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
pub(crate) mod tests {
    use super::*;

    pub(crate) fn el(tag: &str, attrs: Vec<(&str, BmdValue)>, children: Vec<BmdNode>) -> BmdNode {
        let mut n = BmdNode::default();
        n.set_tag(tag.to_owned());
        n.set_attributes(attrs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
        n.set_children(children);
        n
    }

    pub(crate) fn transform(at: [f32; 3]) -> BmdNode {
        let mut t = el("transform", vec![], vec![]);
        for (r, c) in (0..4).flat_map(|r| (0..3).map(move |c| (r, c))) {
            t.attributes_mut().push((format!("m{r}{c}"), BmdValue::F32(if r == 3 { at[c] } else { f32::from(u8::from(r == c)) })));
        }

        t
    }

    /// Three buildings, two props of one model and a decal, two prefab instances (in a list of the same tag), a link to the last building
    /// and instance. All at their own heights.
    fn bmd() -> BmdNode {
        let mode = || ("height_mode", BmdValue::Str(AT_ITS_HEIGHT.into()));
        let building = |key: &str, x: f32| {
            let tags = el("meta_tags", vec![("flags", BmdValue::U64(5)), ("mask", BmdValue::U64(7))], vec![]);
            el("BUILDING", vec![("building_key", BmdValue::Str(key.into())), mode()], vec![transform([x, 0.0, 0.0]), tags])
        };
        let prop = |k: i32, decal: bool, x: f32| {
            let flags = el("flags", vec![("clamp_to_surface", BmdValue::Bool(false))], vec![]);
            let attrs = vec![("key_index", BmdValue::I32(k)), ("decal", BmdValue::Bool(decal)), mode()];
            el("PROP", attrs, vec![transform([x, 0.0, 10.0]), flags])
        };
        let key = |k: &str| {
            let mut n = el("KEY", vec![], vec![]);
            n.set_text(Some(BmdValue::Str(k.into())));
            n
        };
        let instance = |x: f32| el("PREFAB_INSTANCE", vec![("key", BmdValue::Str("well".into())), mode()], vec![transform([x, 0.0, 20.0])]);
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
        edited_on(&Ground::default(), &bmd(), scene(), edit)
    }

    /// The same of another tree and its scene, on a tile's ground.
    fn edited_on(ground: &Ground, was: &BmdNode, mut group: Node, edit: &dyn Fn(&mut Vec<Node>)) -> (BmdNode, String) {
        let mut tree = was.clone();
        let decompiled = placements(&group, reference);
        edit(&mut group.children);
        let mut objects = vec![];
        scene_objects(&group, &reference, None, true, &mut objects);
        let sorted = sort_objects(&objects, &decompiled);
        let (changed, notes) = edit_tree(&mut tree, (&Frame::PREFAB, ground), &decompiled, &sorted.now, &sorted.added, None);
        assert_eq!(changed, tree != *was, "{notes:?}");
        (tree, notes.join("; "))
    }

    /// [`bmd`] with all it has of a tag on the ground.
    fn grounded(tag: &str) -> BmdNode {
        fn walk(n: &mut BmdNode, tag: &str) {
            if n.tag() == tag {
                set_on_ground(n, true);
            }

            n.children_mut().iter_mut().for_each(|c| walk(c, tag));
        }

        let mut tree = bmd();
        walk(&mut tree, tag);
        tree
    }

    /// Whether each of the tree's nodes of a tag stands on the ground, and its own height.
    fn heights(tree: &BmdNode, tag: &str) -> Vec<(bool, f32)> {
        let mut found = vec![];
        tree.descendants(tag, &mut found);
        found.into_iter().filter_map(|n| Some((on_ground(n), crate::bmd3k::transform_matrix(n.child("transform")?)[1][3]))).collect()
    }

    /// The height map of a tile of a cell (256 of the scene's units, four samples) that rises 1000 a sample eastwards.
    fn slope() -> Raster {
        Raster { width: 12, height: 12, channels: 1, samples: Samples::U16((0..12 * 12).map(|i| (i % 12) * 1000).collect()) }
    }

    /// The scene of the tree's second prefab instance, in its group.
    fn grouped(at: [f64; 3]) -> Node {
        let mut group = object(GROUP, "I2", "", at);
        let objects = vec![object(BUILDING, "I2:8", "w", [1.0, 0.0, 0.0]), object(MESH, "I2:9", "x", [0.0, 0.0, 1.0])];
        *group.wrapped_mut("children") = objects;
        let mut scene = Node::new("scene");
        scene.children = vec![group];
        scene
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
    fn a_prefab_instance_goes_with_its_group() {
        let moved = |edit: &dyn Fn(&mut Vec<Node>)| edited_on(&Ground::default(), &bmd(), grouped([200.0, 0.0, 20.0]), edit);
        let (tree, notes) = moved(&|c| {
            put(&mut c[0], [230.0, 4.0, 20.0]);
            c[0].set("orientation", Value::Euler([std::f64::consts::PI, 0.0, 0.0]));
        });
        assert!(notes.starts_with("1 prefab instances moved"), "{notes}");
        assert_eq!((&listed(&tree, "PREFAB_INSTANCE")[1], heights(&tree, "PREFAB_INSTANCE")[1]), (&at("well", 230.0, 20.0), (false, 4.0)));

        // its name is only a name; taken apart, its objects stand where they did; moved in it, they moved it
        let (tree, notes) = moved(&|c| c[0].set("name", Value::Str("mine".into())));
        assert!(tree == bmd() && notes.is_empty(), "{notes}");
        let loose = |c: &mut Vec<Node>, x: f64| {
            let mut out = std::mem::take(c[0].wrapped_mut("children"));
            put(&mut out[0], [x + 1.0, 0.0, 20.0]);
            put(&mut out[1], [x, 0.0, 21.0]);
            *c = out;
        };
        assert!(moved(&|c| loose(c, 200.0)).0 == bmd());
        assert_eq!(listed(&moved(&|c| loose(c, 250.0)).0, "PREFAB_INSTANCE")[1], at("well", 250.0, 20.0));
        let (tree, _) =
            moved(&|c| c[0].wrapped_mut("children").iter_mut().zip([[6.0, 0.0, 0.0], [5.0, 0.0, 1.0]]).for_each(|(n, p)| put(n, p)));
        assert_eq!(listed(&tree, "PREFAB_INSTANCE")[1], at("well", 205.0, 20.0));

        // a copy's objects are added ones, removed with it goes the instance
        let (tree, notes) = moved(&|c| {
            let mut copy = c[0].clone();
            put(&mut copy, [300.0, 0.0, 20.0]);
            c.push(copy);
        });
        assert_eq!((notes.starts_with("2 objects added"), &listed(&tree, "BUILDING")[3]), (true, &at("w", 301.0, 20.0)), "{notes}");
        assert_eq!(listed(&moved(&|c| c.clear()).0, "PREFAB_INSTANCE"), [at("well", 100.0, 20.0)]);
    }

    #[test]
    fn what_stands_on_the_ground_has_no_height_of_its_own() {
        let on = |n: &mut Node, on: bool| n.set("surface_mode", Value::Str(if on { "MSM_LANDSCAPE" } else { "MSM_FREEFORM" }.into()));
        let on_landscape = || {
            let mut scene = scene();
            scene.children[..6].iter_mut().for_each(|n| on(n, true));
            scene
        };
        let was = |tag: &str| grounded(tag);
        for (tag, k) in [("BUILDING", 1), ("PROP", 4)] {
            // the ground under it rose: nothing of its own changed
            let (tree, notes) = edited_on(&Ground::default(), &was(tag), on_landscape(), &|c| {
                let Some(Value::Vec3([x, _, z])) = c[k].get("position").cloned() else { panic!() };
                put(&mut c[k], [x, 30.0, z]);
            });
            assert!(tree == was(tag) && notes.is_empty(), "{notes}");

            // moved, it stays on the ground
            let (tree, _) = edited_on(&Ground::default(), &was(tag), on_landscape(), &|c| put(&mut c[k], [77.0, 30.0, 5.0]));
            assert_eq!((heights(&tree, tag)[1], listed(&tree, tag)[1].1), ((true, 0.0), 77.0), "{tag}");

            // taken off it, it has the height it is at
            let (tree, _) = edited_on(&Ground::default(), &was(tag), on_landscape(), &|c| {
                put(&mut c[k], [77.0, 30.0, 5.0]);
                on(&mut c[k], false);
            });
            assert_eq!(heights(&tree, tag)[1], (false, 30.0), "{tag}");
        }

        // and put on it
        let (tree, _) = edited(&|c| on(&mut c[3], true));
        assert_eq!(heights(&tree, "PROP")[..2], [(true, 0.0), (false, 0.0)]);
        let mut flags = vec![];
        tree.descendants("flags", &mut flags);
        assert_eq!([0, 1].map(|i: usize| flags[i].attribute("clamp_to_surface")), [true, false].map(BmdValue::Bool).each_ref().map(Some));
    }

    #[test]
    fn an_added_object_has_the_height_mode_of_the_scene_not_of_the_one_it_copies() {
        for (was, mode, height) in [(bmd(), "MSM_LANDSCAPE", (true, 0.0)), (grounded("PROP"), "MSM_FREEFORM", (false, 12.0))] {
            let (tree, notes) = edited_on(&Ground::default(), &was, Node::new("scene"), &|c| {
                let mut n = object(MESH, "", "new", [40.0, 12.0, 0.0]);
                n.remove(REF_ATTR);
                n.set("surface_mode", Value::Str(mode.into()));
                c.push(n);
            });
            assert_eq!((notes.starts_with("1 objects added"), heights(&tree, "PROP")[3]), (true, height), "{notes}");
        }
    }

    #[test]
    fn a_prefab_instance_on_the_ground_stays_there_until_it_is_lifted() {
        let (was, map) = (grounded("PREFAB_INSTANCE"), slope());
        let ground = |lowest: f32| Ground::new(&map, (1, 1), (lowest, 65535.0), 2.0).unwrap();
        assert_eq!([0.0, 64.0, 200.0, 230.0].map(|x| ground(0.0).at(x, 20.0)), [4000.0, 5000.0, 7125.0, 7593.75]);
        for (to, height) in [([230.0, 7593.75, 20.0], (true, 0.0)), ([230.0, 7600.0, 20.0], (false, 7600.0))] {
            let (tree, _) = edited_on(&ground(0.0), &was, grouped([200.0, 7125.0, 20.0]), &|c| put(&mut c[0], to));
            assert_eq!((heights(&tree, "PREFAB_INSTANCE")[1], listed(&tree, "PREFAB_INSTANCE")[1].1), (height, 230.0));
        }

        // carried up with its ground, it is where it was
        let (tree, notes) = edited_on(&ground(10.0), &was, grouped([200.0, 7125.0, 20.0]), &|c| put(&mut c[0], [200.0, 7135.0, 20.0]));
        assert!(tree == was && notes.is_empty(), "{notes}");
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
        let (tree, notes) = edited_on(&Ground::default(), &was, scene(), &|c| {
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
        let (tree, _) = edited_on(&Ground::default(), &was, scene(), &|c| {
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
    fn a_building_with_changed_properties_is_counted() {
        // what the decompile gives a building, and a new one of the editor's
        let mut building = Node::new(BUILDING);
        BUILDING_PROPERTIES.iter().for_each(|(k, v)| building.set(*k, v.clone()));
        let mut scene = Node::new("scene");
        scene.children = vec![building.clone(), Node::new(BUILDING)];
        assert_eq!(not_written(&scene), [""; 0]);
        // the opacity is the editor's own: no file of the game has it
        scene.children[0].set("opacity", Value::Float(0.5));
        assert_eq!(not_written(&scene), [""; 0]);
        for (k, v) in [("burn", Value::Bool(true)), ("destruction_level", Value::Int(2)), ("ai_breachable", Value::Bool(false))] {
            let mut edited = building.clone();
            edited.set(k, v);
            scene.children[1] = edited;
            assert_eq!(not_written(&scene), ["1 building(s) with changed properties (burn, destruction_level and so on)"], "{k}");
        }

        // in a layer that isn't exported: only one of the tile's other files, which goes back into its file
        let mut layer = Node::new("LayerInstance");
        layer.set("export_type", Value::Str("LayerExportType_Off".into()));
        layer.children = vec![scene.children.remove(1)];
        scene.children.push(layer);
        assert_eq!(not_written(&scene), [""; 0]);
        scene.children[1].children[0].set(DISTRICT_REF_ATTR, Value::Str("bmd_data.override.buildings.bin#B0".into()));
        assert_eq!(not_written(&scene).len(), 1);
    }

    #[test]
    fn a_layer_that_is_not_exported_takes_the_tiles_own_objects_out() {
        const TOWN: &str = "bmd_data.override.town.bin#B0";
        let layer = |export: &str, children: Vec<Node>| {
            let mut layer = Node::new("LayerInstance");
            layer.set("export_type", Value::Str(export.into()));
            layer.children = children;
            layer
        };
        let building = |reference: &str, x: f64| object(BUILDING, reference, "a", [x, 0.0, 0.0]);
        let town = |x: f64| {
            let mut n = building("", x);
            n.remove(REF_ATTR);
            n.set(DISTRICT_REF_ATTR, Value::Str(TOWN.into()));
            n
        };
        let scene = |main: Vec<Node>, off: Vec<Node>| {
            let mut scene = Node::new("scene");
            scene.children = vec![layer("LayerExportType_Normal", main), layer("LayerExportType_Off", off)];
            scene
        };
        // The references the scene still has, how many are added and how many are left out as added in such a layer.
        let sorted = |scene: &Node, decompiled: &Placements| {
            let mut objects = vec![];
            scene_objects(scene, &tile_reference, None, true, &mut objects);
            let sorted = sort_objects(&objects, decompiled);
            let mut now = sorted.now.keys().map(|r| (*r).to_owned()).collect::<Vec<_>>();
            now.sort_unstable();
            (now, sorted.added.len(), sorted.left)
        };
        let was = scene(vec![building("B0", 0.0), building("B1", 10.0)], vec![town(20.0)]);
        let decompiled = placements(&was, tile_reference);
        let all = ["bmd_data.bin#B0", "bmd_data.bin#B1", TOWN].map(str::to_owned).to_vec();
        assert_eq!(sorted(&was, &decompiled), (all.clone(), 0, 0));
        // the tile's own, moved into it; the other file's, moved in it; a copy of each there
        let taken_out = scene(vec![building("B0", 0.0)], vec![town(25.0), building("B1", 10.0)]);
        assert_eq!(sorted(&taken_out, &decompiled), (vec![all[0].clone(), TOWN.to_owned()], 0, 0));
        let copied = scene(vec![building("B0", 0.0), building("B1", 10.0)], vec![town(20.0), town(30.0), building("B1", 40.0)]);
        assert_eq!(sorted(&copied, &decompiled), (all, 0, 2));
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
        assert!(edit_tree(&mut tree, (&Frame::PREFAB, &Ground::default()), &decompiled, &all, &[], None).0);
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
        let back = frame.matrix(&Placement { key: String::new(), position, euler, scale: None, on_ground: false }, scale);
        assert!(back.iter().zip(&m).all(|(b, r)| b.iter().zip(r).all(|(x, y)| (x - f64::from(*y)).abs() < 1e-6)), "{back:?}");
    }

    #[test]
    fn placements_read_back() {
        let mut placed = placements(&scene(), reference);
        placed.get_mut("P0:1").unwrap().scale = Some([1.0, 2.5, 0.1]);
        placed.get_mut("B1").unwrap().on_ground = true;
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
