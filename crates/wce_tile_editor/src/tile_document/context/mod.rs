//! The open tile in the context of a battle map (`wce_tile::battle_map::context`): the tiles around it (their terrain with the game's terrain
//! shaders, buildings, trees, decals, lights, effects, rivers) and the map's low-frequency ground, in the open tile's own frame, streamed in
//! chunks around a focus point (the camera's). Read-only: nothing of it can be picked or edited.
//!
//! As the game draws a battle: one LF height map for the whole map (`LfMap`, the map's LF laid into the open frame) under every terrain, each
//! tile's own heights in its vertices. So a placement is its tile's heights buffer and material turned and moved by a world matrix (the blend
//! shader turns the maps with its rotation index), and each distinct tile is opened once (`template`, cached on disk by `cache`).
//!
//! Chunks of CHUNK x CHUNK map cells own the placements whose origin cell they hold and the cells nobody covers; each is drawn at a level of
//! detail by its distance from the focus (`stream`): near everything, mid the tiles' coarse heights, low-resolution material, buildings and
//! rivers, ground the same without the buildings and with a smaller material, far the LF ground alone (a placement's rectangle of it), and
//! past the rings blocks of BLOCK x BLOCK chunks in one piece, with their tiles' ground merged out to the ground ring and the LF past it. Every cell has one owner at any level, so the levels never overlap.
//!
//! Heights (ASSUMPTION, see the module docs of `context` in wce_tile for the game's formula): the game puts every tile on the map's LF
//! (`LF * 3000 - 20 + the tile's height`). The open tile's ground is drawn on it too, relative to the median LF under it (its objects and
//! picking keep its own heights: off by the LF's variation under it, which the report gives; the game lifts each of them by the LF at its own
//! x, z, and so are Three Kingdoms' objects drawn: `MapFacts::context_lifts_objects`); the neighbours' objects are lifted as the game lifts
//! them, each by its kind and position type (`map_object`, wce_tile's `MapObject::lift`, Linux
//! `BATTLE_MAP_DEFINITION::adjust_object_heights`): with what the editor reads, all by the LF at their position.

pub mod cache;
pub mod custom_mesh;
pub mod stream;
pub mod template;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::lf_derive::LfDerive;
use wce_scene::render_scene::{
    LfMap, LfSamples, Payload, RenderScene, Terrain, TerrainImage, TerrainMaterial, TkGround, Water, WaterVertex,
};
use wce_tile::battle_map::context::{Affine2, CELL, LfField, Lift, MapObject, MapPlacement, PlacedMap, PositionType, SEA_LF_HEIGHT, Spot};
use wce_tile::tile_project::TileProject;

use super::{MATERIAL_IDS, NORMAL_IDS, next_id};
use crate::terrain_bake::TerrainLook;
use crate::terrain_material::{retexture, terrain_normal_image};
use wce_formats::tile_climate::ClimateList;

use crate::climate_db::effective_climates;
use template::{BOX_ABOVE, BOX_BELOW, Grid, SKIRT, Template, mean_of_material};
use wce_formats::tile_entry::TileTextureGroup;
use wce_vfs::files::Files;

pub use stream::{ChunkChange, ChunkKey, Lod, StreamStats, Streamer};
pub use wce_tile::sources::tile_dir;

/// Map cells a side of a chunk.
pub const CHUNK: i32 = 8;

/// Chunks a side of a block ([`Lod::Block`], [`Lod::Merged`]).
pub const BLOCK: i32 = 8;

/// The largest distant square ([`Lod::Distant`], blocks a side) that keeps its custom-mesh tiles (the cliffs; casting no shadow).
/// Further, their cells are sea bed, a cell or two at hundreds of cells off: capture A's camera spent 13 ms a frame on the whole
/// map's cliffs once the far ring reached the far plane (7.7 ms without them, 10.1 ms with the 2 x 2 squares'; F1's coasts unchanged).
const DISTANT_CUSTOM: i32 = 2;

/// How far a block's blend box reaches past its heights (scene units).
const BLOCK_BOX: f64 = 500.0;

/// Texels of a block's colour a cell.
const BLOCK_TEXELS: i32 = 4;

/// The sea bed in a block, as a baked material stores it: dark, as the sea tiles' own ground is. ASSUMPTION: one colour for all of them.
const SEA_BED: [u8; 4] = [46, 54, 66, 255];

/// The most texels a side of the LF normal map.
const LF_NORMAL_SIDE: i32 = 4096;

/// How far the plain ground's blend box reaches past its rectangle (scene units): next to the tiles of a chunk, and in the far ring (where
/// the depth the blend shader reads its positions from is coarser: a thinner margin left lines of pixels to no box, drawn black).
const PLAIN_MARGIN: f64 = 2.0;
const FAR_MARGIN: f64 = 16.0;

/// Whether a tile location is of the `sea` set (`terrain\tiles\battle\sea\...`; not `sea_coast` and the others).
fn is_sea_set(location: &str) -> bool {
    location.split(['\\', '/']).filter(|s| !s.is_empty()).nth(3).is_some_and(|set| set.eq_ignore_ascii_case("sea"))
}

/// How far above the sea (metres) the land LF under a sea tile may be for the tile to go on the sea's LF (`Frame::on_sea_lf`): the cliff
/// coasts' sea tiles' medians are -14 .. -20 m, TDD's Long Lake's 626 m (its lowest too); the lowest sample under the tile is compared.
const SEA_LF_REACH: f64 = 10.0;

/// How deep a custom-mesh tile's floor lies under the sea (metres): see `Frame::place`.
const FLOOR_DEPTH: f64 = 40.0;

/// How far under the land LF a campaign map's cliff floor lies where it is land (metres): under the cliff mesh's top, on the LF too.
const CAMPAIGN_FLOOR_UNDER: f64 = 2.0;

/// What to build.
#[derive(Clone)]
pub struct ContextRequest {
    pub map: Arc<PlacedMap>,
    pub spot: Spot,

    /// The open tile's size in cells and its scene units per metre. No cells (0, 0): the map's own frame (the Terrain tool), its origin at
    /// `spot` with the map's axes (x along the columns, z up the rows), nothing left out and the heights measured from the sea.
    pub cells: (i32, i32),
    pub unit: f64,

    /// The open tile's mask (`MapPlacement::mask`): the cells it leaves out are drawn from the tiles that lie there.
    pub mask: Option<Arc<[bool]>>,

    /// The open tile's objects are drawn on the LF too (`MapFacts::context_lifts_objects`).
    pub lifts_objects: bool,

    /// The rings around the focus, in cells: everything, the mid level, the tiles' ground, the LF ground.
    pub near: i32,
    pub mid: i32,
    pub ground: i32,
    pub far: i32,

    /// The kit's raw_data folder (the tile database's settings).
    pub raw_root: PathBuf,

    /// The raw_data folders a placement's tile is looked for in, the first that has it wins (`wce_tile::sources`: the projects, then the
    /// Assembly Kits), then the `provider` (the packs); without a provider `raw_root` after them.
    pub tile_roots: Vec<PathBuf>,

    /// The game's Assembly Kit with the tiles (`TileProject::game_kit`): the neighbours' trees are generated with its parameters when
    /// `raw_root`'s kit has none (the projects' kit layout).
    pub game_kit: Option<PathBuf>,
    pub look: TerrainLook,
    pub trees: bool,
    /// The tiles' grass as well (generated as the game does, drawn in the near ring): the battle as the game shows it (the Cinematic
    /// tool's ground). Off in the editing views, where it is the open tile's alone.
    pub grass: bool,

    /// The ground ring's material is baked (`Template::bake_far`), and blocks draw the far ground (Attila's and Rome 2's renderers have a
    /// pass for baked materials; Three Kingdoms' has none, and does without: `Streamer::new`).
    pub bake_ground: bool,

    /// The material the LF ground's plain one is made from (the open tile's; else the first neighbour's), and its tile's texture groups
    /// (to give it other climates' textures).
    pub plain: Option<Arc<TerrainMaterial>>,
    pub groups: Option<TileTextureGroup>,

    /// The folder of the cached templates (none: always open the tiles).
    pub cache: Option<PathBuf>,

    /// The fallback when no root has a placement's tile: makes its folder from the packs (decompiled into the kit's layout) from its
    /// location and variation.
    pub provider: Option<TileProvider>,
}

/// An open tile's mask for its request ([`ContextRequest::mask`]).
pub fn open_mask(p: &TileProject) -> Option<Arc<[bool]>> {
    let extent = (f64::from(p.info.cells_x) * CELL, f64::from(p.info.cells_y) * CELL);
    template::Mask::of(p.entry.as_ref(), extent).map(|m| m.cells.into())
}

/// Makes a tile's folder from its location and variation (see [`ContextRequest::provider`]).
pub type TileProvider = Arc<dyn Fn(&str, &str) -> Result<PathBuf, String> + Send + Sync>;

/// A tile location, variation and climate.
pub type TileKey = (Arc<str>, Arc<str>, String);

/// A plain material's base and its id.
type PlainBase = (Option<Arc<TerrainMaterial>>, u64);

/// The plain materials by grid size, far ring or not, and climate.
type Plains = HashMap<(i32, i32, bool, u8), Arc<TerrainMaterial>>;

/// What a chunk or a block is built from: a placement's tile (none when it could not be opened), whether a placement's tile is a custom-mesh
/// one, and a ground texture's mean colour.
pub struct BlockSource<'a> {
    pub template: &'a dyn Fn(usize) -> Option<Arc<Template>>,
    pub is_custom: &'a dyn Fn(usize) -> bool,
    pub mean: &'a dyn Fn(&str) -> Option<[f32; 3]>,

    /// Whether a chunk is drawn by a block at the moment.
    pub in_block: &'a dyn Fn(ChunkKey) -> bool,

    /// The tiles' own heights over the LF at a map cell point, when known without opening them (a campaign map's far material's
    /// relief): the unpainted blocks' ground.
    pub relief: &'a dyn Fn(f64, f64) -> Option<f32>,

    /// Calls `each` with the placements in order (until it says stop), their tiles opened ahead of it side by side: the far bake's, one
    /// by one, took 85 of a cold campaign map's 123 s (`Shared::open_ahead`). Where tiles are opened as they come, just the loop.
    pub open_ahead: &'a dyn Fn(&[usize], &mut dyn FnMut(usize) -> bool),
}

/// A cell no placement gives a climate.
const NO_CLIMATE: u8 = u8::MAX;

/// A campaign map's far material as the game's terrain resolve reads it (`s_far_diffuse_map`, `s_far_normal_map`: docs/re/terrain.md,
/// "Far blend"): the whole map's ground in one square image over the map's rectangle, row 0 its north edge. The game's are 8192 a side,
/// made at load (RenderDoc, capture A) on its D3D build, 4096 on its GL build (`TERRAIN_SCENE_NODE::create_terrain_view_textures`); `size`
/// here.
#[derive(Clone, Debug, Default)]
pub struct FarMap {
    pub size: u32,

    /// RGBA8 rows: the colour as the tiles' far bakes store it (the square root of the linear colour: the shader squares it), the alpha
    /// their detail byte.
    pub diffuse: Arc<Vec<u8>>,

    /// RGBA8 rows: the normal as the game packs it (alpha its x, green its up component, red and blue 255; the shader makes the third).
    pub normal: Arc<Vec<u8>>,

    /// The tiles' own heights over the LF (scene units; 0 where no tile is): the far blocks' relief without opening their tiles.
    pub relief: Arc<Vec<f32>>,
}

impl FarMap {
    /// The relief at a map cell point (x right, y down: the map's cells over its width and height), bilinear.
    pub fn relief_at(&self, x: f64, y: f64, w: u32, h: u32) -> f32 {
        let n = self.size as usize;
        if n == 0 || self.relief.len() < n * n {
            return 0.0;
        }
        let (u, v) = (
            (x / f64::from(w) * n as f64 - 0.5).clamp(0.0, (n - 1) as f64),
            (y / f64::from(h) * n as f64 - 0.5).clamp(0.0, (n - 1) as f64),
        );
        let (i, j) = (u.floor() as usize, v.floor() as usize);
        let (i1, j1) = ((i + 1).min(n - 1), (j + 1).min(n - 1));
        let (fu, fv) = ((u - i as f64) as f32, (v - j as f64) as f32);
        let r = |a: usize, b: usize| self.relief[b * n + a];
        let top = r(i, j) + (r(i1, j) - r(i, j)) * fu;
        let bottom = r(i, j1) + (r(i1, j1) - r(i, j1)) * fu;
        top + (bottom - top) * fv
    }
}

/// A heights buffer the terrains of a size share.
type Heights = Arc<Vec<f32>>;

/// A 4 x 4 of the frame transform: x' = a x + b z + c, z' = d x + e z + f, y + dy.
fn matrix(a: &Affine2, dy: f32) -> Float4x4 {
    let m = &a.m;
    let mut r = Float4x4::IDENTITY;
    r.m[0] = [m[0][0] as f32, 0.0, m[0][1] as f32, m[0][2] as f32];
    r.m[1][3] = dy;
    r.m[2] = [m[1][0] as f32, 0.0, m[1][1] as f32, m[1][2] as f32];
    r
}

/// The bounding rectangle of a frame rectangle's image: x0, z0, x1, z1.
fn bounds(a: &Affine2, x0: f64, z0: f64, x1: f64, z1: f64) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (x, z) in [(x0, z0), (x1, z0), (x0, z1), (x1, z1)] {
        let (px, pz) = a.apply(x, z);
        b = [b[0].min(px), b[1].min(pz), b[2].max(px), b[3].max(pz)];
    }

    b
}

/// A mesh instance's POSITION5..7 as a tree's untilted matrix (rows), when they are one: a 3 x 3 part that is not degenerate.
fn untilted(rows: &[[f32; 4]; 3]) -> Option<Float4x4> {
    let r = |i: usize, j: usize| f64::from(rows[i][j]);
    let det = r(0, 0) * (r(1, 1) * r(2, 2) - r(1, 2) * r(2, 1)) - r(0, 1) * (r(1, 0) * r(2, 2) - r(1, 2) * r(2, 0))
        + r(0, 2) * (r(1, 0) * r(2, 1) - r(1, 1) * r(2, 0));
    if det.abs() < 1e-9 {
        return None;
    }

    let mut m = Float4x4::IDENTITY;
    m.m[..3].copy_from_slice(rows);
    Some(m)
}

/// What a neighbour's entity is to the game's height adjustment (`MapObject::lift`, Linux `BATTLE_MAP_DEFINITION::adjust_object_heights`),
/// from what the editor has. tile.ted has no position type: TEd exports every building `lf_relative`, the binary tiles of the packs have
/// no other (the decompile reports any other as a loss), so a model is an `lf_relative` building (a prop model is lifted the same). The
/// decals are props whose `clamp_to_surface` TEd and the compile write false (so the battle's square does not matter: `lift(false)`), the
/// lights `lf_relative` (version 3 markers, the compile's 1). Grass, trees and rivers are not in the game's lists: generated on, or part of,
/// the tile's ground, whose own heights they already have, so they take the LF as the ground does.
fn map_object(p: &Payload) -> MapObject {
    match p {
        Payload::Decal(_) => MapObject::Prop { clamp_to_surface: false },
        Payload::VfxEmitter(_) => MapObject::ParticleEmitter,
        Payload::PointLight(_) => MapObject::PointLight { lf_relative: true },
        _ => MapObject::Building(PositionType::LfRelative),
    }
}

/// The x, z of an entity's position.
fn position(m: &Float4x4) -> (f64, f64) {
    (f64::from(m.m[0][3]), f64::from(m.m[2][3]))
}

