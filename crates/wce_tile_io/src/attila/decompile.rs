//! An exported (binary) tile as a TEd project: the model of `attila.tile_binary` turned into the model `attila.ted_project` writes
//! (docs/plans/tile_roundtrip.md, Phase 2 step 3; docs/formats/tile_decompile.md).
//!
//! What the binary does not carry is reported as a loss ([`Losses`]): layer names and structure, the camera, the vegetation seeds, the
//! nogo / LF influence maps, the height map's border ring, TEd-only properties.

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::cs2_parsed::Cs2Parsed;
use rpfm_lib::files::tile_database::TileDatabase;
use wce_tile::vegetation::list_xz_to_metres;
use wce_tile_model::{Document, Entry, MapKind, Node, OpaqueFile, Raster, Samples, Sym, Tile, TileMap, Value};

/// The variant a Three Kingdoms settlement is decompiled in when none is given.
pub use wce_formats::bmd3k::DEFAULT_VARIANT as TK_DEFAULT_VARIANT;

use crate::TileFormat;
use crate::bmd3k::{shows as tk_shows, tag_table as tk_tag_table};
use crate::conventions::Bob;
use crate::three_kingdoms::carried_objects;
use crate::three_kingdoms::objects::Ground;

use super::building_list::BattlefieldBuilding;
use super::compile::{MarkerKey, marker_insertion_order};
use super::ted_project;
use super::tile_binary::buildings;

/// A building key's number of destruction levels.
pub type LevelsOf<'a> = &'a (dyn Fn(&str) -> Option<u32> + Sync);

/// A building key's `battlefield_buildings` `destruct_thresholds`: the starting damage of each level between the first and the last.
pub type ThresholdsOf<'a> = &'a (dyn Fn(&str) -> Option<Vec<f32>> + Sync);

/// Reads a file of the game's packs (`prefabs/x.bmd`).
pub type FileReader<'a> = &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync);

/// A building key's `battlefield_buildings` category.
pub type CategoryOf<'a> = &'a (dyn Fn(&str) -> Option<String> + Sync);

/// Three Kingdoms: the prefab a building slot's group shows in a variant (`building_levels_campaign_building_slot_groups`: the group and
/// the variant's `building_level_<n>` -> `prefab_name`), none when no building of that level fills the group.
pub type SlotPrefabOf<'a> = &'a (dyn Fn(&str, &[String]) -> Option<String> + Sync);

/// What the decompiler can be told besides the tile.
#[derive(Default)]
pub struct Context<'a> {
    /// The tile databases, searched in order for the tile's entry (a mod's before the game's).
    pub databases: &'a [TileDatabase],

    /// The number of destruction levels of a building key ([`destruction_levels`] of its `.cs2.parsed`), to turn the binary's starting
    /// damage (level / (levels - 1)) back into TEd's destruction level; without it a damaged building gets level 1.
    pub building_levels: Option<LevelsOf<'a>>,

    /// The `battlefield_buildings` category of a building key: TEd writes `weak_wall`, `ai_breachable` and `dockable` for `fort_wall`,
    /// `dockable` for `unbreachable_fort_wall`, none for the others. Without it they are written when they differ from a plain building's.
    pub building_category: Option<CategoryOf<'a>>,

    /// The `destruct_thresholds` of a building key (TEd exports level k, between the first and the last, as threshold k - 1).
    pub building_thresholds: Option<ThresholdsOf<'a>>,

    /// The game's conventions: what its files mean at a version.
    pub conventions: crate::conventions::TileConventions,

    /// The game's files, for what a tile references (Three Kingdoms: the prefabs its BMD instances); none: not read.
    pub read: Option<FileReader<'a>>,

    /// Three Kingdoms: what fills a settlement's building slots ([`SlotPrefabOf`]); none: the slots stay empty.
    pub slot_prefab: Option<SlotPrefabOf<'a>>,

    /// The variant Three Kingdoms' tagged objects are decompiled in (tag values: `building_level_3`, `wi` ...); none:
    /// [`TK_DEFAULT_VARIANT`].
    pub variant: Option<&'a [String]>,

    /// The tree list whose trees become the "Decompiled vegetation" layer (default `outfield_tents.tree_list.bin`, then
    /// `default.tree_list.bin`; see docs/formats/tile_decompile.md).
    pub tree_list: Option<&'a str>,
}

/// What the conversion could not carry over, or had to make up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Losses {
    pub notes: Vec<String>,
}

impl Losses {
    fn note(&mut self, what: impl Into<String>) {
        self.notes.push(what.into());
    }
}

/// `terrain/tiles/battle/settlement_western_cities/western_city_b/small` -> (`terrain\tiles\battle\settlement_western_cities\western_city_b`,
/// `small`).
pub fn split_location(folder: &str) -> (String, String) {
    let folder = folder.trim_end_matches('/').replace('\\', "/");
    let (tile, variation) = folder.rsplit_once('/').unwrap_or(("", &folder));
    (tile.replace('/', "\\"), variation.to_owned())
}

/// The entry's file name, as the kit names them: the location after `terrain\tiles\<kind>\`, `\` -> `_`, `.xml`.
pub fn entry_file_name(location: &str) -> String {
    let parts = location.split('\\').collect::<Vec<_>>();
    format!("{}.xml", parts.get(3..).map(|p| p.join("_")).unwrap_or_default())
}

/// The entry's file name of a row at `location`: by the location, a Three Kingdoms one with its variation, as that game's database names
/// them. It has a row a size (`valleys_grass_infield_small` 1x2 ... 4x3) and tiles in another tile's folder: each has an entry of its own.
pub fn row_file_name(
    location: &str,
    row: &rpfm_lib::files::tile_database::tile::Tile,
    conventions: &crate::conventions::TileConventions,
) -> String {
    match row.variations().first().filter(|_| conventions.bob == Bob::ThreeKingdoms) {
        Some(v) => entry_file_name(&format!(r"{location}\{}", v.location())),
        None => entry_file_name(location),
    }
}

/// The tile of a location in the databases, as (database, index): the first database that has it (list a mod's database before the
/// game's).
pub fn find_tile(databases: &[TileDatabase], location: &str) -> Option<(usize, usize)> {
    databases
        .iter()
        .enumerate()
        .find_map(|(d, db)| db.tiles().iter().position(|t| t.location().eq_ignore_ascii_case(location)).map(|i| (d, i)))
}

/// The tile of a location that has a variation, as [`find_tile`] (Three Kingdoms' tiles of one folder are rows of their own, one
/// variation each); else the location's first.
pub fn find_tile_variation(databases: &[TileDatabase], location: &str, variation: &str) -> Option<(usize, usize)> {
    databases
        .iter()
        .enumerate()
        .find_map(|(d, db)| {
            db.tiles()
                .iter()
                .position(|t| {
                    t.location().eq_ignore_ascii_case(location)
                        && t.variations().iter().any(|v| v.location().eq_ignore_ascii_case(variation))
                })
                .map(|i| (d, i))
        })
        .or_else(|| find_tile(databases, location))
}

/// An entry number, as its `%.6f` text reads back.
fn f(v: f32) -> Value {
    Value::Float(crate::xml::values::Num::Fixed6.quantise(f64::from(v)))
}

fn b(v: bool) -> Value {
    Value::Bool(v)
}

fn s(v: &str) -> Value {
    Value::Str(v.to_owned())
}

fn i(v: impl Into<i64>) -> Value {
    Value::Int(v.into())
}

fn node(class: &str, props: Vec<(&str, Value)>) -> Node {
    let mut n = Node::new(class);
    for (k, v) in props {
        n.set(k, v);
    }

    n
}

/// Tile `index` of a database as its entry (`TILES/*.xml`), in the order and shape BOB writes them.
pub fn entry_node(db: &TileDatabase, index: usize) -> Node {
    let t = &db.tiles()[index];
    let mut root = node(
        "TILE",
        vec![
            ("serialise_version", i(*t.serialise_version())),
            ("location", s(t.location())),
            ("tile_set", s(t.tile_set())),
            ("mask", s(t.mask())),
            ("width", i(*t.width())),
            ("height", i(*t.height())),
            ("red", f(*t.red())),
            ("green", f(*t.green())),
            ("blue", f(*t.blue())),
            ("requires_infield_lodding", b(*t.requires_infield_lodding())),
            ("random_rotatable", b(*t.random_rotatable())),
            ("custom_alpha_blend_texture", s(t.custom_alpha_blend_texture())),
            ("scalable", b(*t.scalable())),
            ("encampable", b(*t.encampable())),
            ("custom_blend_tile", s(t.custom_blend_tile())),
        ],
    );

    root.children.push(node(
        "TEXTURE_GROUP",
        vec![("red", s(t.texture_red())), ("green", s(t.texture_green())), ("blue", s(t.texture_blue())), ("alpha", s(t.texture_alpha()))],
    ));

    let mut vars = Node::new("VARIATIONS");
    for v in t.variations() {
        vars.children.push(node(
            "VARIATION",
            vec![
                ("serialise_version", i(*v.serialise_version())),
                ("location", s(v.location())),
                ("min_height", f(*v.min_height())),
                ("scale", f(*v.scale())),
                ("normal_strength", f(*v.normal_strength())),
                ("overlap_border_size", f(*v.overlap_border_size())),
                ("raw_data_tri_density", i(*v.raw_data_tri_density())),
                ("blend_common", s(v.blend_common())),
                ("index_common", s(v.index_common())),
                ("normal_common", s(v.normal_common())),
                ("red", f(*v.red())),
                ("green", f(*v.green())),
                ("blue", f(*v.blue())),
                ("barbarian", b(*v.barbarian())),
            ],
        ));
    }

    // BOB writes an empty VARIATIONS as a pair on two lines.
    if vars.children.is_empty() {
        vars.trivia_mut().layout.push((crate::xml::layout::EMPTY_PAIR, b"\r\n\t".to_vec().into()));
    }

    root.children.push(vars);
    let mut targets = Node::new("TILE_LINK_TARGETS");
    for lt in t.link_targets() {
        targets.children.push(node(
            "TILE_LINK_TARGET",
            vec![("serialise_version", i(*lt.serialise_version())), ("tile_set", s(lt.tile_set())), ("x", i(*lt.x())), ("y", i(*lt.y()))],
        ));
    }

    root.children.push(targets);
    let mut links = Node::new("TILE_LINKS");
    for l in t.links() {
        let mut n = node(
            "TILE_LINK",
            vec![
                ("serialise_version", i(*l.serialise_version())),
                ("link_set", s(l.link_set())),
                ("x", i(*l.x())),
                ("y", i(*l.y())),
                ("base_x", i(*l.base_x())),
                ("base_y", i(*l.base_y())),
                ("is_entry", b(*l.is_entry())),
                ("blend_size", i(*l.blend_size())),
                ("no_offline_blend", b(*l.no_offline_blend())),
                ("test", s(l.test())),
            ],
        );

        n.children.push(Node::new("blend_quad"));
        links.children.push(n);
    }

    root.children.push(links);
    root
}

/// Tile `index` of a database as its entry's XML, as BOB writes it.
pub fn entry_xml(db: &TileDatabase, index: usize) -> Vec<u8> {
    crate::xml::write(&entry_node(db, index), &ted_project::entry_style(), &super::schema::EntrySchema)
}

/// The heights' document: the CHMF's, else (Three Kingdoms) the `.compressed_map`'s, which has the CHMF's `min`, `max` and `spacing`.
fn height_document(binary: &Tile) -> Option<&Document> {
    binary.document("hf_height_map.data").or_else(|| binary.document("hf_height_map.compressed_map"))
}

/// The TEd height map from the binary's heights: the samples of the CHMF's first region inside a border ring of `border` pixels filled from
/// the edge. Returns the raster and the entry's min / scale that make its raw values the samples. The conventions say how the tile's mesh
/// lies over them.
fn height_map(
    binary: &Tile,
    cells: (u32, u32),
    border_cells: u32,
    conventions: &crate::conventions::TileConventions,
    losses: &mut Losses,
) -> Option<(Raster, f32, f32)> {
    let doc = height_document(binary)?;
    let m = binary.map(MapKind::Height, 0)?;
    let Samples::U16(src) = &m.raster.samples else { return None };
    let size = (m.raster.width, m.raster.height);
    // Three Kingdoms': without the samples that fill up the last blocks of the region
    let own = if conventions.bob == Bob::ThreeKingdoms {
        let of_map = |k: &str| doc.root.get(k).and_then(Value::as_int).and_then(|v| u32::try_from(v).ok());
        let of_map = (of_map("width")?, of_map("height")?);
        crate::three_kingdoms::terrain_edit::cropped(src, size, of_map).map(|px| (of_map, px))
    } else {
        None
    };
    let ((w, h), src) = own.as_ref().map_or((size, src), |(size, px)| (*size, px));
    let mut min = doc.root.get("min").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    // The samples run from min to max: the variation's scale is the difference.
    let mut max = doc.root.get("max").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    let missing = doc.root.children.iter().find(|c| c.class == "region").and_then(|r| r.get("missing_blocks")).and_then(Value::as_int);
    let spacing = doc.root.get("spacing").and_then(Value::as_int).unwrap_or(1).max(1) as f64;
    // The game draws the tile's mesh (Rome 2's campaign, capture A: the terrain draw over `mediterranean_mountains/large_short_30_l`
    // has its mesh's 10 502 triangles), so where the height map is not the mesh's ground it is the mesh's heights: a height map missing
    // blocks, or one whose samples under the mesh are off it by more than `MESH_DISAGREES` on average and left at 0 under it in more than
    // `UNSET_UNDER_MESH` of them (that tile's: its blocks there all there but 0, 2 630 of 423 936 samples set, the mesh a 28 m mountain).
    let filled = mesh_filled(binary, src, (w, h), spacing, (min, max), conventions.z_from_far_edge).and_then(|(samples, lo, hi, gap)| {
        match missing {
            Some(n) => losses.note(format!(
                "height map: {n} blocks missing from hf_height_map.data: the heights from mesh.rigid_model_v2, which the game draws"
            )),
            None if gap.mean > MESH_DISAGREES && gap.unset > UNSET_UNDER_MESH => losses.note(format!(
                "height map: hf_height_map.data {:.1} m off mesh.rigid_model_v2 on average under it, {:.0} % of it 0 there: the heights \
                 from the mesh, which the game draws",
                gap.mean,
                gap.unset * 100.0
            )),
            None => return None,
        }
        (min, max) = (lo, hi);
        Some(samples)
    });
    let src: &[u16] = filled.as_deref().unwrap_or(src);
    if doc.root.children.iter().filter(|c| c.class == "region").count() != 1 {
        losses.note("height map: more than one region, only the first is used");
    }

    // Pixels per cell from the samples (cells * ppc + 1 per axis).
    let ppc = (w - 1) / cells.0.max(1);
    if (h - 1) / cells.1.max(1) != ppc || (w - 1) % cells.0.max(1) != 0 {
        losses.note(format!("height map: {w} x {h} samples do not fit {} x {} cells", cells.0, cells.1));
    }

    let border = border_cells * ppc;
    let (ow, oh) = ((cells.0 + 2 * border_cells) * ppc, (cells.1 + 2 * border_cells) * ppc);
    let mut out = vec![0u16; (ow * oh) as usize];
    for y in 0..oh {
        for x in 0..ow {
            let sx = (x as i64 - i64::from(border)).clamp(0, i64::from(w) - 1) as u32;
            let sy = (y as i64 - i64::from(border)).clamp(0, i64::from(h) - 1) as u32;
            out[(y * ow + x) as usize] = src[(sy * w + sx) as usize];
        }
    }

    if border > 0 {
        losses.note(format!("height map: the border ring ({border_cells} cell, {border} px) is not in the binary: filled from the edge"));
    }

    Some((Raster { width: ow, height: oh, channels: 1, samples: Samples::U16(out) }, min, max - min))
}

/// How far (metres, on average over the samples the mesh covers) a height map may be off its tile's mesh before the mesh's heights are
/// taken instead. BOB's mesh is a simplification of the same ground: off by centimetres where both are the tile's.
const MESH_DISAGREES: f32 = 1.0;

/// The share of the samples the mesh covers that a height map may leave at 0 (unset, its minimum) more than `MESH_DISAGREES` under or
/// over the mesh, before the mesh's heights are taken instead: a height map with its ground there is kept. Where a battle tile's mesh has
/// ground it is its height map's (Rome 2's settlements: median 1 mm), but its skirt (the vertices of alpha 0 along its edges, 10 m and more
/// down) and a mesh narrower than its height map (the minor ports: 768 of 1024 m, the rest filled from its edge) put 12 of Rome 2's 206
/// settlement tiles 3.5 to 8.8 m off on average, with at most 0.15 % of their samples at 0. Rome 2's 348 campaign tiles off their meshes
/// on average leave 1.07 % to 54 % of those samples at 0 (their mountains: the height map has no ground there).
const UNSET_UNDER_MESH: f64 = 0.005;

/// How a height map stands against its tile's mesh where the mesh covers it.
struct MeshGap {
    /// Metres off the mesh, on average.
    mean: f32,

    /// The share of the samples at 0 (unset) more than `MESH_DISAGREES` off the mesh.
    unset: f64,
}

/// A height map's samples with the tile's mesh where it covers them (`terrain_heights::mesh_heights`, its z from the far edge when
/// `flip`), in a range that holds both; the samples, min and max, and how far the height map is off the mesh where the mesh covers it. None
/// without a mesh.
fn mesh_filled(
    binary: &Tile,
    src: &[u16],
    (w, h): (u32, u32),
    spacing: f64,
    (min, max): (f32, f32),
    flip: bool,
) -> Option<(Vec<u16>, f32, f32, MeshGap)> {
    let file = binary.files.iter().find(|f| f.path.eq_ignore_ascii_case("mesh.rigid_model_v2"))?;
    let bytes = file.data.bytes().ok()?;
    let model = wce_formats::rigid_model::decode(&bytes[..]).ok()?;
    // The samples' spacing in the mesh's units: the height map's, but half that where the mesh spans half its grid (Rome 2's campaign
    // tiles: `mediterranean_mountains/large_short_30_l`'s 576 x 736 samples at spacing 8, its mesh 2304 x 2944, the game's instance 0.00261
    // world units a mesh unit, 128 a cell: 4 a sample; at 8 the mesh went into a quarter of the tile, its mountain in a corner).
    let reach =
        model.lods().first()?.mesh_blocks().first()?.mesh().vertices().iter().map(|v| f64::from(v.position().x)).fold(0.0, f64::max);
    let grid = f64::from(w.saturating_sub(1).max(1)) * spacing;
    let spacing = if (reach / grid - 0.5).abs() < 0.05 { spacing / 2.0 } else { spacing };
    let mesh = super::terrain_heights::mesh_heights(&model, w, h, spacing, flip)?;
    let metres = |s: u16| min + (max - min) * f32::from(s) / 65535.0;
    // A sample no triangle covers keeps the height map's, but one of a missing block (read as 0, the map's minimum) is none of the
    // tile's ground: the game draws only the mesh, and the plain ground at the LF shows there. Its height over the LF, 0 m (RenderDoc,
    // TDD's Rauros: the 47 samples along the lake tile's west edge the mesh leaves out drew a 36 m trench at the lake's bed; the game's
    // ground there is the LF's, 226.7 m against the LF's 230).
    let heights: Vec<f32> = src.iter().zip(&mesh).map(|(&s, m)| m.unwrap_or_else(|| if s == 0 { 0.0 } else { metres(s) })).collect();
    let (sum, unset, n) = src
        .iter()
        .zip(&mesh)
        .filter_map(|(&s, m)| m.map(|m| (s, (m - metres(s)).abs())))
        .fold((0.0f64, 0usize, 0usize), |(a, u, n), (s, d)| (a + f64::from(d), u + usize::from(s == 0 && d > MESH_DISAGREES), n + 1));
    let gap = MeshGap { mean: (sum / n.max(1) as f64) as f32, unset: unset as f64 / n.max(1) as f64 };
    let (lo, hi) = heights.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let range = (hi - lo).max(1e-6);
    Some((heights.iter().map(|&v| ((v - lo) / range * 65535.0).round().clamp(0.0, 65535.0) as u16).collect(), lo, hi, gap))
}