/// A field of the map (its LF, its sea LF) in the open frame, on the field's own lattice (the frame's axes are the map's turned by whole
/// quarter turns, so its samples are the map's pixels): `LF * height - VERTICAL_OFFSET` m, relative to the median LF under the open tile.
/// `k`: the frame's z stretch (its z step is the x step times it).
#[allow(clippy::too_many_arguments)]
fn lf_map(
    map: &PlacedMap,
    f: Option<&LfField>,
    height: f64,
    from_map: &Affine2,
    to_map: &Affine2,
    lf_level: f64,
    unit: f64,
    k: f64,
    campaign: bool,
) -> Option<LfMap> {
    let vertical_offset = map.vertical_offset;
    let f = f.filter(|f| f.w > 1 && f.h > 1)?;
    let (ppx, ppy) = (f64::from(f.w) / f64::from(map.width), f64::from(f.h) / f64::from(map.height));
    let s = CELL / ppx;
    let sz = s * k;
    let mut b = bounds(from_map, 0.0, 0.0, f64::from(f.w - 1) / ppx, f64::from(f.h - 1) / ppy);
    // A campaign map's game LF has two samples a cell, the field's box averages (main_attila: the field eight a cell, the game's texture
    // 4064 x 2882, BOB's 4 x 4 `lf_height_map_lq.dds`, `campaign_level`), and the terrain shader puts its texel k at k / 2 cells: the
    // mean of samples 4k .. 4k + 3, centred a sample and a half further on. The samples move back by that (3/16 of a cell, north-west),
    // so a point's height is the game's: at the main_attila coast below capture A's camera, eleven points off by 6.8 m rms on the field's
    // own lattice, 3.0 m with it moved so (the best fit then 1/16 of a cell further south, 1.2 m: not explained).
    // `shift` (samples) takes a node back to its own sample.
    let mut shift = (0.0, 0.0);
    if campaign && ppx > 2.0 && ppy > 2.0 {
        let (dx, dy) = ((ppx / 2.0 - 1.0) * 0.5 / ppx, (ppy / 2.0 - 1.0) * 0.5 / ppy);
        let (a, o) = (from_map.apply(-dx, -dy), from_map.apply(0.0, 0.0));
        let (ox, oz) = (a.0 - o.0, a.1 - o.1);
        b = [b[0] + ox, b[1] + oz, b[2] + ox, b[3] + oz];
        shift = (dx * ppx, dy * ppy);
    }
    let (nx, nz) = (((b[2] - b[0]) / s).round() as i32 + 1, ((b[3] - b[1]) / sz).round() as i32 + 1);
    // The frame lays the field's samples out one to one (the Terrain tool's: the map's own frame, rows the other way up): the field's
    // samples themselves, shared (the campaign's LF is 375 MB), else resampled.
    let sample = |i: f64, j: f64| {
        let (cx, cy) = to_map.apply(b[0] + i * s, b[1] + j * sz);
        (cx * ppx + shift.0, cy * ppy + shift.1)
    };
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    let same_size = u32::try_from(nx).ok() == Some(f.w) && u32::try_from(nz).ok() == Some(f.h);
    let last_y = f64::from(f.h - 1);
    let shared = if !same_size {
        None
    } else if near(sample(0.0, 0.0), (0.0, last_y)) && near(sample(1.0, 0.0), (1.0, last_y)) && near(sample(0.0, 1.0), (0.0, last_y - 1.0))
    {
        Some(true)
    } else if near(sample(0.0, 0.0), (0.0, 0.0)) && near(sample(1.0, 0.0), (1.0, 0.0)) && near(sample(0.0, 1.0), (0.0, 1.0)) {
        Some(false)
    } else {
        None
    };

    if let Some(flip) = shared {
        let mut lf = LfMap {
            x0: b[0] as f32,
            z0: b[1] as f32,
            step: s as f32,
            step_z: sz as f32,
            nx,
            nz,
            values: LfSamples::shared(f.values.clone(), flip),
            scale: (height / unit) as f32,
            offset: ((vertical_offset + lf_level) / unit) as f32,
            id: next_id(&NORMAL_IDS),
            ..Default::default()
        };

        lf_normals(&mut lf);
        return Some(lf);
    }

    let field = f.values.read();
    let mut values = vec![0u16; (nx * nz) as usize];
    values.par_chunks_mut(nx as usize).enumerate().for_each(|(j, row)| {
        for (i, v) in row.iter_mut().enumerate() {
            let (cx, cy) = to_map.apply(b[0] + i as f64 * s, b[1] + j as f64 * sz);
            let (px, py) = ((cx * ppx + shift.0).clamp(0.0, f64::from(f.w - 1)), (cy * ppy + shift.1).clamp(0.0, f64::from(f.h - 1)));
            let (x0, y0) = (px.floor() as u32, py.floor() as u32);
            let (x1, y1) = ((x0 + 1).min(f.w - 1), (y0 + 1).min(f.h - 1));
            let (fx, fy) = (px - f64::from(x0), py - f64::from(y0));
            let at = |x: u32, y: u32| f64::from(field[(y * f.w + x) as usize]);
            let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
            let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
            *v = (top * (1.0 - fy) + bottom * fy).round() as u16;
        }
    });
    drop(field);

    let mut lf = LfMap {
        x0: b[0] as f32,
        z0: b[1] as f32,
        step: s as f32,
        step_z: sz as f32,
        nx,
        nz,
        values: LfSamples::new(values),
        scale: (height / unit) as f32,
        offset: ((vertical_offset + lf_level) / unit) as f32,
        id: next_id(&NORMAL_IDS),
        ..Default::default()
    };

    lf_normals(&mut lf);
    Some(lf)
}

/// The LF map's normals as the blend shader reads `s_lf_normal_map`: at uv = (x, -z) / normal_world, wrapping, so the image lays the map's
/// normals around a torus of that size; .a = x, .g = -z of the unit normal * 0.5 + 0.5.
/// A campaign map's drawn LF: `derive`'s view of the field (`wce_scene::lf_derive`: the land's box averages, the sea pass's read), laid
/// out as the Terrain tool's frame lays a field (the map's own frame, rows the other way up); none in another frame (a tile's context
/// turned or moved: it keeps the field's own, `lf_map`).
#[allow(clippy::too_many_arguments)]
fn derived_lf(
    map: &PlacedMap,
    f: Option<&LfField>,
    height: f64,
    from_map: &Affine2,
    to_map: &Affine2,
    lf_level: f64,
    unit: f64,
    k: f64,
    derive: LfDerive,
) -> Option<LfMap> {
    let f = f.filter(|f| f.w > 1 && f.h > 1)?;
    let (vw, vh) = derive.size(f.w, f.h);
    let (ppx, ppy) = (f64::from(vw) / f64::from(map.width), f64::from(vh) / f64::from(map.height));
    let (s, b) = (CELL / ppx, bounds(from_map, 0.0, 0.0, f64::from(vw - 1) / ppx, f64::from(vh - 1) / ppy));
    let sz = s * k;
    let at_node = |i: f64, j: f64| {
        let (cx, cy) = to_map.apply(b[0] + i * s, b[1] + j * sz);
        (cx * ppx, cy * ppy)
    };
    let near = |a: (f64, f64), c: (f64, f64)| (a.0 - c.0).abs() < 1e-3 && (a.1 - c.1).abs() < 1e-3;
    let last = f64::from(vh - 1);
    if !(near(at_node(0.0, 0.0), (0.0, last)) && near(at_node(1.0, 0.0), (1.0, last)) && near(at_node(0.0, 1.0), (0.0, last - 1.0))) {
        return None;
    }

    let field = f.values.read();
    let (fw, fh) = (f.w, f.h);
    let at = |x: i64, y: i64| f64::from(field[(y.clamp(0, i64::from(fh) - 1) * i64::from(fw) + x.clamp(0, i64::from(fw) - 1)) as usize]);
    let mut values = vec![0u16; (vw * vh) as usize];
    values.par_chunks_mut(vw as usize).enumerate().for_each(|(jv, row)| {
        let j = i64::from(vh) - 1 - jv as i64;
        for (i, v) in row.iter_mut().enumerate() {
            *v = derive.sample(&at, fw, fh, i as i64, j).round() as u16;
        }
    });
    drop(field);

    let mut lf = LfMap {
        x0: b[0] as f32,
        z0: b[1] as f32,
        step: s as f32,
        step_z: sz as f32,
        nx: vw as i32,
        nz: vh as i32,
        values: LfSamples::new(values),
        scale: (height / unit) as f32,
        offset: ((map.vertical_offset + lf_level) / unit) as f32,
        id: next_id(&NORMAL_IDS),
        ..Default::default()
    };
    lf_normals(&mut lf);
    Some(lf)
}

/// A campaign map's LF normals as the game binds them to its terrain (`s_lf_normal_map`: `terrain/campaigns/<map>/lf_normal.dds`, BOB's
/// DXT5 of the kit's `normal.dds`, 8128 x 5764 on main_attila, R 255, G the normal's z, B 0, A its x; RenderDoc, capture A, every blend
/// draw): an authored map with detail the LF has not, not the LF's slopes. The kit's file first (its R and G the x and z, B up), else
/// the packs'; read at its second mip (two texels a cell, the LF view's) into `lf`'s normal image, texel by texel at the point
/// `normal_texel` takes. Whether it was found; logs how its components follow the LF's own slopes (their correlation over the map).
/// DEVIATION: an LF stroke's texels are made again from the heights (the renderer's `normal_texel`), not from the file.
///
/// Rome 2's campaign maps ship no `lf_normal.dds`: their normal map is in chunks, `terrain/campaigns/<map>/normals/normal_N.dds`
/// ([`chunk_mosaic`]); without them the LF's own slopes stay, which lack the map's relief (Rome 2's capture A: the game's G-buffer normals
/// show the ridges and valleys, the editor's then only the tiles' detail).
fn game_lf_normals(lf: &mut LfMap, to_map: &Affine2, map: &PlacedMap, raw_root: &Path, files: Option<&dyn Files>) -> bool {
    // The folder (a map of the packs is listed as `campaigns/<folder> (game files)`).
    let name = map.name.rsplit(['/', '\\']).next().unwrap_or(&map.name);
    let name = name.split(" (").next().unwrap_or(name);
    let kit = raw_root.join("terrain/campaigns").join(name).join("normal.dds");
    let read = |b: Vec<u8>| wce_formats::dds_decode::dds_decode_mip(&b, 1).ok();
    let (img, x_channel, from) = match std::fs::read(&kit) {
        Ok(b) => (read(b), 0usize, kit.display().to_string()),
        Err(_) => {
            let path = format!("terrain/campaigns/{name}/lf_normal.dds");
            match files.map(|f| f.read(&path)) {
                Some(Ok(b)) => (read(b.to_vec()), 3usize, path),
                _ => {
                    let Some((f, field)) = files.zip(map.lf.as_ref()) else { return false };
                    let m = chunk_mosaic(f, name, field.w, field.h);
                    // No file at all: the game binds `terrain/textures/common/flat_normal.dds` (`TERRAIN_SCENE_NODE::register_needed`),
                    // so the ground is lit flat, not by its slopes.
                    if m.is_none() && f.read(&format!("terrain/campaigns/{name}/normals/normal_0.dds")).is_err() {
                        let (w, h) = lf.normal_size();
                        let px = [255u8, 255, 0, 128].repeat((w * h) as usize);
                        lf.normal = TerrainImage { w: w as u32, h: h as u32, rgba: Some(Arc::new(px)) };
                        wce_foundation::log::info(format!("map context: {name} has no LF normal map: the ground lit flat, as the game's"));
                        return true;
                    }
                    if m.is_none() && f.read(&format!("terrain/campaigns/{name}/normals/normal_0.dds")).is_ok() {
                        wce_foundation::log::warn(format!(
                            "map context: {name}'s normal chunks are not a grid of 576-pixel chunks over its {} x {} LF",
                            field.w, field.h
                        ));
                    }
                    (m, 3usize, format!("terrain/campaigns/{name}/normals"))
                }
            }
        }
    };
    let Some(img) = img else { return false };
    wce_foundation::log::info(format!("map context: {name}'s LF normals from {from} ({} x {})", img.w, img.h));
    let (iw, ih) = (img.w as usize, img.h as usize);
    let (mw, mh) = (f64::from(map.width.max(1)), f64::from(map.height.max(1)));
    let (w, h) = lf.normal_size();
    let k = lf.normal_k.max(1);
    let (s, sz) = (lf.step * k as f32, lf.dz() * k as f32);
    let (wx, wz) = (w as f32 * s, h as f32 * sz);
    let old = lf.normal.rgba.clone();
    let mut px = vec![0u8; (w * h * 4) as usize];
    px.par_chunks_mut((w * 4) as usize).enumerate().for_each(|(r, row)| {
        for c in 0..w as usize {
            let (u, t) = ((c as f32 + 0.5) / w as f32, (r as f32 + 0.5) / h as f32);
            let x = lf.x0 + (u * wx - lf.x0).rem_euclid(wx);
            let z = lf.z0 + (-t * wz - lf.z0).rem_euclid(wz);
            let (mx, my) = to_map.apply(f64::from(x), f64::from(z));
            let fx = ((mx / mw * iw as f64).floor().max(0.0) as usize).min(iw - 1);
            let fy = ((my / mh * ih as f64).floor().max(0.0) as usize).min(ih - 1);
            let p = &img.px[(fy * iw + fx) * 4..(fy * iw + fx) * 4 + 4];
            row[c * 4..c * 4 + 4].copy_from_slice(&[255, p[1], 0, p[x_channel]]);
        }
    });

    // How the file follows the LF's slopes: the correlation of each component with the heights' own (`normal_texel`'s).
    if let Some(old) = old.filter(|o| o.len() == px.len()) {
        let corr = |ch: usize| {
            let n = (px.len() / 4) as f64;
            let (a, b): (Vec<f64>, Vec<f64>) = px.chunks(4).zip(old.chunks(4)).map(|(p, q)| (f64::from(p[ch]), f64::from(q[ch]))).unzip();
            let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
            let cov: f64 = a.iter().zip(&b).map(|(x, y)| (x - ma) * (y - mb)).sum();
            let (va, vb): (f64, f64) = (a.iter().map(|x| (x - ma).powi(2)).sum(), b.iter().map(|y| (y - mb).powi(2)).sum());
            cov / (va * vb).sqrt().max(1e-9)
        };
        wce_foundation::log::info(format!(
            "map context: the LF normals from {from} (x follows the heights' slopes by {:.2}, z by {:.2})",
            corr(3),
            corr(1)
        ));
    }
    lf.normal = TerrainImage { w: w as u32, h: h as u32, rgba: Some(Arc::new(px)) };
    true
}

/// A campaign map's normal map put together from its chunks at their second mip (`normals/normal_N.dds`, docs/re/terry.md, "BOB_Terrain's
/// outputs": 576 x 576 DXT5, N = row * columns + column over a grid of 256 pixels, each the window from (256 column - 32, 256 row - 32);
/// R 255, G the normal's z, B 0, A its x), the LF's `w` x `h` grid at half its size, row 0 as the chunks have it. Rome 2's
/// `main_rome_map`: 736 chunks over its 8128 x 5764 LF. None when a chunk is missing or not that size.
fn chunk_mosaic(files: &dyn Files, name: &str, w: u32, h: u32) -> Option<wce_formats::dds_decode::Rgba8Image> {
    const STEP: u32 = 128;
    const MARGIN: u32 = 16;
    let (cols, rows) = (w.div_ceil(2 * STEP), h.div_ceil(2 * STEP));
    let (ow, oh) = (w / 2, h / 2);
    let mut px = vec![0u8; (ow * oh * 4) as usize];
    for n in 0..cols * rows {
        let b = files.read(&format!("terrain/campaigns/{name}/normals/normal_{n}.dds")).ok()?;
        let c = wce_formats::dds_decode::dds_decode_mip(&b, 1).ok()?;
        if c.w != STEP * 2 + 2 * MARGIN || c.h != c.w {
            return None;
        }
        let (x0, y0) = ((n % cols) * STEP, (n / cols) * STEP);
        for sy in 0..STEP.min(oh.saturating_sub(y0)) {
            let src = (((sy + MARGIN) * c.w + MARGIN) * 4) as usize;
            let dst = (((y0 + sy) * ow + x0) * 4) as usize;
            let len = (STEP.min(ow.saturating_sub(x0)) * 4) as usize;
            px[dst..dst + len].copy_from_slice(&c.px[src..src + len]);
            // Both channels turned, as the game's G-buffer has them (Rome 2's capture A, the shading normals less the geometry's from the
            // depth, over the land: they follow the chunks' A by +0.56 and their G by -0.48 at the chunks' own place, no other offset
            // closer). Turned, the editor's follow the game's by 0.57 in x and 0.59 in z; G alone turned 0.13 and 0.58, A alone 0.57 and
            // 0.18, neither 0.12 and 0.18. Why x is turned is not known: the chunks' A follows the LF's own slopes by +0.46 (the heights'
            // normal_texel convention, which the blend shader reads as the game's); the G-buffer's x still follows the game's only turned.
            for p in px[dst..dst + len].chunks_mut(4) {
                p[1] = 255 - p[1];
                p[3] = 255 - p[3];
            }
        }
    }
    Some(wce_formats::dds_decode::Rgba8Image { w: ow, h: oh, px })
}