/// TEd's blend map (`blend_map.tif`: 16 weights per pixel, channel 4 g + v = texture group g, variation v, summing to 65535) from BOB's
/// reduction of it (docs/re/terrain.md): `blend.dds` holds each group's weight (the sum of its four), `index.dds` the group's variation
/// position t = (w1 + 2 w2 + 3 w3) / (w0 + w1 + w2 + w3) / 3, which the shader reads as a blend of variations floor(3 t) and the next.
/// Each group's weight goes back to those two variations by the fraction, so BOB's reduction of the result gives the same two maps (the
/// variations a group mixed beyond two are lost). Both maps are DXT5: the weights carry its error.
fn blend_map(binary: &Tile) -> Option<Raster> {
    let (bl, ix) = (binary.map(MapKind::BlendTexture, 0)?, binary.map(MapKind::IndexTexture, 0)?);
    let (Samples::U8(b), Samples::U8(x)) = (&bl.raster.samples, &ix.raster.samples) else { return None };
    let (w, h) = (bl.raster.width, bl.raster.height);
    if (ix.raster.width, ix.raster.height) != (w, h) || bl.raster.channels != 4 || ix.raster.channels != 4 {
        return None;
    }

    let mut out = vec![0u16; (w * h) as usize * 16];
    for p in 0..(w * h) as usize {
        let groups: [f64; 4] = std::array::from_fn(|g| f64::from(b[4 * p + g]));
        let total = groups.iter().sum::<f64>();
        // 16 weights in real numbers, then to integers summing to 65535 (largest remainders).
        let mut real = [0.0; 16];
        if total <= 0.0 {
            real[0] = 65535.0;
        } else {
            for (g, gw) in groups.iter().enumerate() {
                let pos = f64::from(x[4 * p + g]) / 255.0 * 3.0;
                let k = (pos.floor() as usize).min(2);
                let f = pos - k as f64;
                let share = gw / total * 65535.0;
                real[4 * g + k] += share * (1.0 - f);
                real[4 * g + k + 1] += share * f;
            }
        }

        let mut ints = real.map(|r| r.floor() as u16);
        let short = 65535 - ints.iter().map(|&v| u32::from(v)).sum::<u32>();
        let mut order = (0..16).collect::<Vec<_>>();
        order.sort_by(|&a, &c| (real[c] - real[c].floor()).total_cmp(&(real[a] - real[a].floor())));
        for &c in order.iter().take(short as usize) {
            ints[c] += 1;
        }

        out[16 * p..16 * p + 16].copy_from_slice(&ints);
    }

    Some(Raster { width: w, height: h, channels: 16, samples: Samples::U16(out) })
}

pub(crate) use wce_tile::ground_types::GROUND_COLOURS;

/// `EMPIREUTILITY::ground_type_from_texture_group` (any other name: grass, with BOB's assert).
pub(crate) fn ground_type_of_group(name: &str) -> u8 {
    match name {
        "forest" => 0,
        "mud" | "settlement_3" | "Settlement_3" => 2,
        "sand" => 3,
        "rock" => 5,
        "urban" | "settlement_2" | "Settlement_2" => 8,
        _ => 1,
    }
}

/// The group BOB's `convert_blend_map` takes a pixel's ground type from: the strongest weight, ties to red, green, blue, alpha.
fn dominant_group(rgba: &[u8]) -> usize {
    (0..4).find(|&k| (0..4).all(|j| rgba[k] >= rgba[j])).unwrap_or(0)
}

/// Names for the four texture groups of an entry made up for the tile (`fallback_database`): per group, the ground type the binary has
/// most where that group is the strongest, as the plainest name of that type (forest, grass, mud, sand, rock, urban).
fn groups_from_ground_types(binary: &Tile) -> Option<[String; 4]> {
    let (bl, gt) = (binary.map(MapKind::BlendTexture, 0)?, binary.map(MapKind::GroundType, 0)?);
    let (Samples::U8(b), Samples::U8(g)) = (&bl.raster.samples, &gt.raster.samples) else { return None };
    let border = bl.raster.width.checked_sub(gt.raster.width)? / 2;
    let mut votes = [[0usize; 13]; 4];
    for y in 0..gt.raster.height {
        for x in 0..gt.raster.width {
            let p = ((y + border) * bl.raster.width + x + border) as usize;
            let v = g[(y * gt.raster.width + x) as usize] as usize;
            if v < 13 {
                votes[dominant_group(&b[4 * p..4 * p + 4])][v] += 1;
            }
        }
    }

    Some(std::array::from_fn(|k| {
        let names = [(0, "forest"), (1, "grass"), (2, "mud"), (3, "sand"), (5, "rock"), (8, "urban")];
        names.iter().max_by_key(|(t, _)| votes[k][*t]).map_or("grass", |(_, n)| n).to_owned()
    }))
}

/// TEd's `ground_type_map.png` (RGBA over the bordered tile) from the binary: BOB's `ground_types.dds` is each pixel's strongest texture
/// group's ground type unless the PNG paints one (docs/re/terrain.md). A pixel is painted wherever the binary's type is not the strongest
/// group's of the decoded `blend.dds`: the painted water, roads ..., and the near ties the DXT5 error turned (so BOB gives the binary's
/// ground types back from the project).
fn ground_type_map(binary: &Tile, groups: [u8; 4], width: u32, height: u32) -> (Raster, usize) {
    let mut px = [0u8, 0, 0, 255].repeat((width * height) as usize);
    let mut painted = 0;
    if let (Some(bl), Some(gt)) = (binary.map(MapKind::BlendTexture, 0), binary.map(MapKind::GroundType, 0))
        && let (Samples::U8(b), Samples::U8(g)) = (&bl.raster.samples, &gt.raster.samples)
        && (bl.raster.width, bl.raster.height) == (width, height)
        && let Some(border) = width.checked_sub(gt.raster.width).map(|d| d / 2)
    {
        for y in 0..gt.raster.height {
            for x in 0..gt.raster.width {
                let p = ((y + border) * width + x + border) as usize;
                let v = g[(y * gt.raster.width + x) as usize];
                let w = &b[4 * p..4 * p + 4];
                let paint = (v as usize) < GROUND_COLOURS.len() && v != groups[dominant_group(w)];
                if paint {
                    px[4 * p..4 * p + 3].copy_from_slice(&GROUND_COLOURS[v as usize]);
                    painted += 1;
                }
            }
        }
    }

    (Raster { width, height, channels: 4, samples: Samples::U8(px) }, painted)
}

// ---- the scene

fn flags(names: &[&str]) -> Value {
    Value::Flags(names.iter().map(|n| Sym::new(n)).collect())
}

/// A number as TEd's files hold it (float32 written `%.6f`).
fn r32(v: f64) -> f64 {
    crate::xml::values::Num::Ted.quantise(v)
}

/// The base properties of a TEd instance in v16's order for most classes (flags first, orientation last are TEd's; the middle is the
/// class's own).
fn instance(class: &str, name: &str, position: [f64; 3], euler: [f64; 3], own: Vec<(&str, Value)>) -> Node {
    let mut n = node(class, vec![("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE"]))]);
    for (k, v) in own {
        n.set(k, v);
    }

    n.set("lf_offset", Value::Float(0.0));
    n.set("position", Value::Vec3(position.map(r32)));
    n.set("name", s(name));
    n.set("surface_mode", s("MSM_FREEFORM"));
    n.set("orientation", Value::Euler(euler.map(r32)));
    n
}

/// A building, prop or tree a Three Kingdoms BMD shows: its key, its transform in the tile's BMD frame, and (props) whether it is a decal.
struct TkObject {
    /// Where it is in the tile's own BMD (`wce_bmd_ref`, three_kingdoms::objects): `B<n>` the n-th BUILDING, `P<l>:<i>` prop i of
    /// PROP_LIST l (depth first, before the variant's filter), `<instance>:<n>` object n, of an inlined prefab.
    reference: String,
    building: bool,
    key: String,
    matrix: crate::bmd3k::Matrix,
    decal: bool,
    /// Whether the game stands it on the ground (`three_kingdoms::objects::on_ground`).
    on_ground: bool,
    /// A tree of an inlined prefab's vegetation (`prefabs/<name>.bmd.0.veg`): `key` is [`tree_key`]'s, `matrix` scales by the tree's scale.
    tree: bool,
    /// The one of [`TkObjects::prefabs`] it is from.
    prefab: Option<usize>,
}

/// A prefab instance whose objects are inlined, those of the prefabs in it too.
struct TkPrefab {
    /// `I<k>`: the k-th PREFAB_INSTANCE of the tile's own BMD; `S<k>`: what fills its k-th BUILDING_SLOT.
    reference: String,
    name: String,
    matrix: crate::bmd3k::Matrix,
    on_ground: bool,
}

/// Where a BMD's nodes stand from: the tile's origin, or a prefab instance's place and whether the game stands it on the ground.
#[derive(Clone, Copy)]
struct TkBase<'a> {
    at: &'a crate::bmd3k::Matrix,
    on_ground: bool,
}

impl TkBase<'_> {
    const ORIGIN: Self = Self { at: &crate::bmd3k::IDENTITY, on_ground: false };
}

/// Not a tag: a settlement with its walls (as when the variant names neither).
pub const TK_WALLED: &str = "walled";

/// Not a tag: a settlement folder's objects without its wall pieces ([`tk_is_wall`]). The game's unfortified battles stand on a folder
/// that has none (`small`); this leaves them out of a walled one.
pub const TK_UNFORTIFIED: &str = "unfortified";

/// A wall piece, by its name: the cities' wall prefabs (`3k_main_han_city_wall_straight_01`, `_gate_01`, `_bastion_01`, `_tower_01`) and
/// the wall buildings (`3k_citywall_*`).
fn tk_is_wall(key: &str) -> bool {
    let name = key.rsplit('/').next().unwrap_or(key);
    name.contains("_city_wall_") || name.starts_with("3k_citywall")
}

/// What Three Kingdoms BMDs show in a variant ([`tk_shows`]), as it is found.
struct TkObjects<'a> {
    /// The game's files, for the prefabs (`prefabs/<key>.bmd`).
    read: Option<FileReader<'a>>,
    variant: &'a [String],
    /// The height of the tile's ground at a place (x, z) of its BMD, none for a prefab on its own.
    ground: Option<&'a dyn Fn(f32, f32) -> f32>,
    objects: Vec<TkObject>,
    prefabs: Vec<TkPrefab>,
    /// The file of each prefab instance that could not be inlined.
    missed: Vec<String>,
    /// The first building met, the tile's or a prefab's: the template of one the compile adds.
    template: Option<rpfm_lib::files::bmd::table::BmdNode>,
}

impl<'a> TkObjects<'a> {
    fn new(read: Option<FileReader<'a>>, variant: &'a [String], ground: Option<&'a dyn Fn(f32, f32) -> f32>) -> Self {
        Self { read, variant, ground, objects: vec![], prefabs: vec![], missed: vec![], template: None }
    }

    /// Where a node under `base` stands, and whether that is on the ground: its own height (0) does not say so. With the base on the
    /// ground, what is at its origin is on it as well.
    fn place(&self, base: TkBase<'_>, n: &rpfm_lib::files::bmd::table::BmdNode) -> Option<(crate::bmd3k::Matrix, bool)> {
        let at = crate::bmd3k::mul(base.at, &crate::bmd3k::transform_matrix(n.child("transform")?));
        if crate::three_kingdoms::objects::on_ground(n) {
            return Some((self.grounded(at), true));
        }

        let origin = at.iter().zip(base.at).take(3).all(|(a, b)| (a[3] - b[3]).abs() < 1e-3);
        Some((at, base.on_ground && origin))
    }

    /// A place put on the tile's ground.
    fn grounded(&self, mut at: crate::bmd3k::Matrix) -> crate::bmd3k::Matrix {
        if let Some(ground) = self.ground {
            at[1][3] = ground(at[0][3], at[2][3]);
        }

        at
    }

    /// An object more: one of a prefab instance goes by the instance's reference and its number among all of them.
    fn push(&mut self, mut o: TkObject) {
        if let Some(p) = o.prefab {
            o.reference = format!("{}:{}", self.prefabs[p].reference, self.objects.len());
        }

        self.objects.push(o);
    }

    /// The buildings and props of a BMD tree under `base` that show in the variant, and its prefab instances' (nested up to 8 deep);
    /// `prefab`: the instance the tree is inlined for.
    fn add(&mut self, tree: &rpfm_lib::files::bmd::table::BmdNode, base: TkBase<'_>, depth: usize, prefab: Option<usize>) {
        let table = tk_tag_table(tree);
        let variant = self.variant;
        let unfortified = variant.iter().any(|v| v == TK_UNFORTIFIED);
        let mut found = vec![];
        tree.descendants("BUILDING", &mut found);
        for (n, bn) in found.into_iter().enumerate().filter(|(_, n)| tk_shows(n, &table, variant)) {
            let key = bn.attribute("building_key").and_then(|v| v.as_str());
            let (Some(key), Some((matrix, on_ground))) = (key, self.place(base, bn)) else { continue };
            if unfortified && tk_is_wall(key) {
                continue;
            }

            if self.template.is_none() {
                self.template = Some(bn.clone());
            }

            let (reference, key) = (format!("B{n}"), key.to_owned());
            self.push(TkObject { reference, building: true, key, matrix, decal: false, on_ground, tree: false, prefab });
        }

        let mut lists = vec![];
        tree.descendants("PROP_LIST", &mut lists);
        for (l, list) in lists.into_iter().enumerate() {
            let keys: Vec<String> = list
                .child("KEYS")
                .map(|k| k.children().iter().map(|c| c.text().as_ref().and_then(|v| v.as_str()).unwrap_or_default().to_owned()).collect())
                .unwrap_or_default();
            for (i, prop) in list.child("PROPS").map(|p| p.children().as_slice()).unwrap_or_default().iter().enumerate() {
                if !tk_shows(prop, &table, variant) {
                    continue;
                }

                let index = prop.attribute("key_index").and_then(|v| v.as_u64()).unwrap_or(u64::MAX) as usize;
                let (Some(key), Some((matrix, on_ground))) = (keys.get(index), self.place(base, prop)) else { continue };
                let decal = matches!(prop.attribute("decal"), Some(rpfm_lib::files::bmd::table::BmdValue::Bool(true)));
                let (reference, key) = (format!("P{l}:{i}"), key.clone());
                self.push(TkObject { reference, building: false, key, matrix, decal, on_ground, tree: false, prefab });
            }
        }

        let mut instances = vec![];
        tree.descendants("PREFAB_INSTANCE", &mut instances);
        for (k, p) in instances.into_iter().enumerate().filter(|(_, p)| tk_shows(p, &table, variant)) {
            let (Some(key), Some(at)) = (p.attribute("key").and_then(|v| v.as_str()), self.place(base, p)) else { continue };
            let key = key.replace('\\', "/").to_lowercase();
            if unfortified && tk_is_wall(&key) {
                continue;
            }

            let file = if key.ends_with(".bmd") { key } else { format!("prefabs/{key}.bmd") };
            self.inline(file, at, depth, prefab, format!("I{k}"));
        }
    }

    /// The objects of the prefab `file` placed at `at`, its trees too: more of the instance `prefab`, else a new instance's, `reference`.
    fn inline(
        &mut self,
        file: String,
        (at, on_ground): (crate::bmd3k::Matrix, bool),
        depth: usize,
        prefab: Option<usize>,
        reference: String,
    ) {
        let inner = self.read.filter(|_| depth < 8).and_then(|r| r(&file)).and_then(|b| crate::bmd3k::bmd_tree(&b));
        let Some(inner) = inner else {
            self.missed.push(file);
            return;
        };

        // An instance of the tile has a group, which stands on the ground; what is in it does with it. One in a prefab has none.
        let grouped = prefab.is_none() && self.ground.is_some();
        let prefab = prefab.unwrap_or_else(|| {
            let name = file.trim_start_matches("prefabs/").trim_end_matches(".bmd").to_owned();
            self.prefabs.push(TkPrefab { reference, name, matrix: at, on_ground });
            self.prefabs.len() - 1
        });
        self.add(&inner, TkBase { at: &at, on_ground: on_ground && !grouped }, depth + 1, Some(prefab));
        if let Some(veg) = self.read.and_then(|r| r(&format!("{file}.0.veg"))) {
            self.add_trees(&veg, &at, prefab);
        }
    }

    /// The objects of a tree's building slots (`BUILDING_SLOT`: `group_name`, a 4 x 4 `transform`; the settlement's district files) that
    /// show in the variant: the prefab `slot_prefab` gives the group, at the slot. The game places these at run time from the settlement's
    /// buildings (the palace of a city tile); the decompile shows one level's, read-only: no file's node answers to their references.
    fn add_slots(&mut self, tree: &rpfm_lib::files::bmd::table::BmdNode, slot_prefab: SlotPrefabOf<'_>) {
        let table = tk_tag_table(tree);
        let mut slots = vec![];
        tree.descendants("BUILDING_SLOT", &mut slots);
        for (k, slot) in slots.into_iter().enumerate().filter(|(_, n)| tk_shows(n, &table, self.variant)) {
            let group = slot.attribute("group_name").and_then(|v| v.as_str());
            let (Some(group), Some(at)) = (group, self.place(TkBase::ORIGIN, slot)) else { continue };
            if let Some(prefab) = slot_prefab(group, self.variant) {
                self.inline(format!("prefabs/{}.bmd", prefab.to_lowercase()), at, 0, None, format!("S{k}"));
            }
        }
    }

    /// The trees of a prefab's vegetation file (`prefabs/<name>.bmd.0.veg`, a FASTBIN tree list in the prefab's own frame, as its
    /// buildings' transforms: han_a's `gen_streets_tree01` holds nothing else, `wa_villa_s_06`'s ginkgo stands by its planter) placed by
    /// the prefab instance's matrix `at`, unturned (the game turns a list's trees by a random yaw, `tree_nodes` leaves them unturned too).
    fn add_trees(&mut self, veg: &[u8], at: &crate::bmd3k::Matrix, prefab: usize) {
        use rpfm_lib::files::fastbin_lists::TreeListFile;
        let Ok(file) = TreeListFile::decode(&mut Cursor::new(veg), &None) else { return };
        for t in file.tree_list().tree_list() {
            let key = tree_key(t.key());
            for v in t.value() {
                let sc = *v.scale();
                let mut local = crate::bmd3k::IDENTITY;
                for (c, row) in local.iter_mut().take(3).enumerate() {
                    row[c] = sc;
                }
                local[0][3] = *v.x();
                local[1][3] = *v.y();
                local[2][3] = *v.z();
                let matrix = self.grounded(crate::bmd3k::mul(at, &local));
                let (reference, key) = (String::new(), key.clone());
                let prefab = Some(prefab);
                self.push(TkObject { reference, building: false, key, matrix, decal: false, on_ground: true, tree: true, prefab });
            }
        }
    }

    /// The objects as nodes of the scene (`frame`), those of a prefab instance in an instance group at its place that has the prefab's
    /// name: it moves and goes as one, which is what the export writes. `trees`: the prefabs' trees too. `tie` gives a node its reference.
    fn nodes(&self, frame: &crate::three_kingdoms::objects::Frame, trees: bool, tie: &dyn Fn(&mut Node, &str)) -> Vec<Node> {
        use wce_foundation::math::Double3;
        use wce_tile::world_transform::{euler_from_matrix, euler_matrix};
        let mut groups: Vec<_> = self
            .prefabs
            .iter()
            .map(|p| {
                let (position, euler, _) = frame.place(&p.matrix);
                // the numbers its node has
                let (position, euler) = (position.map(r32), euler.map(r32));
                let mut g = instance("UserInstanceGroup", &p.name, position, euler, vec![]);
                // what fills a slot is only shown
                if p.reference.starts_with('I') {
                    g.set("flags", tk_draggable());
                }

                if p.on_ground {
                    g.set(wce_tile::project_files::ON_GROUND_ATTR, s("true"));
                }

                tie(&mut g, &p.reference);
                (g, Double3::from(position), euler_matrix(euler.into()).transpose())
            })
            .collect();
        let mut out = vec![];
        for o in self.objects.iter().filter(|o| trees || !o.tree) {
            let (position, euler, scale) = frame.place(&o.matrix);
            let Some((group, from, back)) = o.prefab.map(|p| &mut groups[p]) else {
                let mut n = tk_instance_node(o, position, euler, scale);
                n.set("flags", tk_draggable());
                tie(&mut n, &o.reference);
                out.push(n);
                continue;
            };
            let turned = if o.tree { Default::default() } else { euler_matrix(euler.into()) };
            let within = (*back * (Double3::from(position) - *from), euler_from_matrix(&(*back * turned)));
            let mut n = tk_instance_node(o, within.0.into(), within.1.into(), scale);
            // a prefab's tree is its prefab's file's
            if !o.tree {
                tie(&mut n, &o.reference);
            }

            group.wrapped_mut("children").push(n);
        }

        out.extend(groups.into_iter().map(|(g, ..)| g).filter(|g| !g.children.is_empty()));
        out
    }
}

/// The flags of what the mouse moves in the editor: what the export writes.
fn tk_draggable() -> Value {
    flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"])
}

/// The tag values the objects of a tile's `file` ([`layer_of`]) have whatever the battle's variant is, by its `LAYER_INSTANCE` in `main`,
/// the tile's `bmd_data.bin`; none for a layer without (the game's `override_tags`), as a settlement's districts.
fn tk_own_tags(main: &rpfm_lib::files::bmd::table::BmdNode, file: &str) -> Vec<String> {
    use rpfm_lib::files::bmd::table::BmdValue;
    let mut layers = vec![];
    main.descendants("LAYER_INSTANCE", &mut layers);
    let layer = layers.into_iter().find(|l| {
        let path = l.attribute("path").and_then(BmdValue::as_str).unwrap_or_default();
        path.rsplit(['/', '\\']).next().is_some_and(|name| name.eq_ignore_ascii_case(file))
    });
    let own = layer.filter(|l| matches!(l.attribute("unknown_bool"), Some(BmdValue::Bool(true)))).and_then(|l| l.child("meta_tags"));
    let flags = own.and_then(|t| t.attribute("flags")).and_then(BmdValue::as_u64).unwrap_or(0);
    let table = tk_tag_table(main);
    table.into_iter().take(64).enumerate().filter(|(b, _)| flags >> b & 1 == 1).map(|(_, (_, value))| value).collect()
}

/// The first few of `names` for a note, each once.
fn some_names(mut names: Vec<String>) -> String {
    const SHOWN: usize = 8;
    names.sort();
    names.dedup();
    let more = names.len().saturating_sub(SHOWN);
    names.truncate(SHOWN);
    names.join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

/// A 3K object as TEd's instance: a building with default building settings, a prop as a mesh or a projected decal, a prefab's tree as a
/// vegetation instance. What the game stands on the ground is on the landscape, the rest at its own height.
fn tk_instance_node(o: &TkObject, pos: [f64; 3], euler: [f64; 3], scale: [f64; 3]) -> Node {
    let mut n = if o.tree {
        instance("VEGETATION_INSTANCE", "tree", pos, euler, vec![("key", s(&o.key)), ("scale", Value::Float(r32(scale[0])))])
    } else if o.building {
        let mut own = vec![
            ("opacity", Value::Float(1.0)),
            ("building_tech_level", s("TL_TECH_LEVEL1")),
            ("bounds_colour", Value::Colour([1.0, 0.0, 0.0, 1.0])),
            ("indestructible", b(false)),
            ("glow_amount", Value::Float(1.0)),
            ("key", s(&o.key)),
            ("dirt_level", Value::Float(1.0)),
            ("destruction_level", i(0)),
            ("toggleable", b(false)),
            ("burn", b(false)),
            ("burn_amount", Value::Float(1.0)),
        ];
        // 3K scales buildings (59 % of 1 792 in the extracted tiles are not 1: crates at 2.4); TEd's buildings have none, the editor's
        // own project keeps it (dropped only for TEd)
        if scale.iter().any(|s| (s - 1.0).abs() > 1e-4) {
            own.push(("scale", Value::Vec3(scale.map(r32))));
        }

        instance("BUILDING_INSTANCE", &o.key, pos, euler, own)
    } else {
        let scale = Value::Vec3(scale.map(r32));
        if o.decal {
            instance("ProjectedDecalInstance", "Projected Decal", pos, euler, vec![("scale", scale), ("key", s(&o.key))])
        } else {
            instance("SIMPLE_MESH_INSTANCE", "Object", pos, euler, vec![("scale", scale), ("key", s(&o.key))])
        }
    };
    if o.on_ground {
        n.set("surface_mode", s("MSM_LANDSCAPE"));
    }

    n
}

/// A Three Kingdoms prefab (`prefabs/<key>.bmd`, BMD 35) as TEd's prefab group (`UserInstanceGroup` named `key`, the Prefab tool's
/// form, docs/formats/three_kingdoms_tiles.md): its buildings and props in `variant` (none: [`TK_DEFAULT_VARIANT`]), the prefabs it
/// places inlined through `read`, in its own frame. Returns the group and how many prefab instances in it could not be inlined.
///
/// # Errors
///
/// The bytes are not a BMD 35.
pub fn three_kingdoms_prefab_group(
    bytes: &[u8],
    key: &str,
    read: Option<FileReader<'_>>,
    variant: Option<&[String]>,
) -> Result<(Node, usize), String> {
    let tree = crate::bmd3k::bmd_tree(bytes).ok_or_else(|| format!("{key}: not a version 35 BMD"))?;
    let variant: Vec<String> = match variant {
        Some(v) => v.to_vec(),
        None => TK_DEFAULT_VARIANT.iter().map(|s| (*s).to_owned()).collect(),
    };
    let mut found = TkObjects::new(read, &variant, None);
    found.add(&tree, TkBase::ORIGIN, 0, None);
    let mut g = node(
        "UserInstanceGroup",
        vec![
            ("flags", flags(&["OIF_VISIBLE"])),
            ("position", Value::Vec3([0.0; 3])),
            ("name", s(key)),
            ("orientation", Value::Euler([0.0; 3])),
        ],
    );
    // Not the trees of the prefabs it places (`TkObjects::add_trees`): only their own files hold them.
    for o in found.objects.iter().filter(|o| !o.tree) {
        let (pos, euler, scale) = crate::three_kingdoms::objects::Frame::PREFAB.place(&o.matrix);
        g.wrapped_mut("children").push(tk_instance_node(o, pos, euler, scale));
    }

    Ok((g, found.missed.len()))
}

/// The layer, and the first building met (the tile's or a prefab's: the template of a building the compile adds).
type TkLayer = (Node, Option<rpfm_lib::files::bmd::table::BmdNode>);

/// The buildings and props of a Three Kingdoms tile's `bmd_data.bin` (version 35, read as a tree by rpfm_lib) as
/// a layer of TEd instances, none when the tile has no such BMD; its prefab instances as groups of their objects when the context can read
/// the game's files. A 3K position (x, y, z) is (x / 2, y, z / 2) metres of the height map (`bmd3k_frame_check`), and so it is in the
/// scene: 3K's z is not turned round as Attila's lists' is ([`Frame`]). A prefab's BMD is in the same units as the tile's. `ground` is the
/// tile's: what the game stands on it has no height of its own.
fn three_kingdoms_objects(
    binary: &Tile,
    fr: Frame,
    ground: &Ground,
    ctx: &Context,
    losses: &mut Losses,
) -> Result<Option<TkLayer>, String> {
    let read = ctx.read;
    let variant: Vec<String> = match ctx.variant {
        Some(v) => v.to_vec(),
        None => TK_DEFAULT_VARIANT.iter().map(|s| (*s).to_owned()).collect(),
    };
    let Some(doc) = binary.document("bmd_data.bin").filter(|d| d.root.child("tree").is_some()) else { return Ok(None) };
    let one = Tile { documents: vec![doc.clone()], source_format: Some(super::tile_binary::ID), ..Default::default() };
    let (files, _) = super::TileBinary.write(&one).map_err(|e| e.to_string())?;
    let bytes = files.folder.get("bmd_data.bin").map(|b| b.bytes()).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
    let Some(tree) = crate::bmd3k::bmd_tree(&bytes) else {
        losses.note("bmd_data.bin: the version 35 tree did not read back: no objects");
        return Ok(None);
    };

    let frame = crate::three_kingdoms::objects::Frame::new(fr.xz);
    let ground = |x: f32, z: f32| frame.ground(ground, x, z);
    let mut found = TkObjects::new(read, &variant, Some(&ground));
    found.add(&tree, TkBase::ORIGIN, 0, None);
    // A prefab's trees are not in this layer: it is exported, and its vegetation instances would go into the tile's tree list besides the
    // prefab's own file (the districts layer, not exported, shows them).
    let prefab_trees = found.objects.iter().filter(|o| o.tree).count();
    let buildings = found.objects.iter().filter(|o| o.building).count();
    let props = found.objects.len() - prefab_trees - buildings;
    let mut l = layer("Decompiled objects", "LayerExportType_Normal");
    *l.wrapped_mut("children") = found.nodes(&frame, false, &|n, r| n.set(crate::three_kingdoms::objects::REF_ATTR, s(r)));

    let missed = std::mem::take(&mut found.missed);
    let missed = if missed.is_empty() {
        String::new()
    } else {
        format!("; {} prefab instances not inlined (no game files, or their BMD did not read): {}", missed.len(), some_names(missed))
    };
    losses.note(format!(
        "bmd_data.bin (Three Kingdoms): {buildings} buildings and {props} props decompiled (a prefab instance's in a group; the variant {}) with default building settings{missed}; {prefab_trees} trees of its prefabs not shown",
        variant.join(", ")
    ));

    // The tile's other object files in layers that are not exported (TEd's export leaves them out): a settlement's districts
    // (`bmd_data.settlement_district_*.bin`: its houses, by region and district) in one, a file with tags of its own
    // (`bmd_data.override.<name>.bin`: a resource tile's temple, the town of a gate battle) in one each. Each object is tied to its file's
    // node (`DISTRICT_REF_ATTR`): moved and removed objects are written back into that file by the compile
    // (`three_kingdoms::objects::write_scene`).
    let mut districts = layer("Settlement districts", "LayerExportType_Off");
    let mut own_layers = vec![];
    let (mut files_read, mut shown) = (0, 0);
    let (mut in_slots, mut slots_missed) = (0, vec![]);
    let others = binary.documents.iter().filter(|d| d.root.child("tree").is_some());
    for (d, name) in others.filter_map(|d| Some((d, crate::three_kingdoms::objects::layer_of(&d.name)?))) {
        let own = tk_own_tags(&tree, &d.name);
        let one = Tile { documents: vec![d.clone()], source_format: Some(super::tile_binary::ID), ..Default::default() };
        let Ok((written, _)) = super::TileBinary.write(&one) else { continue };
        let Some(bytes) = written.folder.get(&d.name).and_then(|b| b.bytes().ok().map(|b| b.to_vec())) else { continue };
        let Some(tree) = crate::bmd3k::bmd_tree(&bytes) else { continue };
        let variant = crate::bmd3k::with_own(&variant, &own, &tk_tag_table(&tree));
        let mut found = TkObjects::new(read, &variant, Some(&ground));
        found.add(&tree, TkBase::ORIGIN, 0, None);
        if let Some(slot_prefab) = ctx.slot_prefab {
            let (placed, missed) = (found.objects.len(), found.missed.len());
            found.add_slots(&tree, slot_prefab);
            slots_missed.extend(found.missed.drain(missed..));
            in_slots += found.objects.len() - placed;
        }

        let nodes = found.nodes(&frame, true, &|n, r| {
            n.set(wce_tile::project_files::DISTRICT_REF_ATTR, s(&format!("{}#{r}", d.name)));
            if n.class == "BUILDING_INSTANCE" && !own.is_empty() {
                n.set(wce_tile::project_files::OWN_TAGS_ATTR, s(&own.join(" ")));
            }
        });
        if let Some(name) = name.strip_prefix("override.") {
            let tags = own.join(", ");
            losses.note(format!(
                "{} (Three Kingdoms): {} objects shown, with the tags {tags} (moved and removed ones are written back into it)",
                d.name,
                found.objects.len()
            ));
            let mut l = layer(name, "LayerExportType_Off");
            *l.wrapped_mut("children") = nodes;
            own_layers.push(l);
        } else {
            files_read += 1;
            shown += found.objects.len();
            districts.wrapped_mut("children").extend(nodes);
        }
    }

    if files_read > 0 {
        losses.note(format!("Three Kingdoms settlement districts: {shown} objects of {files_read} district BMDs shown (moved and removed ones are written back into their files)"));
        if in_slots > 0 {
            losses.note(format!("Three Kingdoms settlement districts: {in_slots} of them are building slots', which are not written back"));
        }

        if !slots_missed.is_empty() {
            let n = slots_missed.len();
            let names = some_names(slots_missed);
            losses.note(format!("Three Kingdoms settlement districts: {n} prefabs of the building slots did not read: {names}"));
        }
        l.wrapped_mut("children").push(districts);
    }

    l.wrapped_mut("children").extend(own_layers);
    Ok(Some((l, found.template)))
}

/// A TEd layer.
fn layer(name: &str, export_type: &str) -> Node {
    node(
        "LayerInstance",
        vec![
            ("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE"])),
            ("export_type", s(export_type)),
            ("lf_offset", Value::Float(0.0)),
            ("position", Value::Vec3([0.0; 3])),
            ("name", s(name)),
            ("surface_mode", s("MSM_FREEFORM")),
            ("orientation", Value::Euler([0.0; 3])),
        ],
    )
}

/// tile.ted of version 16 without layers: modules, the root, a camera looking at the tile from its south edge.
fn project(extent: (f64, f64)) -> Node {
    let mut p = node("project", vec![("version", i(16))]);
    let mut modules = Node::new("modules");
    modules.children.push(node("Vegetation", vec![("generation_seed", i(0))]));
    modules.children.push(node("Grass", vec![("generation_seed", i(0))]));
    p.children.push(modules);
    let mut scene = Node::new("scene");
    scene.children.push(node(
        "SCENE_GRAPH",
        vec![
            ("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE"])),
            ("export_type", s("LayerExportType_Normal")),
            ("lf_offset", Value::Float(0.0)),
            ("position", Value::Vec3([0.0; 3])),
            ("name", s("root")),
            ("surface_mode", s("MSM_FREEFORM")),
            ("orientation", Value::Euler([0.0; 3])),
        ],
    ));
    p.children.push(scene);
    let (cx, cz) = (extent.0, extent.1 * 2.0);
    p.children.push(node(
        "camera",
        vec![
            ("vertical_fov", Value::Float(r32(std::f64::consts::FRAC_PI_3))),
            ("orthographic", b(false)),
            ("orthographic_height", Value::Float(1.0)),
            ("far_distance", Value::Float(12000.0)),
            ("smoothed", b(true)),
            ("target", Value::Vec3([cx, 0.0, cz * 0.5].map(r32))),
            ("ground_height", Value::Float(1.4)),
            ("DOF_blur_size", Value::Float(0.0)),
            ("terrain_collision", b(false)),
            ("head_bob", b(false)),
            ("aspect_ratio", Value::Float(1.687541)),
            ("focal_length", Value::Float(0.0)),
            ("position", Value::Vec3([cx, extent.0.max(extent.1), cz * 1.1].map(r32))),
            ("DOF_focus", s("variance(0,40)")),
            ("movement_mode", s("CM_LOOK")),
            ("roll", Value::Float(0.0)),
            ("near_distance", Value::Float(1.0)),
        ],
    ));
    p
}

/// The scene graph's root of a project made by [`project`].
fn graph(p: &mut Node) -> &mut Node {
    &mut p.child_mut("scene").expect("scene").children[0]
}

/// The euler angles of a quaternion (i, j, k, w), TEd's `Rz(c) * Ry(a) * Rx(-b)` (gimbal lock: c = 0).
pub fn quaternion_euler(q: [f64; 4]) -> [f64; 3] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt().max(1e-30);
    let (x, y, z, w) = (q[0] / n, q[1] / n, q[2] / n, q[3] / n);
    rows_euler([
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ])
}

/// A building of a binary list as TEd's instance, top level of its layer: scene x = 2 x, scene z = 2 (extent z - z), scene y = y (the
/// list keeps x / z in metres, y in scene units; docs/formats/tile_ted.md).
fn building_node(bl: &BattlefieldBuilding, fr: Frame, ctx: &Context, losses: &mut BuildingLosses) -> Node {
    let p = bl.position.map(f64::from);
    let pos = [fr.x(p[0]), p[1], fr.z(p[2])];
    let euler = quaternion_euler(bl.orientation.map(f64::from));
    let mut own = vec![
        ("opacity", Value::Float(1.0)),
        ("building_tech_level", s("TL_TECH_LEVEL1")),
        ("bounds_colour", Value::Colour([1.0, 0.0, 0.0, 1.0])),
        ("indestructible", b(bl.indestructible)),
        ("glow_amount", Value::Float(1.0)),
        ("key", s(&bl.key)),
        ("dirt_level", Value::Float(1.0)),
        ("destruction_level", i(destruction_level(bl, ctx, losses))),
        ("toggleable", b(bl.toggleable.unwrap_or(false))),
        ("burn", b(bl.on_fire)),
        // Rome 2's list has the amount (TEd's default 1: Attila's lists have none).
        ("burn_amount", Value::Float(bl.burn_amount.map_or(1.0, |a| crate::xml::values::Num::Ted.quantise(f64::from(a))))),
    ];

    // TEd keeps the wall flags only on walls (their category); without the category: when they differ from a plain building's.
    // A value a plain building would not have is kept whatever the category says (egyptian_fort_straight_with_solid_squared_bastion of
    // dunes/nile is not a wall in the kit's tables but not breachable in the binary).
    let odd_wall = !bl.ai_breachable || bl.weak_point;
    let (walls, docks) = match ctx.building_category.map(|f| f(&bl.key)) {
        Some(Some(c)) => (c == "fort_wall" || odd_wall, c == "fort_wall" || c == "unbreachable_fort_wall" || !bl.dockable),
        Some(None) | None => {
            let odd = !bl.ai_breachable || !bl.dockable || bl.weak_point;
            (odd, odd)
        }
    };

    if walls {
        own.push(("weak_wall", b(bl.weak_point)));
        own.push(("ai_breachable", b(bl.ai_breachable)));
    }

    if docks {
        own.push(("dockable", b(bl.dockable)));
    }

    if bl.scale != [1.0; 3] {
        losses.scaled += 1;
    }

    if bl.start_disabled {
        losses.start_disabled += 1;
    }

    if bl.position_type.is_some_and(|t| t != 2) {
        losses.position_type += 1;
    }

    instance("BUILDING_INSTANCE", &bl.key, pos, euler, own)
}

/// The buildings of a BMD document (`battlefield_building_list` > `buildings` > `item`), as the building list's.
fn bmd_buildings(bmd: &Node) -> Vec<BattlefieldBuilding> {
    let Some(items) = bmd.child("battlefield_building_list").and_then(|l| l.child("buildings")) else { return vec![] };
    let fl = |n: Option<&Node>, k: &str| n.and_then(|n| n.get(k)).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let bo = |n: Option<&Node>, k: &str| n.and_then(|n| n.get(k)).and_then(Value::as_bool).unwrap_or(false);
    items
        .children
        .iter()
        .map(|it| {
            let (pos, ori, scale, props) = (it.child("position"), it.child("orientation"), it.child("scale"), it.child("properties"));
            BattlefieldBuilding {
                key: it.get("building_key").and_then(Value::as_str).unwrap_or_default().to_owned(),
                position: [fl(pos, "x"), fl(pos, "y"), fl(pos, "z")],
                orientation: [fl(ori, "i"), fl(ori, "j"), fl(ori, "k"), fl(ori, "w")],
                scale: [fl(scale, "x"), fl(scale, "y"), fl(scale, "z")],
                starting_damage: fl(props, "starting_damage_unary"),
                on_fire: bo(props, "on_fire"),
                start_disabled: bo(props, "start_disabled"),
                weak_point: bo(props, "weak_point"),
                ai_breachable: bo(props, "ai_breachable"),
                indestructible: bo(props, "indestructible"),
                dockable: bo(props, "dockable"),
                position_type: Some(match it.get("position_type").and_then(Value::as_str) {
                    Some("BBPT_RELATIVE") => 0,
                    Some("BBPT_ABSOLUTE") => 1,
                    _ => 2,
                }),
                toggleable: Some(bo(props, "toggleable")),
                lite: Some(bo(props, "lite")),
                burn_amount: None,
            }
        })
        .collect()
}

/// The destruction levels of a building from its collision file (`rigidmodels/buildings/<key>/<key>_tech.cs2.parsed`): the most destructs
/// of its pieces (TEd's export divides by the last level: roman_fort_straight, pieces of 3, 2 and 2 destructs, has levels 0 to 2).
pub fn destruction_levels(cs2_parsed: &[u8]) -> Option<u32> {
    let c = Cs2Parsed::decode(&mut Cursor::new(cs2_parsed), &None).ok()?;
    c.pieces().iter().map(|p| p.destructs().len() as u32).max()
}

/// TEd's destruction level of a building of the binary, the inverse of its export (`Ted::BMDExporter::export_`): with
/// `destruct_thresholds`, damage 1 is the last level and a threshold its level (index + 1); without, damage = level / (levels - 1), more
/// than 1 for a level past the model's (eastern_small_domestic_1, 2 levels, has buildings at level 2: damage 2).
fn destruction_level(bl: &BattlefieldBuilding, ctx: &Context, losses: &mut BuildingLosses) -> i64 {
    if bl.starting_damage <= 0.0 {
        return 0;
    }

    let thresholds = ctx.building_thresholds.and_then(|f| f(&bl.key)).unwrap_or_default();
    match ctx.building_levels.and_then(|f| f(&bl.key)) {
        Some(levels) if levels > 1 => match thresholds.iter().position(|&t| t == bl.starting_damage) {
            Some(i) => i as i64 + 1,
            None if !thresholds.is_empty() && bl.starting_damage == 1.0 => i64::from(levels - 1),
            None => (f64::from(bl.starting_damage) * f64::from(levels - 1)).round() as i64,
        },
        _ => {
            losses.unknown_levels += 1;
            1
        }
    }
}

// ---- markers

/// (record, group key) of a markers document: the key is the group's first part (a string: the model, the effect, the light's name; a
/// number: the AI hint type).
fn marker_records(doc: &Node) -> Vec<(&Node, Option<&Value>)> {
    let recs = doc.children.iter().filter(|c| c.class == "record").collect::<Vec<_>>();
    let mut keys = vec![None; recs.len()];
    if let Some(gs) = doc.child("groups") {
        for g in &gs.children {
            let key = g.children.first().and_then(|k| k.get("value"));
            for &i in g.get("indices").and_then(Value::as_ints).unwrap_or_default() {
                if let Some(k) = keys.get_mut(i as usize) {
                    *k = key;
                }
            }
        }
    }

    recs.into_iter().zip(keys).collect()
}