fn lf_normals(lf: &mut LfMap) {
    lf.normal_k = ((lf.nx.max(lf.nz) + LF_NORMAL_SIDE - 1) / LF_NORMAL_SIDE).max(1);
    let (w, h) = lf.normal_size();
    let (s, sz) = (lf.step * lf.normal_k as f32, lf.dz() * lf.normal_k as f32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let lfr = &*lf;
    let values = lfr.values.read();
    px.par_chunks_mut((w * 4) as usize).enumerate().for_each(|(r, row)| {
        for (c, out) in row.chunks_mut(4).enumerate() {
            out.copy_from_slice(&lfr.normal_texel(&values, c as i32, r as i32));
        }
    });

    drop(values);
    lf.normal = TerrainImage { w: w as u32, h: h as u32, rgba: Some(Arc::new(px)) };
    lf.normal_world = [w as f32 * s, h as f32 * sz];
}

/// A material of one colour: `base` with its blend and index maps averaged into one pixel and a flat normal (the LF map's normals shade it).
fn plain_material(base: &TerrainMaterial, id: u64, normal_id: u64) -> TerrainMaterial {
    let average = |img: &TerrainImage| -> TerrainImage {
        let Some(px) = &img.rgba else { return img.clone() };
        let mut sum = [0u64; 4];
        for p in px.as_chunks::<4>().0 {
            for k in 0..4 {
                sum[k] += u64::from(p[k]);
            }
        }

        let n = (px.len() / 4).max(1) as u64;
        TerrainImage { w: 1, h: 1, rgba: Some(Arc::new(sum.iter().map(|v| (v / n) as u8).collect())) }
    };

    let mut m = base.clone();
    m.blend = average(&base.blend);
    m.index = average(&base.index);
    m.normal = TerrainImage { w: 1, h: 1, rgba: Some(Arc::new(vec![255, 127, 0, 127])) };
    m.alpha = TerrainImage::default();
    m.three_kingdoms = base.three_kingdoms.as_deref().map(|g| {
        let (blend0, blend1) = (average(&g.blend0), average(&g.blend1));
        Arc::new(TkGround { blend0, blend1, normal_dds: None, overlay_dds: None, ..g.clone() })
    });
    (m.y0, m.y1) = (-BOX_BELOW, BOX_ABOVE);
    m.id = id;
    m.normal_id = normal_id;
    m
}

/// What a frame knows of the placements: who owns each cell, each cell's climate, the placements by the chunk of their origin, the most
/// cells one reaches.
struct MapIndex {
    owner: Vec<u32>,
    climate: Vec<u8>,
    by_chunk: HashMap<ChunkKey, Vec<usize>>,
    reach: i32,
    extent: HashMap<ChunkKey, [i32; 4]>,
}

/// A chunk's own cells in a map of `w` x `h`, `[x0, y0, x1, y1)`.
fn chunk_cells(key: ChunkKey, w: i32, h: i32) -> [i32; 4] {
    [key.0 * CHUNK, key.1 * CHUNK, ((key.0 + 1) * CHUNK).min(w), ((key.1 + 1) * CHUNK).min(h)]
}

impl MapIndex {
    /// The index of `map`, made of this one, `old`'s, by taking away the placements `gone` (their indices there) and putting in `added`
    /// (theirs in `map`): what [`Self::new`] makes of it without an open tile, but for a reach that only grows.
    fn changed(self, old: &PlacedMap, map: &PlacedMap, gone: &[usize], added: &[usize]) -> Self {
        let Self { mut owner, mut climate, by_chunk, reach, mut extent } = self;
        let (w, h) = (map.width as i32, map.height as i32);
        let cw = (w + CHUNK - 1) / CHUNK;
        let chunk_of = |p: &MapPlacement| (p.x.div_euclid(CHUNK), p.y.div_euclid(CHUNK));

        // Where the kept ones are now.
        let (mut out, mut new) = (gone.iter().copied().peekable(), added.iter().copied().peekable());
        let mut at = 0;
        let now: Vec<usize> = (0..old.placements.len())
            .map(|i| {
                if out.next_if_eq(&i).is_some() {
                    return usize::MAX;
                }
                while new.next_if_eq(&at).is_some() {
                    at += 1;
                }
                at += 1;
                at - 1
            })
            .collect();
        let mut by_chunk: HashMap<ChunkKey, Vec<usize>> =
            by_chunk.into_iter().map(|(k, v)| (k, v.into_iter().map(|i| now[i]).filter(|&i| i != usize::MAX).collect())).collect();
        let changed = || gone.iter().map(|&i| &old.placements[i]).chain(added.iter().map(|&i| &map.placements[i]));
        let origins: std::collections::HashSet<ChunkKey> = changed().map(chunk_of).collect();
        for &i in added {
            by_chunk.entry(chunk_of(&map.placements[i])).or_default().push(i);
        }
        for k in &origins {
            if let Some(v) = by_chunk.get_mut(k) {
                v.sort_unstable();
            }
        }
        by_chunk.retain(|_, v| !v.is_empty());

        // The chunks those with a changed origin reach, and what the ones under a change's cells hold, made again.
        for &key in &origins {
            let own = [key.0 * CHUNK, key.1 * CHUNK, (key.0 + 1) * CHUNK, (key.1 + 1) * CHUNK];
            let list = by_chunk.get(&key).map_or(&[][..], Vec::as_slice);
            let e = list
                .iter()
                .map(|&i| map.placements[i].rect())
                .fold(own, |e, r| [e[0].min(r[0]), e[1].min(r[1]), e[2].max(r[2]), e[3].max(r[3])]);
            if e == own {
                extent.remove(&key);
            } else {
                extent.insert(key, e);
            }
        }

        let reach = changed().map(|p| p.rect()).fold(reach, |a, r| a.max(r[2] - r[0]).max(r[3] - r[1]));
        let mut cells: std::collections::HashSet<ChunkKey> = std::collections::HashSet::new();
        for r in changed().map(|p| p.rect()) {
            let x = r[0].max(0).div_euclid(CHUNK)..=(r[2].min(w) - 1).div_euclid(CHUNK);
            cells
                .extend((r[1].max(0).div_euclid(CHUNK)..=(r[3].min(h) - 1).div_euclid(CHUNK)).flat_map(|y| x.clone().map(move |x| (x, y))));
        }
        let near = (reach + CHUNK - 1) / CHUNK;
        for key in cells {
            let own = chunk_cells(key, w, h);
            let mut over: Vec<usize> = (key.1 - near..=key.1)
                .flat_map(|y| (key.0 - near..=key.0).map(move |x| (x, y)))
                .filter_map(|k| by_chunk.get(&k))
                .flatten()
                .copied()
                .collect();
            over.sort_unstable();
            let row = |y: i32| (y * w + own[0]) as usize..(y * w + own[2]) as usize;
            for y in own[1]..own[3] {
                owner[row(y)].fill(0);
                climate[row(y)].fill(NO_CLIMATE);
            }
            // As in new(), give each cell to a tile that owns it before filling holes in masks.
            let placements = over.iter().map(|&i| &map.placements[i]);
            for (p, whole) in placements.clone().map(|p| (p, false)).chain(placements.filter(|p| p.mask.is_some()).map(|p| (p, true))) {
                let (r, k) = (p.rect(), chunk_of(p));
                let known = map.climate_of(p).is_some();
                for y in r[1].max(own[1])..r[3].min(own[3]) {
                    for x in r[0].max(own[0])..r[2].min(own[2]) {
                        if !whole && p.mask.is_some() && !p.has(x, y) {
                            continue;
                        }
                        let c = (y * w + x) as usize;
                        if owner[c] == 0 {
                            owner[c] = (k.1 * cw + k.0) as u32 + 2;
                        }
                        if known && climate[c] == NO_CLIMATE {
                            climate[c] = p.climate;
                        }
                    }
                }
            }
        }

        Self { owner, climate, by_chunk, reach, extent }
    }
}

/// A value for each cell of a map, from the first placement that gives it one.
struct Cells<T> {
    w: i32,
    h: i32,
    none: T,
    values: Vec<T>,
}

impl<T: Copy + PartialEq> Cells<T> {
    fn new(map: &PlacedMap, none: T) -> Self {
        let (w, h) = (map.width as i32, map.height as i32);
        Self { w, h, none, values: vec![none; (w.max(0) * h.max(0)) as usize] }
    }

    /// `v` for the cells of a placement that have none yet: those that are its tile's own, or (`whole`) all it covers.
    fn mark(&mut self, p: &MapPlacement, whole: bool, v: T) {
        let (r, whole) = (p.rect(), whole || p.mask.is_none());
        for y in r[1].max(0)..r[3].min(self.h) {
            for x in r[0].max(0)..r[2].min(self.w) {
                let c = &mut self.values[(y * self.w + x) as usize];
                if *c == self.none && (whole || p.has(x, y)) {
                    *c = v;
                }
            }
        }
    }
}

impl MapIndex {
    /// `me`: the open tile's placement.
    fn new(map: &PlacedMap, me: &MapPlacement) -> Self {
        // The first tile with a cell of its own there owns it (the open tile, then the placements in the map's order): the cells a mask
        // leaves out are the tiles' that lie there. One where none does stays with the first to cover it.
        let cw = (map.width as i32 + CHUNK - 1) / CHUNK;
        let mut owner = Cells::new(map, 0);
        owner.mark(me, false, 1);

        // The climates, the same way (the open tile's own placement gives its cells theirs).
        let mut climate = Cells::new(map, NO_CLIMATE);
        for whole in [false, true] {
            for p in map.placements.iter().filter(|p| map.climate_of(p).is_some() && (!whole || p.mask.is_some())) {
                climate.mark(p, whole, p.climate);
            }
        }

        let open = me.rect();
        let mut masked = vec![];
        let mut by_chunk: HashMap<ChunkKey, Vec<usize>> = HashMap::new();
        let (mut reach, mut extent) = (0, HashMap::new());
        for (i, p) in map.placements.iter().enumerate() {
            // Not under the open tile: none with a cell of its own where the open tile has one (a masked tile leaves some of its rectangle
            // to others); no open tile (the Terrain tool's frame: an empty rectangle at the map's centre) hides nothing.
            let r = p.rect();
            let (x0, x1) = (r[0].max(open[0]), r[2].min(open[2]));
            if (r[1].max(open[1])..r[3].min(open[3])).any(|y| (x0..x1).any(|x| p.has(x, y) && me.has(x, y))) {
                continue;
            }

            let key = (p.x.div_euclid(CHUNK), p.y.div_euclid(CHUNK));
            let who = (key.1 * cw + key.0) as u32 + 2;
            owner.mark(p, false, who);
            if p.mask.is_some() {
                masked.push((p, who));
            }
            reach = reach.max(r[2] - r[0]).max(r[3] - r[1]);
            by_chunk.entry(key).or_default().push(i);
            if r[0] < key.0 * CHUNK || r[1] < key.1 * CHUNK || r[2] > (key.0 + 1) * CHUNK || r[3] > (key.1 + 1) * CHUNK {
                let e = extent.entry(key).or_insert([key.0 * CHUNK, key.1 * CHUNK, (key.0 + 1) * CHUNK, (key.1 + 1) * CHUNK]);
                *e = [e[0].min(r[0]), e[1].min(r[1]), e[2].max(r[2]), e[3].max(r[3])];
            }
        }

        for (p, who) in masked {
            owner.mark(p, true, who);
        }

        Self { owner: owner.values, climate: climate.values, by_chunk, reach, extent }
    }
}

/// The map seen from the open tile: its frame, its LF map, the placements by chunk and the cells they cover.
pub struct Frame {
    pub map: Arc<PlacedMap>,
    pub unit: f64,

    /// The frame's z (north) over the map's cells' (1: square cells), part of `from_map` / `to_map`: a campaign map (its tiles
    /// `terrain/tiles/campaign/...`) is drawn in the game's world, the hex grid's, 2 / sqrt 3 longer north to south (`CAMPAIGN_Z_SCALE`;
    /// docs/re/renderer.md, "The campaign frame"): its ground (tiles, the LF, the sea) stretched by it, the models only moved. 1 on a
    /// battle map.
    pub z_stretch: f64,

    /// The open tile's cells and its placement, its frame -> map cells and back.
    pub open: [i32; 4],
    me: MapPlacement,
    pub to_map: Affine2,
    pub from_map: Affine2,

    /// The median and range of the LF under the open tile (metres).
    pub lf_level: f64,
    pub lf_range: f64,
    lifts_objects: bool,
    pub lf: Option<Arc<LfMap>>,

    /// The sea tiles' LF (`PlacedMap::sea_lf`): none, the sea tiles on a flat -20 m.
    pub sea_lf: Option<Arc<LfMap>>,

    /// A campaign map's fields on their own lattices where `lf` and `sea_lf` are views drawn as the game reads them
    /// (`wce_scene::lf_derive`): what the Terrain tool picks and paints on (none: `lf` and `sea_lf` are the fields' own).
    pub lf_edit: Option<Arc<LfMap>>,
    pub sea_lf_edit: Option<Arc<LfMap>>,

    /// The placements by the chunk of their origin cell (those over the open tile's own cells left out); who draws each cell (row by row: 0
    /// nobody, 1 the open tile, else the chunk of the placement over it: `owner_of`); the cells a tile reaches past its origin at most.
    pub by_chunk: HashMap<ChunkKey, Vec<usize>>,
    owner: Vec<u32>,
    reach: i32,
    /// The cells of the chunks whose placements reach past them (`chunk_extent`).
    extent: HashMap<ChunkKey, [i32; 4]>,

    /// Each cell's climate (row by row, the first placement over it; NO_CLIMATE: none), the database's climates, the look and the
    /// files the plain material is given another climate's textures with.
    climate: Vec<u8>,
    climates: ClimateList,
    pub look: TerrainLook,
    files: Option<Arc<dyn Files>>,

    /// The plain material's base and the LF ground's shared pieces: a heights buffer of zeros per grid size (every rectangle of that size
    /// draws it), the plain material per rectangle size (one id: one set of maps on the GPU).
    plain_base: Mutex<Option<Arc<TerrainMaterial>>>,
    /// The texture groups of the plain base's tile (the request's, else those of the tile that offered it, `offer_plain`): without them
    /// no climate's plain ground got its textures (the Terrain tool has no open tile; every climate drew the grass tile's green).
    groups: Mutex<Option<TileTextureGroup>>,
    plain_normal_id: u64,
    zeros: Mutex<HashMap<(i32, i32), Heights>>,

    /// Per climate (NO_CLIMATE: the look's): the plain material's base with its textures and its id; the plain material per rectangle
    /// size and climate.
    plain_bases: Mutex<HashMap<u8, PlainBase>>,

    /// A campaign map's sea material: a `sea` tile's own (every one is `sand_a`, the texture the game's sea pass draws), for the sea's
    /// ground past the rings (`on_sea`); offered by the first such tile read.
    sea_material: Mutex<Option<Arc<TerrainMaterial>>>,

    /// The climates' plain colours (`plain_colour`).
    plain_colours: Mutex<HashMap<u8, [u8; 4]>>,
    plains: Mutex<Plains>,
}

impl Frame {
    /// The frame of a request (slow on the campaign map: its LF map; run it away from the UI thread).
    pub fn new(rq: &ContextRequest, files: Option<Arc<dyn Files>>) -> Self {
        let map = rq.map.clone();
        let me = MapPlacement {
            location: Arc::default(),
            variation: Arc::default(),
            x: rq.spot.x,
            y: rq.spot.y,
            w: rq.cells.0,
            h: rq.cells.1,
            rotation: rq.spot.rotation,
            flipped: false,
            climate: 0,
            any_variation: false,
            mask: rq.mask.clone(),
        };
        let open = me.rect();
        // A campaign map's tiles (`terrain/tiles/campaign/...`) take the campaign database's climates and textures, its LF is the game's
        // (`lf_map`), and its ground is in the game's world (`Frame::z_stretch`).
        let campaign =
            map.placements.iter().take(64).any(|p| p.location.replace('\\', "/").to_ascii_lowercase().contains("/tiles/campaign/"));
        let k = if campaign { wce_scene::campaign_lighting::CAMPAIGN_Z_SCALE } else { 1.0 };
        let from_map = Affine2 { m: [[1.0, 0.0, 0.0], [0.0, k, 0.0]] }.then_after(&me.to_map().inverse());
        let to_map = from_map.inverse();
        let (lf_level, lf_range) = if rq.cells == (0, 0) { (0.0, 0.0) } else { map.lf_stats(open) };
        let lf = lf_map(&map, map.lf.as_ref(), map.lf_height, &from_map, &to_map, lf_level, rq.unit, k, campaign).map(Arc::new);
        let sea_lf = lf_map(&map, map.sea_lf.as_ref(), SEA_LF_HEIGHT, &from_map, &to_map, lf_level, rq.unit, k, false).map(Arc::new);
        // A campaign map draws its fields as the game reads them: the land's box averages at two samples a cell, the sea pass's read.
        let land_box = map.lf.as_ref().map_or(1, |f| f.w / map.width.max(1) / 2);
        let drawn_lf = (campaign && land_box > 1)
            .then(|| derived_lf(&map, map.lf.as_ref(), map.lf_height, &from_map, &to_map, lf_level, rq.unit, k, LfDerive::Box(land_box)))
            .flatten()
            .map(|mut lf| {
                game_lf_normals(&mut lf, &to_map, &map, &rq.raw_root, files.as_deref());
                Arc::new(lf)
            });
        let drawn_sea = campaign
            .then(|| derived_lf(&map, map.sea_lf.as_ref(), SEA_LF_HEIGHT, &from_map, &to_map, lf_level, rq.unit, k, LfDerive::GameSea))
            .flatten()
            .map(Arc::new);
        let (lf, lf_edit) = match drawn_lf {
            Some(d) => (Some(d), lf),
            None => (lf, None),
        };
        let (sea_lf, sea_lf_edit) = match drawn_sea {
            Some(d) => (Some(d), sea_lf),
            None => (sea_lf, None),
        };
        wce_foundation::log::info(format!("map context: the frame's LF maps made, {}", wce_foundation::heap::note()));

        let index = MapIndex::new(&map, &me);
        let kind = if campaign { "campaign" } else { "battle" };
        let kit_climates =
            ClimateList::load(&rq.raw_root.join(format!("terrain/tiles/{kind}/_tile_database/_settings.xml"))).unwrap_or_default();
        let climates = effective_climates(kit_climates, kind, files.as_deref());
        let MapIndex { owner, climate, by_chunk, reach, extent } = index;
        Self {
            map,
            unit: rq.unit,
            z_stretch: k,
            open,
            me,
            to_map,
            from_map,
            lf_level,
            lf_range,
            lifts_objects: rq.lifts_objects,
            lf,
            sea_lf,
            lf_edit,
            sea_lf_edit,
            by_chunk,
            owner,
            reach,
            extent,
            climate,
            climates,
            look: rq.look.clone(),
            files,
            plain_base: Mutex::new(rq.plain.clone()),
            groups: Mutex::new(rq.groups.clone()),
            plain_normal_id: next_id(&NORMAL_IDS),
            zeros: Mutex::default(),
            plain_bases: Mutex::default(),
            sea_material: Mutex::default(),
            plain_colours: Mutex::default(),
            plains: Mutex::default(),
        }
    }

    /// The same frame over other placements of the same map (the Terrain tool's fill run again after an edit): its LF maps, climates
    /// and materials kept, the placements' chunks and cells worked out again (a while on the campaign map: away from the UI thread).
    pub fn with_map(&self, map: Arc<PlacedMap>) -> Self {
        let index = MapIndex::new(&map, &self.me);
        self.with_index(map, index)
    }

    /// [`Self::with_map`] of its own map without the placements `gone` (indices, in order) and with those of `map` at `added`, the others
    /// the same (`PlacedMap::changed`): only what they touch is worked out again.
    pub fn with_change(&self, map: Arc<PlacedMap>, gone: &[usize], added: &[usize]) -> Self {
        let open = self.open;
        if open[0] < open[2] && open[1] < open[3] {
            return self.with_map(map);
        }

        let index = MapIndex {
            owner: self.owner.clone(),
            climate: self.climate.clone(),
            by_chunk: self.by_chunk.clone(),
            reach: self.reach,
            extent: self.extent.clone(),
        };
        let index = index.changed(&self.map, &map, gone, added);
        self.with_index(map, index)
    }

    fn with_index(&self, map: Arc<PlacedMap>, index: MapIndex) -> Self {
        let MapIndex { owner, climate, by_chunk, reach, extent } = index;
        Self {
            map,
            unit: self.unit,
            z_stretch: self.z_stretch,
            open: self.open,
            me: self.me.clone(),
            to_map: self.to_map,
            from_map: self.from_map,
            lf_level: self.lf_level,
            lf_range: self.lf_range,
            lifts_objects: self.lifts_objects,
            lf: self.lf.clone(),
            sea_lf: self.sea_lf.clone(),
            lf_edit: self.lf_edit.clone(),
            sea_lf_edit: self.sea_lf_edit.clone(),
            by_chunk,
            owner,
            reach,
            extent,
            climate,
            climates: self.climates.clone(),
            look: self.look.clone(),
            files: self.files.clone(),
            plain_base: Mutex::new(self.plain_base.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()),
            groups: Mutex::new(self.groups.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()),
            plain_normal_id: self.plain_normal_id,
            zeros: Mutex::default(),
            plain_bases: Mutex::default(),
            sea_material: Mutex::new(self.sea_material.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()),
            plain_colours: Mutex::default(),
            plains: Mutex::default(),
        }
    }

    /// The most cells a placement reaches past its origin.
    pub fn reach(&self) -> i32 {
        self.reach
    }

    /// The cells a chunk draws, `[x0, y0, x1, y1)`: its own and those of its placements, which reach past it (a chunk builds its tiles
    /// whole).
    pub fn chunk_extent(&self, key: ChunkKey) -> [i32; 4] {
        self.extent.get(&key).copied().unwrap_or([key.0 * CHUNK, key.1 * CHUNK, (key.0 + 1) * CHUNK, (key.1 + 1) * CHUNK])
    }

    /// The LF height under a frame point relative to the open tile (scene units).
    pub fn lift(&self, x: f64, z: f64) -> f32 {
        self.lf.as_ref().map_or(0.0, |lf| lf.height_at(x as f32, z as f32))
    }

    /// The drawn ground at a frame point: the LF plus the tile's own heights there (the highest of the placements over its cell whose
    /// template `template` has ready: a masked tile's ground slopes down where another lies), the LF alone where none is ready. A campaign
    /// map's props and trees stand on it: on the LF alone they floated over the tiles that sink below it (TDD's Emyn Muil, 2026-11-16).
    pub fn ground_at(&self, x: f64, z: f64, template: &dyn Fn(usize) -> Option<Arc<Template>>) -> f32 {
        self.ground_known(x, z, template).0
    }

    /// [`Frame::ground_at`], and whether every placement over the point was there (false: a tile not read yet, its ground missing).
    pub fn ground_known(&self, x: f64, z: f64, template: &dyn Fn(usize) -> Option<Arc<Template>>) -> (f32, bool) {
        let mut known = true;
        let (mx, my) = self.to_map.apply(x, z);
        let (cx, cy) = (mx.floor() as i32, my.floor() as i32);
        let back = (self.reach + CHUNK - 1) / CHUNK;
        let (kx, ky) = (cx.div_euclid(CHUNK), cy.div_euclid(CHUNK));
        let mut own: Option<f32> = None;
        for gy in ky - back..=ky {
            for gx in kx - back..=kx {
                for &i in self.by_chunk.get(&(gx, gy)).map_or(&[][..], Vec::as_slice) {
                    let p = &self.map.placements[i];
                    let r = p.rect();
                    if cx < r[0] || cx >= r[2] || cy < r[1] || cy >= r[3] {
                        continue;
                    }

                    match template(i) {
                        Some(t) if t.custom.is_none() => {
                            let (lx, lz) = p.to_map().inverse().apply(mx, my);
                            let h = t.own.height(lx, lz);
                            own = Some(own.map_or(h, |o| o.max(h)));
                        }
                        Some(_) => {}
                        None => known = false,
                    }
                }
            }
        }

        (self.lift(x, z) + own.unwrap_or(0.0), known)
    }

    /// Where the map's north (smaller rows) is in the frame (x, z): +z unless the open tile is placed turned.
    pub fn north(&self) -> [f32; 2] {
        let (a, b) = (self.from_map.apply(0.0, 1.0), self.from_map.apply(0.0, 0.0));
        [(b.0 - a.0) as f32, (b.1 - a.1) as f32]
    }

    /// The map cell under a frame point.
    pub fn cell_of(&self, x: f64, z: f64) -> (f64, f64) {
        self.to_map.apply(x, z)
    }

    /// The chunks of the map.
    pub fn chunks(&self) -> (i32, i32) {
        ((self.map.width as i32 + CHUNK - 1) / CHUNK, (self.map.height as i32 + CHUNK - 1) / CHUNK)
    }

    /// A placement's climate: the map's when the database has its textures, else the look's.
    pub fn climate_name(&self, i: usize) -> String {
        self.map
            .climate_of(&self.map.placements[i])
            .filter(|c| self.climates.find(c).is_some())
            .map_or_else(|| self.look.climate.clone(), str::to_owned)
    }

    /// The plain material's base for a climate and its id: the base itself for the look's climate (or NO_CLIMATE), else the base with that
    /// climate's textures (made once).
    fn plain_for(&self, climate: u8) -> PlainBase {
        let mut bases = self.plain_bases.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(b) = bases.get(&climate).filter(|b| b.0.is_some()) {
            return b.clone();
        }

        let base = self.plain_base.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let name = self.map.climates.get(usize::from(climate)).filter(|c| self.climates.find(c).is_some());
        let groups = self.groups.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let made = match (&base, name, &groups, &self.files) {
            (Some(base), Some(name), Some(groups), Some(files)) if *name != self.look.climate => {
                let look = TerrainLook { climate: name.clone(), ..self.look.clone() };
                let id = next_id(&MATERIAL_IDS);
                // A climate whose ground is none of the grass tile's groups (TDD's `wasteland`, `mordor_a`; a desert's sand) has it on all
                // four channels: retextured only where the tile says `climate`, Mordor's ash plains showed the grass tile's green.
                let set = self.climates.find(name).map(|c| c.texture_set.clone()).unwrap_or_default();
                let own = [&groups.red, &groups.green, &groups.blue, &groups.alpha].into_iter().any(|g| g.eq_ignore_ascii_case(&set));
                let groups = if set.is_empty() || own {
                    groups.clone()
                } else {
                    let c = "climate".to_owned();
                    TileTextureGroup { red: c.clone(), green: c.clone(), blue: c.clone(), alpha: c }
                };
                (Some(Arc::new(retexture(base, &groups, &look, &self.climates, files.as_ref(), id))), id)
            }

            _ => (base, bases.get(&climate).map_or_else(|| next_id(&MATERIAL_IDS), |b| b.1)),
        };

        bases.insert(climate, made.clone());
        made
    }

    /// A campaign map's sea material (`sea_material`), when there is none yet.
    pub fn offer_sea(&self, m: &Option<Arc<TerrainMaterial>>) {
        let mut sea = self.sea_material.lock().unwrap_or_else(|p| p.into_inner());
        if sea.is_none() {
            sea.clone_from(m);
        }
    }

    /// A base for the plain material, when there is none yet.
    pub fn offer_plain(&self, m: &Option<Arc<TerrainMaterial>>, groups: impl FnOnce() -> Option<TileTextureGroup>) {
        let mut base = self.plain_base.lock().unwrap_or_else(|p| p.into_inner());
        if base.is_none() && m.is_some() {
            // The groups first: whoever sees the base sees its groups (`plain_for` keeps what it makes).
            *self.groups.lock().unwrap_or_else(|p| p.into_inner()) = groups();
            base.clone_from(m);
        }
    }

    /// The cells of an area for which `take` holds, as rectangles: rows cut into runs, a run grown down while the rows below have it.
    fn runs(&self, area: [i32; 4], take: impl Fn(u32, i32, i32) -> bool) -> Vec<[i32; 4]> {
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let area = [area[0].max(0), area[1].max(0), area[2].min(w), area[3].min(h)];
        let (aw, ah) = ((area[2] - area[0]).max(0) as usize, (area[3] - area[1]).max(0) as usize);
        let mut free: Vec<bool> = (0..aw * ah)
            .map(|k| {
                let (x, y) = (area[0] + (k % aw) as i32, area[1] + (k / aw) as i32);
                take(self.owner[(y * w + x) as usize], x, y)
            })
            .collect();

        let mut out = vec![];
        for y in 0..ah {
            let mut x = 0;
            while x < aw {
                if !free[y * aw + x] {
                    x += 1;
                    continue;
                }

                let x0 = x;
                while x < aw && free[y * aw + x] {
                    x += 1;
                }

                let mut y1 = y + 1;
                while y1 < ah && (x0..x).all(|k| free[y1 * aw + k]) {
                    y1 += 1;
                }

                for yy in y..y1 {
                    for k in x0..x {
                        free[yy * aw + k] = false;
                    }
                }

                out.push([area[0] + x0 as i32, area[1] + y as i32, area[0] + x as i32, area[1] + y1 as i32]);
            }
        }

        out
    }

    /// The owner value of a chunk's placements in `owner`.
    fn owner_of(&self, key: ChunkKey) -> u32 {
        (key.1 * self.chunks().0 + key.0) as u32 + 2
    }

    /// [`Self::runs`] cut by climate: each rectangle with the climate of its cells.
    fn runs_by_climate(&self, area: [i32; 4], take: impl Fn(u32, i32, i32) -> bool) -> Vec<([i32; 4], u8)> {
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let at = |x: i32, y: i32| self.climate[(y * w + x) as usize];
        let mut seen = vec![];
        for y in area[1].max(0)..area[3].min(h) {
            for x in area[0].max(0)..area[2].min(w) {
                let c = at(x, y);
                if !seen.contains(&c) && take(self.owner[(y * w + x) as usize], x, y) {
                    seen.push(c);
                }
            }
        }

        seen.into_iter().flat_map(|c| self.runs(area, |o, x, y| at(x, y) == c && take(o, x, y)).into_iter().map(move |r| (r, c))).collect()
    }

    /// The cells of a chunk nobody covers.
    fn uncovered(&self, key: ChunkKey) -> Vec<([i32; 4], u8)> {
        self.runs_by_climate([key.0 * CHUNK, key.1 * CHUNK, (key.0 + 1) * CHUNK, (key.1 + 1) * CHUNK], |o, _, _| o == 0)
    }

    /// The cells a chunk draws, but those in `except`: those of its placements (which reach out of it by up to the largest tile) when
    /// `placed`, else its own nobody covers.
    fn owned(&self, key: ChunkKey, except: &[[i32; 4]], placed: bool, in_block: &dyn Fn(ChunkKey) -> bool) -> Vec<([i32; 4], u8)> {
        let (me, c) = (self.owner_of(key), [key.0 * CHUNK, key.1 * CHUNK, (key.0 + 1) * CHUNK, (key.1 + 1) * CHUNK]);
        let inside = |x: i32, y: i32| x >= c[0] && x < c[2] && y >= c[1] && y < c[3];
        let cut = |x: i32, y: i32| except.iter().any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3]);
        // A block draws every cell of its square, whichever chunk's tile it is: those cells are not this chunk's to draw too (capture
        // G: a mountain tile reaching from a far chunk into a block stood there twice, the chunk's strips' skirts a sawtooth along
        // the block's edge).
        let blocked = |x: i32, y: i32| in_block((x.div_euclid(CHUNK), y.div_euclid(CHUNK)));
        self.runs_by_climate([c[0], c[1], c[2] + self.reach, c[3] + self.reach], |o, x, y| {
            (if placed { o == me } else { o == 0 && inside(x, y) }) && !cut(x, y) && !blocked(x, y)
        })
    }

    /// The LF ground over a rectangle of map cells: a grid of zero heights on the LF's lattice (the shader adds the LF), the plain material
    /// of the cells' climate.
    fn ground(&self, r: [i32; 4], far: bool, climate: u8) -> (Float4x4, Payload) {
        self.ground_with(r, far, climate, None)
    }

    /// The heights of an LF ground grid on a campaign map from `source`: its points over the sea (sea tiles, cliffs, uncovered cells)
    /// at the sea bed, the others at the far material's relief (none yet: 0); none when every point is 0.
    fn ground_heights(&self, r: [i32; 4], b: [f64; 4], nx: i32, nz: i32, step: f64, source: &BlockSource) -> Option<Vec<f32>> {
        // Each cell's once (`cell_on_sea` looks at every placement over it).
        let rw = (r[2] - r[0]).max(0);
        let on_sea: Vec<bool> =
            (r[1]..r[3]).flat_map(|y| (r[0]..r[2]).map(move |x| (x, y))).map(|(x, y)| self.cell_on_sea(x, y, source.is_custom)).collect();
        let sea = on_sea.iter().any(|&s| s);
        if !sea && (source.relief)(f64::from(r[0]), f64::from(r[1])).is_none() {
            return None;
        }
        let bed = self.sea_y() - (self.map.vertical_offset / self.unit) as f32;
        let k = self.z_stretch;
        let mut heights = vec![0.0f32; (nx * nz) as usize];
        for j in 0..nz {
            for i in 0..nx {
                let (x, z) = (b[0] + f64::from(i) * step, b[1] + f64::from(j) * step * k);
                let (mx, my) = self.to_map.apply(x, z);
                // At the bed only when every cell the point touches is the sea, those past the rectangle too: two grounds side by side
                // then agree along their edge (each took its own edge cells, and the land's edge stood on the LF over the sea's bed beside
                // it: wedges of sky down the far coasts, F1).
                let cell_sea = |cx: i32, cy: i32| {
                    if cx >= r[0] && cx < r[2] && cy >= r[1] && cy < r[3] {
                        on_sea[((cy - r[1]) * rw + (cx - r[0])) as usize]
                    } else {
                        self.cell_on_sea(cx, cy, source.is_custom)
                    }
                };
                const E: f64 = 1e-6;
                let at_sea = sea
                    && [(-E, -E), (E, -E), (-E, E), (E, E)]
                        .iter()
                        .all(|(dx, dy)| cell_sea((mx + dx).floor() as i32, (my + dy).floor() as i32));
                heights[(j * nx + i) as usize] = if at_sea { bed - self.lift(x, z) } else { (source.relief)(mx, my).unwrap_or(0.0) };
            }
        }
        Some(heights)
    }

    /// [`Self::ground`]; with `source`, on a campaign map its heights from it (`ground_heights`: the sea at its bed, the land at the far
    /// material's relief): for ground on the land's LF that a sea tile's own (on the sea's LF) does not replace.
    fn ground_with(&self, r: [i32; 4], far: bool, climate: u8, source: Option<&BlockSource>) -> (Float4x4, Payload) {
        let b = bounds(&self.from_map, f64::from(r[0]), f64::from(r[1]), f64::from(r[2]), f64::from(r[3]));
        // Its grid square in its own units (the LF's x step), the frame's z stretch in its world matrix.
        let step = self.lf.as_ref().map_or(CELL / 4.0, |lf| f64::from(lf.step));
        let k = self.z_stretch;
        let (nx, nz) = (((b[2] - b[0]) / step).round() as i32 + 1, ((b[3] - b[1]) / k / step).round() as i32 + 1);
        // On a campaign map the points over sea tiles (and uncovered cells: the open sea) at the sea bed, as the blocks have them: the
        // land LF stands out of the sea under some (35 m beside main_attila's islands), and the ground there showed as dark flats.
        let sea_heights = source.filter(|_| self.is_campaign()).and_then(|s| self.ground_heights(r, b, nx, nz, step, s));
        // A level of detail only on flat ground (the shader adds the LF at every vertex): with heights of its own (the far relief, the
        // sea bed) two grounds side by side at different strides parted along their edge, the coarse one's line cutting across the fine
        // one's peaks (capture G: a sawtooth of cracks across a mountain tile's far strips).
        let lod = sea_heights.is_none();
        let heights = match sea_heights {
            Some(h) => Arc::new(h),
            None => self
                .zeros
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry((nx, nz))
                .or_insert_with(|| Arc::new(vec![0.0; (nx * nz) as usize]))
                .clone(),
        };
        let (base, plain_id) = self.plain_for(climate);
        let material = base.map(|base| {
            self.plains
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry((nx, nz, far, climate))
                .or_insert_with(|| {
                    // A little past its rectangle (one colour: its maps wrap onto themselves), so two of them side by side leave no pixel to
                    // neither (the resolve would draw it black).
                    // One id per climate and one normal id for all sizes: one set of maps on the GPU (a normal id per size had the renderer make
                    // the normal map again every time the next terrain's size differed).
                    let mut m = plain_material(&base, plain_id, self.plain_normal_id);
                    let (w, h) = (f64::from(nx - 1) * step, f64::from(nz - 1) * step);
                    let e = if far { FAR_MARGIN } else { PLAIN_MARGIN };
                    (m.x0, m.z0, m.x1, m.z1) = (-e, -e, w + e, h + e);
                    Arc::new(m)
                })
                .clone()
        });
        // No skirt with heights of its own: it closed F1's one-pixel holes where two of them meet (1 359 -> 64), but a 256-cell ground
        // grew to 258 and its campaign patch (at most 256) split in four: twice the draws, the shadows 30 ms more a frame from high up.
        // With heights of its own its box reaches them: the plain box stands 30 units over the LF, and the far relief's mountains (40
        // to 90 m over it) came out of it, black (capture G: a sawtooth across a mountain tile's far strips).
        let material = match (&material, lod) {
            (Some(m), false) => {
                let (lo, hi) = heights.iter().fold((0.0f32, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
                let mut m = (**m).clone();
                (m.y0, m.y1) = (f64::from(lo) - BOX_BELOW, f64::from(hi) + BOX_ABOVE);
                Some(Arc::new(m))
            }
            _ => material,
        };

        let t = Terrain {
            nx,
            nz,
            origin_x: 0.0,
            origin_z: 0.0,
            step: step as f32,
            heights,
            lod,
            tile_metres: 32.0,
            material,
            lf: self.lf.clone(),
            legacy: false,
            ..Default::default()
        };
        let mut world = Float4x4::IDENTITY;
        (world.m[0][3], world.m[2][3]) = (b[0] as f32, b[1] as f32);
        world.m[2][2] = k as f32;
        (world, Payload::Terrain(t))
    }

    /// Whether a map cell is the sea on a campaign map: no placement over it, a cliff's (`custom`), or a sea tile's (`on_sea_lf`) with no
    /// land tile under it. A coast tile under a sea tile (`sea_coast` on layer 0, `sea` over it) is the land: the game draws it on the
    /// land's LF, its sea tile on the sea's, and the higher shows (the shore; RenderDoc, capture A).
    fn cell_on_sea(&self, x: i32, y: i32, custom: &dyn Fn(usize) -> bool) -> bool {
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        if x < 0 || y < 0 || x >= w || y >= h {
            return true;
        }
        match self.owner[(y * w + x) as usize] {
            0 => true,
            1 => false,
            _ => {
                let (mut sea, mut land) = (false, false);
                for i in self.over_cell(x, y) {
                    if custom(i) {
                        return true;
                    }
                    if self.on_sea_lf(i) {
                        sea = true;
                    } else {
                        land = true;
                    }
                }
                sea && !land
            }
        }
    }

    /// A map cell as the ground sees it, for scripts: who draws it and whether it is the sea (custom-mesh tiles by `custom`).
    pub fn cell_note(&self, x: i32, y: i32, custom: &dyn Fn(usize) -> bool) -> String {
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let owner = if x < 0 || y < 0 || x >= w || y >= h { u32::MAX } else { self.owner[(y * w + x) as usize] };
        let over: Vec<String> = self.over_cell(x, y).map(|i| format!("{i}{}", if self.on_sea_lf(i) { " sea" } else { "" })).collect();
        format!("owner {owner}, over [{}], sea {}", over.join(", "), self.cell_on_sea(x, y, custom))
    }

    /// A map cell's plain ground: its climate and the textures of that climate's plain material.
    pub fn plain_note(&self, x: i32, y: i32) -> String {
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let c = self.climate.get((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize).copied().unwrap_or(NO_CLIMATE);
        let groups = self
            .groups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|g| [g.red.clone(), g.green.clone(), g.blue.clone(), g.alpha.clone()]);
        let textures = self.plain_for(c).0.map(|m| m.diffuse.iter().step_by(4).cloned().collect::<Vec<_>>());
        format!(
            "plain: climate {c} ({:?}), look {}, base groups {groups:?}, textures {textures:?}",
            self.map.climates.get(usize::from(c)),
            self.look.climate
        )
    }

    /// The placements over a map cell, every layer's (`by_chunk` holds a placement in its origin's chunk).
    fn over_cell(&self, x: i32, y: i32) -> impl Iterator<Item = usize> + '_ {
        let back = (self.reach + CHUNK - 1) / CHUNK;
        let (kx, ky) = (x.div_euclid(CHUNK), y.div_euclid(CHUNK));
        (ky - back..=ky)
            .flat_map(move |gy| (kx - back..=kx).map(move |gx| (gx, gy)))
            .flat_map(move |k| self.by_chunk.get(&k).map_or(&[][..], Vec::as_slice).iter().copied())
            .filter(move |&i| {
                let r = self.map.placements[i].rect();
                x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
            })
    }

    /// The height of the sea (0 m) in the frame.
    pub fn sea_y(&self) -> f32 {
        (-self.lf_level / self.unit) as f32
    }

    /// The height the shaders measure from (the scene's `sea_level`): the sea, plus a step and a half of the 16-bit LF (6.9 cm). The terrain
    /// shader lifts land and sinks sea bed by 9 cm by the sign of that height; the map's coasts sit a step above 0 m (the LF holds 0 m to
    /// 4.6 cm), and the tiles, built against their own sea at 0, lay their quays on ground just below it: measured from the sea itself, that
    /// ground was land, rose 18 cm against the quays and fought with them as the camera moved. A deviation from the game's arithmetic: ground
    /// less than 6.9 cm above the sea counts as sea bed.
    pub fn bias_y(&self) -> f32 {
        ((self.map.lf_height / 65535.0 * 1.5 - self.lf_level) / self.unit) as f32
    }

    /// The sea: one plane at 0 m over the cells within `reach` of a frame point (ASSUMPTION: the battle sea is at 0 m; the LF's lowest value is
    /// -vertical_offset, -20 m, under the open sea), drawn relative to the open tile like the rest. Where the ground is higher it hides it.
    /// It goes past the map's edges: the game's sea mesh reaches 28.8 km around the camera whatever the map (docs/re/water.md); cut at the
    /// edge, the sea ended short of the horizon near one (sea_coast/2x2_bb_straight's campaign placement is 101 cells from the top) and the
    /// far ground's last edge and skirts showed beyond it as dark lines.
    pub fn sea(&self, at: (f64, f64), reach: i32) -> (Float4x4, Payload) {
        let (cx, cy) = self.cell_of(at.0, at.1);
        let r = f64::from(reach);
        let b = bounds(&self.from_map, cx - r, cy - r, cx + r, cy + r);
        let y = self.sea_y();
        let v = |x: f64, z: f64| WaterVertex { x: x as f32, y, z: z as f32, u: x as f32, v: z as f32, fade: 1.0, ..Default::default() };
        // Its version follows its rectangle (the renderer lays a plane's chunks out again when it changes).
        let version = b.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, v| (h ^ v.to_bits()).wrapping_mul(0x0100_0000_01B3));
        let sea = Water {
            river: false,
            foam: 0.0,
            verts: vec![v(b[0], b[1]), v(b[2], b[1]), v(b[0], b[3]), v(b[2], b[3])],
            indices: vec![0, 2, 1, 1, 2, 3],
            material: None,
            version,
        };
        (Float4x4::IDENTITY, Payload::Water(sea))
    }

    /// A floor under the open tile (its cells, off the LF, no lower than the sea tiles' bed or `deepest` m, whichever is lower, less a metre),
    /// as a custom-mesh tile's (`place`). Its sea edges stand over the sea tiles' bed (Rome 2's Carthage: -20 m against their -40 m), and
    /// through that gap the views under the tile reached the sky, which the sea refracted as a bright strip along the edges. A skirt on
    /// the tile's grid closed it but showed on its land edges, a dotted line where a neighbour's ground lay a little lower than the edge.
    pub fn open_floor(&self, deepest: f64) -> Option<(Float4x4, Payload)> {
        let depth = FLOOR_DEPTH.max(1.0 - deepest);
        let (mut world, ground) = self.ground(self.open, false, NO_CLIMATE);
        let Payload::Terrain(t) = ground else { return None };
        world.m[1][3] = self.sea_y() - (depth / self.unit) as f32;
        // No blend box of its own: the blend pass tests a box's xz rectangle only, not its heights (docs/re/terrain.md, "Pass structure"),
        // so the floor's plain colour, at any depth, went into every pixel of the tile over it and dulled its ground (TDD's
        // middle_men_port_a, 2026-11-22). The open tile's own box covers the same cells and colours the floor where it shows.
        Some((world, Payload::Terrain(Terrain { lf: None, no_blend_box: true, ..t })))
    }

    /// A placement drawn from its tile at a level: its terrain (the tile's heights buffer and material, turned and moved), then its entities
    /// moved into the frame and lifted by the LF at their position.
    fn place(&self, i: usize, t: &Template, lod: Lod, out: &mut Vec<(Float4x4, Payload)>) {
        let a = self.from_map.then_after(&self.map.placements[i].to_map());
        let frame = matrix(&a, 0.0);
        let (grid, material, rim) = match lod {
            Lod::Near => (&t.near, &t.material, t.near_rim),
            Lod::Ground => (&t.coarse, &t.material_far, t.coarse_rim),
            _ => (&t.coarse, &t.material_low, t.coarse_rim),
        };

        // The ground ring draws nothing that is seen in a cut. Like water, the cuts are drawn as they are: moved into the frame here and
        // lifted.
        let lifted = |p: Float3| {
            let p = frame.transform_point(p);
            Float3::new(p.x, p.y + self.lift(f64::from(p.x), f64::from(p.z)), p.z)
        };
        let cuts = t.cuts.iter().filter(|_| lod != Lod::Ground).map(|cut| cut.map(lifted)).collect();

        let terrain = Terrain {
            nx: grid.nx,
            nz: grid.nz,
            origin_x: grid.ox,
            origin_z: grid.oz,
            step: grid.step,
            heights: grid.heights.clone(),
            lod: true,
            rim,
            material: material.clone(),
            lf: self.lf.clone(),
            legacy: false,
            custom: t.custom.clone(),
            cuts: Arc::new(cuts),
            ..Default::default()
        };

        // A sea tile (the `sea` set) on the sea's LF, not the land's: the game draws its sea geometry pass with the battle's
        // `lf_sea_height_map.dds` bound (fn 0x119256e0 with sea = 1, pass 0x15), 0 (-20 m) on all but 5246 of its pixels; on the land's LF a
        // sea tile next to a cliff rose up to 40 m out of the sea over its last 32 m, where the game (same camera, from a memory dump)
        // has open sea. ASSUMPTION: that the game's sea pass is what draws the sea tiles was not traced (which patches it draws); the
        // sea LF is taken as 0 everywhere (its few other pixels are not read). Only a sea tile at the sea (`on_sea_lf`): a mod's lake of
        // sea tiles high up (TDD's Long Lake, 626 m) stays on the land's LF.
        if self.on_sea_lf(i) {
            out.push(self.on_sea(frame, terrain));
            return self.place_entities(t, lod, frame, out);
        }

        // A custom-mesh tile's floor: the same grid as its own terrain (whose patches are not drawn) at a fixed depth under the sea, off
        // the LF. Beside the mesh is the sea, and the sea is transparent: with nothing under it the background showed through. The LF
        // there is the land the cliff drops from, so the floor cannot follow it; it is where the sea tiles' bed is on the open sea's LF
        // (LF 0: -20 m, and their own -20 m), so their skirts (40 m) reach it. ASSUMPTION: what the game has there was not traced.
        // A cliff without a blend map of its own (`load_custom_template`) has no material to lend it: the plain one of its climate.
        // A campaign map's: on the land LF, the parts of the tile its mesh leaves bare that lie against land (`custom_floor_heights`) a
        // little under it, the rest (under the mesh, against the sea) at the battle's depth under it. At the battle's fixed depth for all,
        // main_attila's inner cliff south-east of Rome (`6x4_inner_right_t1_r3`, its mesh 47 % of its cells) left a flat hole showing the
        // sea where the game has land.
        if let (Some(_), Some((f, state)), "campaign") = (&t.custom, &t.floor, self.climates.kind.as_str()) {
            let material = terrain.material.clone().or_else(|| self.plain_over(i, grid));
            let heights = self.custom_floor_heights(i, f, state, frame.m[1][1]);
            let ground = Terrain {
                nx: f.nx,
                nz: f.nz,
                origin_x: f.ox,
                origin_z: f.oz,
                step: f.step,
                heights: Arc::new(heights),
                custom: None,
                material,
                // The tile's box once: the cliff's, when it has a material; a cliff without one (`6x4_diag_right_l0_r2/ab`: no blend
                // map) leaves it to the floor's plain ground, or nothing weighed its top and it resolved to the far ground's sea bed.
                no_blend_box: terrain.material.is_some(),
                ..terrain.clone()
            };
            out.push((frame, Payload::Terrain(ground)));
        } else if t.custom.is_some() {
            let mut floor = frame;
            floor.m[1][3] = self.sea_y() - (FLOOR_DEPTH / self.unit) as f32;
            let material = terrain.material.clone().or_else(|| self.plain_over(i, grid));
            let ground = Terrain { custom: None, lf: None, material, ..terrain.clone() };
            out.push((floor, Payload::Terrain(ground)));
        }

        out.push((frame, Payload::Terrain(terrain)));
        self.place_entities(t, lod, frame, out);
    }

    /// A campaign cliff floor's heights over the LF (tile units; `scale_y` the frame's): the points its mesh leaves bare on the cliff's
    /// land side (`custom_floor`: the mesh's vertex nearest them is in its upper half) whose nearest edge of the tile has a land tile
    /// beyond it, a little under the LF (`CAMPAIGN_FLOOR_UNDER`: the land behind an inner cliff); the others (under the mesh, on its sea
    /// side, against sea tiles or the open sea) twice `FLOOR_DEPTH` under it.
    /// ASSUMPTION: what the game draws where a cliff's mesh does not reach was not traced (its screenshots: land behind that cliff, sea in
    /// front of the others).
    fn custom_floor_heights(&self, i: usize, f: &Grid, state: &[u8], scale_y: f32) -> Vec<f32> {
        let p = &self.map.placements[i];
        let to_map = p.to_map();
        let me = p.rect();
        let (nx, nz) = (f.nx as usize, f.nz as usize);
        let under = |m: f64| -((m / self.unit) as f32) / scale_y.max(1e-6);
        // The sea side twice the battle's depth under the LF: the land LF stands 20 - 30 m up under some sea in front of the cliffs, and
        // at one depth the floor there showed lighter through the water than the open sea's.
        let (land_h, sea_h) = (under(CAMPAIGN_FLOOR_UNDER), under(2.0 * FLOOR_DEPTH));
        // Whether a map cell beside the tile is under a land tile (not of the sea set, not a cliff); none: the open sea.
        let land_at = |x: i32, y: i32| {
            if x >= me[0] && x < me[2] && y >= me[1] && y < me[3] {
                return false;
            }

            let (cx, cy) = (x.div_euclid(CHUNK), y.div_euclid(CHUNK));
            let r = (self.reach + CHUNK - 1) / CHUNK;
            (cy - r..=cy + r).flat_map(|ky| (cx - r..=cx + r).map(move |kx| (kx, ky))).any(|k| {
                self.by_chunk.get(&k).is_some_and(|list| {
                    list.iter().any(|&j| {
                        let q = &self.map.placements[j];
                        let rr = q.rect();
                        x >= rr[0] && x < rr[2] && y >= rr[1] && y < rr[3] && !is_sea_set(&q.location) && !q.location.contains("cliff")
                    })
                })
            })
        };

        // Each bare point is what lies beyond the tile's nearest edge: the cell just outside it, straight out (a bare region can reach round a
        // cliff's end from the sea to the land, so regions mislead).
        let (x0, z0) = (f64::from(f.ox), f64::from(f.oz));
        let (x1, z1) = (x0 + (nx - 1) as f64 * f64::from(f.step), z0 + (nz - 1) as f64 * f64::from(f.step));
        // The tile's own rectangle (the grid reaches `-x0` past it all round): only its points can be land. Its margin overlaps the
        // neighbours, which draw their own ground; a margin point by a corner took the land beyond the other edge, and the floor stood
        // at the land LF's height over the sea in front of the cliff, sloping down through its face (capture F: beige panels on the
        // cliffs south-east of Rome, nearer than the mesh, where the game draws only the cliff).
        let (ex, ez) = (x1 + x0, z1 + z0);
        let inside = |x: f64, z: f64| (-1e-6..=ex + 1e-6).contains(&x) && (-1e-6..=ez + 1e-6).contains(&z);
        let mut heights = vec![sea_h; nx * nz];
        for k in 0..nx * nz {
            // Covered, or on the sea side: a diagonal cliff's sea side reaches an edge with land beyond it (`2x2_bl_rt` south-east of
            // Rome), and by the edge alone its floor stood at the land's height in front of the face.
            if state[k] != 1 {
                continue;
            }

            let (x, z) = (x0 + (k % nx) as f64 * f64::from(f.step), z0 + (k / nx) as f64 * f64::from(f.step));
            if !inside(x, z) {
                continue;
            }
            let out = 64.0;
            let edges = [(x - x0, (x0 - out, z)), (x1 - x, (x1 + out, z)), (z - z0, (x, z0 - out)), (z1 - z, (x, z1 + out))];
            let (_, (ox, oz)) = edges.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).expect("four edges");
            let (u, v) = to_map.apply(ox, oz);
            if land_at(u.floor() as i32, v.floor() as i32) {
                heights[k] = land_h;
            }
        }

        heights
    }

    /// The plain material of a placement's climate (that of its first cell) over a grid of its tile.
    fn plain_over(&self, i: usize, grid: &Grid) -> Option<Arc<TerrainMaterial>> {
        let r = self.map.placements[i].rect();
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let climate = self.climate.get((r[1].clamp(0, h - 1) * w + r[0].clamp(0, w - 1)) as usize).copied().unwrap_or(NO_CLIMATE);
        let (base, id) = self.plain_for(climate);
        let base = base?;
        let mut m = plain_material(&base, id, self.plain_normal_id);
        let e = PLAIN_MARGIN;
        let (x0, z0) = (f64::from(grid.ox), f64::from(grid.oz));
        let (x1, z1) = (x0 + f64::from(grid.nx - 1) * f64::from(grid.step), z0 + f64::from(grid.nz - 1) * f64::from(grid.step));
        (m.x0, m.z0, m.x1, m.z1) = (x0 - e, z0 - e, x1 + e, z1 + e);
        Some(Arc::new(m))
    }

    /// A sea tile's ground (`frame`: where it stands on the land's LF) on the sea's LF: the map's sea LF (`LF * 400 - 20` m), else a
    /// flat -20 m (the sea LF taken as 0).
    fn on_sea(&self, mut frame: Float4x4, t: Terrain) -> (Float4x4, Payload) {
        // A campaign map's sea tiles are drawn as the game's sea pass draws them (`Terrain::sea_floor`; RenderDoc, capture A): sand with
        // an up normal, none of the terrain's blend, so the coast tiles' ground (on the land's LF) shows where it is higher: the shore.
        let campaign = self.is_campaign();
        // Past the rings its ground is a plain one (its climate's grass): the sea tiles' own material once one has been read.
        let material = if campaign && t.material.as_ref().is_some_and(|m| m.baked || m.diffuse[0] != self.sea_diffuse()) {
            self.sea_material.lock().unwrap_or_else(|p| p.into_inner()).clone().or(t.material)
        } else {
            t.material
        };
        let t = Terrain { sea_floor: campaign, material, ..t };
        match &self.sea_lf {
            Some(sea) => (frame, Payload::Terrain(Terrain { lf: Some(sea.clone()), ..t })),
            None => {
                frame.m[1][3] = self.sea_y() - (self.map.vertical_offset / self.unit) as f32;
                (frame, Payload::Terrain(Terrain { lf: None, ..t }))
            }
        }
    }

    /// Whether the game draws a campaign map's sea tiles in a sea pass of their own (`MapFacts::campaign_sea_pass`; without game files,
    /// as Attila).
    fn sea_pass(&self) -> bool {
        self.files.as_ref().and_then(|f| f.game()).is_none_or(|g| g.map.campaign_sea_pass)
    }

    /// Whether a battle map's sea tiles stand on the sea's LF (`MapFacts::battle_sea_lf`; without game files, as Attila's).
    fn battle_sea_lf(&self) -> bool {
        self.files.as_ref().and_then(|f| f.game()).is_none_or(|g| g.map.battle_sea_lf)
    }

    /// The sea material's first texture (`sea_material`; empty without one).
    fn sea_diffuse(&self) -> String {
        self.sea_material.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map_or_else(String::new, |m| m.diffuse[0].clone())
    }

    /// Whether a placement is drawn on the sea's LF (`place`): a tile of the `sea` set whose land LF reaches the sea somewhere (the lowest
    /// of its cells' quarter-cell samples at most SEA_LF_REACH m above 0; the cliff coasts' are -14 .. -20 m). TDD builds the Long Lake (`rom_third_age_map`) of sea tiles on a flat 626 m LF, and
    /// its battle sea LF is -20 m there: drawn on it, the lake's tiles sank 646 m into pits between their coast tiles. Not the median:
    /// Thrones' campaign has land LF ridges up to 38 m under sea tiles off its coast (`sea/1x1` at (377, 807) of `vik_attila_map`: lowest
    /// -1 m, median 11.5 m), which the game draws as open sea; on the land's LF they rose out of it as sand banks (2026-11-16).
    fn on_sea_lf(&self, i: usize) -> bool {
        let p = &self.map.placements[i];
        if !is_sea_set(&p.location) {
            return false;
        }

        // A campaign map's sea tiles are its open sea, wherever the land LF is (south of Rome it stands out of the water under some).
        if self.climates.kind == "campaign" {
            return true;
        }

        // Three Kingdoms' stand on the land's LF, which its coast tiles meet them on: on the sea's, 30 m under it there, the shore broke
        // off in steps along the cells.
        if !self.battle_sea_lf() {
            return false;
        }

        let r = p.rect();
        (r[1] * 4..r[3] * 4)
            .flat_map(|y| (r[0] * 4..r[2] * 4).map(move |x| (x, y)))
            .map(|(x, y)| self.map.lf_metres((f64::from(x) + 0.5) / 4.0, (f64::from(y) + 0.5) / 4.0))
            .min_by(f64::total_cmp)
            .is_none_or(|m| m <= SEA_LF_REACH)
    }

    /// A model's matrix moved by the frame but not stretched by it: the z row of its 3 x 3 part over the frame's z stretch (its position
    /// stays where the stretched frame puts it).
    fn unstretch(&self, m: &mut Float4x4) {
        if self.z_stretch != 1.0 {
            let k = self.z_stretch as f32;
            for c in 0..3 {
                m.m[2][c] /= k;
            }
        }
    }

    /// A placement's entities moved into the frame (`frame`) and lifted as the game lifts them ([`map_object`]): the LF at their position.
    fn place_entities(&self, t: &Template, lod: Lod, frame: Float4x4, out: &mut Vec<(Float4x4, Payload)>) {
        let n = if lod == Lod::Near { t.entities.len() } else { t.mid };
        for (w, payload) in &t.entities[..n] {
            // The ground ring keeps the rivers (they are part of the land) and leaves what stands on it.
            if lod == Lod::Ground && !matches!(payload, Payload::Water(_)) {
                continue;
            }

            // The grass patches are drawn as they are (no world matrix): each moved into the frame here and lifted.
            if let Payload::Grass(g) = payload {
                let m = frame * *w;
                let instances: Vec<[f32; 12]> = g
                    .instances
                    .iter()
                    .map(|r| {
                        let p = Float4x4 {
                            m: [[r[0], r[1], r[2], r[3]], [r[4], r[5], r[6], r[7]], [r[8], r[9], r[10], r[11]], [0.0, 0.0, 0.0, 1.0]],
                        };
                        let mut q = m * p;
                        q.m[1][3] += self.lift(f64::from(q.m[0][3]), f64::from(q.m[2][3]));
                        let [a, b, c, _] = q.m;
                        [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3]]
                    })
                    .collect();
                out.push((
                    Float4x4::IDENTITY,
                    Payload::Grass(wce_scene::render_scene::Grass { model: g.model.clone(), instances: Arc::new(instances) }),
                ));
                continue;
            }

            // The renderer draws water vertices as they are (no world matrix): moved into the frame here, lifted per vertex.
            if let Payload::Water(water) = payload {
                let m = frame * *w;
                let mut water = water.clone();
                for v in &mut water.verts {
                    let q = m.transform_point(Float3::new(v.x, v.y, v.z));
                    (v.x, v.y, v.z) = (q.x, q.y + self.lift(f64::from(q.x), f64::from(q.z)), q.z);
                }

                out.push((Float4x4::IDENTITY, Payload::Water(water)));
                continue;
            }

            // A model is moved into the stretched frame, not stretched itself (the game's buildings and props are uniform in its
            // stretched world: RenderDoc, docs/re/renderer.md "The campaign frame"): the z row of its 3 x 3 part without the stretch. A
            // lake's water planes (`water_plane` models scaled over it) are the ground's: stretched with their shores.
            let mut world = frame * *w;
            let water_plane = matches!(payload, Payload::MeshInstance(mi) if mi.model.to_ascii_lowercase().contains("water_plane"));
            if !water_plane {
                self.unstretch(&mut world);
            }
            let (x, z) = position(&world);
            let lift = match map_object(payload).lift(false) {
                Lift::Lf => self.lift(x, z),
                // The tile's own height under it too (its own frame's point), as the drawn ground there is.
                Lift::Terrain => self.lift(x, z) + t.own.height(f64::from(w.m[0][3]), f64::from(w.m[2][3])),
                Lift::None => 0.0,
            };
            world.m[1][3] += lift;

            // A tree's untilted matrix (POSITION5..7: the tree shaders blend it with the world one per vertex, `untilted_rows`) moves with
            // it: left in the tile's frame, every vertex was pulled towards a place hundreds of metres off (long streaks). Other models'
            // POSITION5..7 are shader parameters (their 3 x 3 part is zero).
            let mut payload = payload.clone();
            if let Payload::MeshInstance(mi) = &mut payload
                && let Some(rows) = untilted(&[mi.p5, mi.p6, mi.p7])
            {
                let mut m = frame * rows;
                self.unstretch(&mut m);
                m.m[1][3] += lift;
                [mi.p5, mi.p6, mi.p7] = [m.m[0], m.m[1], m.m[2]];
            }

            out.push((world, payload));
        }
    }

    /// A block as one terrain ([`Lod::Block`], [`Lod::Merged`]; `key` its first chunk): one grid, one colour image, one draw, where its tiles
    /// and the LF's rectangles were hundreds. The grid holds what a tile's own does, the heights over the LF (the shader adds it): a tile's
    /// where `paint` opens the tiles, none where it doesn't. The sea tiles' and the uncovered cells' stand at the sea bed, which is off the
    /// land's LF (`on_sea`), so the one grid takes them in too; what the sea leaves of the bed is not seen from where a block is drawn. A
    /// custom-mesh tile keeps its mesh. Every cell is drawn by the block it is in, whichever chunk owns its tile. `blocks` blocks a side:
    /// more than one is a distant square ([`Lod::Distant`]): as many times coarser (a vertex every `blocks` cells, `4 / blocks` colour
    /// texels a cell) and no shadow.
    fn build_block(&self, key: ChunkKey, paint: bool, source: &BlockSource, blocks: i32) -> Vec<(Float4x4, Payload)> {
        #[derive(Clone, Copy, PartialEq)]
        enum Cell {
            Land,
            Sea,
            Tile(usize),
        }

        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let side = blocks * BLOCK * CHUNK;
        let area = [key.0 * CHUNK, key.1 * CHUNK, (key.0 * CHUNK + side).min(w), (key.1 * CHUNK + side).min(h)];
        let (aw, ah) = (area[2] - area[0], area[3] - area[1]);
        let mut cells: Vec<Cell> = (0..aw * ah)
            .map(|k| {
                let (x, y) = (area[0] + k % aw, area[1] + k / aw);
                let sea = match self.owner[(y * w + x) as usize] {
                    0 => self.climates.kind == "campaign",
                    o => o == 1,
                };

                if sea { Cell::Sea } else { Cell::Land }
            })
            .collect();

        // The placements over its cells, from their chunks: up to the largest tile before the block.
        let mut out = vec![];
        let mut tiles: HashMap<usize, (Arc<Template>, Affine2)> = HashMap::new();
        let back = (self.reach + CHUNK - 1) / CHUNK;
        for cy in key.1 - back..key.1 + blocks * BLOCK {
            for cx in key.0 - back..key.0 + blocks * BLOCK {
                for &i in self.by_chunk.get(&(cx, cy)).map_or(&[][..], Vec::as_slice) {
                    let p = &self.map.placements[i];
                    let r = p.rect();
                    if r[0] >= area[2] || r[2] <= area[0] || r[1] >= area[3] || r[3] <= area[1] {
                        continue;
                    }

                    let kind = if (source.is_custom)(i) {
                        // Its mesh, once: by the block of its chunk.
                        let mine = cx >= key.0 && cy >= key.1;
                        match (source.template)(i) {
                            Some(t) => {
                                if mine && blocks <= DISTANT_CUSTOM {
                                    let first = out.len();
                                    self.place(i, &t, Lod::Far, &mut out);
                                    if blocks > 1 {
                                        for (_, p) in &mut out[first..] {
                                            if let Payload::Terrain(t) = p {
                                                t.no_shadow = true;
                                            }
                                        }
                                    }
                                }

                                Cell::Sea
                            }

                            None => continue,
                        }
                    } else if self.on_sea_lf(i) {
                        Cell::Sea
                    } else if paint {
                        match (source.template)(i) {
                            Some(t) => {
                                tiles.insert(i, (t, p.to_map().inverse()));
                                Cell::Tile(i)
                            }

                            None => continue,
                        }
                    } else {
                        continue;
                    };

                    for y in r[1].max(area[1])..r[3].min(area[3]) {
                        for x in r[0].max(area[0])..r[2].min(area[2]) {
                            let at = &mut cells[((y - area[1]) * aw + x - area[0]) as usize];
                            if self.owner[(y * w + x) as usize] > 1 && !matches!(at, Cell::Tile(_)) {
                                *at = kind;
                            }
                        }
                    }
                }
            }
        }

        // A sea tile's cell that a land tile shares (a coast tile under it) is the land's, as `cell_on_sea` has it (the shore follows the
        // LF; else the coasts stepped from cell to cell).
        for k in 0..(aw * ah) as usize {
            let (x, y) = (area[0] + k as i32 % aw, area[1] + k as i32 / aw);
            if matches!(cells[k], Cell::Sea) && self.owner[(y * w + x) as usize] > 1 && !self.cell_on_sea(x, y, source.is_custom) {
                cells[k] = Cell::Land;
            }
        }

        let b = bounds(&self.from_map, f64::from(area[0]), f64::from(area[1]), f64::from(area[2]), f64::from(area[3]));
        let cell_at = |x: f64, z: f64| {
            let (mx, my) = self.to_map.apply(x, z);
            let (cx, cy) = ((mx.floor() as i32).clamp(area[0], area[2] - 1), (my.floor() as i32).clamp(area[1], area[3] - 1));
            ((mx, my), (cx, cy), cells[((cy - area[1]) * aw + cx - area[0]) as usize])
        };

        // The heights at twice the grid's density: the fine ones are for the normal map. The grid's rows are square in its own units and
        // its world matrix stretches them (a campaign map's hex z): a row is z_stretch frame units on. Taken a frame unit apart, its rows
        // read the map ever further south of where they were drawn (six cells at a block's north edge, and a block 15 % taller than its
        // square): main_attila's land south of the islands west of Rome stood as flats over their sea tiles.
        let bed = self.sea_y() - (self.map.vertical_offset / self.unit) as f32;
        let k = self.z_stretch;
        // The fine samples' spacing (half the grid's), and as many as cover the block with every other one a vertex: odd counts (a
        // distant block cut by the map's edge can be an odd number of cells, a grid a vertex short; its last row reaches past the edge).
        let s = CELL / 2.0 * f64::from(blocks);
        let (fw, fh) =
            (((b[2] - b[0]) / (2.0 * s) - 1e-6).ceil() as i32 * 2 + 1, ((b[3] - b[1]) / k / (2.0 * s) - 1e-6).ceil() as i32 * 2 + 1);
        let mut grid = Vec::with_capacity((fw / 2 + 1) as usize * (fh / 2 + 1) as usize);
        let mut relief = vec![0.0f32; (fw * fh) as usize];
        for j in 0..fh {
            for i in 0..fw {
                let (x, z) = (b[0] + f64::from(i) * s, b[1] + f64::from(j) * s * k);
                let (at, _, cell) = cell_at(x, z);
                let own = match cell {
                    Cell::Tile(k) => {
                        let (t, inverse) = &tiles[&k];
                        let (lx, lz) = inverse.apply(at.0, at.1);
                        t.own.height(lx, lz)
                    }

                    // A block not painted: its tiles' relief from the far material, when there is one (the mountains past the rings).
                    Cell::Land => (source.relief)(at.0, at.1).unwrap_or(0.0),
                    Cell::Sea => 0.0,
                };

                relief[(j * fw + i) as usize] = own;
                if i % 2 == 0 && j % 2 == 0 {
                    grid.push(if matches!(cell, Cell::Sea) { bed - self.lift(x, z) } else { own });
                }
            }
        }

        let (nx, nz) = (fw / 2 + 1, fh / 2 + 1);
        let (lo, hi) = grid.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));

        // The colour.
        let texels = f64::from(BLOCK_TEXELS) / f64::from(blocks);
        let (tw, th) = ((f64::from(fw - 1) * s / CELL * texels).round() as usize, (f64::from(fh - 1) * s / CELL * texels).round() as usize);
        let mut colour = vec![255u8; tw * th * 4];
        for (j, row) in colour.chunks_exact_mut(tw * 4).enumerate() {
            for (i, texel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = b[0] + (i as f64 + 0.5) / tw as f64 * (b[2] - b[0]);
                let z = b[1] + (j as f64 + 0.5) / th as f64 * (b[3] - b[1]);
                let (at, (cx, cy), cell) = cell_at(x, z);
                let painted = match cell {
                    Cell::Tile(k) => {
                        let (t, inverse) = &tiles[&k];
                        let (lx, lz) = inverse.apply(at.0, at.1);
                        t.far_colour(lx, lz)
                    }

                    _ => None,
                };

                // Under the sea its bed, not the climate's ground: the sea shows what is under it, and a bright bed took the coast away.
                let under = matches!(cell, Cell::Sea) || self.lift(x, z) < self.sea_y();
                let c = painted
                    .unwrap_or_else(|| if under { SEA_BED } else { self.plain_colour(self.climate[(cy * w + cx) as usize], source.mean) });
                texel.copy_from_slice(&c);
            }
        }

        let climate = self.climate[(area[1] * w + area[0]) as usize];
        let Some(base) = self.plain_for(climate).0 else { return out };
        let mut m = (*base).clone();
        // The grid in its own units (square cells), the frame's z stretch in its world matrix.
        let (gw, gh) = (b[2] - b[0], (b[3] - b[1]) / self.z_stretch);
        m.baked = true;
        m.blend = TerrainImage { w: tw as u32, h: th as u32, rgba: Some(Arc::new(colour)) };
        m.index = TerrainImage::default();
        m.alpha = TerrainImage::default();
        m.normal = terrain_normal_image(&relief, fw, fh, s, s, fw as u32, fh as u32);
        m.diffuse = Default::default();
        m.normal_tex = Default::default();
        (m.x0, m.z0, m.x1, m.z1) = (-FAR_MARGIN, -FAR_MARGIN, gw + FAR_MARGIN, gh + FAR_MARGIN);
        // Tall: the blend pass finds a pixel's height from its depth, which is tens of units off from where a block is seen, and a pixel out of
        // every box is black (lines along the blocks' edges, from high up). Only what the box covers on the screen costs, and that is little.
        (m.y0, m.y1) = (f64::from(lo - SKIRT) - BLOCK_BOX, f64::from(hi) + BLOCK_BOX);
        m.id = next_id(&MATERIAL_IDS);
        m.normal_id = next_id(&NORMAL_IDS);
        // A skirt, as a tile's: two blocks read different tiles along their shared edge, and the gap between them showed as a line. No level
        // of detail: at a vertex a cell it is coarse already, the shader takes the LF at the vertices, and two blocks at different strides
        // parted by far more than a skirt closes (black lines, block-wide, in the distance).
        let g = Grid { nx, nz, ox: 0.0, oz: 0.0, step: (2.0 * s) as f32, heights: Arc::new(grid) }.skirted();
        let t = Terrain {
            nx: g.nx,
            nz: g.nz,
            origin_x: g.ox,
            origin_z: g.oz,
            step: g.step,
            heights: g.heights,
            lod: false,
            tile_metres: 32.0,
            material: Some(Arc::new(m)),
            lf: self.lf.clone(),
            legacy: false,
            no_shadow: blocks > 1,
            ..Default::default()
        };
        let mut world = Float4x4::IDENTITY;
        (world.m[0][3], world.m[2][3]) = (b[0] as f32, b[1] as f32);
        world.m[2][2] = self.z_stretch as f32;
        out.push((world, Payload::Terrain(t)));
        out
    }

    /// Whether this is a campaign map's frame (its tiles in the campaign database).
    pub fn is_campaign(&self) -> bool {
        self.climates.kind == "campaign"
    }

    /// The map's south-west and north-east corners in the frame (map cells (0, h) and (w, 0)).
    pub fn corners(&self) -> ((f64, f64), (f64, f64)) {
        let (w, h) = (f64::from(self.map.width), f64::from(self.map.height));
        (self.from_map.apply(0.0, h), self.from_map.apply(w, 0.0))
    }

    /// The map's far material (`FarMap`), `size` texels a side: each texel the far colour of the tile drawing its cell (the first one over
    /// it, as the blocks take them; not a cliff's or a sea tile's), else clear (0) as the game's; the normal from the LF and the tiles'
    /// own heights (DEVIATION: the game's is its blend pass's normal target). Every tile is opened once, in placement order (slow on a whole map:
    /// run it away from the UI thread). `stop` ends it early (None).
    pub fn far_map(&self, size: u32, source: &BlockSource, stop: &dyn Fn() -> bool) -> Option<FarMap> {
        let n = size as usize;
        let mut far = FarMap {
            size,
            diffuse: Arc::new(vec![0u8; n * n * 4]),
            normal: Arc::new(vec![255u8; n * n * 4]),
            relief: Arc::new(vec![0.0; n * n]),
        };
        self.bake_far(&mut far, None, source, stop)?;
        Some(far)
    }

    /// `base` made again over some map cells (x0, y0, x1, y1; an edit's): a copy with their texels baked again from this frame.
    pub fn far_map_over(&self, base: &FarMap, cells: [i32; 4], source: &BlockSource, stop: &dyn Fn() -> bool) -> Option<FarMap> {
        let mut far = base.clone();
        self.bake_far(&mut far, Some(cells), source, stop)?;
        Some(far)
    }

    /// Bakes `far`'s texels over `cells` (all of them without), with a texel around them for the normals.
    fn bake_far(&self, far: &mut FarMap, cells: Option<[i32; 4]>, source: &BlockSource, stop: &dyn Fn() -> bool) -> Option<()> {
        let n = far.size as usize;
        let (w, h) = (self.map.width as i32, self.map.height as i32);
        let (sw, ne) = self.corners();
        let (fw, fh) = (ne.0 - sw.0, ne.1 - sw.1);
        // A texel's point in the frame and its map cell.
        let frame_of = |i: usize, j: usize| (sw.0 + (i as f64 + 0.5) / n as f64 * fw, ne.1 - (j as f64 + 0.5) / n as f64 * fh);
        // The texels baked: the cells' (rows go south as the map's), two more around.
        let texel = |c: i32, cells: i32| f64::from(c) / f64::from(cells) * n as f64;
        let [k0, j0, k1, j1] = match cells {
            Some(c) => [
                (texel(c[0], w).floor() as i64 - 2).clamp(0, n as i64) as usize,
                (texel(c[1], h).floor() as i64 - 2).clamp(0, n as i64) as usize,
                (texel(c[2], w).ceil() as i64 + 2).clamp(0, n as i64) as usize,
                (texel(c[3], h).ceil() as i64 + 2).clamp(0, n as i64) as usize,
            ],
            None => [0, 0, n, n],
        };
        let (ww, wh) = (k1.saturating_sub(k0), j1.saturating_sub(j0));
        if ww == 0 || wh == 0 {
            return Some(());
        }
        let window = [
            (k0 as f64 / n as f64 * f64::from(w)).floor() as i32,
            (j0 as f64 / n as f64 * f64::from(h)).floor() as i32,
            (k1 as f64 / n as f64 * f64::from(w)).ceil() as i32,
            (j1 as f64 / n as f64 * f64::from(h)).ceil() as i32,
        ];

        // The tiles drawn: every blend tile but the sea's, custom-mesh ones (the cliffs) too (`render_far_terrain_area`: the tiles with
        // `TRM_BLEND`, not `m_sea_tile`). A cell takes the highest of their own heights over it, as `ground_at` does (a masked tile's
        // ground slopes down where another lies: Attila's `large_oval_60_r` over the grass tiles in its mask's holes, taken alone, sank
        // them 256 m). A cliff has no heights of its own (0 over the LF: its mesh is the relief): its blend colours the texels no other
        // tile paints, and leaves the heights alone. Attila's packs ship no cliff with a blend map; the kits' have some.
        let drawn = |i: usize| !self.on_sea_lf(i);

        let diffuse = Arc::make_mut(&mut far.diffuse);
        let relief = Arc::make_mut(&mut far.relief);
        // The window's own: heights (NaN: none yet), painted, the highest own height so far.
        let mut heights = vec![f32::NAN; ww * wh];
        let mut painted = vec![false; ww * wh];
        let mut best = vec![f32::NEG_INFINITY; ww * wh];
        for j in j0..j1 {
            relief[j * n + k0..j * n + k1].fill(0.0);
        }
        // Their tiles opened ahead of the painting, side by side (`BlockSource::open_ahead`); the painting in placement order.
        let ids: Vec<usize> = (0..self.map.placements.len())
            .filter(|&i| {
                let r = self.map.placements[i].rect();
                !(r[2] <= window[0] || r[0] >= window[2] || r[3] <= window[1] || r[1] >= window[3]) && drawn(i)
            })
            .collect();
        let mut stopped = false;
        (source.open_ahead)(&ids, &mut |i| {
            if stop() {
                stopped = true;
                return false;
            }
            let p = &self.map.placements[i];
            let r = p.rect();
            let Some(t) = (source.template)(i) else { return true };
            let cliff = (source.is_custom)(i);
            if cliff && t.material_far.as_ref().is_none_or(|m| !m.baked) {
                return true;
            }
            let inverse = p.to_map().inverse();
            // The texels whose cells lie in its rectangle.
            let (u0, u1) = (texel(r[0], w).floor() as i64, texel(r[2], w).ceil() as i64);
            let (v0, v1) = (texel(r[1], h).floor() as i64, texel(r[3], h).ceil() as i64);
            for j in v0.max(j0 as i64)..v1.min(j1 as i64) {
                for k in u0.max(k0 as i64)..u1.min(k1 as i64) {
                    let (x, z) = frame_of(k as usize, j as usize);
                    let (mx, my) = self.to_map.apply(x, z);
                    let (cx, cy) = (mx.floor() as i32, my.floor() as i32);
                    if cx < r[0] || cy < r[1] || cx >= r[2] || cy >= r[3] || cx < 0 || cy < 0 || cx >= w || cy >= h {
                        continue;
                    }
                    if self.owner[(cy * w + cx) as usize] <= 1 {
                        continue;
                    }
                    let (at, local) = (j as usize * n + k as usize, (j as usize - j0) * ww + (k as usize - k0));
                    let (lx, lz) = inverse.apply(mx, my);
                    if cliff {
                        if !painted[local]
                            && let Some(c) = t.far_colour(lx, lz)
                        {
                            diffuse[at * 4..at * 4 + 4].copy_from_slice(&c);
                            painted[local] = true;
                        }
                        continue;
                    }
                    let own = t.own.height(lx, lz);
                    if own <= best[local] {
                        continue;
                    }
                    best[local] = own;
                    if let Some(c) = t.far_colour(lx, lz) {
                        diffuse[at * 4..at * 4 + 4].copy_from_slice(&c);
                        painted[local] = true;
                    }
                    relief[at] = own;
                    heights[local] = own + self.lift(x, z);
                }
            }
            true
        });
        if stopped {
            return None;
        }

        // The rest stays clear, (0, 0, 0, 0) in both maps, as the game's bake leaves the texels no tile draws
        // (`TERRAIN_SCENE_NODE::render_far_terrain_area`: each section cleared, the tiles' blend meshes accumulated and divided by their
        // weight, 0 where none); the sea's own pass draws over the sea's. Their heights the LF's, for the neighbours' normals.
        diffuse[j0 * n * 4..j1 * n * 4]
            .par_chunks_mut(n * 4)
            .zip(heights.par_chunks_mut(ww))
            .zip(painted.par_chunks(ww))
            .enumerate()
            .for_each(|(jj, ((row, hs), done))| {
                let j = j0 + jj;
                for kk in 0..ww {
                    let k = k0 + kk;
                    if hs[kk].is_nan() {
                        let (x, z) = frame_of(k, j);
                        hs[kk] = self.lift(x, z);
                    }
                    if !done[kk] {
                        row[k * 4..k * 4 + 4].fill(0);
                    }
                }
            });

        // The normals: the heights' central differences (scene units both ways; rows go south, the frame's z north). The window's edge
        // texels lack a neighbour (but at the map's edge): theirs stay as they were.
        let (dx, dz) = (fw / n as f64, fh / n as f64);
        let normal = Arc::make_mut(&mut far.normal);
        let edge = |v: usize, lo: usize, hi: usize| (v == lo && lo > 0) || (v + 1 == hi && hi < n);
        normal[j0 * n * 4..j1 * n * 4].par_chunks_mut(n * 4).enumerate().for_each(|(jj, row)| {
            let j = j0 + jj;
            if edge(j, j0, j1) {
                return;
            }
            for kk in 0..ww {
                let k = k0 + kk;
                if !painted[(j - j0) * ww + kk] {
                    row[k * 4..k * 4 + 4].fill(0);
                    continue;
                }
                if edge(k, k0, k1) {
                    continue;
                }
                let hgt = |a: usize, b: usize| f64::from(heights[b.clamp(j0, j1 - 1).saturating_sub(j0) * ww + a.clamp(k0, k1 - 1) - k0]);
                let gx = (hgt(k + 1, j) - hgt(k.saturating_sub(1), j)) / (2.0 * dx);
                let gz = (hgt(k, j.saturating_sub(1)) - hgt(k, j + 1)) / (2.0 * dz);
                let l = (gx * gx + gz * gz + 1.0).sqrt();
                let q = |v: f64| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                row[k * 4 + 1] = q(1.0 / l);
                row[k * 4 + 3] = q(-gx / l);
            }
        });

        Some(())
    }

    /// The colour of a climate's plain ground, as a baked material stores it: what its material averages to.
    fn plain_colour(&self, climate: u8, mean: &dyn Fn(&str) -> Option<[f32; 3]>) -> [u8; 4] {
        let mut known = self.plain_colours.lock().unwrap_or_else(|p| p.into_inner());
        *known
            .entry(climate)
            .or_insert_with(|| self.plain_for(climate).0.as_deref().map_or([128, 128, 128, 255], |m| mean_of_material(m, mean)))
    }

    /// A chunk at a level: its placements from their tiles (`template` gives a placement's tile, none when it could not be opened: its
    /// rectangle gets LF ground), and LF ground over its cells nobody covers. `is_custom` says whether a placement's tile is a custom-mesh one.
    pub fn build_chunk(&self, key: ChunkKey, lod: Lod, source: &BlockSource) -> Vec<(Float4x4, Payload)> {
        match lod {
            Lod::Block | Lod::Merged => return self.build_block(key, lod == Lod::Merged, source, 1),
            Lod::Distant(n) => return self.build_block(key, false, source, 1 << n),
            _ => {}
        }

        let mut out = self.chunk_levels(key, lod, source);

        // Cells of its own that belong to a tile drawn by a block: a chunk keeps to its tiles and a block to its square, and a tile that
        // starts in a block and reaches in here was neither's (holes down to the sea bed along the blocks' edges).
        let (cw, _) = self.chunks();
        let by_block = |o: u32| o > 1 && (source.in_block)(((o as i32 - 2) % cw, (o as i32 - 2) / cw));
        let area = [key.0 * CHUNK, key.1 * CHUNK, (key.0 + 1) * CHUNK, (key.1 + 1) * CHUNK];
        let me = self.owner_of(key);
        // On the land's LF whatever tile they belong to: a campaign map's sea there at its bed (beside main_attila's islands the land LF
        // stands 35 m out of the sea under sea tiles, and these showed as dark flats).
        out.extend(
            self.runs_by_climate(area, |o, _, _| o != me && by_block(o))
                .into_iter()
                .map(|(r, c)| self.ground_with(r, true, c, Some(source))),
        );
        out
    }

    /// A chunk at a level, as [`Self::build_chunk`] says, without the cells of tiles the blocks draw.
    fn chunk_levels(&self, key: ChunkKey, lod: Lod, source: &BlockSource) -> Vec<(Float4x4, Payload)> {
        let (template, is_custom) = (source.template, source.is_custom);
        // Far: the LF ground over everything it draws, in as few rectangles as its cells make; but a custom-mesh tile (the cliffs) keeps
        // its mesh (its coarsest level by distance): the LF under it is the land its cliff drops from, which drawn plain stood as a slab
        // over the sea. Their tiles are few (48 cliffs), opened once for all their placements. A sea tile's rectangle is on the sea's LF.
        if lod == Lod::Far {
            let mut out = vec![];
            let mut cut = vec![];
            for &i in self.by_chunk.get(&key).map_or(&[][..], Vec::as_slice) {
                let p = &self.map.placements[i];
                if is_custom(i)
                    && let Some(t) = template(i)
                {
                    self.place(i, &t, Lod::Far, &mut out);
                    cut.push(p.rect());
                } else if self.on_sea_lf(i) && self.sea_pass() {
                    // A sea tile's ground on the sea's LF (`place`): on the land's, next to a cliff it rose out of the sea. Without a sea pass
                    // (Rome 2) the tiles' ground below takes it, its points over the sea at the bed: a ground of its own at the bed left a
                    // gap down from the land's edge, which the far coasts showed as stepped bands of sky (F1).
                    let c = if self.map.climate_of(p).is_some() { p.climate } else { NO_CLIMATE };
                    let (world, ground) = self.ground(p.rect(), true, c);
                    if let Payload::Terrain(t) = ground {
                        out.push(self.on_sea(world, t));
                    }

                    // Its cells but those a land tile shares (a coast tile under it): their ground is the land's too (the shore).
                    let r = p.rect();
                    let sea: Vec<(i32, i32)> = (r[1]..r[3])
                        .flat_map(|y| (r[0]..r[2]).map(move |x| (x, y)))
                        .filter(|&(x, y)| self.cell_on_sea(x, y, is_custom))
                        .collect();
                    if sea.len() as i32 == (r[2] - r[0]) * (r[3] - r[1]) {
                        cut.push(r);
                    } else {
                        cut.extend(sea.into_iter().map(|(x, y)| [x, y, x + 1, y + 1]));
                    }
                }
            }

            // The tiles' ground with their relief from the far material, once there is one (a campaign map's mountains past the rings).
            out.extend(self.owned(key, &cut, true, source.in_block).into_iter().map(|(r, c)| self.ground_with(r, true, c, Some(source))));
            out.extend(self.owned(key, &cut, false, source.in_block).into_iter().map(|(r, c)| self.uncovered_ground(r, true, c)));
            return out;
        }

        let mut out = vec![];
        for &i in self.by_chunk.get(&key).map_or(&[][..], Vec::as_slice) {
            match template(i) {
                Some(t) => self.place(i, &t, lod, &mut out),
                None => {
                    let p = &self.map.placements[i];
                    let c = if self.map.climate_of(p).is_some() { p.climate } else { NO_CLIMATE };
                    out.push(self.ground(p.rect(), false, c));
                }
            }
        }

        for (r, c) in self.uncovered(key) {
            out.push(self.uncovered_ground(r, false, c));
        }

        out
    }

    /// The ground of cells no tile covers. On a campaign map those are its open sea (the tile map's deep sea, no tile of its own): on the
    /// sea's LF as a sea tile is (`on_sea`). The land LF there holds what its painters left under the water: south of Rome a dome of
    /// sand stood out of the sea where the game has open water. In the rings with a skirt, as a tile's ground has, at full detail:
    /// where its edge met a sea tile's at the same height, rounding left single pixels to neither, and the sea over them showed the sky
    /// (Rome 2's capture A: a dashed white line along a sea tile's west edge, cell x 606). Not past them: there its grounds are large,
    /// and at full detail they cost the terrain blend 22 ms a frame from high up (main_emperor, 49 game units up).
    fn uncovered_ground(&self, r: [i32; 4], far: bool, c: u8) -> (Float4x4, Payload) {
        let (world, ground) = self.ground(r, far, c);
        match ground {
            Payload::Terrain(t) if self.climates.kind == "campaign" && far => self.on_sea(world, t),
            Payload::Terrain(t) if self.climates.kind == "campaign" => {
                let g = Grid { nx: t.nx, nz: t.nz, ox: t.origin_x, oz: t.origin_z, step: t.step, heights: t.heights.clone() }.skirted();
                let t = Terrain { nx: g.nx, nz: g.nz, origin_x: g.ox, origin_z: g.oz, heights: g.heights, lod: false, ..t };
                self.on_sea(world, t)
            }
            g => (world, g),
        }
    }

    /// A line for the report: the LF under the open tile.
    pub fn lf_note(&self) -> String {
        format!(
            "LF under the tile {:.1} m median, {:.1} m range{}",
            self.lf_level,
            self.lf_range,
            if self.lf_range > 2.0 && !self.lifts_objects {
                format!(": its objects may be off the ground by up to {:.1} m", self.lf_range * 0.5 / self.unit)
            } else {
                String::new()
            }
        )
    }
}