fn num(n: &Node, k: &str) -> f64 {
    n.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// The world rotation of a marker's 3 x 3 (rows `a`, scale removed): the markers keep the rotation transposed and in the frame with z
/// mirrored, R = F a^T F with F = diag(1, 1, -1) (for a turn about y alone that is `a` itself).
fn marker_rotation(a: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let f = [1.0, 1.0, -1.0];
    std::array::from_fn(|i| std::array::from_fn(|j| f[i] * a[j][i] * f[j]))
}

/// The euler angles of a rotation given by its rows.
/// Of the two angle sets, the one with the smaller pitch and roll: TEd's own (a turn about y past 90 degrees is (a, 0, 0), not
/// (pi - a, pi, pi), whose float sines are not 0); a pitch or roll within 1e-9 of 0 is 0.
pub(crate) fn rows_euler(r: [[f64; 3]; 3]) -> [f64; 3] {
    use std::f64::consts::PI;
    // a from atan2, not asin: near a turn of 90 degrees the asin of an f32 element loses most of its digits; gimbal lock by cos a, not
    // by sin a = 1 (an f32 row of a scaled matrix can give exactly 1 at 90.009 degrees).
    let ca = r[2][1].hypot(r[2][2]);
    let a = (-r[2][0]).atan2(ca);
    let locked = ca < 1e-12;
    let (beta, c) = if locked { ((-r[1][2]).atan2(r[1][1]), 0.0) } else { (r[2][1].atan2(r[2][2]), r[1][0].atan2(r[0][0])) };
    let wrap = |v: f64| {
        if v > PI {
            v - 2.0 * PI
        } else if v <= -PI {
            v + 2.0 * PI
        } else {
            v
        }
    };
    let zero = |v: f64| if v.abs() < 1e-9 { 0.0 } else { v };
    let one = [a, -beta, c];
    let other = [wrap(PI - a), wrap(-beta - PI), wrap(c - PI)];
    let cost = |e: &[f64; 3]| e[1].abs() + e[2].abs();
    let e = if !locked && cost(&other) < cost(&one) - 1e-12 { other } else { one };
    // Near the lock (cos a under 0.01) b and c come from elements of the size of cos a: refined against all nine elements (Gauss-Newton
    // on Rz(c) Ry(a) Rx(-b), the order of wce_tile::world_transform::euler_matrix).
    let e = if ca < 1e-2 { refine_euler(r, e) } else { e };
    [e[0], zero(e[1]), zero(e[2])]
}

/// The euler angles `e` refined so that Rz(c) Ry(a) Rx(-b) is closest to the rotation `r` (rows): a few Gauss-Newton steps over the nine
/// elements, numerical derivatives.
fn refine_euler(r: [[f64; 3]; 3], mut e: [f64; 3]) -> [f64; 3] {
    let m = |e: [f64; 3]| -> [f64; 9] {
        let (sa, ca) = e[0].sin_cos();
        let (sb, cb) = (-e[1]).sin_cos();
        let (sc, cc) = e[2].sin_cos();
        // Rz(c) * Ry(a) * Rx(beta), beta = -b.
        [
            cc * ca,
            cc * sa * sb - sc * cb,
            cc * sa * cb + sc * sb,
            sc * ca,
            sc * sa * sb + cc * cb,
            sc * sa * cb - cc * sb,
            -sa,
            ca * sb,
            ca * cb,
        ]
    };
    let target = [r[0][0], r[0][1], r[0][2], r[1][0], r[1][1], r[1][2], r[2][0], r[2][1], r[2][2]];
    for _ in 0..8 {
        let base = m(e);
        let res: [f64; 9] = std::array::from_fn(|k| base[k] - target[k]);
        let h = 1e-7;
        let jac: [[f64; 9]; 3] = std::array::from_fn(|j| {
            let mut d = e;
            d[j] += h;
            let p = m(d);
            std::array::from_fn(|k| (p[k] - base[k]) / h)
        });
        // Solve (J^T J) dx = -J^T res (3 x 3).
        let mut a = [[0.0f64; 4]; 3];
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] = (0..9).map(|k| jac[i][k] * jac[j][k]).sum::<f64>() + if i == j { 1e-12 } else { 0.0 };
            }
            a[i][3] = -(0..9).map(|k| jac[i][k] * res[k]).sum::<f64>();
        }

        for c in 0..3 {
            let piv = (c..3).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs())).unwrap_or(c);
            a.swap(c, piv);
            if a[c][c].abs() < 1e-30 {
                return e;
            }

            for rr in 0..3 {
                if rr != c {
                    let f = a[rr][c] / a[c][c];
                    let pivot = a[c];
                    for (x, p) in a[rr].iter_mut().zip(pivot).skip(c) {
                        *x -= f * p;
                    }
                }
            }
        }

        let dx = [a[0][3] / a[0][0], a[1][3] / a[1][1], a[2][3] / a[2][2]];
        e = [e[0] + dx[0], e[1] + dx[1], e[2] + dx[2]];
        if dx.iter().all(|d| d.abs() < 1e-13) {
            break;
        }
    }

    e
}

/// TEd's seasons flags of a bit mask (bit 0 winter, 1 spring, 2 summer, 3 autumn).
fn seasons(mask: i64) -> Value {
    let names = ["SEASON_BF_WINTER", "SEASON_BF_SPRING", "SEASON_BF_SUMMER", "SEASON_BF_AUTUMN"];
    flags(&names.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, n)| *n).collect::<Vec<_>>())
}

/// A prop record: a projected decal, or a model (SIMPLE_MESH_INSTANCE). The matrix rows hold the rotation ([`marker_rotation`]) times |scale| / 2;
/// the position is (x, y, z) halved and z mirrored: scene (2 x, 2 y, 2 (extent - z)). The decal's scale fields are TEd's scale halved;
/// `signed`: they are signed and the rows' lengths their magnitudes (`TileConventions::signed_decal_fields`), else the fields are
/// magnitudes and the rows carry the sign.
fn prop_node(rec: &Node, key: &str, fr: Frame, signed: bool) -> Node {
    let m = rec.get("transform").and_then(Value::as_floats).unwrap_or(&[0.0; 16]);
    let decal = rec.get("is_decal").and_then(Value::as_int) == Some(1);
    let half = if decal {
        [num(rec, "scale_x"), num(rec, "scale_y"), num(rec, "scale_z")]
    } else {
        std::array::from_fn(|k| (m[4 * k] * m[4 * k] + m[4 * k + 1] * m[4 * k + 1] + m[4 * k + 2] * m[4 * k + 2]).sqrt())
    };

    // A decal's row k is |scale_k| (F R^T F)_k, its signed scale in its fields (TEd's z is usually negative, `++-`; osgiliath has `+++`
    // ones); in a version 5 file the fields are magnitudes and the row the signed scale (dunes/nile's decals). A model's row k is f_k scale_k (F R^T F)_k, f = (1, 1, -1), the scale its rows' lengths, positive unless that makes the
    // rotation a mirror (a negative determinant: then the axis that leaves the model upright is negative). The water planes of
    // dunes/nile: a turn about y and a positive scale, as the kit has them.
    let mut half = half;
    let f = [1.0, 1.0, -1.0];
    let rows_of = |half: &[f64; 3]| -> [[f64; 3]; 3] {
        std::array::from_fn(|k| {
            let n = if decal && signed {
                half[k].abs()
            } else if decal {
                half[k]
            } else {
                f[k] * half[k]
            };
            let n = if n.abs() < 1e-12 { 1e-12 } else { n };
            [m[4 * k] / n, m[4 * k + 1] / n, m[4 * k + 2] / n]
        })
    };
    let det = |a: &[[f64; 3]; 3]| {
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    // A version 5 decal's scale fields are magnitudes: TEd's negative z is in its rows (a mirror with the fields' signs).
    if decal && !signed && det(&rows_of(&half)) < 0.0 {
        half[2] = -half[2];
    }

    if !decal && det(&rows_of(&half)) < 0.0 {
        // A mirror: the axis whose negative scale leaves the model most upright (r11 of the rotation closest to 1).
        let upright = |h: &[f64; 3]| marker_rotation(rows_of(h))[1][1];
        let flip = |k: usize| {
            let mut h = half;
            h[k] = -h[k];
            h
        };
        half = [flip(1), flip(2), flip(0)].into_iter().max_by(|a, b| upright(a).total_cmp(&upright(b))).unwrap_or(half);
    }

    let rows = marker_rotation(rows_of(&half));

    let pos = [fr.x(m[12]), fr.prop_y * m[13], fr.z(m[14])];
    let scale = Value::Vec3([fr.xz * half[0], fr.prop_y * half[1], fr.xz * half[2]].map(r32));
    if decal {
        instance(
            "ProjectedDecalInstance",
            "Projected Decal",
            pos,
            rows_euler(rows),
            vec![
                ("scale", scale),
                ("key", s(key)),
                ("parallax_scale", Value::Float(r32(num(rec, "parallax_scale")))),
                ("tiled", b(num(rec, "tiled") != 0.0)),
            ],
        )
    } else {
        let mut own = vec![("scale", scale), ("key", s(key)), ("seasons", seasons(num(rec, "seasons") as i64))];
        // A version 9 record's visibility, TEd's attributes of the model.
        for v in
            ["visible_inside_snow_zone", "visible_outside_snow_zone", "visible_inside_destruction_zone", "visible_outside_destruction_zone"]
        {
            if let Some(x) = rec.get(v).and_then(Value::as_int) {
                own.push((v, b(x != 0)));
            }
        }

        // The water plane flag is the instance's name (TEd's FUN_00502c60 tests it); the kit's other models are `Object`.
        let name = if num(rec, "unknown_69") != 0.0 { "water_plane" } else { "Object" };
        instance("SIMPLE_MESH_INSTANCE", name, pos, rows_euler(rows), own)
    }
}

/// A particle emitter record as a VFXInstance: the matrix holds the rotation transposed (not mirrored, unlike a prop's: all 42 emitters of
/// western_city_b/small agree), the position is in the buildings' frame (scene (2 x, y, 2 (extent - z))), the scale is TEd's halved.
fn emitter_node(rec: &Node, key: &str, fr: Frame) -> Node {
    let m = rec.get("transform").and_then(Value::as_floats).unwrap_or(&[0.0; 16]);
    // Versions before 9 keep the fields in the bytes after the matrix (docs/formats/tile_compile.md): 6 zeros, autoplay, (7+)
    // use_in_outfield, (8) 2 zeros, the scale, (5+) the seasons; the length tells the version.
    let mut rec = rec.clone();
    if rec.get("autoplay").is_none()
        && let Some(b) = rec.get("unknown_64").and_then(Value::as_bytes).map(<[u8]>::to_vec)
    {
        let (outfield, scale_at, seasons) = match b.len() {
            11 => (None, 7, false),
            15 => (None, 7, true),
            16 => (Some(7), 8, true),
            18 => (Some(7), 10, true),
            _ => (None, usize::MAX, false),
        };
        if scale_at != usize::MAX {
            rec.set("autoplay", i(i64::from(b[6])));
            rec.set("use_in_outfield", i(outfield.map_or(0, |o| i64::from(b[o]))));
            rec.set("scale", Value::Float(f64::from(f32::from_le_bytes(b[scale_at..scale_at + 4].try_into().unwrap()))));
            if seasons {
                rec.set("seasons", i(i64::from(u32::from_le_bytes(b[scale_at + 4..scale_at + 8].try_into().unwrap()))));
            }
        }
    }

    let rec = &rec;
    let rows: [[f64; 3]; 3] = std::array::from_fn(|k| [m[k], m[4 + k], m[8 + k]]);
    instance(
        "VFXInstance",
        "VFX",
        [fr.x(m[12]), m[13], fr.z(m[14])],
        rows_euler(rows),
        vec![
            ("vfx", s(key)),
            ("use_in_outfield", b(num(rec, "use_in_outfield") != 0.0)),
            ("scale", Value::Float(r32(fr.xz * num(rec, "scale")))),
            ("seasons", seasons(rec.get("seasons").and_then(Value::as_int).unwrap_or(15))),
            ("autoplay", b(num(rec, "autoplay") != 0.0)),
        ],
    )
}

/// A point light record (the buildings' frame, no rotation).
fn light_node(rec: &Node, key: &str, fr: Frame) -> Node {
    instance(
        "POINT_LIGHT_INSTANCE",
        key,
        [fr.x(num(rec, "x")), num(rec, "y"), fr.z(num(rec, "z"))],
        [0.0; 3],
        vec![
            ("random_offset", Value::Float(r32(num(rec, "random_offset")))),
            ("animation_type", rec.get("animation_type").cloned().unwrap_or_else(|| s("LAT_NONE"))),
            ("radius", Value::Float(r32(num(rec, "radius")))),
            ("falloff_type", rec.get("falloff_type").cloned().unwrap_or_else(|| s("WPLFT_SMOOTH"))),
            ("colour_min", Value::Float(r32(num(rec, "colour_min")))),
            ("colour_scale", Value::Float(r32(num(rec, "colour_scale")))),
            ("colour", Value::Colour([num(rec, "red"), num(rec, "green"), num(rec, "blue"), 1.0].map(r32))),
            ("animation_speed_scale", Value::Vec2([num(rec, "animation_speed_x"), num(rec, "animation_speed_y")].map(r32))),
        ],
    )
}

/// A BMD transform (`m00` .. `m33`) as 16 numbers, row-major.
fn bmd_matrix(n: Option<&Node>) -> Value {
    Value::Floats((0..16).map(|i| n.map_or(0.0, |n| num(n, &format!("m{}{}", i / 4, i % 4)))).collect())
}

/// A BMD prop (`prop_list` > `markers` > `item`) as a prop marker record and its key (prop_type 1: a decal).
fn bmd_prop_record(item: &Node) -> (Node, String) {
    let mut r = Node::new("record");
    r.set("transform", bmd_matrix(item.child("transform")));
    r.set("is_decal", i(i64::from(item.get("prop_type").and_then(Value::as_int) == Some(1))));
    let sc = item.child("decal_scale");
    for (k, a) in [("scale_x", "x"), ("scale_y", "y"), ("scale_z", "z")] {
        r.set(k, Value::Float(sc.map_or(0.0, |n| num(n, a))));
    }

    // `allow_in_outfield` is the markers' water-plane flag (`unknown_69`: TEd's flags word, bit 3).
    r.set("unknown_69", i(i64::from(item.get("allow_in_outfield").and_then(Value::as_bool).unwrap_or(false))));
    r.set("parallax_scale", Value::Float(num(item, "decal_parallax")));
    r.set("tiled", i(item.get("decal_tiled").and_then(Value::as_int).unwrap_or(0)));
    r.set("seasons", i(15));
    (r, item.get("key").and_then(Value::as_str).unwrap_or_default().to_owned())
}

/// A BMD particle emitter (`particle_emitter_list` > `markers` > `item`) as an emitter marker record and its key.
fn bmd_emitter_record(item: &Node) -> (Node, String) {
    let mut r = Node::new("record");
    r.set("transform", bmd_matrix(item.child("transform")));
    r.set("scale", Value::Float(num(item, "scale")));
    r.set("autoplay", i(i64::from(item.get("autoplay").and_then(Value::as_bool).unwrap_or(true))));
    r.set("use_in_outfield", i(i64::from(item.get("use_in_outfield").and_then(Value::as_bool).unwrap_or(false))));
    r.set("seasons", i(15));
    (r, item.get("key").and_then(Value::as_str).unwrap_or_default().to_owned())
}

/// TEd's vegetation key of a tree model path (`BattleTerrain/vegetation/trees\olive\olive_d.rigid_model_v2` -> `olive.olive_d`).
pub fn tree_key(model: &str) -> String {
    let parts = model.split(['/', '\\']).collect::<Vec<_>>();
    let variant = parts.last().copied().unwrap_or_default();
    let variant = variant.split('.').next().unwrap_or(variant);
    let species = parts.len().checked_sub(2).map_or("", |i| parts[i]);
    format!("{}.{}", species.to_lowercase(), variant.to_lowercase())
}

/// Whether a list position (metres) is on BOB's generator grid at a density: the centre of a cell of 128 / density metres, as every
/// generated object is (`x density / 128 - 0.5` whole, and the same for z, which counts from the far edge of a whole number of cells).
pub use wce_tile::vegetation::static_cover::on_generator_grid;

/// The static trees of a FASTBIN tree list document as TEd's VEGETATION_INSTANCEs (the list's frame: x, z metres with z from the far
/// edge, Three Kingdoms' the scene's own; y in scene units; scale as the list's), and how many generated objects were left out: those
/// on the generator's grid at `density` (BOB makes them from the seeds; an outfield_tents list's yurts, a climate's generated trees).
fn tree_nodes(doc: &Node, fr: Frame, density: u32) -> ListTrees {
    let mut out = ListTrees::default();
    let to_m = list_xz_to_metres(doc.get("three_kingdoms").and_then(Value::as_bool).unwrap_or(false), fr.xz);
    for t in doc.children.iter().filter(|c| c.class == "type") {
        let key = tree_key(t.get("key").and_then(Value::as_str).unwrap_or_default());
        let (pos, scale) = (
            t.get("position").and_then(Value::as_floats).unwrap_or_default(),
            t.get("scale").and_then(Value::as_floats).unwrap_or_default(),
        );
        let flags = t.get("flags").and_then(Value::as_ints).unwrap_or_default();
        for (i, p) in pos.as_chunks::<3>().0.iter().enumerate() {
            let p = [p[0] * to_m, p[1], p[2] * to_m];
            if on_generator_grid(p[0], p[2], density) {
                out.generated.push((p[0], p[2]));
                continue;
            }

            out.statics.push((p[0], p[2]));
            let own = vec![("key", s(&key)), ("scale", Value::Float(r32(scale.get(i).copied().unwrap_or(1.0))))];
            let mut n = instance("VEGETATION_INSTANCE", "tree", [fr.x(p[0]), p[1], fr.z(p[2])], [0.0; 3], own);
            // The list's flag is BOB's `surface_mode == MSM_FREEFORM`.
            if flags.get(i).is_none_or(|f| f & 1 == 0) {
                n.set("surface_mode", s("MSM_LANDSCAPE"));
            }

            out.nodes.push(n);
        }
    }

    out
}

/// A tree list's static trees as TEd instances and where they stand, and where its generated objects stand (metres: x, z from the far
/// edge, or from the near one as the list has it: [`Frame`]).
#[derive(Default)]
struct ListTrees {
    nodes: Vec<Node>,
    statics: Vec<(f64, f64)>,
    generated: Vec<(f64, f64)>,
}

/// [`tree_nodes`] of an older list (`default.tree_list`, Rome 2's: types named by their model with the index of their first record;
/// half-float positions, the scale byte): its trees off the generator's grid, put on the terrain (the list has no known freeform flag).
fn old_tree_nodes(doc: &Node, fr: Frame, density: u32) -> ListTrees {
    let mut out = ListTrees::default();
    let Some(recs) = doc.child("records") else { return out };
    let pos = recs.get("position").and_then(Value::as_floats).unwrap_or_default();
    let scale = recs.get("scale").and_then(Value::as_bytes).unwrap_or_default();
    let n = pos.len() / 3;
    let types = doc.children.iter().filter(|c| c.class == "type").collect::<Vec<_>>();
    for (t, ty) in types.iter().enumerate() {
        let name = ty.get("name").and_then(Value::as_str).unwrap_or_default();
        let key = tree_key(name);
        let first = ty.get("first").and_then(Value::as_int).unwrap_or(0).max(0) as usize;
        let end = types.get(t + 1).and_then(|n| n.get("first").and_then(Value::as_int)).map_or(n, |e| e.max(0) as usize).min(n);
        for i in first..end {
            let p = &pos[3 * i..3 * i + 3];
            if on_generator_grid(p[0], p[2], density) {
                out.generated.push((p[0], p[2]));
                continue;
            }

            out.statics.push((p[0], p[2]));
            let size = scale.get(i).map_or(1.0, |b| f64::from(*b) / 127.0);
            let own = vec![("key", s(&key)), ("scale", Value::Float(r32(size)))];
            let mut n = instance("VEGETATION_INSTANCE", "tree", [fr.x(p[0]), p[1], fr.z(p[2])], [0.0; 3], own);
            n.set("surface_mode", s("MSM_LANDSCAPE"));
            out.nodes.push(n);
        }
    }

    out
}

// ---- logic: polygons, deployment, AI hints, the siege graph

/// Where a tile's binaries put things in TEd's scene: x times the tile database's unit (`xz`: 2 for a battle tile, 0.2 for a campaign one,
/// as BOB divides them; `wce_tile::tile_project::height_unit`), z the same from the far edge (`far`: the extent; none where the game's
/// binaries count it from the near one, `TileConventions::z_from_far_edge`), a prop's y times
/// `prop_y` (2 in a battle tile; 1 in a campaign one: BOB keeps a campaign prop's y and y scale, `swamp_01/4x3/aa`'s water plane at TEd's
/// y -4.90 is at -4.9 in its `prop_marker.markers`, its x 59.85 at 299.2).
#[derive(Clone, Copy, Debug)]
struct Frame {
    far: Option<f64>,
    xz: f64,
    prop_y: f64,
}

impl Frame {
    fn new(extent_z: f64, unit: f64, z_from_far_edge: bool) -> Self {
        Self { far: z_from_far_edge.then_some(extent_z), xz: unit, prop_y: if unit < 1.0 { 1.0 } else { unit } }
    }

    fn x(self, x: f64) -> f64 {
        self.xz * x
    }

    fn z(self, z: f64) -> f64 {
        self.xz * self.far.map_or(z, |far| far - z)
    }
}

/// The binaries' 2D points (x, z, metres; z from the edge [`Frame`] says) in the scene.
fn scene_xz(points: &[(f64, f64)], fr: Frame) -> Vec<(f64, f64)> {
    points.iter().map(|&(x, z)| (fr.x(x), fr.z(z))).collect()
}

/// A TEd polygon instance: at the centre of its points' bounding box (y 0: the binary has no heights; landscape polygons follow the
/// terrain), the points relative to it, the area of the outline. `parent` is the scene position of the instance it goes under.
fn polygon(class: &str, name: &str, pts: &[(f64, f64)], closed: bool, own: Vec<(&str, Value)>, parent: (f64, f64)) -> Node {
    // TEd gives an open polygon an area too (separators, siege streets), but for the AI hints (0 in the kit).
    let with_area = closed || class != "AI_HINT_POLYGON_INSTANCE";
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for &(x, z) in pts {
        lo = (lo.0.min(x), lo.1.min(z));
        hi = (hi.0.max(x), hi.1.max(z));
    }

    let c = if pts.is_empty() { (0.0, 0.0) } else { ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0) };
    let area = if with_area {
        (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum::<f64>()
            .abs()
            / 2.0
    } else {
        0.0
    };

    let g = |v: f64| crate::xml::values::Num::G.quantise(v);
    let mut n = node(
        class,
        vec![
            ("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"])),
            ("recenter_polygon", i(0)),
            ("lf_offset", Value::Float(0.0)),
        ],
    );
    n.set("line_colour", Value::Colour([1.0, 1.0, 1.0, 1.0]));
    for (k, v) in own {
        n.set(k, v);
    }

    n.set("polygon_closed", i(i64::from(closed)));
    n.set("position", Value::Vec3([c.0 - parent.0, 0.0, c.1 - parent.1].map(r32)));
    n.set("selected_line_colour", Value::Colour([1.0, 0.0, 0.0, 1.0]));
    n.set("name", s(name));
    n.set("polygon_shape", s("PS_POLYGON"));
    n.set("area", Value::Float(r32(area)));
    n.set("surface_mode", s("MSM_LANDSCAPE"));
    n.set("orientation", Value::Euler([0.0; 3]));
    let points = n.wrapped_mut("points");
    for &(x, z) in pts {
        points.push(node("point", vec![("position", Value::Vec3([g(x - c.0), 0.0, g(z - c.1)]))]));
    }

    n
}