/// Puts entities on a layer of the scene (cleared first); they can't be picked.
pub fn publish(
    scene: &mut RenderScene,
    layer: wce_scene::render_scene::LayerId,
    entities: Vec<(Float4x4, Payload)>,
    doc: wce_scene::render_scene::DocumentId,
) {
    scene.clear_layer(layer);
    scene.reserve(entities.len());
    for (world, payload) in entities {
        let e = scene.add(layer, world, payload, wce_scene::render_scene::SourceRef { doc, item: u64::MAX });
        if let Some(en) = scene.find_mut(e) {
            en.locked = true;
        }
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;

    #[test]
    fn an_index_changed_is_the_one_made_new() {
        // A map of tiles of 1 to 11 cells over each other, in no order of place.
        let tile = |k: usize| MapPlacement {
            location: format!("t{}", k % 7).into(),
            x: (k * 37 % 90) as i32,
            y: (k * 53 % 70) as i32,
            w: 1 + (k % 11) as i32,
            h: 1 + (k % 4) as i32,
            rotation: [0x10, 0x20, 0x40, 0x80][k % 4],
            climate: (k % 3) as u8,
            ..Default::default()
        };
        let old = PlacedMap {
            width: 90,
            height: 70,
            climates: vec!["a".to_owned(), "b".to_owned()],
            placements: (0..300).map(tile).collect(),
            ..Default::default()
        };
        let gone = [0, 5, 6, 120, 299];
        let added = [0, 1, 40, 200, 297, 298];
        let map = old.changed(&gone, added.iter().map(|&at| (at, tile(at + 1000))));
        assert_eq!(map.placements.len(), 300 - 5 + 6);
        assert!(added.iter().all(|&at| map.placements[at] == tile(at + 1000)));
        let kept: Vec<&MapPlacement> = (0..map.placements.len()).filter(|i| !added.contains(i)).map(|i| &map.placements[i]).collect();
        assert!(kept.into_iter().eq((0..300).filter(|i| !gone.contains(i)).map(|i| &old.placements[i])));

        let made = MapIndex::new(&old, &MapPlacement::default()).changed(&old, &map, &gone, &added);
        let new = MapIndex::new(&map, &MapPlacement::default());
        assert_eq!(made.owner, new.owner);
        assert_eq!(made.climate, new.climate);
        assert_eq!(made.by_chunk, new.by_chunk);
        assert_eq!(made.extent, new.extent);
        assert!(made.reach >= new.reach);
    }
}

#[cfg(test)]
mod tests {
    use wce_foundation::game::GameProfile;

    use super::*;

    #[test]
    fn a_plain_three_kingdoms_ground_is_one_colour() {
        let image = |px: &[[u8; 4]]| TerrainImage { w: px.len() as u32, h: 1, rgba: Some(Arc::new(px.concat())) };
        let ground = TkGround {
            blend0: image(&[[200, 0, 0, 0], [0, 100, 0, 0]]),
            blend1: image(&[[0, 0, 0, 0], [0, 0, 0, 50]]),
            slices: [3; 8],
            params: [4; 8],
            normal_dds: Some(Default::default()),
            overlay_dds: Some(Default::default()),
            detail_colour: String::new(),
            detail_normal: String::new(),
            array: Default::default(),
        };
        let m = plain_material(&TerrainMaterial { three_kingdoms: Some(Arc::new(ground)), ..Default::default() }, 5, 6);
        let g = m.three_kingdoms.unwrap();
        assert_eq!((&g.blend0, &g.blend1), (&image(&[[100, 50, 0, 0]]), &image(&[[0, 0, 0, 25]])));
        assert!(g.normal_dds.is_none() && g.overlay_dds.is_none(), "nor the tile's own shading and tint");
        assert_eq!((g.slices, g.params), ([3; 8], [4; 8]));
    }

    #[test]
    fn cells_a_mask_leaves_out_are_the_tiles_that_lie_there() {
        let at = |x, y, w, h, climate, mask: &[bool]| MapPlacement {
            location: "set".into(),
            variation: "aa".into(),
            x,
            y,
            w,
            h,
            rotation: 0x10,
            flipped: false,
            climate,
            any_variation: false,
            mask: (!mask.is_empty()).then(|| mask.into()),
        };
        // A tile of 2 x 2 cells where four chunks meet, without its south-west cell: a tile of one cell lies there, two more beside it.
        let masked = at(7, 7, 2, 2, 0, &[true, true, false, true]);
        let map = PlacedMap {
            width: 16,
            height: 16,
            climates: vec!["cold".to_owned(), "arid".to_owned()],
            placements: vec![masked.clone(), at(7, 8, 1, 1, 1, &[]), at(9, 7, 1, 1, 0, &[]), at(6, 8, 2, 1, 0, &[])],
            ..Default::default()
        };
        // The placements shown, and who owns the masked tile's west cells and its south-east one (2: the first chunk, 4: the one south).
        let shown = |map: &PlacedMap, me: &MapPlacement| {
            let index = MapIndex::new(map, me);
            let mut shown = index.by_chunk.into_values().flatten().collect::<Vec<_>>();
            shown.sort_unstable();
            (shown, [(7, 7), (7, 8), (8, 8)].map(|(x, y)| index.owner[y * 16 + x]))
        };
        let none = at(8, 8, 0, 0, 0, &[]);
        assert_eq!(shown(&map, &none), (vec![0, 1, 2, 3], [2, 4, 2]), "no tile open");
        assert_eq!(shown(&map, &masked), (vec![1, 2, 3], [1, 4, 1]), "the masked tile open");
        assert_eq!(shown(&map, &map.placements[1]), (vec![0, 2], [2, 1, 2]), "the tile in its corner open");
        let whole = MapPlacement { mask: None, ..masked.clone() };
        assert_eq!(shown(&map, &whole), (vec![2], [1, 1, 1]), "without the mask the rectangle is the open tile's");
        assert_eq!(MapIndex::new(&map, &none).climate[8 * 16 + 7], 1, "its climate too");

        let alone = PlacedMap { placements: vec![masked], ..map.clone() };
        assert_eq!(shown(&alone, &none), (vec![0], [2, 2, 2]), "no other tile there");

        // Painting over a masked corner and undoing it must agree with reopening the map.
        let added = [1, 2, 3];
        let painted = MapIndex::new(&alone, &none).changed(&alone, &map, &[], &added);
        let opened = MapIndex::new(&map, &none);
        assert_eq!(painted.owner, opened.owner);
        assert_eq!(painted.climate, opened.climate);
        let undone = painted.changed(&map, &alone, &added, &[]);
        let original = MapIndex::new(&alone, &none);
        assert_eq!(undone.owner, original.owner);
        assert_eq!(undone.climate, original.climate);
    }

    /// No files, but the game they would be of.
    struct Of(&'static GameProfile);

    impl Files for Of {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            Err(format!("missing {path}"))
        }

        fn exists(&self, _: &str) -> bool {
            false
        }

        fn list(&self, _: &str, _: &str) -> Vec<String> {
            vec![]
        }

        fn game(&self) -> Option<&GameProfile> {
            Some(self.0)
        }
    }

    #[test]
    fn sea_tiles_stand_on_the_lf_their_game_puts_them_on() {
        let at = |kind: &str, set: &str, x| MapPlacement {
            location: format!("terrain\\tiles\\{kind}\\{set}\\").into(),
            variation: "aa".into(),
            x,
            y: 0,
            w: 1,
            h: 1,
            rotation: 0x10,
            flipped: false,
            climate: 0,
            any_variation: false,
            mask: None,
        };
        // The sea tile, the coast tile beside it: which stand on the sea's LF. The land's LF is at 0 m under both.
        let on_sea = |kind: &str, files: Option<Arc<dyn Files>>| {
            let map =
                PlacedMap { width: 2, height: 1, placements: vec![at(kind, "sea", 0), at(kind, "sea_coast", 1)], ..Default::default() };
            let request = ContextRequest {
                map: Arc::new(map),
                spot: Spot { x: 0, y: 0, rotation: 0x10 },
                cells: (0, 0),
                unit: 2.0,
                mask: None,
                lifts_objects: false,
                near: 1,
                mid: 1,
                ground: 1,
                far: 1,
                raw_root: PathBuf::new(),
                tile_roots: vec![],
                game_kit: None,
                look: TerrainLook::default(),
                trees: false,
                grass: false,
                bake_ground: false,
                plain: None,
                groups: None,
                cache: None,
                provider: None,
            };
            let frame = Frame::new(&request, files);
            [0, 1].map(|i| frame.on_sea_lf(i))
        };
        let of = |game| Some(Arc::new(Of(game)) as Arc<dyn Files>);
        assert_eq!(on_sea("battle", None), [true, false]);
        assert_eq!(on_sea("battle", of(&GameProfile::ATTILA)), [true, false]);
        assert_eq!(on_sea("battle", of(&GameProfile::THREE_KINGDOMS)), [false, false], "it stands on the land's");
        assert_eq!(on_sea("campaign", of(&GameProfile::THREE_KINGDOMS)), [true, false], "a campaign map's are its open sea");
    }
}