/// The `position` children's (x, y) of an XML element.
fn xml_points(e: &Node) -> Vec<(f64, f64)> {
    e.children
        .iter()
        .filter(|c| c.class == "position")
        .map(|c| {
            (
                c.get("x").and_then(Value::as_str).and_then(|v| v.parse().ok()).unwrap_or(0.0),
                c.get("y").and_then(Value::as_str).and_then(|v| v.parse().ok()).unwrap_or(0.0),
            )
        })
        .collect()
}

/// Every descendant of a class.
fn all<'a>(n: &'a Node, class: &str, out: &mut Vec<&'a Node>) {
    for c in &n.children {
        if c.class == class {
            out.push(c);
        }

        all(c, class, out);
    }
}

fn str_attr(n: &Node, k: &str) -> String {
    n.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The polylines of a marker record (`points`, or `polylines` > `polyline` > `points`) as (x, z) pairs.
fn record_polylines(rec: &Node) -> Vec<Vec<(f64, f64)>> {
    let pts = |v: &[f64]| v.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect::<Vec<_>>();
    if let Some(p) = rec.get("points").and_then(Value::as_floats) {
        return vec![pts(p)];
    }

    rec.child("polylines")
        .map_or(vec![], |l| l.children.iter().filter_map(|c| c.get("points").and_then(Value::as_floats)).map(pts).collect())
}

/// TEd's AI hint type of the markers' number (the index in TEd's table).
fn hint_type(n: i64) -> String {
    // TEd's table (wce_tile::property_enums::AI_HINT_TYPE, read from TEd.AssemblyKit.exe).
    const NAMES: [&str; 41] = [
        "AIH_DEFENSIVE_LINE",
        "AIH_DEFENSIVE_HILL",
        "AIH_DEAD_GROUND",
        "AIH_IMPASSIBLE",
        "AIH_TOWN_CLUSTER",
        "AIH_CHOKE_POINT",
        "AIH_GOOD_CAVALRY_GROUND",
        "AIH_COVER",
        "AIH_AMBUSH_FOREST",
        "AIH_AMBUSH_BUILDINGS",
        "AIH_REDOUBT",
        "AIH_SUITABLE_GROUND_BOMBARDMENT",
        "AIH_SUITABLE_DEPLOYABLE_GABIONADE",
        "AIH_SUITABLE_DEPLOYABLE_FOUGASSE",
        "AIH_SUITABLE_DEPLOYABLE_CHEVAUX_DE_FRISE",
        "AIH_SUITABLE_DEPLOYABLE_EARTHWORKS",
        "AIH_FORDING_POINT",
        "AIH_FORT_APPROACH",
        "AIH_BRIDGE_CROSSING",
        "AIH_BEACH_LANDING",
        "AIH_RIVER_EDGE",
        "AIH_SIEGE_AREA_NODE",
        "AIH_SIEGE_INTERSECTION_NODE",
        "AIH_SIEGE_STREET_EDGE",
        "AIH_CAPTURE_POINT_MAJOR",
        "AIH_CAPTURE_POINT_MINOR",
        "AIH_SIEGE_WALL_AREA_NODE",
        "AIH_SIEGE_AREA_CONNECTION_EDGE",
        "AIH_SIEGE_WALL_EDGE",
        "AIH_COVER_LINE",
        "AIH_SIEGE_ENTRY_NODE",
        "AIH_AMBUSH_MELEE_LINE",
        "AIH_AMBUSH_MISSILE_LINE",
        "AIH_AMBUSH_CAVALRY_LINE",
        "AIH_AMBUSH_DEFENDER_INITIAL_PATH",
        "AIH_FORT_PERIMETER",
        "AIH_BEACH_LANDING_FORT_APPROACH",
        "AIH_AMBUSH_ASSAULT_AREA",
        "AIH_AMBUSH_FIREBALL_LINE",
        "AIH_DEFAULT_DEPLOYMENT_LINE",
        "AIH_SIEGE_PALISADE_EDGE",
    ];

    usize::try_from(n).ok().and_then(|i| NAMES.get(i)).map_or_else(|| format!("{n}"), |s| (*s).to_owned())
}

/// A no-go region (`non_terrain_outlines.xml`, a BMD's `non_terrain_outlines`) through scene points.
fn nogo_node(pts: &[(f64, f64)]) -> Node {
    polygon(
        "NOGO_REGION_POLYGON_INSTANCE",
        "No-go region",
        pts,
        true,
        vec![("line_colour", Value::Colour([0.65, 0.0, 0.0, 1.0]))],
        (0.0, 0.0),
    )
}

/// A zone (`zones.xml`, a BMD's `zones_template_list`) through scene points, with TEd's defaults for what the files do not keep.
fn zone_node(pts: &[(f64, f64)]) -> Node {
    polygon(
        "ZONE_POLYGON_INSTANCE",
        "Zone",
        pts,
        true,
        vec![
            ("purpose", s("EFP_LOW_WALL")),
            ("rank_count", i(0)),
            ("zone_skirt_distance", Value::Float(3.0)),
            ("locked", b(false)),
            ("max_subdivisions", i(100)),
            ("rank_distance", Value::Float(3.0)),
            ("subdivision_length", Value::Float(5.0)),
        ],
        (0.0, 0.0),
    )
}

/// The civilian deployment zones below a node (`civilian_deployment.bin`, a BMD's `civilian_deployment_list`): a polygon each with its
/// kind and size.
fn civilian_nodes(root: &Node, fr: Frame) -> Vec<Node> {
    let mut list = vec![];
    all(root, "civilian_deployment_list", &mut list);
    list.iter()
        .flat_map(|l| l.children.iter().filter(|c| c.class == "item"))
        .map(|zone| {
            let pts = zone.child("area").and_then(|a| a.child("points")).map_or(vec![], bmd_points);
            polygon(
                "CivilianDeploymentZone",
                "Civilian Deployment Zone",
                &scene_xz(&pts, fr),
                true,
                vec![
                    ("line_colour", Value::Colour([0.294, 0.0, 0.51, 1.0])),
                    ("civilian_type", s(&str_attr(zone, "kind"))),
                    ("civilian_amount", s(&str_attr(zone, "size"))),
                ],
                (0.0, 0.0),
            )
        })
        .collect()
}

/// The points of a BMD point array (`item`s with x and y).
fn bmd_points(n: &Node) -> Vec<(f64, f64)> {
    n.children.iter().map(|p| (num(p, "x"), num(p, "y"))).collect()
}

/// The logic layer: outlines, zones, deployment areas, AI hints and separators, the siege graph.
fn logic_layer(binary: &Tile, fr: Frame, losses: &mut Losses) -> Node {
    let mut l = layer("Logic", "LayerExportType_Normal");
    let mut items = vec![];
    let xml_outlines = |file: &str| {
        binary
            .document(file)
            .map_or(vec![], |d| d.root.children.iter().filter(|c| c.class == "OUTLINE").map(xml_points).collect::<Vec<_>>())
    };
    for pts in xml_outlines("go_outlines.xml") {
        items.push(polygon(
            "GO_REGION_POLYGON_INSTANCE",
            "Go region",
            &scene_xz(&pts, fr),
            true,
            vec![("line_colour", Value::Colour([0.0, 0.25, 0.0, 1.0]))],
            (0.0, 0.0),
        ));
    }

    for pts in xml_outlines("non_terrain_outlines.xml") {
        items.push(nogo_node(&scene_xz(&pts, fr)));
    }

    if let Some(z) = binary.document("zones.xml") {
        let mut zones = vec![];
        all(&z.root, "BATTLEFIELD_ZONE_TEMPLATE", &mut zones);
        for t in zones {
            items.push(zone_node(&scene_xz(&xml_points(t), fr)));
        }

        if !items.is_empty() {
            losses.note("zones: purpose, ranks and skirt are not in zones.xml (TEd's defaults)");
        }
    }

    // Deployment: a group per (alliance, area), a polygon per boundary.
    if let Some(d) = binary.document("deployment_areas.xml") {
        let mut alliances = vec![];
        all(&d.root, "ALLIANCE", &mut alliances);
        for a in alliances {
            let alliance = str_attr(a, "id").parse::<i64>().unwrap_or(0);
            for area in a.children.iter().filter(|c| c.class == "deployment_area") {
                // An area without an orientation (9 of the packs' 777) gets no facing direction, so the compiler writes none.
                let facing = area.child("orientation").map(|o| str_attr(o, "radians").parse::<f64>().unwrap_or(0.0));
                let mut g = instance(
                    "DeploymentZonePolygonInstanceGroup",
                    "Deployment Zone",
                    [0.0; 3],
                    [0.0; 3],
                    vec![
                        ("deployment_category", s(&str_attr(area, "category"))),
                        ("deployment_type", s("EDZT_1V1")),
                        ("new_polygon_type", s("PDM_POLYGON")),
                        ("deployment_zone_id", i(str_attr(area, "id").parse::<i64>().unwrap_or(0))),
                        ("add_polygon", i(0)),
                        ("alliance_id", i(alliance)),
                    ],
                );

                g.set("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"]));
                // The file's angle is TEd's facing + pi / 2 wrapped into (-pi, pi]: the facing is back in [0, 2 pi).
                if let Some(f) = facing {
                    let mut f = f as f32 - super::compile::TED_HALF_PI;
                    if f < 0.0 {
                        f += super::compile::TED_TWO_PI;
                    }

                    g.set("facing_direction", Value::Float(r32(f64::from(f))));
                }

                for bnd in area.children.iter().filter(|c| c.class == "boundary") {
                    let kind = match str_attr(bnd, "type").as_str() {
                        "standard additive" => "DZPT_ADDITIVE",
                        "standard subtractive" => "DZPT_SUBSTRACTIVE",
                        "guerrilla exclusion additive" => "DZPT_GUERRILLA_EXCLUSION_ADDITIVE",
                        _ => "DZPT_GUERRILLA_EXCLUSION_SUBTRACTIVE",
                    };

                    g.wrapped_mut("children").push(polygon(
                        "DEPLOYMENT_ZONE_POLYGON_INSTANCE",
                        "Deployment Zone Polygon",
                        &scene_xz(&xml_points(bnd), fr),
                        true,
                        vec![
                            ("line_colour", Value::Colour([0.0, 0.0, 1.0, 0.7])),
                            ("subdivision_length", Value::Float(5.0)),
                            ("max_subdivisions", i(100)),
                            ("deployment_polygon_type", s(kind)),
                        ],
                        (0.0, 0.0),
                    ));
                }

                items.push(g);
            }
        }

        losses.note("deployment: the deployment type (1v1 ...) is not in deployment_areas.xml (EDZT_1V1)");
    }

    // AI hints and separators.
    if let Some(d) = binary.document("ai_hint_polyline_marker.markers") {
        for (rec, key) in marker_records(&d.root) {
            let ty = hint_type(key.and_then(Value::as_int).unwrap_or(0));
            for mut pts in record_polylines(rec) {
                // A closed hint (the fort perimeter) repeats its first point at the end.
                let closed =
                    pts.len() > 3 && pts.first().zip(pts.last()).is_some_and(|(a, b)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
                if closed {
                    pts.pop();
                }

                items.push(polygon(
                    "AI_HINT_POLYGON_INSTANCE",
                    "AI hint polygon",
                    &scene_xz(&pts, fr),
                    closed,
                    vec![
                        ("subdivision_length", Value::Float(5.0)),
                        ("max_subdivisions", i(100)),
                        ("hint_type", s(&ty)),
                        ("is_generated", b(false)),
                        ("generated", b(false)),
                    ],
                    (0.0, 0.0),
                ));
            }
        }
    }

    if let Some(d) = binary.document("ai_separator_marker.markers") {
        for (rec, key) in marker_records(&d.root) {
            let ty = key.and_then(Value::as_str).unwrap_or("PALT_NONE").to_owned();
            for pts in record_polylines(rec) {
                items.push(polygon(
                    "AISeparatorInstance",
                    "AI Separator",
                    &scene_xz(&pts, fr),
                    false,
                    vec![("subdivision_length", Value::Float(5.0)), ("max_subdivisions", i(100)), ("type", s(&ty))],
                    (0.0, 0.0),
                ));
            }
        }
    }

    // The siege graph: a node (area, intersection, wall area, entry: its boundary and bounding box) or an edge (street, connection, wall:
    // the street and its boundaries) per polyline list.
    if let Some(d) = binary.document("ai_hint_polyline_list_marker.markers") {
        for (rec, key) in marker_records(&d.root) {
            let lines = record_polylines(rec);
            let k = key.and_then(Value::as_int).unwrap_or(0);
            let (class, ty, names) = match k {
                21 => ("SiegeAINodeInstance", "SANT_AREA", ["Bounding Box", "Boundary"]),
                22 => ("SiegeAINodeInstance", "SANT_INTERSECTION", ["Bounding Box", "Boundary"]),
                26 => ("SiegeAINodeInstance", "SANT_WALL_AREA", ["Bounding Box", "Boundary"]),
                30 => ("SiegeAINodeInstance", "SANT_ENTRY", ["Bounding Box", "Boundary"]),
                23 => ("SiegeAIEdgeInstance", "SAET_STREET", ["Street", "Street boundary"]),
                27 => ("SiegeAIEdgeInstance", "SAET_AREA_CONNECTION", ["Street", "Street boundary"]),
                40 => ("SiegeAIEdgeInstance", "SAET_PALISADE", ["Street", "Street boundary"]),
                _ => ("SiegeAIEdgeInstance", "SAET_WALL", ["Street", "Street boundary"]),
            };

            let node_pos = if class == "SiegeAINodeInstance" {
                lines.first().map_or((0.0, 0.0), |p| {
                    let p = scene_xz(p, fr);
                    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
                    for &(x, z) in &p {
                        lo = (lo.0.min(x), lo.1.min(z));
                        hi = (hi.0.max(x), hi.1.max(z));
                    }

                    ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0)
                })
            } else {
                (0.0, 0.0)
            };

            let mut n = instance(
                class,
                if class == "SiegeAINodeInstance" { "Siege AI Node" } else { "Siege AI Edge" },
                [node_pos.0, 0.0, node_pos.1],
                [0.0; 3],
                vec![("add_boundary", i(0)), ("type", s(ty))],
            );
            n.set("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"]));
            for (j, pts) in lines.iter().enumerate() {
                let name = names[j.min(1)];
                // A node's bounding box and boundary are closed, an edge's street and boundaries open.
                let closed = class == "SiegeAINodeInstance";
                n.wrapped_mut("children").push(polygon("SIEGE_AI_POLYGON_INSTANCE", name, &scene_xz(pts, fr), closed, vec![], node_pos));
            }

            items.push(n);
        }
    }

    // Civilian deployment zones (civilian_deployment.bin).
    if let Some(d) = binary.document("civilian_deployment.bin") {
        items.extend(civilian_nodes(&d.root, fr));
    }

    // The normal layers' capture locations (the escalation layers' are in their BMDs).
    if let Some(doc) = binary.document("capture_location_list.xml") {
        items.extend(xml_captures(&doc.root).iter().enumerate().map(|(k, c)| capture_node(c, &capture_name(k), fr)));
        let mut lists = vec![];
        all(&doc.root, "CAPTURE_LOCATION_LIST", &mut lists);
        // The others (alternative sets) are carried: the compile writes them after the project's list.
        if lists.len() > 1 {
            losses.note(format!("capture_location_list.xml: {} lists, the first decompiled, the others carried (TEd writes one; two of Rome 2's tiles have three)", lists.len()));
        }
    }

    // Civilian shelters (civilian_shelter.bin): TEd's target and position; a capacity (CA's and TDD's tools only) as
    // `max_shelter_capacity`, which the kit's TEd does not show but the compiler reads.
    if let Some(d) = binary.document("civilian_shelter.bin") {
        let mut list = vec![];
        all(&d.root, "civilian_shelter_list", &mut list);
        for item in list.iter().flat_map(|l| l.children.iter().filter(|c| c.class == "item")) {
            let Some(area) = item.child("area") else { continue };
            let at = |x: &str, y: &str| (fr.x(num(area, x)), fr.z(num(area, y)));
            let ((tx, tz), (px, pz)) = (at("min_x", "min_y"), at("max_x", "max_y"));
            let mut n = node("CivilianShelter", vec![("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"]))]);
            n.set("target", Value::Vec3([r32(tx), 0.0, r32(tz)]));
            n.set("lf_offset", Value::Float(0.0));
            n.set("colour_1", Value::Colour([0.0, 1.0, 0.0, 0.8]));
            n.set("colour_2", Value::Colour([1.0, 0.0, 0.0, 0.8]));
            n.set("position", Value::Vec3([r32(px), 0.0, r32(pz)]));
            n.set("name", s("Civilian Shelter"));
            n.set("surface_mode", s("MSM_LANDSCAPE"));
            n.set("orientation", Value::Euler([0.0; 3]));
            let capacity = num(item, "capacity");
            if capacity < f64::from(u32::MAX) {
                n.set("max_shelter_capacity", i(capacity as i64));
            }

            items.push(n);
        }
    }

    *l.wrapped_mut("children") = items;
    l
}

/// A capture location as the binary has it (the binary's frame: x, z mirrored, half scale), from a BMD set or `capture_location_list.xml`.
struct CaptureLocation {
    flag: (f64, f64),
    facing: (f64, f64),
    major: bool,
    key: String,
    min_players: i64,
    max_players: i64,
    radius: f64,
    points: Vec<(f64, f64)>,

    /// The indices of the buildings linked to it in its list (TEd: the buildings whose `capture_location` is its name).
    links: Vec<usize>,
}

/// The name a decompiled capture location gets (its index in its list): the linked buildings' `capture_location`.
fn capture_name(index: usize) -> String {
    format!("capture_point_{}", index + 1)
}

/// The capture location each building of a list is linked to (by index), from the captures' links; a building linked twice keeps the
/// first and is counted.
fn building_captures(caps: &[CaptureLocation], losses: &mut Losses) -> std::collections::HashMap<usize, String> {
    let mut of = std::collections::HashMap::new();
    let mut twice = 0;
    for (k, c) in caps.iter().enumerate() {
        for &b in &c.links {
            match of.entry(b) {
                std::collections::hash_map::Entry::Occupied(_) => twice += 1,
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(capture_name(k));
                }
            }
        }
    }

    if twice > 0 {
        losses.note(format!("capture links: {twice} buildings linked to two capture locations (TEd links one)"));
    }

    of
}

/// Whether (x, z) is inside the polygon (even-odd rule).
fn inside(poly: &[(f64, f64)], x: f64, z: f64) -> bool {
    let mut c = false;
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        if (a.1 > z) != (b.1 > z) && x < a.0 + (z - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            c = !c;
        }
    }
    c
}

/// TEd's LiteBuildingZones back from the buildings' `lite` flags (scene x, z, lite): the exporter marks a building lite when its position
/// is inside a zone (every paired building of the kit's zoned tiles), the zones themselves are not in the binary. A quadtree over the
/// buildings' bounds: a square without others' buildings is covered whole, a mixed one is split, down to 1/4 scene unit (then a square per
/// lite building); touching rectangles of equal sides merge. Returns the zones and the buildings they would get wrong.
fn lite_zones(buildings: &[(f64, f64, bool)]) -> (Vec<Vec<(f64, f64)>>, usize) {
    if !buildings.iter().any(|b| b.2) {
        return (vec![], 0);
    }

    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for &(x, z, _) in buildings {
        lo = (lo.0.min(x), lo.1.min(z));
        hi = (hi.0.max(x), hi.1.max(z));
    }

    let size = (hi.0 - lo.0).max(hi.1 - lo.1) + 1.0;
    let all = buildings.iter().collect::<Vec<_>>();
    let mut rects = vec![];
    quad(&all, (lo.0 - 0.5, lo.1 - 0.5), size, &mut rects);

    // Merge touching rectangles with a common side until none merge: (x0, z0, x1, z1).
    loop {
        let mut merged = false;
        'outer: for a in 0..rects.len() {
            for b in a + 1..rects.len() {
                let (p, q): (Rect, Rect) = (rects[a], rects[b]);
                let joined = if p.1 == q.1 && p.3 == q.3 && (p.2 == q.0 || q.2 == p.0) {
                    Some((p.0.min(q.0), p.1, p.2.max(q.2), p.3))
                } else if p.0 == q.0 && p.2 == q.2 && (p.3 == q.1 || q.3 == p.1) {
                    Some((p.0, p.1.min(q.1), p.2, p.3.max(q.3)))
                } else {
                    None
                };

                if let Some(r) = joined {
                    rects[a] = r;
                    rects.swap_remove(b);
                    merged = true;
                    break 'outer;
                }
            }
        }

        if !merged {
            break;
        }
    }

    let zones = rects.iter().map(|&(a, c, b, d)| vec![(a, c), (b, c), (b, d), (a, d)]).collect::<Vec<_>>();
    let wrong = buildings.iter().filter(|&&(x, z, lite)| zones.iter().any(|p| inside(p, x, z)) != lite).count();
    (zones, wrong)
}

/// A rectangle (x0, z0, x1, z1).
type Rect = (f64, f64, f64, f64);

/// A quadtree square of [`lite_zones`]: `bs` the buildings inside it.
fn quad(bs: &[&(f64, f64, bool)], at: (f64, f64), size: f64, out: &mut Vec<Rect>) {
    if !bs.iter().any(|b| b.2) {
        return;
    }

    if bs.iter().all(|b| b.2) {
        out.push((at.0, at.1, at.0 + size, at.1 + size));
        return;
    }

    if size <= 0.25 {
        // Lite and other buildings closer than a quarter unit: the lite ones' own squares (those at the very place stay wrong).
        for b in bs.iter().filter(|b| b.2) {
            out.push((b.0 - 0.01, b.1 - 0.01, b.0 + 0.01, b.1 + 0.01));
        }

        return;
    }

    let h = size / 2.0;
    for (dx, dz) in [(0.0, 0.0), (h, 0.0), (0.0, h), (h, h)] {
        let o = (at.0 + dx, at.1 + dz);
        let sub = bs.iter().copied().filter(|b| b.0 >= o.0 && b.0 < o.0 + h && b.1 >= o.1 && b.1 < o.1 + h).collect::<Vec<_>>();
        quad(&sub, o, h, out);
    }
}

/// The capture locations of a BMD document (`capture_location_set` > `capture_location_sets` > `item` > `capture_locations` > `item`).
fn bmd_captures(bmd: &Node) -> Vec<CaptureLocation> {
    let mut sets = vec![];
    all(bmd, "capture_locations", &mut sets);
    let xy = |n: Option<&Node>, d: (f64, f64)| n.map_or(d, |n| (num(n, "x"), num(n, "y")));
    sets.iter()
        .flat_map(|s| s.children.iter().filter(|c| c.class == "item"))
        .map(|loc| CaptureLocation {
            flag: xy(loc.child("location"), (0.0, 0.0)),
            facing: xy(loc.child("flag_facing"), (1.0, 0.0)),
            major: str_attr(loc, "capture_point_type") == "CAPTURE_LOCATION_MAJOR",
            key: str_attr(loc, "database_key"),
            min_players: loc.get("valid_for_min_num_players").and_then(Value::as_int).unwrap_or(2),
            max_players: loc.get("valid_for_max_num_players").and_then(Value::as_int).unwrap_or(8),
            radius: num(loc, "radius"),
            points: loc.child("location_points").map_or(vec![], |p| p.children.iter().map(|c| (num(c, "x"), num(c, "y"))).collect()),
            links: loc.child("building_links").map_or(vec![], |l| {
                l.children.iter().filter_map(|c| c.get("building_index").and_then(Value::as_int)).map(|i| i as usize).collect()
            }),
        })
        .collect()
}

/// The capture locations of `capture_location_list.xml` (`CAPTURE_LOCATION` elements: `position_x` / `position_y` the flag,
/// `capture_point_list` the points `x,y;x,y...`, `flag_facing` `x,y`; the values are text).
fn xml_captures(doc: &Node) -> Vec<CaptureLocation> {
    // The first list's (an older file of Rome 2 has more).
    let mut lists = vec![];
    all(doc, "CAPTURE_LOCATION_LIST", &mut lists);
    let mut locs = vec![];
    all(lists.first().copied().unwrap_or(doc), "CAPTURE_LOCATION", &mut locs);
    let f = |n: &Node, k: &str| str_attr(n, k).trim().parse::<f64>().unwrap_or(0.0);
    let pair = |t: &str| {
        let mut it = t.split(',').map(|v| v.trim().parse::<f64>().unwrap_or(0.0));
        (it.next().unwrap_or(0.0), it.next().unwrap_or(0.0))
    };
    locs.iter()
        .map(|loc| CaptureLocation {
            flag: (f(loc, "position_x"), f(loc, "position_y")),
            facing: pair(&str_attr(loc, "flag_facing")),
            major: str_attr(loc, "capture_point_type_v2") == "CAPTURE_LOCATION_MAJOR",
            key: str_attr(loc, "database_key"),
            min_players: f(loc, "valid_for_min_num_players") as i64,
            max_players: f(loc, "valid_for_max_num_players") as i64,
            radius: f(loc, "radius"),
            points: str_attr(loc, "capture_point_list").split(';').filter(|p| !p.trim().is_empty()).map(pair).collect(),
            links: str_attr(loc, "building_list").split(';').filter_map(|i| i.trim().parse().ok()).collect(),
        })
        .collect()
}

/// A capture location as TEd's CaptureLocationInstance with its boundary. A circle (a radius and one point): the instance at the centre,
/// the flag at `flag_position` from it, the boundary TEd's circle of the radius doubled (as the kit has them). A polygon through the
/// points: the instance at the flag.
fn capture_node(c: &CaptureLocation, name: &str, fr: Frame) -> Node {
    let scene = |(x, z): (f64, f64)| (fr.x(x), fr.z(z));
    let flag = scene(c.flag);
    let circle = c.radius > 0.0 && c.points.len() <= 1;
    let centre = if circle { c.points.first().map_or(flag, |&p| scene(p)) } else { flag };
    // The binary's facing vector (x, y) is TEd's angle atan2(-y, x) (the z mirror).
    let facing = (-c.facing.1).atan2(c.facing.0).rem_euclid(std::f64::consts::TAU);
    let mut n = instance(
        "CaptureLocationInstance",
        name,
        [r32(centre.0), 0.0, r32(centre.1)],
        [0.0; 3],
        vec![
            ("flag_facing", Value::Float(r32(facing))),
            ("database_type", s(&c.key)),
            ("min_num_players", i(c.min_players)),
            ("type", s(if c.major { "CLT_MAJOR" } else { "CLT_MINOR" })),
            ("max_num_players", i(c.max_players)),
            ("flag_position", Value::Vec3([r32(flag.0 - centre.0), 0.0, r32(flag.1 - centre.1)])),
        ],
    );

    n.set("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"]));
    n.set("surface_mode", s("MSM_LANDSCAPE"));
    let boundary = if circle {
        // TEd's circle: 20 points from +z towards +x, (r sin a, r cos a) for a = 0, 18, ... 342 degrees.
        let r = fr.xz * c.radius;
        let ring = (0..20)
            .map(|k| {
                let a = f64::from(k) * 18f64.to_radians();
                (centre.0 + r * a.sin(), centre.1 + r * a.cos())
            })
            .collect::<Vec<_>>();

        let mut b = polygon("CaptureLocationPolygonInstance", "Boundary", &ring, true, vec![("radius", Value::Float(r32(r)))], centre);
        b.set("polygon_shape", s("PS_CIRCLE"));
        b
    } else {
        polygon("CaptureLocationPolygonInstance", "Boundary", &scene_xz(&c.points, fr), true, vec![], centre)
    };

    n.wrapped_mut("children").push(boundary);
    n
}

#[derive(Default)]
struct BuildingLosses {
    unknown_levels: usize,
    scaled: usize,
    start_disabled: usize,
    position_type: usize,
}

/// A tile database with one tile for a location no database has (the assembly_kit battles of mods, tiles left out of the game's): the
/// size from the CHMF (samples x spacing, 128 m cells), one variation, the rest of the fields their defaults. A row of `databases` is the
/// template: it carries the game's serialise versions of the tile and its variation, which rpfm's `Default` leaves at 0.
fn fallback_database(databases: &[TileDatabase], binary: &Tile, location: &str, variation: &str) -> Result<TileDatabase, String> {
    let template = databases
        .iter()
        .flat_map(|d| d.tiles().iter())
        .find(|t| !t.variations().is_empty())
        .ok_or("no tile database to make an entry from")?;
    let doc = height_document(binary).ok_or("no tile database has the tile, and no height map to size it")?;
    let m = binary.map(MapKind::Height, 0).ok_or("no heights to size the tile")?;
    let spacing = doc.root.get("spacing").and_then(Value::as_f64).unwrap_or(1.0);
    let cells = |samples: u32| ((f64::from(samples - 1) * spacing / 128.0).round() as u32).max(1);
    let mut db = TileDatabase::default();
    db.tiles_mut().push(template.clone());
    let t = &mut db.tiles_mut()[0];
    t.set_location(location.to_owned());
    t.set_tile_set(String::new());
    t.set_mask(String::new());
    t.set_width(cells(m.raster.width));
    t.set_height(cells(m.raster.height));
    t.set_red(0.0);
    t.set_green(0.0);
    t.set_blue(0.0);
    t.set_requires_infield_lodding(false);
    t.set_random_rotatable(false);
    t.set_custom_alpha_blend_texture(String::new());
    t.set_scalable(false);
    t.set_encampable(false);
    t.set_custom_blend_tile(String::new());
    t.set_texture_red(String::new());
    t.set_texture_green(String::new());
    t.set_texture_blue(String::new());
    t.set_texture_alpha(String::new());
    t.links_mut().clear();
    t.link_targets_mut().clear();
    t.variations_mut().truncate(1);
    let v = &mut t.variations_mut()[0];
    v.set_location(variation.to_owned());
    v.set_normal_strength(1.0);
    v.set_overlap_border_size(1.0);
    v.set_raw_data_tri_density(128);
    v.set_blend_common(String::new());
    v.set_index_common(String::new());
    v.set_normal_common(String::new());
    v.set_red(0.0);
    v.set_green(0.0);
    v.set_blue(0.0);
    v.set_barbarian(false);
    Ok(db)
}

/// The rivers baked into a tile's terrain mesh (the packs ship no river splines) as TEd's: splines fitted to the block's rows
/// (`river::fit_splines`), per river a `SplineRiverInstance` and its `river_spline<n>.xml`. The mesh is the files' frame (z the other
/// way: file z = extent - z); the scene's x and z are the file's times the tile's unit (`unit`: 2, doubled, for a battle tile, 0.2 for a
/// campaign one, as BOB divides them), its widths too (`wce_tile::river_files`: the file's width is the point's halved in a battle
/// tile), its heights the file's (the factor 1 TEd's older rivers have, which the editor's save keeps: the editor draws a river at its
/// points' heights).
fn river_nodes(mesh: &[u8], extent_z: f64, unit: f64) -> (Vec<Node>, Vec<wce_tile_model::RiverSplines>) {
    use super::river::{FIT_TOLERANCE, read_river_block, river_rows};
    let Some(block) = read_river_block(mesh) else { return (vec![], vec![]) };
    river_nodes_of(&river_rows(&block), Some(extent_z), unit, FIT_TOLERANCE)
}

/// [`river_nodes`] from the rivers' rows, fitted within `tolerance`; their z counts from the tile's edge at `far`, or is the scene's.
pub(super) fn river_nodes_of(
    rivers: &[Vec<super::river::RiverRow>],
    far: Option<f64>,
    unit: f64,
    tolerance: f32,
) -> (Vec<Node>, Vec<wce_tile_model::RiverSplines>) {
    use super::river::fit_splines_within;
    let g = |v: f64| crate::xml::values::Num::G.quantise(v);
    let (mut instances, mut files) = (vec![], vec![]);
    for (n, rows) in rivers.iter().enumerate() {
        let segments = fit_splines_within(rows, tolerance);
        if segments.is_empty() {
            continue;
        }

        // The points: each segment's start, then the last one's end; per point its controls, values and the alpha there.
        let file = |p: [f32; 3]| {
            let [x, y, z] = p.map(f64::from);
            [x, y, far.map_or(z, |far| far - z)]
        };
        let scene = |p: [f32; 3]| {
            let f = file(p);
            [unit * f[0], f[1], unit * f[2]]
        };
        let mut root = Node::new("SEGMENTED_SPLINE");
        for seg in &segments {
            let mut spline = Node::new("SPLINE");
            for (k, (p, alpha)) in seg.points.iter().zip([seg.alpha[0], seg.alpha[0], seg.alpha[1], seg.alpha[1]]).enumerate() {
                let f = file(*p);
                spline.children.push(node(
                    &format!("POINT{k}"),
                    vec![
                        ("width", Value::Float(g(f64::from(seg.width[0])))),
                        ("x", Value::Float(g(f[0]))),
                        ("y", Value::Float(g(f[1]))),
                        ("foam_amount", Value::Float(g(f64::from(seg.foam[0])))),
                        ("z", Value::Float(g(f[2]))),
                        ("alpha_fade", Value::Float(g(f64::from(alpha)))),
                        ("flow_speed", Value::Float(g(f64::from(seg.flow[0])))),
                    ],
                ));
            }

            root.children.push(spline);
        }

        files.push(wce_tile_model::RiverSplines { index: Some(n as u32), root });
        let origin = scene(segments[0].points[0]);
        let rel = |p: [f32; 3]| {
            let s = scene(p);
            Value::Vec3([g(s[0] - origin[0]), g(s[1] - origin[1]), g(s[2] - origin[2])])
        };
        let mut river = node(
            "SplineRiverInstance",
            vec![
                ("flags", flags(&["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"])),
                ("lf_offset", Value::Float(0.0)),
                ("position", Value::Vec3(origin.map(r32))),
                ("step_size", Value::Float(10.0)),
                ("flatten", i(0)),
                ("select_all_points", i(0)),
                ("closed", i(0)),
                ("name", s("River Spline")),
                ("surface_mode", s("MSM_FREEFORM")),
                ("orientation", Value::Euler([0.0; 3])),
            ],
        );
        // A river the editor's river shader draws (its foam in its block): marked again, so an export keeps its foam, flow and fade drawn.
        if rows.first().is_some_and(|r| r.marked) {
            river.set(wce_tile::river_files::RIVER_SHADER_ATTR, s("1"));
        }

        let points = river.wrapped_mut("points");
        for k in 0..=segments.len() {
            let (values, alpha, at, control_out) = match segments.get(k) {
                Some(seg) => (seg, seg.alpha[0], seg.points[0], seg.points[1]),
                None => {
                    let last = &segments[k - 1];
                    (last, last.alpha[1], last.points[3], last.points[3])
                }
            };
            let control_in = if k == 0 { at } else { segments[k - 1].points[2] };
            points.push(node(
                "point",
                vec![
                    ("width", Value::Float(r32(unit * f64::from(values.width[0])))),
                    ("foam_amount", Value::Float(r32(f64::from(values.foam[0])))),
                    ("alpha_fade", Value::Float(r32(f64::from(alpha)))),
                    ("terrain_offset", Value::Float(0.0)),
                    ("controlIn", rel(control_in)),
                    ("position", rel(at)),
                    ("flow_speed", Value::Float(r32(f64::from(values.flow[0])))),
                    ("controlOut", rel(control_out)),
                ],
            ));
        }

        instances.push(river);
    }

    (instances, files)
}

/// The TEd project of an exported tile. `folder` is the tile's folder in the pack (`terrain/tiles/battle/<set>/<tile>/<variation>`).
///
/// # Errors
///
/// The databases do not have the tile.
pub fn decompile(binary: &Tile, folder: &str, ctx: &Context) -> Result<(Tile, Losses), String> {
    let (location, variation) = split_location(folder);
    let mut losses = Losses::default();
    let fallback;
    let databases = match find_tile(ctx.databases, &location) {
        Some(_) => ctx.databases,
        None => {
            fallback = [fallback_database(ctx.databases, binary, &location, &variation)?];
            losses.note(format!("entry: no tile database has {location}; made from the binary (size from the heights, the rest defaults)"));
            &fallback[..]
        }
    };

    let (d, index) = find_tile_variation(databases, &location, &variation).ok_or_else(|| format!("no tile database has {location}"))?;
    let row = &databases[d].tiles()[index];
    // Three Kingdoms' objects are a tile's BMD of version 35, typed as a tree; 96 of its battle tiles have none.
    let three_kingdoms =
        ctx.conventions.bob == Bob::ThreeKingdoms || binary.document("bmd_data.bin").is_some_and(|d| d.root.child("tree").is_some());
    let mut out = Tile { source_format: None, variation: Some(variation.clone()), ..Default::default() };
    let mut entry = entry_node(&databases[d], index);
    let vi = row.variations().iter().position(|v| v.location().eq_ignore_ascii_case(&variation));
    if vi.is_none() {
        losses.note(format!("the entry has no variation {variation}"));
    }

    let border_cells = vi.map_or(1.0, |v| *row.variations()[v].overlap_border_size()) as u32;
    let mut height_range = (0.0, 0.0);
    if let Some((raster, min, range)) = height_map(binary, (*row.width(), *row.height()), border_cells, &ctx.conventions, &mut losses) {
        // The height map's samples per subtile (the binary's; some shipped tiles are coarser than their entry says).
        let ppc = raster.width / (*row.width() + 2 * border_cells).max(1);
        out.maps.push(TileMap { kind: MapKind::Height, index: 0, raster });
        height_range = (min, range);

        // The variation's numbers become the binary's, so the raw values are its samples.
        if let Some(v) = vi
            && let Some(vn) = entry.child_mut("VARIATIONS").and_then(|vs| vs.children.get_mut(v))
        {
            // So does its density: the project's height map has the binary's samples per subtile.
            let density = vn.get("raw_data_tri_density").and_then(Value::as_int);
            if density != Some(i64::from(ppc)) && ppc > 0 {
                losses.note(format!(
                    "entry: {variation} raw_data_tri_density {density:?} -> {ppc} (the binary's heights' samples per subtile)"
                ));
                vn.set("raw_data_tri_density", i(ppc));
            }

            let (old_min, old_scale) = (vn.get("min_height").and_then(Value::as_f64), vn.get("scale").and_then(Value::as_f64));
            if old_min != f(min).as_f64() || old_scale != f(range).as_f64() {
                losses.note(format!(
                    "entry: {variation} min_height / scale {old_min:?} / {old_scale:?} -> {min} / {range} (the binary's heights)"
                ));
            }

            vn.set("min_height", f(min));
            vn.set("scale", f(range));
        }
    } else {
        losses.note("no hf_height_map.data: no height map");
    }

    // An entry made up for the tile has no texture groups: named after the binary's ground types.
    if databases.as_ptr() != ctx.databases.as_ptr()
        && let Some(names) = groups_from_ground_types(binary)
        && let Some(tg) = entry.child_mut("TEXTURE_GROUP")
    {
        for (c, n) in ["red", "green", "blue", "alpha"].iter().zip(&names) {
            tg.set(*c, s(n));
        }

        losses.note(format!("entry: texture groups {names:?} from the ground types (the climate's textures of those names)"));
    }

    match blend_map(binary) {
        Some(raster) => {
            let (w, h) = (raster.width, raster.height);
            let groups = entry.child("TEXTURE_GROUP").map_or([1; 4], |tg| {
                ["red", "green", "blue", "alpha"].map(|c| ground_type_of_group(tg.get(c).and_then(Value::as_str).unwrap_or_default()))
            });

            let (ground, painted) = ground_type_map(binary, groups, w, h);
            // In the order the project reader gives them (by file name).
            out.maps.push(TileMap { kind: MapKind::Blend, index: 0, raster });
            out.maps.push(TileMap { kind: MapKind::GroundType, index: 0, raster: ground });
            losses.note("blend map: from blend.dds / index.dds (DXT5), at most two variations per texture group");
            if painted > 0 {
                losses
                    .note(format!("ground type map: {painted} pixels painted where ground_types.dds is not the strongest texture group's"));
            }
        }
        // Its own two are carried with the terrain's files, and painted there.
        None if three_kingdoms => {}
        None => losses.note("blend map: no blend.dds / index.dds of the same size"),
    }

    // The scene.
    let extent = (f64::from(*row.width()) * 128.0, f64::from(*row.height()) * 128.0);
    let unit = wce_tile::tile_project::height_unit(std::path::Path::new(&format!("/{folder}")));
    let fr = Frame::new(extent.1, unit, ctx.conventions.z_from_far_edge);
    let mut p = project(extent);
    losses.note("tile.ted: the camera, the vegetation seeds and the layers' names and structure are not in the binary (made up)");
    let mut bl = BuildingLosses::default();
    let mut lite_of = vec![];
    // The building lists: `building_list` from the normal layers, `building_list_<name>` from a separate layer of that name (TEd's
    // LayerExportType_Separate). The campaign river tiles' `far_building_list` and the version 11 `building_list_sprawl` have no TEd
    // source in the kit (legacy files): carried along as files, as the `.xml` twins some tiles ship.
    for doc in binary.documents.iter().filter(|d| d.root.class == "BATTLEFIELD_BUILDING_LIST") {
        let name = doc.name.as_str();
        let separate = name.strip_prefix("building_list_").filter(|_| !name.ends_with(".xml"));
        let current = doc.root.get("version").and_then(Value::as_int).is_some_and(|v| ctx.conventions.current_building_list(v));
        // TEd writes no main list for a project without buildings, but one per separate layer, empty or not: an empty main list (the
        // campaign river tiles') is legacy.
        let empty = doc.root.children.is_empty();
        let (layer_name, export) = match (name, separate) {
            ("building_list", _) if current && !empty => ("Buildings".to_owned(), "LayerExportType_Normal"),
            (_, Some(n)) if current && n != "sprawl" => (n.to_owned(), "LayerExportType_Separate"),
            _ => {
                let one = Tile { documents: vec![doc.clone()], ..Default::default() };
                let (files, _) = super::TileBinary.write(&one).map_err(|e| e.to_string())?;
                if let Some(data) = files.folder.get(name) {
                    out.files.push(OpaqueFile { path: name.to_owned(), data: data.clone() });
                    losses.note(format!("buildings: {name} has no TEd source (a legacy list): carried along as a file"));
                }

                continue;
            }
        };

        let list = buildings(doc)?;
        let mut l = layer(&layer_name, export);
        // The main list's buildings linked to the capture locations of capture_location_list.xml.
        let linked = match binary.document("capture_location_list.xml") {
            Some(c) if name == "building_list" => building_captures(&xml_captures(&c.root), &mut losses),
            _ => Default::default(),
        };
        for (k, b) in list.iter().enumerate() {
            let mut node = building_node(b, fr, ctx, &mut bl);
            if let Some(c) = linked.get(&k) {
                node.set("capture_location", s(c));
            }

            l.wrapped_mut("children").push(node);
            // The zones decide the main list's flags (the kit's zoned tiles); the other lists' are not theirs.
            if let Some(lite) = b.lite.filter(|_| name == "building_list") {
                lite_of.push((fr.x(f64::from(b.position[0])), fr.z(f64::from(b.position[2])), lite));
            }
        }

        graph(&mut p).wrapped_mut("children").push(l);
    }

    // Three Kingdoms: the objects are in bmd_data.bin's version 35 tree (no building list, no markers).
    let mut tk_template = None;
    let heights = out.maps.iter().find(|m| m.kind == MapKind::Height).map(|m| &m.raster);
    let ground = heights.and_then(|map| Ground::new(map, (*row.width(), *row.height()), height_range, unit)).unwrap_or_default();
    if let Some((l, template)) = three_kingdoms_objects(binary, fr, &ground, ctx, &mut losses)? {
        graph(&mut p).wrapped_mut("children").push(l);
        tk_template = template;
    }

    let (zones, wrong) = lite_zones(&lite_of);
    if !zones.is_empty() {
        let mut l = layer("Lite building zones", "LayerExportType_Normal");
        for z in &zones {
            l.wrapped_mut("children").push(polygon(
                "LiteBuildingZone",
                "Lite Building zone",
                z,
                true,
                vec![("line_colour", Value::Colour([1.0, 0.78, 0.98, 1.0]))],
                (0.0, 0.0),
            ));
        }

        graph(&mut p).wrapped_mut("children").push(l);
        losses.note(format!("lite building zones: not in the binary, {} made from the buildings' lite flags", zones.len()));
    }

    if wrong > 0 {
        losses.note(format!("lite building zones change flags: {wrong} buildings would get another lite flag"));
    }

    // The escalation layers (TEd's LayerExportType_Escalation<n>, exported into bmd_data_escalation<n>).
    for n in 1..=3 {
        let Some(doc) = binary.document(&format!("bmd_data_escalation{n}.bin")) else { continue };
        let items = |list: &str| doc.root.child(list).and_then(|l| l.child("markers")).map_or(&[][..], |m| &m.children[..]);
        let mut l = layer(&format!("Escalation {n}"), &format!("LayerExportType_Escalation{n}"));
        let caps = bmd_captures(&doc.root);
        let linked = building_captures(&caps, &mut losses);
        for (k, b) in bmd_buildings(&doc.root).iter().enumerate() {
            let mut node = building_node(b, fr, ctx, &mut bl);
            if let Some(c) = linked.get(&k) {
                node.set("capture_location", s(c));
            }

            l.wrapped_mut("children").push(node);
        }

        // The props and emitters are grouped by key in TEd's marker table order: the groups are placed in an insertion order that gives
        // it back (the records' own order kept in a group).
        let mut unordered = 0;
        let mut in_table_order = |records: Vec<(Node, String)>| {
            let mut keys: Vec<String> = vec![];
            for (_, k) in &records {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }

            let table = keys.iter().map(|k| MarkerKey::Text(k.clone())).collect::<Vec<_>>();
            let order = match marker_insertion_order(&table) {
                Some(o) => o.into_iter().map(|k| if let MarkerKey::Text(s) = k { s } else { String::new() }).collect(),
                None => {
                    unordered += 1;
                    keys
                }
            };
            order.into_iter().flat_map(|k| records.iter().filter(|(_, r)| *r == k).cloned().collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        for (rec, key) in in_table_order(items("prop_list").iter().map(bmd_prop_record).collect()) {
            l.wrapped_mut("children").push(prop_node(&rec, &key, fr, true));
        }

        for (rec, key) in in_table_order(items("particle_emitter_list").iter().map(bmd_emitter_record).collect()) {
            l.wrapped_mut("children").push(emitter_node(&rec, &key, fr));
        }

        if unordered > 0 {
            losses.note(format!("escalation props / emitters: no insertion order gives the marker table's order ({unordered} lists of bmd_data_escalation{n}.bin)"));
        }

        l.wrapped_mut("children").extend(caps.iter().enumerate().map(|(k, c)| capture_node(c, &capture_name(k), fr)));
        // No-go regions, zones and civilian deployment zones.
        if let Some(nt) = doc.root.child("non_terrain_outlines").and_then(|n| n.child("empire_outline")) {
            for o in &nt.children {
                let pts = o.child("outline").map_or(vec![], bmd_points);
                l.wrapped_mut("children").push(nogo_node(&scene_xz(&pts, fr)));
            }
        }

        if let Some(zs) = doc.root.child("zones_template_list").and_then(|n| n.child("zones")) {
            for z in &zs.children {
                let pts = z
                    .child("battlefield_zone_template")
                    .and_then(|t| t.child("outline"))
                    .and_then(|o| o.child("outline"))
                    .map_or(vec![], bmd_points);
                l.wrapped_mut("children").push(zone_node(&scene_xz(&pts, fr)));
            }
        }

        if let Some(c) = doc.root.child("civilian_deployment_list") {
            l.wrapped_mut("children").extend(civilian_nodes(c, fr));
        }

        // TEd writes an escalation layer's file even when it is empty.
        graph(&mut p).wrapped_mut("children").push(l);
    }

    // TEd writes no markers file without records: an empty one (the legacy campaign river tiles') is carried along. So is an empty
    // civilian_deployment.bin (154 tiles ship one, others none: the compiler writes it when there are zones) or civilian_shelter.bin
    // (some of TDD's).
    let empty_civilians = |d: &wce_tile_model::Document| {
        let list = match d.name.as_str() {
            "civilian_deployment.bin" => "civilian_deployment_list",
            "civilian_shelter.bin" => "civilian_shelter_list",
            _ => return false,
        };
        let mut l = vec![];
        all(&d.root, list, &mut l);
        !l.iter().any(|l| l.children.iter().any(|c| c.class == "item"))
    };
    for doc in binary
        .documents
        .iter()
        .filter(|d| (d.name.ends_with(".markers") && !d.root.children.iter().any(|c| c.class == "record")) || empty_civilians(d))
    {
        let one = Tile { documents: vec![doc.clone()], ..Default::default() };
        let (files, _) = super::TileBinary.write(&one).map_err(|e| e.to_string())?;
        if let Some(data) = files.folder.get(&doc.name) {
            out.files.push(OpaqueFile { path: doc.name.clone(), data: data.clone() });
        }
    }

    // definition.xml's climate is TEd's preview climate when it exported, not in the project: the file is carried along (the compiler
    // takes the climate from it).
    // vegetation_exclusion.xml (4 encampments): TEd's box of the buildings' render bounds, padded (`FUN_005002d0`, `FUN_005022e0`); the
    // bounds are the loaded models' in the editor, not reproduced: the file is carried along.
    // sound_emitter_list.xml, tree_random_seed.xml and loading_screen_radar.jpg (a few shipped tiles): nothing in TEd's project or BOB
    // makes them; carried along.
    // Rome 2's `<building list>.outlines` (outlines of a list's buildings, empty in the shipped tiles looked at): carried along too. So is
    // its one `generic_marker.markers` (front-end characters' positions: no TEd instance type is known for them).
    let outlines = binary.documents.iter().map(|d| d.name.clone()).filter(|n| n.to_lowercase().ends_with(".outlines")).collect::<Vec<_>>();
    let carried =
        ["definition.xml", "vegetation_exclusion.xml", "sound_emitter_list.xml", "tree_random_seed.xml", "generic_marker.markers"];
    for name in carried.into_iter().chain(outlines.iter().map(String::as_str)) {
        let Some(doc) = binary.document(name) else { continue };
        let one =
            Tile { documents: vec![doc.clone()], source_format: binary.source_format, source: binary.source.clone(), ..Default::default() };
        let (files, _) = super::TileBinary.write(&one).map_err(|e| e.to_string())?;
        if let Some(data) = files.folder.get(name) {
            out.files.push(OpaqueFile { path: name.to_owned(), data: data.clone() });
        }
    }

    // A capture location file with several lists (Rome 2's alternative sets): carried whole, the compile writes its other lists after
    // the project's.
    if let Some(doc) = binary.document("capture_location_list.xml") {
        let mut lists = vec![];
        all(&doc.root, "CAPTURE_LOCATION_LIST", &mut lists);
        if lists.len() > 1 {
            let one = Tile {
                documents: vec![doc.clone()],
                source_format: binary.source_format,
                source: binary.source.clone(),
                ..Default::default()
            };
            let (files, _) = super::TileBinary.write(&one).map_err(|e| e.to_string())?;
            if let Some(data) = files.folder.get("capture_location_list.xml") {
                out.files.push(OpaqueFile { path: super::compile::CAPTURE_ALTERNATIVES.to_owned(), data: data.clone() });
            }
        }
    }

    let extra = binary
        .files
        .iter()
        .filter(|f| super::compile::carried_into_export(&f.path) && !out.files.iter().any(|o| o.path == f.path))
        .cloned()
        .collect::<Vec<_>>();
    out.files.extend(extra);

    // The markers of the normal layers.
    let key_str = |k: Option<&Value>| k.and_then(Value::as_str).unwrap_or_default().to_owned();
    for (file, layer_name) in
        [("prop_marker.markers", "Props"), ("particle_emitter_marker.markers", "VFX"), ("point_light_marker.markers", "Point lights")]
    {
        let Some(doc) = binary.document(file) else { continue };
        let recs = marker_records(&doc.root);
        if recs.is_empty() {
            continue;
        }

        let mut l = layer(layer_name, "LayerExportType_Normal");
        for (rec, key) in recs {
            let key = key_str(key);
            l.wrapped_mut("children").push(match file {
                "prop_marker.markers" => prop_node(
                    rec,
                    &key,
                    fr,
                    ctx.conventions.signed_decal_fields(doc.root.get("version").and_then(Value::as_int).unwrap_or(9)),
                ),
                "particle_emitter_marker.markers" => emitter_node(rec, &key, fr),
                _ => light_node(rec, &key, fr),
            });
        }

        graph(&mut p).wrapped_mut("children").push(l);
    }

    let logic = logic_layer(binary, fr, &mut losses);
    if !logic.wrapped("children").is_empty() {
        losses.note("logic: the polygons' heights are not in the binary (landscape polygons at height 0)");
        graph(&mut p).wrapped_mut("children").push(logic);
    }

    // The trees: one list's static trees, as explicit instances, inside exclusion polygons around them (BOB keeps only the static trees
    // inside one, and generates nothing there); the generated objects are left out (the seeds that made them are not in the binary): the
    // editor's generator and BOB make them again around the polygons. The polygons leave out where any list has a generated object.
    let lists = ctx.tree_list.map_or(vec!["outfield_tents.tree_list.bin", "default.tree_list.bin"], |l| vec![l]);
    // Three of Three Kingdoms' tiles have a procedural BMD and no lists.
    let vegetation = binary.documents.iter().any(|d| super::stage_c::kind_of(&d.name).is_some())
        || three_kingdoms && binary.files.iter().any(|f| super::stage_c::kind_of(&f.path).is_some());
    if vegetation {
        // A tile without the FASTBIN lists (Rome 2's) has the older default list.
        let doc = lists
            .iter()
            .find_map(|l| binary.document(l))
            .or_else(|| ctx.tree_list.is_none().then(|| binary.document("default.tree_list")).flatten());
        // The generator ran at the database's density (the row's, before the height map's may replace it above).
        let density = vi.map_or(128, |v| *row.variations()[v].raw_data_tri_density()).max(1);
        let read = |d: &Node| if d.class == "TREE_LIST" { old_tree_nodes(d, fr, density) } else { tree_nodes(d, fr, density) };
        let trees = doc.map(|d| read(&d.root)).unwrap_or_default();
        if let Some(doc) = doc.filter(|_| !trees.nodes.is_empty() || !trees.generated.is_empty()) {
            let again = if three_kingdoms { "" } else { " (the generation seeds are not in the binary: generated again)" };
            losses.note(format!(
                "vegetation: {} static trees of {} as explicit instances; its {} generated objects left out{again}",
                trees.nodes.len(),
                doc.name,
                trees.generated.len()
            ));
        }

        let generated = binary
            .documents
            .iter()
            .filter(|d| {
                let n = d.name.to_lowercase();
                n.ends_with(".tree_list.bin") || n.ends_with(".tree_list")
            })
            .flat_map(|d| read(&d.root).generated)
            .collect::<Vec<_>>();
        // Nothing is generated for a Three Kingdoms tile, so nothing has to be kept from its trees.
        let statics = if three_kingdoms { &[][..] } else { &trees.statics };
        let cover = wce_tile::vegetation::static_cover::static_cover(statics, &generated, extent);
        let mut l = layer("Decompiled vegetation", "LayerExportType_Normal");
        for outline in &cover {
            // From the list's metres to the scene's half metres, z as `Frame` has it.
            let pts = outline.iter().map(|&(x, z)| (fr.x(x), fr.z(z))).collect::<Vec<_>>();
            l.wrapped_mut("children").push(polygon("VegetationExclusionPolygonInstance", "Static trees", &pts, true, vec![], (0.0, 0.0)));
        }

        if !cover.is_empty() {
            losses.note(format!(
                "vegetation: {} exclusion polygons around the static trees (the rest of the tile is generated)",
                cover.len()
            ));
        }

        l.wrapped_mut("children").extend(trees.nodes);
        graph(&mut p).wrapped_mut("children").push(l);
    }

    if bl.unknown_levels > 0 {
        losses.note(format!("buildings: {} damaged buildings without a known number of destruction levels: level 1", bl.unknown_levels));
    }

    if bl.scaled + bl.start_disabled + bl.position_type > 0 {
        losses.note(format!(
            "buildings: TEd has no scale, start_disabled or other position type: {} scaled, {} disabled, {} not lf_relative",
            bl.scaled, bl.start_disabled, bl.position_type
        ));
    }

    if !three_kingdoms {
        losses.note("buildings: surface_mode (landscape / freeform) is not in the binary: freeform, at the binary's heights");
    }

    out.scene = Some(p);
    out.entry = Some(Entry { file_name: row_file_name(&location, row, &ctx.conventions), root: entry });

    // Stage B's files (BOB's terrain: textures, meshes, heights, outlines, the water surface) carried in `decompiled_terrain/` with the
    // fingerprints of what they come from: a decompiled project only approximates BOB's inputs (the heights from the CHMF, the blend map
    // from the DDS, no river splines), so the compile writes them back while their inputs are unchanged (`stage_b::stage_b_files`).
    let (files, _) = super::TileBinary.write(binary).map_err(|e| e.to_string())?;
    {
        use super::stage_b::{CARRIED_DIR, fingerprints, group_of};
        // The rivers as splines to edit (the fingerprints include them: the files are written back while unchanged): the terrain mesh's
        // block, or a Three Kingdoms battle tile's river model, whose z is the scene's (a campaign tile's: the model is drawn, `baked_river`;
        // its splines and their export are not known).
        let place = format!("/{folder}");
        let place = std::path::Path::new(&place);
        let unit = wce_tile::tile_project::height_unit(place);
        let bytes = |name: &str| files.folder.get(name).and_then(|b| b.bytes().ok());
        let baked = bytes("mesh.rigid_model_v2").map(|mesh| (river_nodes(&mesh, extent.1, unit), "the water baked into the terrain mesh"));
        let modelled = || {
            use crate::three_kingdoms::river::{FIT_TOLERANCE, model_rows};
            let model = bytes("river_mesh.wsmodel.rigid_model_v2").filter(|_| !wce_tile::tile_project::is_campaign_tile(place))?;
            Some((
                river_nodes_of(&model_rows(&model, unit as f32)?, None, unit, FIT_TOLERANCE),
                "the river model (its widths; it has no flow, fade or foam)",
            ))
        };
        if let Some(((rivers, splines), from)) = baked.filter(|((rivers, _), _)| !rivers.is_empty()).or_else(modelled)
            && !rivers.is_empty()
        {
            let mut l = layer("Decompiled rivers", "LayerExportType_Normal");
            l.wrapped_mut("children").extend(rivers);
            if let Some(p) = out.scene.as_mut() {
                graph(p).wrapped_mut("children").push(l);
            }

            losses.note(format!("rivers: {} fitted to {from} as splines (the packs have none)", splines.len()));
            out.rivers = splines;
        }

        let mut any = false;
        for (name, data) in files.folder.iter().filter(|(n, _)| group_of(n).is_some()) {
            out.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{name}"), data: data.clone() });
            any = true;
        }

        if any {
            let text = super::carry::text(&fingerprints(&out));
            out.files.push(OpaqueFile {
                path: format!("{CARRIED_DIR}/{}", super::carry::FINGERPRINTS),
                data: wce_tile_model::Blob::Bytes(text.into_bytes().into()),
            });
            losses.note("terrain: BOB's files carried along (written back while the heights, maps, buildings, rivers and water planes are unchanged)");
        }
    }

    // The vegetation files (stage C's: tree and grass lists, procedural BMDs; and the older lists and per-climate emitters the packs
    // ship) carried in `decompiled_vegetation/` with the fingerprints of what they come from, so the compile writes them back while
    // the project's trees, terrain and seeds are unchanged (`stage_c::stage_c_files`).
    if vegetation {
        use super::stage_c::{CARRIED_DIR, FINGERPRINTS, Fingerprints, kind_of};
        let docs = binary.documents.iter().filter(|d| kind_of(&d.name).is_some()).cloned().collect();
        let one = Tile { documents: docs, source_format: binary.source_format, source: binary.source.clone(), ..Default::default() };
        let (files, _) = super::TileBinary.write(&one).map_err(|e| e.to_string())?;
        for (name, data) in files.folder {
            out.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{name}"), data });
        }

        for f in binary.files.iter().filter(|f| kind_of(&f.path).is_some()) {
            out.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{}", f.path), data: f.data.clone() });
        }

        match Fingerprints::of(&out) {
            _ if three_kingdoms => losses.note("vegetation: the tree and grass lists carried along, written back as they are"),
            Ok(f) => {
                out.files.push(OpaqueFile {
                    path: format!("{CARRIED_DIR}/{FINGERPRINTS}"),
                    data: wce_tile_model::Blob::Bytes(f.text().into_bytes().into()),
                });
                losses.note("vegetation: the tree, grass and procedural files carried along (written back while the trees, terrain and seeds are unchanged)");
            }
            Err(e) => losses.note(format!(
                "vegetation: the files carried along without fingerprints ({e}): the compile regenerates them, or keeps them while it can't"
            )),
        }
    }

    // Three Kingdoms' object files (BMD 35) and those no stage reads, carried.
    if three_kingdoms {
        let (objects, others) = carried_objects::carry(&mut out, &files.folder);
        if objects > 0 {
            losses.note("objects (Three Kingdoms): the BMD files carried along");
        }

        if others > 0 {
            losses.note(format!("{others} files the editor does not read carried along"));
        }

        crate::three_kingdoms::objects::carry(&mut out, tk_template.as_ref(), ctx.variant.unwrap_or_default());
    }

    // The carried files in the order the project reader gives them (by path).
    out.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((out, losses))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_three_kingdoms_tile_without_objects_keeps_its_no_go_file_and_what_no_stage_reads() {
        use crate::attila::compile::{CompileContext, compile};
        let conventions = crate::conventions::TileConventions::THREE_KINGDOMS;
        let mut row = rpfm_lib::files::tile_database::tile::Tile::default();
        row.set_location(r"terrain\tiles\battle\set\tile".to_owned());
        row.set_width(1);
        row.set_height(1);
        let mut database = TileDatabase::default();
        database.tiles_mut().push(row);
        let carried = ["bmd_nogo_data.bin", "debug_map.png", "default_procedural_bmd_data.bin"].map(|n| (n, n.as_bytes()));
        let blob = |b: &[u8]| wce_tile_model::Blob::Bytes(b.to_vec().into());
        let files = crate::TileFiles { folder: carried.map(|(n, b)| (n.to_owned(), blob(b))).into(), ..Default::default() };
        let (binary, _) = crate::attila::TileBinary.read(&files).expect("read");
        let ctx = Context { databases: &[database], conventions, ..Default::default() };
        let (mut project, _) = decompile(&binary, "terrain/tiles/battle/set/tile/aa", &ctx).expect("decompile");
        let compiled = |project: &Tile| {
            let (out, notes) = compile(project, &CompileContext { conventions, ..Default::default() }).expect("compile");
            let (files, _) = crate::attila::TileBinary.write(&out).expect("write");
            for (name, bytes) in carried {
                assert_eq!(files.folder[name].bytes().unwrap()[..], *bytes, "{name}");
            }

            assert!(!files.folder.contains_key("building_list"), "Attila's");
            notes.notes.join("; ")
        };
        assert!(!compiled(&project).contains("NOT"));
        let at = [("position", Value::Vec3([1.0; 3])), ("orientation", Value::Euler([0.0; 3])), ("key", s("house"))];
        graph(project.scene.as_mut().unwrap()).wrapped_mut("children").push(node("BUILDING_INSTANCE", at.to_vec()));
        let notes = compiled(&project);
        assert!(notes.contains("1 objects added NOT written: the tile has no bmd_data.bin"), "{notes}");
    }

    #[test]
    fn what_the_game_stands_on_the_ground_is_placed_on_it() {
        use crate::three_kingdoms::objects::tests::{el, transform};
        use rpfm_lib::files::bmd::table::BmdValue::Str;
        let building = |key: &str, mode: &str, at: [f32; 3]| {
            el("BUILDING", vec![("building_key", Str(key.into())), ("height_mode", Str(mode.into()))], vec![transform(at)])
        };
        let of_prefab = [building("a", "BHM_TERRAIN", [10.0, 0.0, 4.0]), building("b", "BHM_PARENT", [10.0, 3.0, 4.0])];
        let tree = el("BMD", vec![], of_prefab.to_vec());
        let ground = |x: f32, z: f32| 50.0 + x + z;
        let mut base = crate::bmd3k::IDENTITY;
        (base[0][3], base[1][3]) = (100.0, 7.0);
        let heights = |ground: Option<&dyn Fn(f32, f32) -> f32>| {
            let mut found = TkObjects::new(None, &[], ground);
            found.add(&tree, TkBase { at: &base, on_ground: false }, 0, None);
            found.objects.iter().map(|o| (o.on_ground, o.matrix[1][3])).collect::<Vec<_>>()
        };
        assert_eq!(heights(Some(&ground)), [(true, 164.0), (false, 10.0)]);
        assert_eq!(heights(None), [(true, 7.0), (false, 10.0)], "a prefab on its own has no ground");

        let of_nested = [building("a", "BHM_PARENT", [0.0; 3]), building("b", "BHM_PARENT", [0.0, 0.0, 2.0])];
        let mut found = TkObjects::new(None, &[], Some(&ground));
        found.add(&el("BMD", vec![], of_nested.to_vec()), TkBase { at: &base, on_ground: true }, 1, None);
        assert_eq!(found.objects.iter().map(|o| o.on_ground).collect::<Vec<_>>(), [true, false], "at the origin of a prefab on the ground");
    }

    #[test]
    fn a_prefab_instances_objects_are_in_a_group_where_it_stands() {
        use crate::three_kingdoms::objects::{Frame, REF_ATTR, placements, tile_reference};
        // a quarter turn about y
        let turned = |x: f32, y: f32, z: f32| [[0.0, 0.0, 1.0, x], [0.0, 1.0, 0.0, y], [-1.0, 0.0, 0.0, z], [0.0, 0.0, 0.0, 1.0]];
        let object = |matrix, on_ground, tree: bool, prefab| {
            let (reference, key) = ("B0".to_owned(), "house".to_owned());
            TkObject { reference, building: !tree, key, matrix, decal: false, on_ground, tree, prefab }
        };
        let mut found = TkObjects::new(None, &[], None);
        for (reference, on_ground) in [("I4", true), ("I5", false)] {
            let matrix = turned(100.0, 7.0, 50.0);
            found.prefabs.push(TkPrefab { reference: reference.to_owned(), name: "farm".to_owned(), matrix, on_ground });
        }

        found.push(object(turned(1.0, 2.0, 3.0), false, false, None));
        found.push(object(turned(104.0, 9.0, 50.0), false, false, Some(0)));
        found.push(object(crate::bmd3k::IDENTITY, true, false, Some(0)));
        found.push(object(turned(100.0, 7.0, 50.0), true, true, Some(1)));

        let nodes = |trees: bool| found.nodes(&Frame::new(2.0), trees, &|n, r| n.set(REF_ATTR, s(r)));
        assert_eq!(nodes(true).len(), 3, "the tree's prefab has its group where trees are shown");
        let mut scene = Node::new("scene");
        scene.children = nodes(false);
        let [house, farm] = &scene.children[..] else { panic!("{:?}", scene.children) };
        let text = |n: &Node, k: &str| n.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        assert_eq!((text(farm, "name"), text(farm, wce_tile::project_files::ON_GROUND_ATTR)), ("farm".to_owned(), "true".to_owned()));
        let pieces = &farm.children[0].children;
        assert_eq!([house, farm, &pieces[0]].map(|n| n.get("flags") == Some(&tk_draggable())), [true, true, false]);
        assert_eq!([&pieces[0], &pieces[1]].map(|n| text(n, "surface_mode")), ["MSM_FREEFORM", "MSM_LANDSCAPE"]);

        // each where its matrix puts it
        let placed = placements(&scene, tile_reference);
        assert_eq!(placed.keys().collect::<Vec<_>>(), ["B0", "I4", "I4:1", "I4:2"].map(|r| format!("bmd_data.bin#{r}")).each_ref());
        let matrices = [&found.objects[0].matrix, &found.prefabs[0].matrix, &found.objects[1].matrix, &found.objects[2].matrix];
        for (p, m) in placed.values().zip(matrices) {
            let (position, euler, _) = Frame::new(2.0).place(m);
            let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
            assert!(near(p.position, position) && near(p.euler, euler), "{p:?} for {position:?} {euler:?}");
        }
    }

    #[test]
    fn only_three_kingdoms_counts_z_from_the_near_edge() {
        let at = |game| {
            let fr = Frame::new(1024.0, 2.0, crate::conventions::TileConventions::of(game).z_from_far_edge);
            (fr.x(10.0), fr.z(10.0))
        };
        use wce_foundation::game::GameProfile;
        assert_eq!(
            [&GameProfile::ATTILA, &GameProfile::ROME_2, &GameProfile::THREE_KINGDOMS].map(at),
            [(20.0, 2028.0), (20.0, 2028.0), (20.0, 20.0)]
        );
    }

    #[test]
    fn three_kingdoms_wall_pieces_by_name() {
        for k in ["prefabs/3k_main_han_city_wall_straight_01.bmd", "3k_main_han_city_wall_gate_01", "3k_citywall_straightwall_stairs"] {
            assert!(tk_is_wall(k), "{k}");
        }

        for k in ["prefabs/3k_main_han_city_barricade_01.bmd", "settlement_towers_40m_01", "3k_cityprop_bamboo_bridge_wide_3a"] {
            assert!(!tk_is_wall(k), "{k}");
        }
    }

    #[test]
    fn a_three_kingdoms_layers_own_tags_are_those_it_overrides_the_battles_with() {
        use rpfm_lib::files::bmd::table::{BmdNode, BmdValue};
        let el = |tag: &str, attrs: Vec<(&str, BmdValue)>, children: Vec<BmdNode>| {
            let mut n = BmdNode::default();
            n.set_tag(tag.to_owned());
            n.set_attributes(attrs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
            n.set_children(children);
            n
        };
        let value = |v: &&str| {
            let mut n = el("value", vec![], vec![]);
            n.set_text(Some(BmdValue::Str((*v).to_owned())));
            n
        };
        let tags = |name: &str, values: &[&str]| {
            el("meta_data_entry", vec![("name", BmdValue::Str(name.to_owned()))], values.iter().map(value).collect())
        };
        let layer = |file: &str, overrides: bool| {
            let path = BmdValue::Str(format!("terrain/tiles/battle/a/{file}"));
            let tags = el("meta_tags", vec![("flags", BmdValue::U64(0b110)), ("mask", BmdValue::U64(0b111))], vec![]);
            el("LAYER_INSTANCE", vec![("path", path), ("unknown_bool", BmdValue::Bool(overrides))], vec![tags])
        };
        let levels = tags("building_level", &["building_level_3", "building_level_5"]);
        let table = el("META_TAG_KEYS", vec![], vec![levels, tags("settlement_district", &["settlement_district_ea"])]);
        let layers = vec![layer("bmd_data.settlement_district_ea.bin", false), layer("bmd_data.override.buildings.bin", true)];
        let main = el("BMD", vec![], vec![table, el("LAYER_INSTANCES", vec![], layers)]);

        assert_eq!(tk_own_tags(&main, "bmd_data.override.buildings.bin"), ["building_level_5", "settlement_district_ea"]);
        assert!(tk_own_tags(&main, "bmd_data.settlement_district_ea.bin").is_empty(), "its tags say which district it is");
        assert!(tk_own_tags(&main, "bmd_data.override.other.bin").is_empty(), "a file the tile does not name");
    }

    #[test]
    fn a_three_kingdoms_tree_list_is_in_scene_units() {
        // A static tree of settlement_city_han_b/small, a tile of 1024 m (2048 units), its z the scene's.
        let list = |three_kingdoms: bool| {
            let mut root = Node::new("TREE_LIST_BIN");
            if three_kingdoms {
                root.set("three_kingdoms", Value::Bool(true));
            }
            let mut t = Node::new("type");
            t.set("key", Value::Str("BattleTerrain/vegetation/trees/maple/maple_n.rigid_model_v2".into()));
            t.set("position", Value::Floats(vec![607.02, 0.82, 765.59]));
            t.set("scale", Value::Floats(vec![0.7]));
            t.set("flags", Value::Ints(vec![0]));
            root.children.push(t);
            tree_nodes(&root, Frame::new(1024.0, 2.0, !three_kingdoms), 128)
        };
        let at = |trees: &ListTrees| match trees.nodes[0].get("position") {
            Some(Value::Vec3(p)) => p.map(f64::from),
            other => panic!("no position: {other:?}"),
        };

        let tk = list(true);
        let p = at(&tk);
        assert!((p[0] - 607.02).abs() < 0.01 && (p[2] - 765.59).abs() < 0.01, "{p:?}");
        assert!((tk.statics[0].0 - 303.51).abs() < 0.01, "the statics are in metres");

        // Attila's lists are metres, twice that in TEd, and z runs from the far edge.
        let p = at(&list(false));
        assert!((p[0] - 1214.04).abs() < 0.01 && (p[2] - 2.0 * (1024.0 - 765.59)).abs() < 0.01, "{p:?}");
        assert_eq!(list_xz_to_metres(true, 0.2), 1.0, "a campaign tile's list is left as it was");
    }

    #[test]
    fn generated_objects_sit_on_the_grid() {
        // density 128: 1 m cells, centres at .5; z counts from the far edge.
        assert!(on_generator_grid(10.5, 300.5, 128));
        assert!(!on_generator_grid(10.5, 300.25, 128));
        assert!(!on_generator_grid(36.131973, 33.204582, 128));
        // density 32: 4 m cells, centres at 2, 6, 10 ...
        assert!(on_generator_grid(6.0, 2.0, 32));
        assert!(!on_generator_grid(6.5, 2.0, 32));
    }

    #[test]
    fn lite_zones_keep_every_flag() {
        // A block of lite houses, others around and between them, two at almost the same place.
        let mut bs = vec![];
        for k in 0..400 {
            let (x, z) = (f64::from(k % 20) * 7.3, f64::from(k / 20) * 5.1);
            bs.push((x, z, x > 40.0 && x < 100.0 && z > 20.0 && (k % 7 != 0)));
        }

        bs.push((60.0, 30.0, true));
        bs.push((60.1, 30.0, false));
        let (zones, wrong) = lite_zones(&bs);
        assert_eq!(wrong, 0);
        assert!(!zones.is_empty());
        for &(x, z, lite) in &bs {
            assert_eq!(zones.iter().any(|p| inside(p, x, z)), lite, "({x}, {z})");
        }

        // All lite: one rectangle; none lite: no zone.
        let all = bs.iter().map(|&(x, z, _)| (x, z, true)).collect::<Vec<_>>();
        assert_eq!(lite_zones(&all).0.len(), 1);
        let none = bs.iter().map(|&(x, z, _)| (x, z, false)).collect::<Vec<_>>();
        assert!(lite_zones(&none).0.is_empty());
    }

    fn prop(m: [f64; 16], decal: bool) -> Node {
        let mut r = Node::new("record");
        r.set("transform", Value::Floats(m.to_vec()));
        r.set("is_decal", i(i64::from(decal)));
        for k in ["scale_x", "scale_y", "scale_z"] {
            r.set(k, Value::Float(1.0));
        }

        r
    }

    #[test]
    fn prop_frames() {
        // A turn about y by a: the record's rows are the rotation's (F A^T F with A a turn about y is A).
        let a: f64 = 0.4;
        let (c, sn) = (a.cos(), a.sin());
        let m = [c, 0.0, sn, 0.0, 0.0, 1.0, 0.0, 0.0, -sn, 0.0, c, 0.0, 10.0, 0.5, 30.0, 1.0];
        let n = prop_node(&prop(m, true), "k", Frame::new(100.0, 2.0, true), true);
        assert_eq!(n.get("position").and_then(Value::as_vec3), Some([20.0, 1.0, 140.0]));
        let o = n.get("orientation").and_then(Value::as_vec3).unwrap();
        assert!((o[0] - r32(a)).abs() < 1e-6 && o[1].abs() < 1e-6 && o[2].abs() < 1e-6, "{o:?}");

        // A simple mesh of the same turn has its z row negated (f = F).
        let mm = [c, 0.0, sn, 0.0, 0.0, 1.0, 0.0, 0.0, sn, 0.0, -c, 0.0, 10.0, 0.5, 30.0, 1.0];
        let n = prop_node(&prop(mm, false), "k", Frame::new(100.0, 2.0, true), true);
        let o = n.get("orientation").and_then(Value::as_vec3).unwrap();
        assert!((o[0] - r32(a)).abs() < 1e-6 && o[1].abs() < 1e-6 && o[2].abs() < 1e-6, "{o:?}");
        assert_eq!(n.get("scale").and_then(Value::as_vec3), Some([2.0, 2.0, 2.0]));
    }

    #[test]
    fn blend_map_reduces_back() {
        // Every group weight and index pattern of a small grid; BOB's reduction of the weights gives them back.
        let (w, h) = (16u32, 16u32);
        let (mut bl, mut ix) = (vec![], vec![]);
        for p in 0..(w * h) {
            let groups = [p * 37 % 256, p * 11 % 97, (p * 5) % 61, if p % 3 == 0 { 0 } else { p % 255 }];
            bl.extend(groups.map(|v| v as u8));
            ix.extend([0, 85, 170, 255].map(|v: u32| ((v + p * 13) % 256) as u8));
        }

        let mut binary = Tile::default();
        for (kind, px) in [(MapKind::BlendTexture, bl.clone()), (MapKind::IndexTexture, ix.clone())] {
            binary.maps.push(TileMap { kind, index: 0, raster: Raster { width: w, height: h, channels: 4, samples: Samples::U8(px) } });
        }

        let r = blend_map(&binary).expect("blend map");
        let Samples::U16(out) = &r.samples else { panic!("not u16") };
        for p in 0..(w * h) as usize {
            let wt = &out[16 * p..16 * p + 16];
            assert_eq!(wt.iter().map(|&v| u32::from(v)).sum::<u32>(), 65535);
            let total = (0..4).map(|g| f64::from(bl[4 * p + g])).sum::<f64>();
            for g in 0..4 {
                let v = &wt[4 * g..4 * g + 4].iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
                let sum = v.iter().sum::<f64>();
                if total > 0.0 {
                    // The group's share of the total, as blend.dds normalised.
                    assert!((sum / 65535.0 - f64::from(bl[4 * p + g]) / total).abs() < 1e-3, "pixel {p} group {g}");
                }

                if sum > 100.0 {
                    let t = (v[1] + 2.0 * v[2] + 3.0 * v[3]) / sum / 3.0 * 255.0;
                    assert!((t - f64::from(ix[4 * p + g])).abs() < 0.6, "pixel {p} group {g}: {t} / {}", ix[4 * p + g]);
                }
            }
        }
    }

    #[test]
    fn ground_type_map_paints_what_the_groups_do_not_give() {
        // 4 x 4 inner pixels in a 1-pixel border: red (grass) everywhere, but one pixel the binary has as deep water and one where green
        // (road) is strongest.
        let (w, h) = (6u32, 6u32);
        let mut bl = [200u8, 50, 0, 5].repeat((w * h) as usize);
        bl[4 * (2 * 6 + 3)..4 * (2 * 6 + 3) + 4].copy_from_slice(&[50, 200, 0, 5]);
        let mut gt = vec![1u8; 16];
        gt[5] = 6;
        gt[6] = 8;
        let mut binary = Tile::default();
        binary.maps.push(TileMap {
            kind: MapKind::BlendTexture,
            index: 0,
            raster: Raster { width: w, height: h, channels: 4, samples: Samples::U8(bl) },
        });
        binary.maps.push(TileMap {
            kind: MapKind::GroundType,
            index: 0,
            raster: Raster { width: 4, height: 4, channels: 1, samples: Samples::U8(gt) },
        });
        let (r, painted) = ground_type_map(&binary, [1, 8, 2, 0], w, h);
        assert_eq!(painted, 1);
        let Samples::U8(px) = &r.samples else { panic!("not u8") };
        // Inner (1, 1) of the border is pixel 2 * 6 + 2: deep water, blue; (2, 1), road from the green group, unpainted.
        assert_eq!(&px[4 * (2 * 6 + 2)..4 * (2 * 6 + 2) + 4], &[0, 0, 255, 255]);
        assert_eq!(&px[4 * (2 * 6 + 3)..4 * (2 * 6 + 3) + 4], &[0, 0, 0, 255]);
        assert_eq!(&px[0..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn capture_circle_from_the_list() {
        let mut list = Node::new("CAPTURE_LOCATION_SET");
        let mut l = Node::new("CAPTURE_LOCATION");
        for (k, v) in [
            ("radius", "7.500000"),
            ("position_x", "569.485779"),
            ("position_y", "449.696472"),
            ("valid_for_min_num_players", "2"),
            ("valid_for_max_num_players", "8"),
            ("capture_point_type_v2", "CAPTURE_LOCATION_MINOR"),
            ("capture_point_list", "569.544983,454.443054"),
            ("database_key", "capture_point_tower_only"),
            ("flag_facing", "-0.309017,0.951057"),
        ] {
            l.set(k, s(v));
        }

        list.children.push(l);
        let caps = xml_captures(&list);
        assert_eq!(caps.len(), 1);
        let n = capture_node(&caps[0], "capture_point_1", Frame::new(1024.0, 2.0, true));
        // The instance at the circle's centre, the flag at the list's position.
        let p = n.get("position").and_then(Value::as_vec3).unwrap();
        let f = n.get("flag_position").and_then(Value::as_vec3).unwrap();
        assert!((p[0] - 1139.089966).abs() < 1e-3 && (p[2] - 1139.113892).abs() < 1e-3, "{p:?}");
        assert!((p[0] + f[0] - 1138.971558).abs() < 1e-3 && (p[2] + f[2] - 1148.607056).abs() < 1e-3, "{f:?}");
        assert_eq!(n.get("flag_facing").and_then(Value::as_f64), Some(r32(4.39823)));
        let boundary = &n.wrapped("children")[0];
        assert_eq!(boundary.get("radius").and_then(Value::as_f64), Some(15.0));
        assert_eq!(boundary.wrapped("points").len(), 20);
    }
}
