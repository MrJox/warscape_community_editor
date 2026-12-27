//! The game's terrain colour pipeline: the compiled shaders of rigidterrain.hlsl, fed the tile's maps.
//!
//! 1. surface: vs30_geom_new + ps30_geom, the terrain grid displaced by the height texture: depth z / w into `zw` (+ hardware depth, stencil
//!    2); vs30_geom_new + ps_depth, the same surface's view-space depth into `viewz`;
//! 2. blend: vs30_blend + ps30_blend, one box per terrain tile; for every pixel it covers, the tile's blend / index / alpha / normal maps and the
//!    climate's diffuse / normal texture arrays make premultiplied colour, normal and light parameters, accumulated into three targets;
//! 3. resolve: vs30_terrain_to_gbuffer + ps30_terrain_to_gbuffer_ss, fullscreen: the accumulated terrain targets (+ mid-distance detail, far
//!    maps, snow) become the G-buffer channels 1 .. 4 of the terrain pixels (stencil 2 -> 1, so the lights treat them as geometry).
//!
//! TerrainBlend meshes (the ground skirts of buildings) join step 1 (rigidterrainblend vs30_main + rigidterrain ps30_geom into `zw`, stencil
//! 2; vs30_geom + ps30_geom, their view-space depth, into `viewz`), so steps 2 and 3 give them the terrain's colour where they stand.
//!
//! Objects are drawn before (pass_gbuffer); the terrain only fills the pixels it wins the depth test for. The legacy terrain patches (rigid
//! G-buffer, flat colour) remain for picking, shadows and the environment cube, and draw the ground of a scene whose terrain has no material.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4, dot, normalize};
use wce_foundation::wce_prof;
use wce_scene::render_scene::{EntityId, LfMap, Payload, RenderScene, Terrain, TerrainImage, TerrainMaterial};

use super::terrain_custom::CustomDraw;
use super::*;
use crate::shader_lib::{bind_sampler, bind_srv};
use crate::texture::{Texture, load_dds_array, make_rgba_texture, make_solid_texture};
use wce_foundation::jobs::io_pool;

const GEOM_VS: &str = "dx11_sm_4_0_rigidterrain.hlsl_vs_vs30_geom_new";
const GEOM_PS: &str = "dx11_sm_3_0_rigidterrain.hlsl_ps_ps30_geom";
const DEPTH_PS: &str = "dx11_sm_4_0_rigidterrain.hlsl_ps_ps_depth";
const BLEND_VS: &str = "dx11_sm_4_0_rigidterrain.hlsl_vs_vs30_blend";
const BLEND_PS: &str = "dx11_sm_4_0_rigidterrain.hlsl_ps_ps30_blend";
const RESOLVE_VS: &str = "dx11_sm_3_0_rigidterrain.hlsl_vs_vs30_terrain_to_gbuffer";
const RESOLVE_PS: &str = "dx11_sm_3_0_rigidterrain.hlsl_ps_ps30_terrain_to_gbuffer_ss";
/// The sea geometry pass's pixel shader (a campaign map's sea tiles: `Terrain::sea_floor`).
const SEA_PS: &str = "dx11_sm_4_0_rigidterrain.hlsl_ps_ps_sea_geom";
const SHADOW_NEW_VS: &str = "dx11_sm_3_0_rigidterrain.hlsl_vs_vs30_shadow_new";

/// The blend pass of a baked material (`TerrainMaterial::baked`), in place of ps30_blend behind the same vs30_blend: the colour from one
/// map, no texture arrays. As ps30_blend (its DXBC) up to the colour: the world position from the depth, the rectangle, the rotation table,
/// the alpha, the tile's normal over the LF's, and the three targets, premultiplied. Its light parameters are those of the first slot
/// (ASSUMPTION: from where this draws, the mix of them is not worth a map), its mid-distance strength is the colour's alpha, and it adds no
/// detail normals.
const BAKED_BLEND_PS: &str = r"
cbuffer camera_VS_PS : register(b0) {
    float4 camera_before[21];
    float4 inv_view_projection[4];
    float4 camera_between[2];
    float4 g_screen_size;
    float g_vpos_texel_offset;
    float3 camera_pad;
    float4 g_viewport_dimensions;
};

cbuffer vs_height_map_cb : register(b1) {
    float4 height_before[3];
    float2 g_world_dimensions;
};

Texture2D t_depth : register(t0);
Texture2D t_alpha : register(t1);
Texture2D t_colour : register(t2);
Texture2D t_normal : register(t3);
Texture2D t_lf_normal : register(t4);
Texture2D t_light_params : register(t5);
SamplerState s_point : register(s0);
SamplerState s_clamp : register(s1);
SamplerState s_wrap : register(s2);

static const float4 TURNS[4] = { float4(1, 0, 0, 0), float4(0, 1, -1, 0), float4(-1, 0, 0, 0), float4(0, -1, 1, 0) };

struct In {
    float4 position : SV_Position;
    float2 world : TEXCOORD0;
    nointerpolation float4 rect : TEXCOORD1;
    nointerpolation float2 turn : TEXCOORD2;
    nointerpolation float4 layers : TEXCOORD3;
};

struct Out {
    float4 colour : SV_Target0;
    float4 normal : SV_Target1;
    float4 light : SV_Target2;
};

float2 two_channel(float4 n) {
    return (n.wy + 0.001961) * 2.0 - 1.0;
}

Out main(In i) {
    float2 pixel = i.position.xy + g_vpos_texel_offset;
    float2 screen = pixel * g_viewport_dimensions.zw;
    float depth = t_depth.SampleLevel(s_point, pixel * g_screen_size.zw, 0).x;
    float4 p = float4(screen * float2(2.0, -2.0) + float2(-1.0, 1.0), depth, 1.0);
    float4 q = float4(dot(p, inv_view_projection[0]), dot(p, inv_view_projection[1]), dot(p, inv_view_projection[2]), dot(p, inv_view_projection[3]));
    float3 world = q.xyz / q.w;
    float2 lo = min(i.rect.xy, i.rect.zw), hi = max(i.rect.xy, i.rect.zw);
    if (any(world.xz < lo) || any(world.xz > hi)) {
        discard;
    }

    float2 centred = (world.xz - lo) / (hi - lo) - 0.5;
    float4 turn = TURNS[(int)floor(i.turn.x + 0.1)];
    float2 uv = float2(centred.x * turn.x + centred.y * turn.z, centred.x * turn.y + centred.y * turn.x) + 0.5;
    float alpha = t_alpha.Sample(s_clamp, uv).x * 1.1 - 0.1;
    if (alpha < 0.0) {
        discard;
    }

    float4 colour = t_colour.Sample(s_clamp, uv);
    float2 own = two_channel(t_normal.Sample(s_wrap, uv));
    float3 tile = normalize(float3(own.y * turn.y + own.x * turn.x, sqrt(max(1.0 - dot(own, own), 0.0)), own.y * turn.x + own.x * turn.z));
    float2 lf = two_channel(t_lf_normal.Sample(s_wrap, world.xz / g_world_dimensions * float2(1.0, -1.0)));
    float3 under = normalize(float3(lf.x, sqrt(max(1.0 - dot(lf, lf), 0.0)), -lf.y));
    float3 normal = normalize(float3(under.x + tile.x, under.y, under.z + tile.z));
    float2 light = t_light_params.SampleLevel(s_point, float2(0.5 / 16.0, 0.5), 0).xy;
    Out o;
    o.colour = float4(colour.rgb * colour.rgb * alpha, alpha);
    o.normal = float4(normal * alpha, alpha);
    o.light = float4(light * alpha, alpha, colour.a * alpha);
    return o;
}
";
const SHADOW_TERRAIN_PS: &str = "dx11_sm_3_0_rigidterrain.hlsl_ps_ps30_shadow";

/// The grid vertex (slot 0) and the instance's three world rows (slot 1), for geom_new and shadow_new.
pub(crate) fn geom_layout() -> [InputElement; 4] {
    [
        element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false),
        element(c"POSITION", 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, true),
        element(c"POSITION", 2, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 16, true),
        element(c"POSITION", 3, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 32, true),
    ]
}

/// Cells a side of a patch (65 x 65 vertices; a campaign tile's are CAMPAIGN_PATCH_CELLS). Its level of detail is chosen per patch:
/// larger patches change how a tile looks at a distance (the map context's mid ring draws its tiles' coarse heights, one patch a tile).
pub const PATCH_CELLS: i32 = 64;

/// Cells a side of a campaign tile's patch: its whole 256-cell tile in one (a draw a tile, where 64-cell patches made a campaign view's
/// near ring 3 000 draws a pass, CPU-bound on the draws alone).
const CAMPAIGN_PATCH_CELLS: i32 = 256;

/// The patch side a terrain's heights are cut into. A campaign terrain's is its grid's own (rounded up to a power of two: the pool keeps
/// a 64 MB buffer per side), at most CAMPAIGN_PATCH_CELLS: a patch's buffer is (side + 1)² vertices whatever the grid, and at 256 every
/// coarse tile (65 x 65) and piece of LF ground took 0.79 MB of video memory. Rome 2's campaign map, its far ground drawn by tiles,
/// held 15 000 of them at Rome (11.5 GB) and 37 000 a view later, past the card's memory.
fn patch_cells(t: &Terrain) -> i32 {
    if t.material.as_ref().is_some_and(|m| m.campaign) {
        let own = (t.nx.max(t.nz) - 1).max(1) as u32;
        (own.next_power_of_two() as i32).min(CAMPAIGN_PATCH_CELLS)
    } else {
        PATCH_CELLS
    }
}

/// The index format of a patch side's grid (16 bits while its vertices fit).
fn patch_index_format(cells: i32) -> DXGI_FORMAT {
    if (cells + 1) * (cells + 1) <= 65536 { DXGI_FORMAT_R16_UINT } else { DXGI_FORMAT_R32_UINT }
}

/// A patch at this many grid steps from the eye starts to skip vertices (see draw_terrain_patches).
const LOD_STEPS: f32 = 128.0;

/// Material updates a terrain material no terrain uses stays on the GPU for.
const MATERIAL_KEEP: u64 = 32;

/// The instance buffer's size.
pub(crate) const INSTANCE_BYTES: usize = 64 * 4096;

/// A patch of a heights buffer: its cells (`cx` x `cz` from cell (pi, pj) * the side), its height range and its vertex buffer, the (side + 1)²
/// grid of (x, height, z) with x, z in cells of the patch (the game's `vsIn_P0`: geom_new takes the high-frequency height from the vertex).
#[derive(Clone, Debug, Default)]
pub(crate) struct HfPatch {
    pi: i32,
    pj: i32,
    cx: i32,
    cz: i32,
    lo: f32,
    hi: f32,
    vb: Option<ID3D11Buffer>,

    /// A flat patch's height: its vertex buffer is the shared flat one (heights 0), its instances raised by it.
    level: Option<f32>,

    /// Its vertices in a shared buffer (`PatchPool`): `vb` is let go once they are copied there, so the draws of every patch of a size
    /// bind one buffer and differ only by their first vertex.
    pooled: Option<Arc<PoolSlot>>,

    /// The largest height error (grid units) of the patch drawn at stride 2^l, by l (`stride_error`): what the main view's stride goes
    /// by besides the distance (`plan_patches`).
    err: [f32; STRIDE_LEVELS],
}

/// Strides 1, 2, 4 ... 256: a campaign tile's patch.
const STRIDE_LEVELS: usize = 9;

/// The most pixels a coarser stride may move the ground by on the screen (`plan_patches`).
const STRIDE_ERROR_PX: f32 = 1.0;

/// The lines of a patch of `n` cells drawn at stride `k`: every k-th vertex (and the last), or with a rim (`Terrain::rim`) every vertex
/// of the rim and every k-th inside it.
fn stride_lines(n: i32, k: i32, rim: i32) -> Vec<i32> {
    if rim == 0 {
        let mut l: Vec<i32> = (0..n).step_by(k.max(1) as usize).collect();
        l.push(n);
        return l;
    }

    let mut l: Vec<i32> = (0..=rim.min(n)).collect();
    let mut x = rim + k;
    while x < n - rim {
        l.push(x);
        x += k;
    }

    l.extend((n - rim).max(rim + 1)..=n);
    l.dedup();
    l
}

/// The largest height error of a patch (`cx` x `cz` cells, `h(x, z)` its heights) drawn on the lines of each stride (`stride_lines`): its
/// vertices against the corners' bilinear blend over their block.
fn stride_error(cx: i32, cz: i32, rim: i32, h: &dyn Fn(i32, i32) -> f32) -> [f32; STRIDE_LEVELS] {
    let mut err = [0.0f32; STRIDE_LEVELS];
    for (l, e) in err.iter_mut().enumerate().skip(1) {
        let k = 1 << l;
        if k > cx.max(cz) {
            *e = f32::MAX;
            continue;
        }

        let (xs, zs) = (stride_lines(cx, k, rim), stride_lines(cz, k, rim));
        for zw in zs.windows(2) {
            for xw in xs.windows(2) {
                let (h00, h10, h01, h11) = (h(xw[0], zw[0]), h(xw[1], zw[0]), h(xw[0], zw[1]), h(xw[1], zw[1]));
                let (w, d) = ((xw[1] - xw[0]) as f32, (zw[1] - zw[0]) as f32);
                for z in zw[0]..=zw[1] {
                    let v = (z - zw[0]) as f32 / d;
                    for x in xw[0]..=xw[1] {
                        let u = (x - xw[0]) as f32 / w;
                        let b = (h00 * (1.0 - u) + h10 * u) * (1.0 - v) + (h01 * (1.0 - u) + h11 * u) * v;
                        *e = e.max((h(x, z) - b).abs());
                    }
                }
            }
        }
    }

    err
}

impl HfPatch {
    /// Whether it has vertices to draw (its own buffer, the shared flat one or a pool's slot).
    fn has_geometry(&self) -> bool {
        self.vb.is_some() || self.pooled.is_some()
    }

    /// The buffer its vertices are in, and the first of them.
    fn vertices(&self) -> Option<(ID3D11Buffer, i32)> {
        match &self.pooled {
            Some(s) => Some((s.buffer.clone(), s.base)),
            None => self.vb.clone().map(|vb| (vb, 0)),
        }
    }

    /// What tells its vertices apart from other patches' (the batching key): the slot, else the buffer.
    fn vertices_key(&self) -> usize {
        match &self.pooled {
            Some(s) => Arc::as_ptr(s) as usize,
            None => self.vb.as_ref().map_or(0, |b| b.as_raw() as usize),
        }
    }
}

/// The patches of one heights buffer: every placement of a tile draws the same ones with its own instance rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct HfGeo {
    /// The buffer it was built from (held: its address is the key) and its grid.
    heights: Arc<Vec<f32>>,
    nx: i32,
    nz: i32,
    step: f32,
    ox: f32,
    oz: f32,
    patches: Vec<HfPatch>,

    /// Cells a side of its patches (`patch_cells`).
    cells: i32,
}

impl HfGeo {
    /// An empty one for a terrain's grid.
    fn new(t: &Terrain) -> Self {
        Self { nx: t.nx, nz: t.nz, step: t.step, ox: t.origin_x, oz: t.origin_z, cells: patch_cells(t), ..Default::default() }
    }

    fn same_grid(&self, t: &Terrain) -> bool {
        self.cells == patch_cells(t)
            && self.nx == t.nx
            && self.nz == t.nz
            && self.step == t.step
            && self.ox == t.origin_x
            && self.oz == t.origin_z
            && self.heights.len() == t.heights.len()
    }
}

/// A patch as an entity places it: its world box (scene units), its size and its instance rows (the 3 x 4 world matrix of the patch grid in
/// game units; the draw moves them into its LF group's frame).
#[derive(Clone, Copy, Debug, Default)]
struct PlacedPatch {
    bmin: [f32; 3],
    bmax: [f32; 3],
    cx: i32,
    cz: i32,
    patch: usize,
    row: [f32; 12],

    /// Cells a side of its buffer's patches.
    cells: i32,

    /// The terrain's rim (`Terrain::rim`) when the patch is its whole grid, else 0: the main view's strides go by it
    /// (`terrain_grid_ib`).
    rim: i32,

    /// Its `HfPatch::err` in scene units (the world's vertical scale).
    err: [f32; STRIDE_LEVELS],

    /// A Three Kingdoms terrain with a skirt ring (`Terrain::rim` > 0): the main view's strides go by `err` also when it is more than one
    /// patch (`rim` 0).
    ringed: bool,

    /// Its vertices' key (`HfPatch::vertices_key`): the patches of one buffer, and every flat patch (they share one), draw as one batch.
    vb: usize,
}

/// A terrain entity's geometry as its world matrix places it (cached until the matrix, the buffer or the LF change).
#[derive(Clone, Debug, Default)]
pub(crate) struct Placed {
    key: usize,
    pub(crate) world: Float4x4,
    lf: u64,
    units: f32,
    lod: bool,
    step: f32,
    patches: Vec<PlacedPatch>,

    /// The box around its patches (world, scene units): a view tests it before the patches.
    bmin: [f32; 3],
    bmax: [f32; 3],

    /// The material's blend box: its id, the world box (min x y z, max x y z, scene units) and the rotation index of the material's maps.
    pub(crate) blend_box: Option<(u64, [f32; 6], f32)>,
}

/// An LF map on the GPU: a square window of its heights around the camera (R16 unorm, rows from the highest z down, as the shader addresses
/// them: `LF_WINDOW` samples a side at most, the whole map when it is smaller) and its normals.
#[derive(Clone, Debug, Default)]
pub(crate) struct LfGpu {
    window: Option<ID3D11ShaderResourceView>,
    window_tex: Option<ID3D11Texture2D>,

    /// The samples' revision this copy is of, and the samples edited since that the window still has to take (i0, j0, i1, j1; end
    /// exclusive): an edit updates those texels, not the textures.
    revision: u64,
    window_dirty: Option<[i32; 4]>,

    /// The window's first sample (column, row of the map) and its side.
    i0: i32,
    j0: i32,
    n: i32,

    /// The normals rolled for a render origin (the shader reads them at the relative position, wrapping), copied on the GPU from the
    /// unrolled ones (`normal_src`) when the origin moves.
    pub(crate) normal: Texture,
    normal_origin: Float3,
    normal_src: Option<ID3D11Texture2D>,
    normal_dst: Option<ID3D11Texture2D>,
}

/// The most samples a side of an LF window (8 MB; 64 km of the campaign map's 32-unit samples).
const LF_WINDOW: i32 = 2048;

/// An LF group's draw: its height texture's view, side, the world position of its column 0 and (row-wise) its sample past the last row, the
/// shader's uv offset and the frame shift that go with them.
struct LfDraw {
    srv: Option<ID3D11ShaderResourceView>,
    n: f32,

    /// The window's size in world units along x and z (z longer on a campaign map: the LF's own z step).
    width: f32,
    width_z: f32,
    scale: f32,
    offset: f32,
    uv_offset: f32,
    shift: [f32; 2],
}

/// A material's blend boxes this frame (with the LF map their terrains read): the instance rows.
type MaterialBoxes = (Arc<TerrainMaterial>, Option<Arc<LfMap>>, Vec<f32>, bool);

/// One patch's vertex buffer: the (cells + 1)² grid (x, height, z), x and z in cells of the patch; past the grid's last row or column the vertices
/// repeat its edge (the index buffers of a smaller patch never reach them).
fn hf_patch_vb(
    dev: &ID3D11Device,
    flat_vbs: &FlatPatches,
    t: &Terrain,
    pi: i32,
    pj: i32,
    cells: i32,
) -> (Option<ID3D11Buffer>, Option<f32>) {
    // A flat patch (its grid's heights all one value: a campaign's LF ground, its shared-geometry tiles) is the same grid wherever it
    // is: one buffer of heights 0 for all of them, its height in its instances, so they draw as one batch (they were a draw call each).
    let at = |x: i32, z: i32| t.height_at((pi * cells + x).min(t.nx - 1), (pj * cells + z).min(t.nz - 1));
    let h0 = at(0, 0);
    let flat = (0..=cells).all(|z| (0..=cells).all(|x| at(x, z).to_bits() == h0.to_bits()));
    if flat {
        let mut shared = flat_vbs.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, vb)) = shared.iter().find(|(c, _)| *c == cells) {
            return (Some(vb.clone()), Some(h0));
        }

        let v: Vec<f32> = (0..=cells).flat_map(|z| (0..=cells).flat_map(move |x| [x as f32, 0.0, z as f32])).collect();
        let vb = immutable_buffer(dev, &f32_bytes(&v), D3D11_BIND_VERTEX_BUFFER);
        if let Some(vb) = &vb {
            shared.push((cells, vb.clone()));
        }

        return (vb, Some(h0));
    }

    let mut v = Vec::with_capacity(((cells + 1) * (cells + 1) * 3) as usize);
    for z in 0..=cells {
        let j = (pj * cells + z).min(t.nz - 1);
        for x in 0..=cells {
            let i = (pi * cells + x).min(t.nx - 1);
            v.extend([x as f32, t.height_at(i, j), z as f32]);
        }
    }

    (immutable_buffer(dev, &f32_bytes(&v), D3D11_BIND_VERTEX_BUFFER), None)
}

/// A heights buffer's patches from `g` (empty, or the same grid's from an older buffer: only the patches whose heights differ are made
/// again). The device is free-threaded: a loading thread may run it.
fn fill_hf(dev: &ID3D11Device, flat_vbs: &FlatPatches, mut g: HfGeo, t: &Terrain) -> HfGeo {
    let (cx, cz, cells) = (t.nx - 1, t.nz - 1, g.cells);
    let (px, pz) = ((cx + cells - 1) / cells, (cz + cells - 1) / cells);
    let reuse = g.patches.len() == (px * pz) as usize;
    if !reuse {
        g.patches = (0..px * pz).map(|k| HfPatch { pi: k % px, pj: k / px, ..Default::default() }).collect();
    }

    for p in &mut g.patches {
        (p.cx, p.cz) = (cells.min(cx - p.pi * cells), cells.min(cz - p.pj * cells));
    }

    let (old_h, nx) = (g.heights.clone(), t.nx as usize);
    let patches = std::mem::take(&mut g.patches);
    // Which changed: compared on the pool (a city's heights are a millisecond at each step of a stroke).
    let compare = reuse && !t.heights.is_empty() && old_h.len() == t.heights.len();
    let rects = patches
        .iter()
        .map(|p| {
            let (i, j) = ((p.pi * cells) as usize, (p.pj * cells) as usize);
            (p.has_geometry(), [i, i + p.cx as usize, j, j + p.cz as usize])
        })
        .collect::<Vec<_>>();
    let dirty = rects
        .into_par_iter()
        .map(|(made, [i0, i1, j0, j1])| {
            !compare
                || !made
                || (j0..=j1).any(|j| {
                    let row = j * nx + i0..=j * nx + i1;
                    t.heights[row.clone()].iter().zip(&old_h[row]).any(|(a, b)| a.to_bits() != b.to_bits())
                })
        })
        .collect::<Vec<_>>();
    g.patches = patches
        .into_iter()
        .zip(dirty)
        .map(|(mut p, dirty)| {
            let (i0, i1) = ((p.pi * cells) as usize, (p.pi * cells + p.cx) as usize);
            let (j0, j1) = ((p.pj * cells) as usize, (p.pj * cells + p.cz) as usize);
            if dirty {
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for j in j0..=j1 {
                    for i in i0..=i1 {
                        let h = t.height_at(i as i32, j as i32);
                        (lo, hi) = (lo.min(h), hi.max(h));
                    }
                }

                (p.lo, p.hi) = (lo, hi);
                let rim = if px * pz == 1 { t.rim } else { 0 };
                let (i0, j0) = (p.pi * cells, p.pj * cells);
                p.err = stride_error(p.cx, p.cz, rim, &|x, z| t.height_at(i0 + x, j0 + z));
                (p.vb, p.level) = hf_patch_vb(dev, flat_vbs, t, p.pi, p.pj, cells);
                // Its old slot goes back to the pool; the main thread pools the new vertices (`pool_patches`).
                p.pooled = None;
            }

            p
        })
        .collect();

    g.heights = t.heights.clone();
    g
}

/// What a loading thread made of a material: its GPU side, the texture arrays it read (for the cache) and what went wrong.
struct MaterialBuilt {
    id: u64,
    gpu: TerrainMatGpu,
    arrays: Vec<((String, bool), Texture)>,
    errors: Vec<String>,
}

/// The GPU side of a terrain material: the tile's maps (mipmapped), the climate's texture arrays (`have` gives the ones already made), the
/// light parameter texture. The device is free-threaded: a loading thread may run it.
fn material_gpu(
    dev: &ID3D11Device,
    files: &dyn crate::files::Files,
    m: &TerrainMaterial,
    have: &dyn Fn(&(String, bool)) -> Option<Texture>,
) -> MaterialBuilt {
    let mut errors = vec![];
    let mut img = |im: &TerrainImage, what: &str| {
        let t = im.rgba.as_ref().map(|rgba| make_rgba_texture(dev, im.w, im.h, rgba, false)).unwrap_or_default();
        if t.srv.is_none() {
            errors.push(format!("terrain material: {what} map did not upload"));
        }

        t
    };

    // The blend and index maps change under a paint stroke: written in place, not made again.
    let patchable = match (&m.blend.rgba, &m.index.rgba) {
        (Some(b), Some(i)) if !m.baked => crate::texture::PatchableRgba::new(dev, m.blend.w, m.blend.h, b)
            .zip(crate::texture::PatchableRgba::new(dev, m.index.w, m.index.h, i)),
        _ => None,
    };

    let (blend, index) = match &patchable {
        Some((b, i)) => (b.texture.clone(), i.texture.clone()),
        None if m.baked => (img(&m.blend, "colour"), Texture::default()),
        None => (img(&m.blend, "blend"), img(&m.index, "index")),
    };

    let patchable_normal = m.normal.rgba.as_ref().and_then(|n| crate::texture::PatchableRgba::new(dev, m.normal.w, m.normal.h, n));
    let normal = patchable_normal.as_ref().map_or_else(|| img(&m.normal, "normal"), |p| p.texture.clone());
    let mut g = TerrainMatGpu {
        normal_id: m.normal_id,
        blend_id: m.blend_id,
        patchable: patchable.map(|p| std::sync::Arc::new(std::sync::Mutex::new(p))),
        patchable_normal: patchable_normal.map(|p| std::sync::Arc::new(std::sync::Mutex::new(p))),
        blend,
        index,
        normal,

        // The tile's weight where it overlaps its neighbours (a map context's); alone, 1 over the whole rectangle.
        alpha: m
            .alpha
            .rgba
            .as_ref()
            .map_or_else(|| make_solid_texture(dev, 0xFFFF_FFFF), |rgba| make_rgba_texture(dev, m.alpha.w, m.alpha.h, rgba, false)),

        // A flat normal (the far-distance normal map is switched off with g_far_tile_distance).
        lf_normal: make_solid_texture(dev, 0x7F00_7FFF),
        black: make_solid_texture(dev, 0),
        ..Default::default()
    };

    // The diffuse / normal texture arrays: slot = 4 * group + variation.
    let mut arrays = vec![];
    let mut array = |paths: &[String; 16], srgb: bool| {
        let key = (paths.join("|"), srgb);
        if let Some(t) = have(&key) {
            return t;
        }

        let mut bytes = vec![None; 16];
        for (i, path) in paths.iter().enumerate() {
            if path.is_empty() || !files.exists(path) {
                continue;
            }

            match files.read(path) {
                Ok(data) => bytes[i] = Some(data),
                Err(error) => errors.push(format!("terrain material: {path}: {error}")),
            }
        }

        let slices = bytes.iter().map(|b| b.as_deref()).collect::<Vec<_>>();
        let (t, bad) = load_dds_array(dev, &slices, srgb, !srgb);
        if bad > 0 {
            errors.push(format!(
                "terrain material: {bad} texture(s) of the climate differ in size / format from the others and are drawn neutral"
            ));
        }

        arrays.push((key, t.clone()));
        t
    };

    if !m.baked {
        g.diffuse = array(&m.diffuse, true);
        g.normals = array(&m.normal_tex, false);
        if g.diffuse.srv.is_none() || g.normals.srv.is_none() {
            errors.push("terrain material: the texture arrays did not build".to_owned());
        }
    }

    // s_light_params: 16 texels (smoothness, reflectivity) per slot.
    let lp: Vec<f32> = (0..16).flat_map(|i| [m.smoothness[i], m.reflectivity[i]]).collect();
    let td = D3D11_TEXTURE2D_DESC {
        Width: 16,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32G32_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };

    let sd = [InitData::new(bytemuck::cast_slice(&lp), 16 * 8)];
    if let Ok(tx) = dev.create_texture_2d(&td, Some(&sd)) {
        g.light_params = dev.create_shader_resource_view(&tx, None).ok();
    }

    MaterialBuilt { id: m.id, gpu: g, arrays, errors }
}

/// What the loading threads finished for the terrain pass (taken in at the next frame).
#[derive(Default)]
pub(crate) struct TerrainJobs {
    materials: Vec<MaterialBuilt>,
    hf: Vec<(usize, HfGeo)>,
}

// SAFETY: D3D11 device children (buffers, textures, views) are free-threaded and reference counted atomically (see SharedDevice); the
// immediate context never goes through these.
unsafe impl Send for TerrainMatGpu {}
// SAFETY: as above.
unsafe impl Send for HfGeo {}
// SAFETY: as above.
unsafe impl Send for MaterialBuilt {}

/// The key of a terrain's heights: its buffer (by its address: held by the geometry while it is kept, so it is not reused) and the grid it
/// is laid on (its size, step and origin: `HfGeo` takes them from the terrain that makes it). By the buffer alone, terrains sharing one
/// (the map context's flat and zero grids, made once by size) at another step or origin would be placed on the first's grid.
fn hf_key(t: &Terrain) -> usize {
    let mut h = Arc::as_ptr(&t.heights) as usize as u64;
    for v in [t.step.to_bits(), t.origin_x.to_bits(), t.origin_z.to_bits(), t.nx as u32, t.nz as u32] {
        h = (h ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3);
    }
    h as usize
}

/// The rotation index of the blend shader's table (`icb`: 0 none, 1 (u, v) -> (-v, u), 2 (-u, -v), 3 (v, -u)) that takes a world point of a
/// box back to the material's own uv under a world matrix (a turn about y in steps of 90 degrees).
pub(super) fn rotation_index(w: &Float4x4) -> f32 {
    let (a, c) = (w.m[0][0], w.m[2][0]);
    let l = (a * a + c * c).sqrt().max(1e-12);
    let (a, c) = (a / l, c / l);
    if a > 0.5 {
        0.0
    } else if a < -0.5 {
        2.0
    } else if c < 0.0 {
        1.0
    } else {
        3.0
    }
}

/// The GPU side of a terrain material.
#[derive(Clone, Debug, Default)]
pub(crate) struct TerrainMatGpu {
    pub(crate) blend: Texture,
    pub(crate) index: Texture,
    pub(crate) normal: Texture,
    pub(crate) alpha: Texture,
    pub(crate) lf_normal: Texture,
    black: Texture,
    pub(crate) diffuse: Texture,
    pub(crate) normals: Texture,
    normal_id: u64,
    blend_id: u64,
    pub(crate) light_params: Option<ID3D11ShaderResourceView>,

    /// The blend and index maps as textures written in place (`TerrainMaterial::blend_dirty`), and the normal map (`normal_dirty`).
    patchable: Option<crate::texture::PatchableMaps>,
    patchable_normal: Option<std::sync::Arc<std::sync::Mutex<crate::texture::PatchableRgba>>>,

    /// The material update it was last used in.
    used: u64,
}

/// What the resolve binds for a campaign map's season snow (`Renderer::campaign_snow_layer`).
struct SnowLayer {
    mask: Option<ID3D11ShaderResourceView>,
    array: Option<ID3D11ShaderResourceView>,

    /// The mask's world size (game units) and the uv offset; the snow group's repeat (game units).
    world: [f32; 2],
    offset: f32,
    repeat: f32,
}

/// A campaign map's season snow for the resolve: the snow group's four variations as a texture array (layer 0 of the resolve's extra
/// layers) and the season's snow mask as an R8 texture (its green, the burnt ground's layer, stays 0), its rows rolled by `roll` so the
/// resolve's one uv offset fits both axes (the mask sampler wraps).
#[derive(Default)]
struct CampaignSnowGpu {
    key: (String, String, String),
    mask: Vec<u8>,
    w: u32,
    h: u32,
    roll: Option<i64>,
    mask_srv: Option<ID3D11ShaderResourceView>,
    array: Option<ID3D11ShaderResourceView>,
}

pub(crate) use wce_foundation::id_hash::{IdMap, IdSet};

/// The terrain pass's targets, of the view's size.
#[derive(Default)]
pub(crate) struct TerrainTargets {
    viewz: Target,
    acc: [Target; 3],
    sea_zw: Target,
    size: (u32, u32),
}

impl TerrainGpuState {
    /// Takes `other` for the pass's targets and gives its own (Three Kingdoms' probe draws its faces in a size of its own: with one set the
    /// pass would make them anew for every face, and again for the view after it).
    pub(crate) fn swap_targets(&mut self, other: &mut TerrainTargets) {
        std::mem::swap(&mut self.viewz, &mut other.viewz);
        std::mem::swap(&mut self.acc, &mut other.acc);
        std::mem::swap(&mut self.sea_zw, &mut other.sea_zw);
        std::mem::swap(&mut self.rt_w, &mut other.size.0);
        std::mem::swap(&mut self.rt_h, &mut other.size.1);
    }
}

/// The terrain pass's state.
#[derive(Default)]
pub(crate) struct TerrainGpuState {
    /// Three Kingdoms' own terrain pass (`terrain_3k`).
    pub(crate) tk: super::terrain_3k::TkState,

    pub active: bool,

    /// The frame camera's eye, for the patches' level of detail (the shadow pass runs before the camera is set).
    pub lod_eye: Float3,
    pub failed: bool,

    /// The patches of the heights buffers by key, and each terrain entity's placement of its buffer.
    hf: IdMap<usize, HfGeo>,

    /// The flat patches' shared vertex buffers.
    flat_vbs: FlatPatches,

    /// The other patches' vertices, packed into shared buffers by patch size.
    pool: PatchPool,

    /// The patch draws' instance rows (`plan_patches`: every LF group's of a pass in one upload, grown to fit), the uploads so far, and the
    /// last pass's plan: the next pass over the same patches in the same frame (the surface's second pass) draws it again as it is.
    patch_inst_vb: Option<ID3D11Buffer>,
    patch_inst_bytes: usize,
    patch_uploads: u64,
    patch_plan: Option<PatchPlan>,

    /// The frame's terrain list as the patch planning reads it (`TerrainRec`, made with the list), the patches of all of them in a row,
    /// and each entity's record.
    recs: Vec<TerrainRec>,
    precs: Vec<PlacedPatch>,
    rec_of: IdMap<EntityId, u32>,

    /// Each record's cluster (`clusters`): a view walks the records in their slots' order, taking those of the clusters in it.
    cluster_of: Vec<u32>,

    /// The list kept from frame to frame (`terrain_surface_entities`): each slot's entity (records, clusters and the patches' store
    /// `precs` by slot), the free slots, the patches of freed slots still in the store, each live slot's place in the frame's list, the
    /// clusters by grid cell (and the one of the terrains without a box) and the cell's size. Made whole again only when the terrains'
    /// placements may all change; while a streamed map changes, the terrains that come and go (made again every frame, 3.8 ms).
    slot_ids: Vec<EntityId>,
    free_slots: Vec<u32>,
    precs_dead: usize,
    pos_of_slot: Vec<u32>,
    cluster_at: IdMap<(i32, i32), u32>,
    cluster_always: Option<u32>,
    cluster_cell: f32,
    seen: Vec<u64>,
    seen_mark: u64,
    moved_ids: Vec<EntityId>,

    /// The views' plans made ahead this frame (`terrain_view_jobs`), and the surface's blend boxes made with its plan.
    prepared: Vec<PreparedView>,
    surface_boxes: Option<(PlanKey, Vec<BoxGroup>)>,

    /// The blend boxes' instance rows (every material's in one upload), grown to fit.
    box_inst_vb: Option<ID3D11Buffer>,
    box_inst_bytes: usize,

    /// The loading threads' work: what they finished, the buffers and materials they are making, and when a buffer they made came (kept a
    /// while for its chunk, which goes on the scene after).
    jobs: Arc<std::sync::Mutex<TerrainJobs>>,
    hf_pending: IdSet<usize>,
    hf_made: HashMap<usize, u64>,
    mat_pending: std::collections::HashSet<u64>,
    pub(crate) placed: IdMap<EntityId, Placed>,
    pub(crate) mat: BTreeMap<u64, TerrainMatGpu>,

    /// The custom meshes by id (`terrain_custom`).
    pub(crate) custom: IdMap<u64, super::terrain_custom::CustomGpu>,

    /// The map context terrains left out for want of a material or heights, said once each.
    unusable_logged: std::collections::HashSet<EntityId>,

    /// The LF maps by id, and a zero one for the terrains without (what the unused height texture reads).
    pub(crate) lf: BTreeMap<u64, LfGpu>,
    lf_zero: Option<ID3D11ShaderResourceView>,

    /// What the geometry was last pruned for: the scene (address), its structure and terrain revisions; and the frame (`clock`) it may be
    /// pruned again from (a streamed map changes its structure every frame while the camera moves: pruned each time, the sets of every
    /// terrain made and searched cost 3 ms a frame).
    prune_key: (usize, u64, u64),
    prune_at: u64,

    /// The terrains moved (the scene's move log, from `moved_at`): a count the frame's list is made again by (`SurfaceFrom::moves`).
    moved_at: u64,
    moves: u64,

    /// The climates' texture arrays by (paths, sRGB): the materials of a scene's tiles mostly use the same ones.
    arrays: BTreeMap<(String, bool), Texture>,

    /// A campaign map's season snow (`RenderScene::campaign_snow`) as the resolve reads it.
    campaign_snow: Option<CampaignSnowGpu>,

    /// A campaign map's far material on the GPU (`RenderScene::campaign_far`): its id, the diffuse and the normal.
    campaign_far: Option<(u64, Option<ID3D11ShaderResourceView>, Option<ID3D11ShaderResourceView>)>,

    /// Material updates so far (a material no terrain uses stays for MATERIAL_KEEP more: a streamed chunk that goes from mid to near and
    /// back would make its maps again).
    material_epoch: u64,

    /// What the materials and arrays were last brought up to date for: the scene (address), its structure and terrain revisions. The
    /// bookkeeping (texture paths joined per terrain) cost 3 ms a frame with a map context's 192 tiles.
    materials_key: (usize, u64, u64),
    /// Index buffers of a patch of cx x cz cells at a stride, and their index counts.
    grid_ib: BTreeMap<(i32, i32, i32, i32, i32), (Option<ID3D11Buffer>, u32)>,
    entities: Vec<EntityId>,

    /// The frame's number (`begin_terrain_frame`) and the terrain entities made ready in it (`terrain_surface_entities`): the material pass
    /// and every shadow cascade take the same list, made once a frame (made per view, a map's 5 500 terrains cost 0.46 ms each time).
    pub(crate) frame: u64,
    surface: Option<(u64, Vec<EntityId>)>,

    /// That list's entities by where they are (indices into it): a view walks the clusters in its frustum, not every terrain (a campaign
    /// view's 11 000 terrains, walked by each of its 21 terrain passes, cost 13 ms a frame).
    clusters: Vec<TerrainCluster>,

    /// What that list was made from, and the LF maps its terrains read: the next frame with the same takes it as it is (made again,
    /// every frame's walk of a campaign view's 20 000 terrains cost 4.6 ms).
    surface_from: Option<SurfaceFrom>,
    surface_lfs: Vec<Arc<LfMap>>,

    /// Counts the changes to the geometry the terrains are placed on (buffers and custom meshes made or dropped).
    pub(crate) made: u64,
    pub(crate) viewz: Target,
    pub(crate) acc: [Target; 3],

    /// The G-buffer's z / w before a campaign map's sea pass (`draw_sea_floor`), and the frame it was taken in: what the campaign sea
    /// reads its depth from, as the game's reads the terrain's depth (capture A: `gbuffer_channel_4_sampler` the terrain passes' depth
    /// target, not the one the sea pass writes). From the sea floor, the water over a coast's sand showed it as dry land.
    pub(crate) sea_zw: Target,
    pub(crate) sea_zw_frame: u64,
    rt_w: u32,
    rt_h: u32,
    pub(crate) box_vb: Option<ID3D11Buffer>,
    pub(crate) box_ib: Option<ID3D11Buffer>,
    pub(crate) resolve_vb: Option<ID3D11Buffer>,
    pub(crate) inst_vb: Option<ID3D11Buffer>,
    pub(crate) ds_depth: Option<ID3D11DepthStencilState>,
    pub(crate) ds_equal: Option<ID3D11DepthStencilState>,
    pub(crate) ds_lequal: Option<ID3D11DepthStencilState>,
    pub(crate) ds_stencil: Option<ID3D11DepthStencilState>,
    pub(crate) ds_resolve: Option<ID3D11DepthStencilState>,

    /// Snow regions: a snowy tile's boxes mark its pixels 3 (2 | 1), resolved apart with the snow's intensity (3 -> 1).
    ds_stencil_snow: Option<ID3D11DepthStencilState>,
    ds_resolve_snow: Option<ID3D11DepthStencilState>,
    pub(crate) bs_add: Option<ID3D11BlendState>,

    /// Rome 2's terrain-blend meshes over the resolved ground: colour blended by the source's alpha (their vertex alpha), alpha kept.
    pub(crate) bs_r2_overlay: Option<ID3D11BlendState>,
    pub(crate) rs_front_cull: Option<ID3D11RasterizerState>,

    /// Rome 2's composite targets (albedo + alpha, normal, gloss) and their size.
    pub(crate) r2_comp: [Target; 3],

    /// The composite as the maps the game's resolve (`_ts`) and grass read (shared.rs `ts_maps_ps`).
    pub(crate) r2_ts: [Target; 3],
    pub(crate) r2_w: u32,
    pub(crate) r2_h: u32,

    /// Rome 2's resolve inputs the grass reads too: the mid-distance detail map (`viewz` holds the depth channel's copy), set by a frame's
    /// resolve.
    pub(crate) r2_detail: Option<ID3D11ShaderResourceView>,
    pub(crate) r2_resolved: bool,
}

/// The frustum test of an axis-aligned box against a view-projection matrix (D3D clip volume: -w <= x, y <= w, 0 <= z <= w).
pub(crate) fn box_in_frustum(vp: &Float4x4, bmin: [f32; 3], bmax: [f32; 3]) -> bool {
    Frustum::new(vp).contains(bmin, bmax)
}

/// A view-projection's six clip planes, made once for the many boxes a pass tests ([`box_in_frustum`] makes them for each box).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frustum([[f32; 4]; 6]);

impl Frustum {
    pub(crate) fn new(vp: &Float4x4) -> Self {
        Self(std::array::from_fn(|plane| {
            std::array::from_fn(|c| {
                let w = vp.m[3][c];
                match plane {
                    0 => w + vp.m[0][c],
                    1 => w - vp.m[0][c],
                    2 => w + vp.m[1][c],
                    3 => w - vp.m[1][c],
                    4 => vp.m[2][c],
                    _ => w - vp.m[2][c],
                }
            })
        }))
    }

    /// The volume without its near plane (`draw_set::Frustum::without_near`).
    pub(crate) fn without_near(mut self) -> Self {
        self.0[4] = [0.0, 0.0, 0.0, 1.0];
        self
    }

    /// Whether an axis-aligned box is at least partly inside (each plane against the box's corner farthest along its normal).
    #[inline]
    pub(crate) fn contains(&self, bmin: [f32; 3], bmax: [f32; 3]) -> bool {
        self.0.iter().all(|p| {
            let (x, y, z) = (
                if p[0] >= 0.0 { bmax[0] } else { bmin[0] },
                if p[1] >= 0.0 { bmax[1] } else { bmin[1] },
                if p[2] >= 0.0 { bmax[2] } else { bmin[2] },
            );
            p[0] * x + p[1] * y + p[2] * z + p[3] >= 0.0
        })
    }
}

/// The entity transforms the material terrain takes: a turn about y (the context's placements, in steps of 90 degrees for the blend boxes),
/// a translation and a scale of z (the tile tool: the height map's rows are not always as far apart as its columns); y stays up.
fn is_ground_world(w: &Float4x4) -> bool {
    let m = &w.m;
    let det = m[0][0] * m[2][2] - m[0][2] * m[2][0];
    m[0][1].abs() < 1e-5
        && m[2][1].abs() < 1e-5
        && m[1][0].abs() < 1e-5
        && m[1][2].abs() < 1e-5
        && (m[1][1] - 1.0).abs() < 1e-5
        && det > 1e-8
}

fn depth_stencil(dev: &ID3D11Device, d: &D3D11_DEPTH_STENCIL_DESC) -> Option<ID3D11DepthStencilState> {
    dev.create_depth_stencil_state(d).ok()
}

impl Renderer {
    fn make_terrain_states(&mut self) {
        if self.terrain.ds_depth.is_some() {
            return;
        }

        let dev = self.dev.clone();
        let t = &mut self.terrain;
        let replace = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_REPLACE,
            StencilFunc: D3D11_COMPARISON_ALWAYS,
        };

        // The surface wins where it is nearest: stencil 2 (ref).
        t.ds_depth = depth_stencil(
            &dev,
            &D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D11_COMPARISON_LESS,
                StencilEnable: true.into(),
                StencilReadMask: 0xFF,
                StencilWriteMask: 0xFF,
                FrontFace: replace,
                BackFace: replace,
            },
        );

        // The same surface again (view-space depth): exactly the pixels it won.
        t.ds_equal = depth_stencil(
            &dev,
            &D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: D3D11_COMPARISON_EQUAL,
                ..Default::default()
            },
        );

        // The terrain-blend meshes' view-space depth comes from another vertex shader than their G-buffer pass: not bit for bit the same depth.
        t.ds_lequal = depth_stencil(
            &dev,
            &D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
                ..Default::default()
            },
        );

        // Only the terrain pixels (stencil 2, or 3 once a snowy tile marked them: bit 1 is what is tested) ...
        let keep = D3D11_DEPTH_STENCILOP_DESC { StencilPassOp: D3D11_STENCIL_OP_KEEP, StencilFunc: D3D11_COMPARISON_EQUAL, ..replace };
        let mut s = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            StencilEnable: true.into(),
            StencilReadMask: 0x02,
            StencilWriteMask: 0xFF,
            FrontFace: keep,
            BackFace: keep,
            ..Default::default()
        };
        t.ds_stencil = depth_stencil(&dev, &s);

        // A snowy tile's boxes (ref 3) also set bit 0 of the pixels they draw.
        let mark = D3D11_DEPTH_STENCILOP_DESC { StencilPassOp: D3D11_STENCIL_OP_REPLACE, ..keep };
        t.ds_stencil_snow = depth_stencil(&dev, &D3D11_DEPTH_STENCIL_DESC { StencilWriteMask: 0x01, FrontFace: mark, BackFace: mark, ..s });

        // ... and they become geometry (stencil 1) for the lights: 2 -> 1 here, 3 -> 1 (bit 1 cleared) in the snowy resolve; the decal bit
        // (`DECAL_RECEIVER`, set with the 2) is not compared and stays.
        s.StencilReadMask = STENCIL_LOW;
        s.FrontFace.StencilPassOp = D3D11_STENCIL_OP_DECR;
        s.BackFace = s.FrontFace;
        t.ds_resolve = depth_stencil(&dev, &s);
        let clear = D3D11_DEPTH_STENCILOP_DESC { StencilPassOp: D3D11_STENCIL_OP_ZERO, ..keep };
        t.ds_resolve_snow =
            depth_stencil(&dev, &D3D11_DEPTH_STENCIL_DESC { StencilWriteMask: 0x02, FrontFace: clear, BackFace: clear, ..s });

        // The tiles accumulate (premultiplied by their alpha).
        t.bs_add = crate::particles::blend_state(
            &dev,
            D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_ONE,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL as u8,
            },
        );

        t.bs_r2_overlay = crate::particles::blend_state(
            &dev,
            D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: (D3D11_COLOR_WRITE_ENABLE_RED | D3D11_COLOR_WRITE_ENABLE_GREEN | D3D11_COLOR_WRITE_ENABLE_BLUE)
                    as u8,
            },
        );

        // The blend boxes: their back faces cover the pixels once, also from inside the box. Not clipped by depth (clamped instead): the
        // back face of a box at the horizon lies past the far plane, and clipped, the ground there got no material (black: the light
        // pass's 0, which Rome 2's log-luminance tone mapping spread into dark blocks).
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_FRONT,
            DepthClipEnable: false.into(),
            ..Default::default()
        };
        t.rs_front_cull = dev.create_rasterizer_state(&rd).ok();

        // The unit box: corner i = (i & 1, i >> 1 & 1, i >> 2 & 1); triangles wound so that (b - a) x (c - a) points outwards, which is clockwise
        // (front) seen from outside.
        let corners: [[f32; 3]; 8] = std::array::from_fn(|i| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32]);

        // -z, +z, -y, +y, -x, +x.
        let quads: [[u16; 4]; 6] = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let mut bi = vec![];
        for q in &quads {
            for (a, b, c) in [(0, 1, 2), (0, 2, 3)] {
                // Oriented by the outward direction of the quad's own centre.
                let (pa, pb, pc) = (corners[q[a] as usize], corners[q[b] as usize], corners[q[c] as usize]);
                let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let mid: [f32; 3] = std::array::from_fn(|k| (pa[k] + pb[k] + pc[k]) / 3.0 - 0.5);
                let dot = n[0] * mid[0] + n[1] * mid[1] + n[2] * mid[2];
                bi.push(q[a]);
                if dot > 0.0 {
                    bi.extend([q[b], q[c]]);
                } else {
                    bi.extend([q[c], q[b]]);
                }
            }
        }

        t.box_vb = immutable_buffer(&dev, &f32_bytes(corners.as_flattened()), D3D11_BIND_VERTEX_BUFFER);
        t.box_ib = immutable_buffer(&dev, &bi.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>(), D3D11_BIND_INDEX_BUFFER);

        // x y z w u v.
        let tri: [[f32; 6]; 6] = [
            [-1.0, -1.0, 0.0, 1.0, 0.0, 1.0],
            [-1.0, 1.0, 0.0, 1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0, 1.0, 1.0, 0.0],
            [-1.0, -1.0, 0.0, 1.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0, 1.0, 0.0],
            [1.0, -1.0, 0.0, 1.0, 1.0, 1.0],
        ];
        t.resolve_vb = immutable_buffer(&dev, &f32_bytes(tri.as_flattened()), D3D11_BIND_VERTEX_BUFFER);
        t.inst_vb = dynamic_buffer(&dev, INSTANCE_BYTES, D3D11_BIND_VERTEX_BUFFER);
    }

    /// The patches of a terrain's heights buffer, shared by the entities that hold the same buffer. A new buffer for an entity whose old one
    /// nobody else draws (a brush stroke on the open tile) rebuilds only the patches whose heights changed. One a loading thread is making
    /// (`terrain_ready`) is left to it.
    fn build_hf(&mut self, id: EntityId, t: &Terrain) {
        let key = hf_key(t);
        if self.terrain.hf.contains_key(&key) || self.terrain.hf_pending.contains(&key) {
            return;
        }

        wce_prof!("terrain.build_hf");
        let old = self.terrain.placed.get(&id).map(|p| p.key).filter(|&k| k != key);
        let exclusive = old.is_some_and(|k| !self.terrain.placed.iter().any(|(&other, p)| other != id && p.key == k));
        let g = match old.filter(|_| exclusive).and_then(|k| self.terrain.hf.remove(&k)) {
            Some(g) if g.same_grid(t) => g,
            _ => HfGeo::new(t),
        };

        let mut g = fill_hf(&self.dev, &self.terrain.flat_vbs, g, t);
        self.pool_patches(&mut g);
        self.terrain.hf.insert(key, g);
        self.terrain.made += 1;

        // Whoever placed the old buffer places the new one again.
        if let Some(p) = self.terrain.placed.get_mut(&id) {
            p.key = usize::MAX;
        }
    }

    /// An entity's placement of its patches: world boxes for culling, instance rows, its blend box (cached until something it depends on
    /// changes).
    fn place_terrain(&mut self, id: EntityId, world: &Float4x4, t: &Terrain) {
        let (key, lf, units) = (hf_key(t), t.lf.as_ref().map_or(0, |lf| lf.id), self.camera.units);
        let material = t.material.as_ref().map(|m| m.id);
        if self.terrain.placed.get(&id).is_some_and(|p| {
            p.key == key && p.world == *world && p.lf == lf && p.units == units && p.lod == t.lod && p.blend_box.map(|b| b.0) == material
        }) {
            return;
        }

        let Some(g) = self.terrain.hf.get(&key) else { return };
        wce_prof!("terrain.place");
        let w = &world.m;
        let mut placed = Placed {
            key,
            world: *world,
            lf,
            units,
            lod: t.lod,
            step: g.step,
            patches: Vec::with_capacity(g.patches.len()),
            bmin: [f32::MAX; 3],
            bmax: [f32::MIN; 3],
            blend_box: None,
        };
        for (k, p) in g.patches.iter().enumerate() {
            if !p.has_geometry() {
                continue;
            }

            // The patch grid's point (x, h, z) in cells is the entity's (ox + x step, h, oz + z step).
            let (ox, oz) = (g.ox + (p.pi * g.cells) as f32 * g.step, g.oz + (p.pj * g.cells) as f32 * g.step);
            let mut row = [0.0f32; 12];
            let level = p.level.unwrap_or(0.0);
            for r in 0..3 {
                row[r * 4..r * 4 + 4].copy_from_slice(
                    &[w[r][0] * g.step, w[r][1], w[r][2] * g.step, w[r][0] * ox + w[r][1] * level + w[r][2] * oz + w[r][3]]
                        .map(|v| v * units),
                );
            }

            // The world box of the patch's corners; the shader moves the surface by up to 9 cm.
            let (x1, z1) = (ox + p.cx as f32 * g.step, oz + p.cz as f32 * g.step);
            let (mut bmin, mut bmax) = ([f32::MAX; 3], [f32::MIN; 3]);
            for (x, y, z) in [
                (ox, p.lo, oz),
                (x1, p.lo, oz),
                (ox, p.lo, z1),
                (x1, p.lo, z1),
                (ox, p.hi, oz),
                (x1, p.hi, oz),
                (ox, p.hi, z1),
                (x1, p.hi, z1),
            ] {
                for r in 0..3 {
                    let v = w[r][0] * x + w[r][1] * y + w[r][2] * z + w[r][3];
                    (bmin[r], bmax[r]) = (bmin[r].min(v), bmax[r].max(v));
                }
            }

            if let Some(lf) = &t.lf {
                let (lo, hi) = lf.range(bmin[0], bmin[2], bmax[0], bmax[2]);
                (bmin[1], bmax[1]) = (bmin[1] + lo, bmax[1] + hi);
            }

            (bmin[1], bmax[1]) = (bmin[1] - 0.2, bmax[1] + 0.2);
            for r in 0..3 {
                (placed.bmin[r], placed.bmax[r]) = (placed.bmin[r].min(bmin[r]), placed.bmax[r].max(bmax[r]));
            }

            let vb = p.vertices_key();
            let rim = if g.patches.len() == 1 { t.rim } else { 0 };
            let err = p.err.map(|e| e * w[1][1].abs());
            let ringed = t.rim > 0 && self.game == super::game::RenderGame::ThreeKingdoms;
            placed.patches.push(PlacedPatch { bmin, bmax, cx: p.cx, cz: p.cz, patch: k, row, vb, cells: g.cells, rim, err, ringed });
        }

        // The blend box: the material's rectangle turned and moved with the entity (not scaled: the tile tool's z scale is in the rectangle),
        // its height range around the terrain's lifted by the LF under it. The world's z stretch (a campaign map's) comes off the turn and
        // goes back on the corners.
        if let Some(m) = t.material.as_ref().filter(|_| !t.no_blend_box) {
            let k = self.camera.z_stretch;
            let (a, c) = (w[0][0], w[2][0] / k);
            let l = (a * a + c * c).sqrt().max(1e-12);
            let (cos, sin) = (a / l, c / l);
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for (x, z) in [(m.x0, m.z0), (m.x1, m.z0), (m.x0, m.z1), (m.x1, m.z1)] {
                let (x, z) = (x as f32, z as f32);
                let (wx, wz) = (cos * x - sin * z + w[0][3], (sin * x + cos * z) * k + w[2][3]);
                (lo[0], lo[1], hi[0], hi[1]) = (lo[0].min(wx), lo[1].min(wz), hi[0].max(wx), hi[1].max(wz));
            }

            let (lf_lo, lf_hi) = t.lf.as_ref().map_or((0.0, 0.0), |lf| lf.range(lo[0], lo[1], hi[0], hi[1]));
            let (y0, y1) = (m.y0 as f32 + w[1][3] + lf_lo, m.y1 as f32 + w[1][3] + lf_hi);
            placed.blend_box = Some((m.id, [lo[0], y0, lo[1], hi[0], y1, hi[1]], rotation_index(world)));
        }

        self.terrain.placed.insert(id, placed);
    }

    /// The GPU side of an LF map: its normal map for the render origin (the heights' window is made when drawn, around the camera).
    fn build_lf(&mut self, lf: &LfMap) {
        let o = self.camera.origin;
        let revision = lf.values.revision();
        if self.terrain.lf.get(&lf.id).is_some_and(|g| g.normal_origin == o && g.revision == revision) {
            return;
        }

        let mut g = self.terrain.lf.remove(&lf.id).unwrap_or_default();
        let (w, h) = (lf.normal.w, lf.normal.h);
        // Made again when the map's normals change size (the copies below address them by its size).
        if (g.normal_src.is_none() || g.normal.width != w || g.normal.height != h)
            && let Some(rgba) = lf.normal.rgba.as_ref().filter(|p| w > 0 && h > 0 && p.len() >= (w * h * 4) as usize)
        {
            // One level: its texel is 64 units or so, more than a pixel covers within the far plane (the smaller levels are never read),
            // and a level can be rolled exactly by any whole number of texels.
            // DEFAULT: an edit of the samples updates its texels.
            let mut td = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };

            g.normal_src = self.dev.create_texture_2d(&td, Some(&[InitData::new(&rgba[..(w * h * 4) as usize], w * 4)])).ok();
            td.Usage = D3D11_USAGE_DEFAULT;
            g.normal_dst = self.dev.create_texture_2d(&td, None).ok();
            let srv = g.normal_dst.as_ref().and_then(|t| self.dev.create_shader_resource_view(t, None).ok());
            g.normal = Texture { srv, width: w, height: h, mips: 1, depth: 1, format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() };
        }

        // Samples edited since: their normal texels again, the window's rows later (`lf_draw`).
        if g.revision != revision {
            if let Some(r) = lf.values.take_dirty() {
                self.update_lf_normals(lf, g.normal_src.as_ref(), r);
                g.window_dirty = Some(g.window_dirty.map_or(r, |d| [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])]));
            }

            g.revision = revision;
        }

        // The shader reads it at uv = (x, -z) / normal_world of the position relative to the origin: rolled by the origin's texels (it is
        // on their grid), column c holds the source's c + ox / texel, row r its r - oz / texel. Four copies at most (the wrap splits both
        // axes).
        if let (Some(src), Some(dst)) = (&g.normal_src, &g.normal_dst) {
            let (tx, tz) = (f64::from(lf.normal_world[0]) / f64::from(w), f64::from(lf.normal_world[1]) / f64::from(h));
            let sx = ((f64::from(o.x) / tx).round() as i64).rem_euclid(i64::from(w)) as u32;
            let sy = (-(f64::from(o.z) / tz).round() as i64).rem_euclid(i64::from(h)) as u32;
            for (dx0, cx0, cx1) in [(0, sx, w), (w - sx, 0, sx)] {
                for (dy0, cy0, cy1) in [(0, sy, h), (h - sy, 0, sy)] {
                    if cx1 > cx0 && cy1 > cy0 {
                        let b = D3D11_BOX { left: cx0, top: cy0, front: 0, right: cx1, bottom: cy1, back: 1 };
                        self.ctx.copy_subresource_region(dst, 0, [dx0, dy0, 0], src, 0, Some(&b));
                    }
                }
            }
        }

        g.normal_origin = o;
        self.terrain.lf.insert(lf.id, g);
    }

    /// An LF group's height texture and addressing for the camera at `eye`. The game's vertex shader reads it at `world xz /
    /// g_world_dimensions + g_lf_uv_offset`: ONE offset for both axes, so a texture's column 0 and its rows must start at the same x and z.
    /// The terrain is drawn in a frame moved by `shift` (the camera constants moved with it) where they do; the offset slides that frame's
    /// origin along the texture's diagonal, to the camera: the terrain's coordinates stay small where it is seen (moved to the map's corner,
    /// 80 km away on the campaign map, they lost the depth's precision: the sea showed through the ground). The window is a square of the map
    /// around the camera, made again when the camera leaves its middle.
    fn lf_draw(&mut self, lf: &LfMap, eye: Float3) -> LfDraw {
        let (s, sz) = (lf.step, lf.dz());
        let n = LF_WINDOW.min((lf.nx.max(lf.nz) as u32).next_power_of_two() as i32);
        let Some(g) = self.terrain.lf.get(&lf.id).cloned() else {
            return LfDraw { srv: None, n: 2.0, width: 1.0e6, width_z: 1.0e6, scale: 0.0, offset: 0.0, uv_offset: 0.0, shift: [0.0, 0.0] };
        };

        // The camera's sample; the window whole when the map fits, else centred on it once it is a quarter of the window off its middle.
        let (ci, cj) = (((eye.x - lf.x0) / s).round() as i32, ((eye.z - lf.z0) / sz).round() as i32);
        let whole = n >= lf.nx && n >= lf.nz;
        let stale =
            g.window.is_none() || g.n != n || (!whole && ((ci - (g.i0 + n / 2)).abs() > n / 4 || (cj - (g.j0 + n / 2)).abs() > n / 4));
        let g = if stale {
            let (i0, j0) = if whole { (0, 0) } else { (ci - n / 2, cj - n / 2) };
            let mut tex = vec![0u16; (n * n) as usize];
            let values = lf.values.read();
            if values.len() == (lf.nx * lf.nz) as usize {
                for (r, row) in tex.chunks_mut(n as usize).enumerate() {
                    let j = (j0 + n - 1 - r as i32).clamp(0, lf.nz - 1);
                    for (c, v) in row.iter_mut().enumerate() {
                        *v = values[(j * lf.nx + (i0 + c as i32).clamp(0, lf.nx - 1)) as usize];
                    }
                }
            }

            drop(values);

            // DEFAULT: an edit of the samples updates its rows (`window_dirty`).
            let td = D3D11_TEXTURE2D_DESC {
                Width: n as u32,
                Height: n as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R16_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };

            let sd = [InitData::new(bytemuck::cast_slice(&tex), (n * 2) as u32)];
            let window_tex = self.dev.create_texture_2d(&td, Some(&sd)).ok();
            let window = window_tex.as_ref().and_then(|tx| self.dev.create_shader_resource_view(tx, None).ok());
            if window.is_none() {
                self.error("terrain: the LF height window did not upload".to_owned());
            }

            let g = LfGpu { window, window_tex, window_dirty: None, i0, j0, n, ..g };
            self.terrain.lf.insert(lf.id, g.clone());
            g
        } else {
            if let Some(d) = g.window_dirty {
                self.update_lf_window(lf, &g, d);
                if let Some(stored) = self.terrain.lf.get_mut(&lf.id) {
                    stored.window_dirty = None;
                }
            }

            g
        };

        // Column 0 at x_t, the row past the last at z_t; the shift is the point of the diagonal through them nearest the camera (one uv
        // offset for both axes: the window's diagonal in uv, its sizes w and wz in the world).
        let (x_t, z_t, w, wz) = (lf.x0 + g.i0 as f32 * s, lf.z0 + (g.j0 - 1) as f32 * sz, n as f32 * s, n as f32 * sz);
        let uv_offset = ((eye.x - x_t) / w + (eye.z - z_t) / wz) / 2.0;
        LfDraw {
            srv: g.window,
            n: n as f32,
            width: w,
            width_z: wz,
            scale: lf.scale,
            offset: lf.offset,
            uv_offset,
            shift: [x_t + uv_offset * w, z_t + uv_offset * wz],
        }
    }

    /// Edited samples (i0, j0, i1, j1; end exclusive) into an LF window: the rows and columns of them it holds.
    fn update_lf_window(&self, lf: &LfMap, g: &LfGpu, d: [i32; 4]) {
        let Some(tex) = &g.window_tex else { return };
        let (n, i0, j0) = (g.n, g.i0, g.j0);
        let (ci0, ci1) = (d[0].max(i0), d[2].min(i0 + n));
        let (cj0, cj1) = (d[1].max(j0), d[3].min(j0 + n));
        if ci0 >= ci1 || cj0 >= cj1 {
            return;
        }

        // Window row r holds sample row j0 + n - 1 - r.
        let (top, bottom) = (j0 + n - cj1, j0 + n - cj0);
        let values = lf.values.read();
        let mut rows = Vec::with_capacity(((ci1 - ci0) * (bottom - top)) as usize);
        for r in top..bottom {
            let j = (j0 + n - 1 - r).clamp(0, lf.nz - 1);
            rows.extend((ci0..ci1).map(|i| values[(j * lf.nx + i.clamp(0, lf.nx - 1)) as usize]));
        }

        drop(values);
        let b = D3D11_BOX { left: (ci0 - i0) as u32, top: top as u32, front: 0, right: (ci1 - i0) as u32, bottom: bottom as u32, back: 1 };
        let _ = self.ctx.update_subresource(tex, 0, Some(&b), bytemuck::cast_slice(&rows), ((ci1 - ci0) * 2) as u32, 0);
    }

    /// Edited samples (i0, j0, i1, j1; end exclusive) into the unrolled LF normal map: the texels whose normals they move (a texel's
    /// samples around: the normal takes the heights a texel to each side), in up to four pieces where the torus wraps.
    fn update_lf_normals(&self, lf: &LfMap, src: Option<&ID3D11Texture2D>, d: [i32; 4]) {
        let Some(src) = src else { return };
        let (w, h) = lf.normal_size();
        let m = lf.normal_k.max(1) + 1;
        let (c0, r1) = lf.normal_texel_of(d[0] - m, d[1] - m);
        let (c1, r0) = lf.normal_texel_of(d[2] - 1 + m, d[3] - 1 + m);
        let span = |a: i32, b: i32, n: i32| if b >= a { vec![(a, b + 1)] } else { vec![(a, n), (0, b + 1)] };
        let values = lf.values.read();
        for (ca, cb) in span(c0, c1, w) {
            for (ra, rb) in span(r0, r1, h) {
                let mut px = Vec::with_capacity(((cb - ca) * (rb - ra) * 4) as usize);
                for r in ra..rb {
                    for c in ca..cb {
                        px.extend_from_slice(&lf.normal_texel(&values, c, r));
                    }
                }

                let b = D3D11_BOX { left: ca as u32, top: ra as u32, front: 0, right: cb as u32, bottom: rb as u32, back: 1 };
                let _ = self.ctx.update_subresource(src, 0, Some(&b), &px, ((cb - ca) * 4) as u32, 0);
            }
        }
    }

    /// A campaign map's far material's textures (made once a material: RGBA8, one level, as the game's are), none until uploaded.
    fn campaign_far_srvs(
        &mut self,
        f: &wce_scene::render_scene::CampaignFar,
    ) -> Option<(Option<ID3D11ShaderResourceView>, Option<ID3D11ShaderResourceView>)> {
        if self.terrain.campaign_far.as_ref().is_none_or(|c| c.0 != f.id) {
            let n = f.size;
            let make = |px: &[u8]| {
                let td = D3D11_TEXTURE2D_DESC {
                    Width: n,
                    Height: n,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                (px.len() >= (n * n * 4) as usize)
                    .then(|| self.dev.create_texture_2d(&td, Some(&[InitData::new(px, n * 4)])).ok())
                    .flatten()
                    .and_then(|tx| self.dev.create_shader_resource_view(&tx, None).ok())
            };
            let (d, nm) = (make(&f.diffuse), make(&f.normal));
            self.terrain.campaign_far = Some((f.id, d, nm));
        }

        let (_, d, n) = self.terrain.campaign_far.as_ref()?;
        d.is_some().then(|| (d.clone(), n.clone()))
    }

    /// A campaign map's season snow as the resolve draws it: its mask (read once, its rows rolled again when the render origin moves) and
    /// the snow group's array (made once a mask, group and season). The resolve's mask uv is `(x / W + o, -z / H + o)` of the position
    /// relative to the render origin, one offset `o` for both axes: o = (origin.x - corner.x) / W fits x exactly, and the mask's rows are
    /// rolled by the rest of z's ((origin.z - corner.z - H) / H + o of a height; the sampler wraps), within a row. None without a mask.
    fn campaign_snow_layer(&mut self, s: &wce_scene::render_scene::CampaignSnow) -> Option<SnowLayer> {
        let key = (s.mask.clone(), s.group.clone(), s.season.clone());
        if self.terrain.campaign_snow.as_ref().is_none_or(|c| c.key != key) {
            let mut c = CampaignSnowGpu { key, ..Default::default() };
            // The game's masks are L8 DDS: a 128-byte header (height at 12, width at 16), then a byte a cell, row 0 the north edge.
            if let Ok(b) = self.files.read(&s.mask) {
                let at = |o: usize| b.get(o..o + 4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
                let (h, w) = (at(12), at(16));
                let n = w as usize * h as usize;
                if n > 0 && b.len() >= 128 + n {
                    (c.mask, c.w, c.h) = (b[128..128 + n].to_vec(), w, h);
                } else {
                    self.error(format!("campaign snow: {} is not an L8 mask", s.mask));
                }
            }

            let slices: Vec<Option<Vec<u8>>> = (0..4)
                .map(|v| {
                    // The variations are the snow's amounts (their alpha: Attila's 1, 55, 189, 255), so a missing season takes the same
                    // variation's summer (the group ships only `_su`).
                    [
                        format!("{}/{v}_{}_diffuse.dds", s.group, s.season),
                        format!("{}/{v}_su_diffuse.dds", s.group),
                        format!("{}/0_{}_diffuse.dds", s.group, s.season),
                    ]
                    .iter()
                    .find_map(|p| self.files.read(p).ok())
                })
                .collect();
            let refs: Vec<Option<&[u8]>> = slices.iter().map(|b| b.as_deref()).collect();
            let (t, bad) = crate::texture::load_dds_array(&self.dev, &refs, true, false);
            c.array = t.srv;
            wce_foundation::log::info(format!(
                "campaign snow: {} {} x {}, the {} group's {} of 4 variations ({bad} unusable), array {}",
                s.mask,
                c.w,
                c.h,
                s.group,
                slices.iter().filter(|b| b.is_some()).count(),
                if c.array.is_some() { "made" } else { "not made" }
            ));
            self.terrain.campaign_snow = Some(c);
        }

        let (u, o) = (self.camera.units, self.camera.origin);
        let (w, h) = (s.size[0], s.size[1]);
        let c = self.terrain.campaign_snow.as_mut()?;
        if c.mask.is_empty() || c.array.is_none() || w <= 0.0 || h <= 0.0 {
            return None;
        }

        let offset = (o.x - s.corner[0]) / w;
        let rest = (o.z - s.corner[1] - h) / h + offset;
        let roll = ((f64::from(rest) * f64::from(c.h)).round() as i64).rem_euclid(i64::from(c.h));
        if c.roll != Some(roll) {
            // Row r of the texture holds the mask's row r - roll.
            let (cw, ch) = (c.w as usize, c.h as usize);
            let mut px = vec![0u8; cw * ch];
            for r in 0..ch {
                let src = (r as i64 - roll).rem_euclid(ch as i64) as usize;
                px[r * cw..(r + 1) * cw].copy_from_slice(&c.mask[src * cw..(src + 1) * cw]);
            }

            let td = D3D11_TEXTURE2D_DESC {
                Width: c.w,
                Height: c.h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            c.mask_srv = self
                .dev
                .create_texture_2d(&td, Some(&[InitData::new(&px, c.w)]))
                .ok()
                .and_then(|t| self.dev.create_shader_resource_view(&t, None).ok());
            c.roll = Some(roll);
        }

        Some(SnowLayer {
            mask: c.mask_srv.clone(),
            array: c.array.clone(),
            world: [w * u, h * u],
            offset,
            repeat: super::tiling(s.pixel_scale * self.tile_scale(), super::ORIGIN_REACH * u),
        })
    }

    /// The height texture of the terrains without an LF map: zero everywhere.
    fn lf_zero(&mut self) -> Option<ID3D11ShaderResourceView> {
        if self.terrain.lf_zero.is_none() {
            let td = D3D11_TEXTURE2D_DESC {
                Width: 2,
                Height: 2,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R16_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };

            let sd = [InitData::new(bytemuck::cast_slice(&[0u16; 4]), 4)];
            self.terrain.lf_zero =
                self.dev.create_texture_2d(&td, Some(&sd)).and_then(|tx| self.dev.create_shader_resource_view(&tx, None)).ok();
        }

        self.terrain.lf_zero.clone()
    }

    /// The index buffer of a patch of `cx` x `cz` cells joining every `k`-th vertex: blocks of k x k cells (the last row and column of them
    /// narrower where k doesn't divide the patch), two triangles each, but the blocks along the patch's edges keep every edge vertex (a fan
    /// from the block's centre), so patches at any two strides meet without cracks. (The main view's k divides the patch but on a tile
    /// with a rim, below; a shadow cascade's need not, the last blocks narrower.)
    ///
    /// With a rim (`Terrain::rim`, the patch its terrain's whole grid): the rim's cells at full resolution across the edges and every
    /// k-th vertex along them, the inside every k-th both ways; one grid of those lines (no T-junction inside; the skirt covers the
    /// outer edge's cracks).
    fn terrain_grid_ib(&mut self, cells: i32, cx: i32, cz: i32, k: i32, rim: i32) -> (Option<ID3D11Buffer>, u32) {
        if let Some(ib) = self.terrain.grid_ib.get(&(cells, cx, cz, k, rim)) {
            return ib.clone();
        }

        wce_prof!("terrain.grid_ib.make");
        let row = cells + 1;
        let v = |x: i32, z: i32| (z * row + x) as u32;
        let mut idx = Vec::<u32>::with_capacity((cx * cz * 6) as usize);
        if rim > 0 && k > 1 {
            let (xs, zs) = (stride_lines(cx, k, rim), stride_lines(cz, k, rim));
            for zw in zs.windows(2) {
                for xw in xs.windows(2) {
                    let (a, b, c, d) = (v(xw[0], zw[0]), v(xw[1], zw[0]), v(xw[0], zw[1]), v(xw[1], zw[1]));
                    idx.extend([a, c, b, b, c, d]);
                }
            }
        }

        let mut z0 = if rim > 0 && k > 1 { cz } else { 0 };
        while z0 < cz {
            let mut x0 = 0;
            while x0 < cx {
                let (x1, z1) = ((x0 + k).min(cx), (z0 + k).min(cz));
                let (a, b, c, d) = (v(x0, z0), v(x1, z0), v(x0, z1), v(x1, z1));
                let (left, right, bottom, top) = (x0 == 0, x1 == cx, z0 == 0, z1 == cz);
                if k == 1 || !(left || right || bottom || top) {
                    // x right, z up (looking down +y): clockwise = front (the surface faces +y).
                    idx.extend([a, c, b, b, c, d]);
                } else {
                    // The perimeter clockwise (up the left side, along the top, down the right, back along the bottom), every vertex on a patch
                    // edge, the corners only elsewhere; a fan from the centre (clockwise too).
                    let mut ring = vec![];
                    let side = |ring: &mut Vec<u32>, fine: bool, from: (i32, i32), dir: (i32, i32), len: i32| {
                        let n = if fine { len } else { 1 };
                        let st = len / n;
                        for i in 0..n {
                            ring.push(v(from.0 + dir.0 * i * st, from.1 + dir.1 * i * st));
                        }
                    };

                    let (w, h) = (x1 - x0, z1 - z0);
                    side(&mut ring, left, (x0, z0), (0, 1), h);
                    side(&mut ring, top, (x0, z1), (1, 0), w);
                    side(&mut ring, right, (x1, z1), (0, -1), h);
                    side(&mut ring, bottom, (x1, z0), (-1, 0), w);
                    // The centre, or the vertex left of / below it in a block one cell wide (a fan from a point of its side: a few
                    // triangles of no area).
                    let centre = v(x0 + w / 2, z0 + h / 2);
                    for i in 0..ring.len() {
                        idx.extend([centre, ring[i], ring[(i + 1) % ring.len()]]);
                    }
                }

                x0 = x1;
            }

            z0 = (z0 + k).min(cz);
        }

        let bytes: Vec<u8> = if patch_index_format(cells) == DXGI_FORMAT_R16_UINT {
            idx.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect()
        } else {
            idx.iter().flat_map(|i| i.to_le_bytes()).collect()
        };

        let ib = immutable_buffer(&self.dev, &bytes, D3D11_BIND_INDEX_BUFFER);
        let out = (ib, idx.len() as u32);
        self.terrain.grid_ib.insert((cells, cx, cz, k, rim), out.clone());
        out
    }

    /// The GPU side of a terrain material, made now (the open tile's; a map context's are made on the loading threads, see `terrain_ready`).
    fn build_terrain_material(&mut self, m: &TerrainMaterial) {
        if let Some(have) = self.terrain.mat.get_mut(&m.id) {
            // A paint stroke only changes the blend and index maps: the rectangle it changed when the maps here are the ones it changed
            // (written in place), else the maps made again.
            if have.blend_id != m.blend_id
                && let (Some(b), Some(i)) = (&m.blend.rgba, &m.index.rgba)
            {
                let patched =
                    m.blend_dirty.filter(|&(from, _)| from == have.blend_id).zip(have.patchable.as_ref()).is_some_and(|((_, rect), p)| {
                        let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
                        if !p.0.fits(m.blend.w, m.blend.h) || !p.1.fits(m.index.w, m.index.h) {
                            return false;
                        }

                        p.0.patch(&self.ctx, b, rect);
                        p.1.patch(&self.ctx, i, rect);
                        true
                    });

                if patched {
                    have.blend_id = m.blend_id;
                } else if let Some((pb, pi)) = crate::texture::PatchableRgba::new(&self.dev, m.blend.w, m.blend.h, b)
                    .zip(crate::texture::PatchableRgba::new(&self.dev, m.index.w, m.index.h, i))
                {
                    (have.blend, have.index) = (pb.texture.clone(), pi.texture.clone());
                    have.patchable = Some(std::sync::Arc::new(std::sync::Mutex::new((pb, pi))));
                    have.blend_id = m.blend_id;
                }
            }

            // A height stroke only changes the normal map: the rectangle a dab changed when the map here is the one it changed, else the
            // map made again.
            if have.normal_id != m.normal_id
                && let Some(rgba) = &m.normal.rgba
            {
                let patched = m.normal_dirty.filter(|&(from, _)| from == have.normal_id).zip(have.patchable_normal.as_ref()).is_some_and(
                    |((_, rect), p)| {
                        let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
                        p.fits(m.normal.w, m.normal.h) && {
                            p.patch(&self.ctx, rgba, rect);
                            true
                        }
                    },
                );

                if patched {
                    have.normal_id = m.normal_id;
                } else if let Some(p) = crate::texture::PatchableRgba::new(&self.dev, m.normal.w, m.normal.h, rgba) {
                    have.normal = p.texture.clone();
                    have.patchable_normal = Some(std::sync::Arc::new(std::sync::Mutex::new(p)));
                    have.normal_id = m.normal_id;
                }
            }

            return;
        }

        if self.terrain.mat_pending.contains(&m.id) {
            return;
        }

        wce_prof!("terrain.build_material");
        let arrays = &self.terrain.arrays;
        let built = material_gpu(&self.dev, self.files.as_ref(), m, &|k| arrays.get(k).cloned());
        self.take_material(built);
    }

    /// A material made (here or on a loading thread) into the pass's maps.
    fn take_material(&mut self, built: MaterialBuilt) {
        for e in built.errors {
            self.error(e);
        }

        for (k, t) in built.arrays {
            self.terrain.arrays.entry(k).or_insert(t);
        }

        let mut gpu = built.gpu;
        gpu.used = self.terrain.material_epoch;
        self.terrain.mat_pending.remove(&built.id);
        self.terrain.mat.insert(built.id, gpu);
    }

    /// A heights buffer's new patches into the pool (`PatchPool`): their vertices copied on the GPU into a slot, their own buffer let go.
    /// Not the flat ones (they share one buffer already), and kept in their own buffer when the pool has no room.
    fn pool_patches(&mut self, g: &mut HfGeo) {
        for p in &mut g.patches {
            if p.level.is_some() || p.pooled.is_some() {
                continue;
            }

            let Some(vb) = p.vb.clone() else { continue };
            let Some(slot) = self.terrain.pool.take(&self.dev, g.cells) else { continue };
            // The patch's buffer is exactly a slot's (cells + 1)² vertices (`hf_patch_vb`).
            self.ctx.copy_subresource_region(&slot.buffer, 0, [slot.base as u32 * 12, 0, 0], &vb, 0, None);
            p.pooled = Some(Arc::new(slot));
            p.vb = None;
        }
    }

    /// Takes in what the loading threads finished.
    fn poll_terrain_jobs(&mut self) {
        let done = std::mem::take(&mut *self.terrain.jobs.lock().unwrap_or_else(|p| p.into_inner()));
        for m in done.materials {
            self.take_material(m);
        }

        let frame = self.clock.frame;
        for (key, mut g) in done.hf {
            self.pool_patches(&mut g);
            self.terrain.hf_pending.remove(&key);
            self.terrain.hf_made.insert(key, frame);
            self.terrain.hf.insert(key, g);
            self.terrain.made += 1;
        }
    }

    /// Whether a terrain's GPU side (its patches, its material's maps) is ready; what is not is made on the loading threads, and the
    /// renderer takes it in at a later frame. A map context puts a streamed chunk on the scene once its terrains are, so making them never
    /// stalls a frame and the chunk it replaces stays drawn meanwhile.
    pub fn terrain_ready(&mut self, t: &Terrain) -> bool {
        self.poll_terrain_jobs();
        let key = hf_key(t);
        let hf = self.terrain.hf.contains_key(&key);
        if !hf && t.nx >= 2 && t.nz >= 2 && self.terrain.hf_pending.insert(key) {
            let (dev, t, jobs) = (crate::model_cache::SharedDevice(self.dev.clone()), t.clone(), self.terrain.jobs.clone());
            let flat_vbs = self.terrain.flat_vbs.clone();
            io_pool().post(
                move || {
                    let g = fill_hf(dev.device(), &flat_vbs, HfGeo::new(&t), &t);
                    jobs.lock().unwrap_or_else(|p| p.into_inner()).hf.push((key, g));
                },
                0.0,
            );
        }

        // Three Kingdoms' ground reads its battle's arrays and its own maps, made when it is drawn (`terrain_3k`).
        if self.game == super::game::RenderGame::ThreeKingdoms {
            return hf;
        }

        let Some(m) = &t.material else { return hf };
        let ready = self.terrain.mat.contains_key(&m.id);
        if !ready && self.terrain.mat_pending.insert(m.id) {
            let have: Vec<((String, bool), Texture)> = [(m.diffuse.join("|"), true), (m.normal_tex.join("|"), false)]
                .into_iter()
                .filter_map(|k| self.terrain.arrays.get(&k).cloned().map(|t| (k, t)))
                .collect();
            let (dev, files, m, jobs) =
                (crate::model_cache::SharedDevice(self.dev.clone()), self.files.clone(), m.clone(), self.terrain.jobs.clone());
            io_pool().post(
                move || {
                    let built =
                        material_gpu(dev.device(), files.as_ref(), &m, &|k| have.iter().find(|(h, _)| h == k).map(|(_, t)| t.clone()));
                    jobs.lock().unwrap_or_else(|p| p.into_inner()).materials.push(built);
                },
                0.0,
            );
        }

        hf && ready
    }

    /// Which terrains the pass takes over this frame: every visible terrain has a material (a mixed scene keeps the legacy ground), not the
    /// environment cube.
    pub(crate) fn prepare_terrain_materials(&mut self, scene: &RenderScene) -> bool {
        wce_prof!("terrain.prepare_materials");
        self.poll_terrain_jobs();
        self.terrain.entities.clear();

        // A shader that didn't load: the legacy ground stays.
        if self.env.active || self.terrain.failed {
            return false;
        }

        let mut total = 0;
        for e in KindIndex::entities(&self.kinds.terrain, scene) {
            let Payload::Terrain(t) = &e.payload else { continue };
            if !scene.drawable(e) {
                continue;
            }

            total += 1;
            // A custom mesh without a material is drawn: the game makes a tile's blend box only when it has both `blend.dds` and
            // `index.dds` (the tile loader, fn 0x118f7410), which none of Attila's campaign cliffs ships; the mesh still takes its
            // neighbours' boxes and its own albedo.
            if (t.material.is_none() && t.custom.is_none()) || t.nx < 2 || t.nz < 2 || t.heights.is_empty() || !is_ground_world(&e.world) {
                // Rome 2 has no legacy ground to fall back on, nor has a map context's terrain (not `legacy`): a terrain without a material
                // (still loading, or none made) is left out. Falling back for it turned the whole ground off: the context's has no
                // legacy patches.
                if self.game == super::game::RenderGame::Rome2 || !t.legacy {
                    if !t.legacy && self.terrain.unusable_logged.insert(e.id) {
                        let (m, ok) = (&e.world.m, t.material.is_some());
                        wce_foundation::log::warn(format!(
                            "terrain: a map context terrain at ({:.0}, {:.0}) is left out: {}",
                            m[0][3],
                            m[2][3],
                            if !ok {
                                "no material"
                            } else if t.heights.is_empty() || t.nx < 2 || t.nz < 2 {
                                "no heights"
                            } else {
                                "not a ground transform"
                            }
                        ));
                    }

                    total -= 1;
                    continue;
                }

                return false;
            }

            self.terrain.entities.push(e.id);
        }

        // The geometry, placements and LF maps of terrains that are gone go (only when the scene's terrains changed).
        let key = (scene.uid(), scene.structure_revision(), scene.terrain_revision());
        if key != self.terrain.prune_key && (key.0 != self.terrain.prune_key.0 || self.clock.frame >= self.terrain.prune_at) {
            self.terrain.prune_key = key;
            self.terrain.prune_at = self.clock.frame + PRUNE_FRAMES;
            let mut lfs = std::collections::BTreeSet::new();
            let alive: IdSet<EntityId> = KindIndex::entities(&self.kinds.terrain, scene)
                .into_iter()
                .filter_map(|e| match &e.payload {
                    Payload::Terrain(t) => {
                        lfs.extend(t.lf.as_ref().map(|lf| lf.id));
                        Some(e.id)
                    }

                    _ => None,
                })
                .collect();

            self.terrain.placed.retain(|id, _| alive.contains(id));
            // The buffers the entities hold, and the ones they held (a new buffer is built from its entity's old one).
            let mut keys: IdSet<usize> = KindIndex::entities(&self.kinds.terrain, scene)
                .into_iter()
                .filter_map(|e| match &e.payload {
                    Payload::Terrain(t) => Some(hf_key(t)),
                    _ => None,
                })
                .collect();

            keys.extend(self.terrain.placed.values().map(|p| p.key));

            // And the ones the loading threads made lately (their chunks wait for the rest of their terrains).
            let frame = self.clock.frame;
            self.terrain.hf_made.retain(|_, at| *at + 600 > frame);
            keys.extend(self.terrain.hf_made.keys());

            // (Not `made`: what goes is no terrain's of the scene, the frame's list stands.)
            self.terrain.hf.retain(|k, _| keys.contains(k));
            self.terrain.lf.retain(|id, _| lfs.contains(id));
        }

        total > 0 && self.terrain.entities.len() == total
    }

    pub(crate) fn pass_terrain_material(&mut self, scene: &RenderScene) {
        self.terrain.r2_resolved = false;
        if self.terrain.entities.is_empty() {
            return;
        }

        wce_prof!("render.terrain");
        self.make_terrain_states();
        // The targets.
        if self.terrain.viewz.tex.is_none() || self.terrain.rt_w != self.gbuffer.w || self.terrain.rt_h != self.gbuffer.h {
            self.terrain.viewz = make_target(&self.dev, self.gbuffer.w, self.gbuffer.h, DXGI_FORMAT_R32_FLOAT);
            self.terrain.sea_zw = make_target(&self.dev, self.gbuffer.w, self.gbuffer.h, DXGI_FORMAT_R32_FLOAT);
            for i in 0..3 {
                self.terrain.acc[i] = make_target(&self.dev, self.gbuffer.w, self.gbuffer.h, DXGI_FORMAT_R16G16B16A16_FLOAT);
            }

            self.terrain.rt_w = self.gbuffer.w;
            self.terrain.rt_h = self.gbuffer.h;
        }

        if self.game == super::game::RenderGame::Rome2 {
            let ents = self.terrain_surface_entities(scene);
            let key = (scene.uid(), terrain_set_key(&ents), scene.terrain_revision());
            if key != self.terrain.materials_key {
                self.terrain.materials_key = key;
                self.update_terrain_materials(&ents);
            }

            if !ents.is_empty() {
                null_ps_srvs(&self.ctx, 16);
                self.draw_terrain_rome2(&ents);
            }

            return;
        }

        // Three Kingdoms: its own pass (`terrain_3k`), not Attila's shaders (3K has none).
        if self.game == super::game::RenderGame::ThreeKingdoms {
            let ents = self.terrain_surface_entities(scene);
            let key = (scene.uid(), terrain_set_key(&ents), scene.terrain_revision());
            if key != self.terrain.materials_key {
                self.terrain.materials_key = key;
                self.terrain.tk.keep_maps(&ents);
            }

            if !ents.is_empty() {
                null_ps_srvs(&self.ctx, 16);
                self.mark_ground_cuts(&ents);
                self.draw_terrain_3k(&ents);
                self.restore_under_ground_cuts();
            }

            return;
        }

        let shaders = [GEOM_VS, GEOM_PS, DEPTH_PS, BLEND_VS, BLEND_PS, RESOLVE_VS, RESOLVE_PS].map(|name| self.shader(name));
        let [Some(geom_vs), Some(geom_ps), Some(depth_ps), Some(blend_vs), Some(blend_ps), Some(res_vs), Some(res_ps)] = shaders else {
            self.terrain.failed = true;
            return;
        };

        null_ps_srvs(&self.ctx, 16);
        // The clip z / w of the blend boxes' depth map is the G-buffer's own depth channel (the terrain-blend meshes wrote theirs in the geometry pass; the
        // surface adds its own below), not cleared here.
        if let Some(rtv) = &self.terrain.viewz.rtv {
            self.ctx.clear_render_target_view(rtv, [1.0, 0.0, 0.0, 1.0]);
        }

        for a in self.terrain.acc.iter().filter_map(|a| a.rtv.as_ref()) {
            self.ctx.clear_render_target_view(a, [0.0; 4]);
        }

        // ---- 1. The surface (per terrain entity: geometry, then the pixel shader's two outputs).
        let ents = self.terrain_surface_entities(scene);

        // The materials (and texture arrays) the scene's terrains use stay; the others go. Only when the terrains changed.
        let key = (scene.uid(), terrain_set_key(&ents), scene.terrain_revision());
        if key != self.terrain.materials_key {
            self.terrain.materials_key = key;
            self.update_terrain_materials(&ents);
        }

        if ents.is_empty() {
            return;
        }

        let geom = geom_vs.clone();
        self.draw_terrain_material(
            &ents,
            scene.snow(),
            scene.campaign_snow.as_ref(),
            scene.campaign_far.as_deref(),
            [geom_vs, geom_ps, depth_ps, blend_vs, blend_ps, res_vs, res_ps],
        );
        self.draw_sea_floor(&ents, &geom);
    }

    /// A campaign map's sea tiles (`Terrain::sea_floor`), as the game's sea geometry pass draws them after the G-buffer's models (RenderDoc,
    /// capture A, events 17966 - 17988: rigidterrain `vs41_geom_new` with the sea's LF and `ps_sea_geom` into the G-buffer, depth
    /// LessEqual): an up normal and one layer of the terrain's diffuse array (`g_sea_texture_index`: the sea tiles' own `sand_a`, layer 0 of
    /// their material here) at world xz over its group's metres per repeat, none of the terrain's blend. The coast tiles' ground (on the
    /// land's LF) shows through where it is higher: the shore.
    fn draw_sea_floor(&mut self, ents: &[&wce_scene::render_scene::Entity], vs: &GameShader) {
        let sea: Vec<&wce_scene::render_scene::Entity> =
            ents.iter().copied().filter(|e| matches!(&e.payload, Payload::Terrain(t) if t.sea_floor && t.material.is_some())).collect();
        if sea.is_empty() {
            return;
        }
        wce_prof!("terrain.sea_floor");
        let Some(ps) = self.shader(SEA_PS) else { return };
        // The depth the sea reads, without the floor (with MSAA the one-sample depth is the terrain's: the floor goes to the MS targets).
        if self.gbuffer.ms.is_none()
            && let (Some(dst), Some(src)) = (&self.terrain.sea_zw.tex, &self.gbuffer.channels[3].tex)
        {
            self.ctx.copy_resource(dst, src);
            self.terrain.sea_zw_frame = self.terrain.frame;
        }
        let Some(il) = self.layout(vs, "terrain_geom", &geom_layout()) else { return };
        let rtvs = self.gbuffer.scene_rtvs();
        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 1);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_input_layout(Some(&il));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        // By material (each sea tile's own: their arrays and repeats).
        let mut groups: Vec<(Arc<TerrainMaterial>, Vec<&wce_scene::render_scene::Entity>)> = vec![];
        for e in sea {
            let Payload::Terrain(Terrain { material: Some(m), .. }) = &e.payload else { continue };
            match groups.iter_mut().find(|(g, _)| g.id == m.id) {
                Some((_, v)) => v.push(e),
                None => groups.push((m.clone(), vec![e])),
            }
        }

        let (cull, clip, u) = (self.camera.main_view_proj, self.camera.cb_view_proj, self.camera.units);
        for (m, group) in groups {
            let g = self.terrain.mat.get(&m.id).cloned().unwrap_or_default();
            let mut arr = [0.0f32; 4];
            arr[0] = super::tiling(m.pixel_scale[0] * self.tile_scale(), super::ORIGIN_REACH * u);
            (arr[1], arr[2]) = (m.outfield_scale[0], m.mid_strength[0]);
            let cbs = &mut self.cbs;
            cbs.set_f("ps_texture_array_cb", "g_sea_texture_index", &[0.0, 0.0]);
            cbs.set_f("ps_texture_array_cb", "g_blend_pixel_scale_array", &arr);
            cbs.set_f("shroud_PS", "g_shroud_enabled", &[if self.shroud.fog_on { 1.0 } else { 0.0 }]);
            self.upload();
            bind_srv(&self.ctx, &ps, "t_diffuse_array", g.diffuse.srv.as_ref());
            ps_samplers(&self.ctx, &ps, &self.states.s_wrap_aniso);
            bind_sampler(&self.ctx, &ps, "s_shroud", self.states.s_clamp_linear.as_ref());
            let triangles = self.draw_terrain_patches(&group, vs, &ps, &cull, &clip);
            self.draw_stats.triangles += triangles;
        }

        // The resolve's constants back as the other terrain passes leave them.
        self.cbs.set_f("ps_texture_array_cb", "g_sea_texture_index", &[0.0, 0.0]);
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
    }

    /// Brings the GPU materials and texture arrays up to date with the scene's terrains (dropping those no terrain uses).
    /// The video memory the terrain materials and the caches hold (estimates, MB), for `mem`.
    pub fn gpu_census(&self) -> String {
        let mb = |b: u64| b / (1 << 20);
        let tb = crate::texture::texture_bytes;
        let mut maps = 0u64;
        for g in self.terrain.mat.values() {
            maps += [&g.blend, &g.index, &g.normal, &g.alpha].iter().map(|t| tb(t, 1)).sum::<u64>();
        }
        let arrays: u64 = self.terrain.arrays.values().map(|t| tb(t, 16)).sum();
        let (tn, tbytes) = self.textures.census();
        let (pool_bufs, pool_bytes) = {
            let bufs = self.terrain.pool.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let n = bufs.iter().filter(|b| b.buffer.is_some()).count();
            let bytes: u64 =
                bufs.iter().filter(|b| b.buffer.is_some()).map(|b| u64::from(b.slots) * ((b.cells + 1) * (b.cells + 1) * 12) as u64).sum();
            (n, bytes)
        };
        let (mut patches, mut own_vb, mut own_bytes) = (0usize, 0usize, 0u64);
        for g in self.terrain.hf.values() {
            for p in &g.patches {
                patches += 1;
                if p.vb.is_some() && p.pooled.is_none() {
                    own_vb += 1;
                    own_bytes += ((g.cells + 1) * (g.cells + 1) * 12) as u64;
                }
            }
        }
        format!(
            "gpu (estimates): height fields {} ({patches} patches; pool {pool_bufs} buffers {} MB; own buffers {own_vb} {} MB), terrain              materials {} (maps {} MB), texture arrays {} ({} MB), custom meshes {}, texture cache {} ({} MB)",
            self.terrain.hf.len(),
            mb(pool_bytes),
            mb(own_bytes),
            self.terrain.mat.len(),
            mb(maps),
            self.terrain.arrays.len(),
            mb(arrays),
            self.terrain.custom.len(),
            tn,
            mb(tbytes)
        )
    }

    fn update_terrain_materials(&mut self, ents: &[&wce_scene::render_scene::Entity]) {
        wce_prof!("terrain.update_materials");
        let ents = ents.to_vec();
        self.terrain.material_epoch += 1;
        let epoch = self.terrain.material_epoch;
        // Each material once (a campaign view has thousands of terrains over a few hundred materials; per terrain, joining its texture
        // paths below cost 11 ms a frame while the camera moved).
        let mut seen = std::collections::HashSet::new();
        let materials: Vec<&Arc<TerrainMaterial>> = ents
            .iter()
            .filter_map(|e| match &e.payload {
                Payload::Terrain(Terrain { material: Some(m), .. }) => seen.insert(m.id).then_some(m),
                _ => None,
            })
            .collect();
        for material in &materials {
            self.build_terrain_material(material);
            if let Some(g) = self.terrain.mat.get_mut(&material.id) {
                g.used = epoch;
            }
        }

        self.terrain.mat.retain(|_, g| g.used + MATERIAL_KEEP > epoch);
        for e in &ents {
            if let Payload::Terrain(Terrain { custom: Some(m), .. }) = &e.payload {
                self.build_custom(m, epoch);
            }
        }

        self.terrain.custom.retain(|_, g| g.used + MATERIAL_KEEP > epoch);
        self.terrain.made += 1;

        let arrays: std::collections::HashSet<(String, bool)> =
            materials.iter().flat_map(|m| [(m.diffuse.join("|"), true), (m.normal_tex.join("|"), false)]).collect();
        self.terrain.arrays.retain(|k, _| arrays.contains(k));
    }

    /// The material terrain's passes (surface, blend boxes, resolve) over its entities.
    fn draw_terrain_material(
        &mut self,
        list: &[&wce_scene::render_scene::Entity],
        snow: Option<&wce_scene::render_scene::SnowRegions>,
        campaign_snow: Option<&wce_scene::render_scene::CampaignSnow>,
        campaign_far: Option<&wce_scene::render_scene::CampaignFar>,
        shaders: [std::rc::Rc<GameShader>; 7],
    ) {
        // A campaign map's sea tiles are the sea pass's (`draw_sea_floor`).
        let land = |e: &&wce_scene::render_scene::Entity| !matches!(&e.payload, Payload::Terrain(t) if t.sea_floor);
        let all: Vec<_> = list.iter().copied().filter(land).collect();
        if all.is_empty() {
            return;
        }
        let ents: Vec<_> = self.terrain_in_view(list, &self.camera.main_view_proj).into_iter().filter(land).collect();
        let [geom_vs, geom_ps, depth_ps, blend_vs, blend_ps, res_vs, res_ps] = shaders;
        let Some(geom_il) = self.layout(&geom_vs, "terrain_geom", &geom_layout()) else { return };
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_input_layout(Some(&geom_il));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        let (zw_rtv, viewz_rtv) = (self.gbuffer.channels[3].rtv.clone(), self.terrain.viewz.rtv.clone());
        let (ds_depth, ds_equal) = (self.terrain.ds_depth.clone(), self.terrain.ds_equal.clone());
        // A custom-mesh tile's mesh instead of its patches (`terrain_custom`).
        let custom_vs = self.shader(super::terrain_custom::CUSTOM_GEOM_VS);
        let how = custom_vs.as_deref().map_or(CustomDraw::None, CustomDraw::Depth);
        {
            wce_prof!("terrain.surface_1");
            self.draw_surface_view(list, &geom_vs, &geom_ps, &zw_rtv, &ds_depth, TERRAIN_STENCIL, how);
        }
        self.gpu_timer.mark("terrain surface 2");
        {
            wce_prof!("terrain.surface_2");
            self.draw_surface_view(list, &geom_vs, &depth_ps, &viewz_rtv, &ds_equal, 0, how);
        }
        self.gpu_timer.mark("terrain blend meshes");
        self.ctx.set_input_layout(Some(&geom_il));

        // The terrain-blend meshes' view-space depth (`geometry_30`): the resolve places them with it.
        let (terrain_draws, draws) = (std::mem::take(&mut self.draw_lists.terrain_draws), std::mem::take(&mut self.draw_lists.draws));
        let (vis_terrain, vis) = (std::mem::take(&mut self.draw_lists.vis_terrain), std::mem::take(&mut self.draw_lists.vis));
        let firsts = self.draw_lists.gbuffer_firsts;
        let d = blend_mesh::BlendDraw {
            dsv: self.gbuffer.dsv.clone(),
            vs: blend_mesh::BLEND_GEOM_VS,
            ps: blend_mesh::BLEND_GEOM_PS,
            targets: vec![viewz_rtv.clone()],
            depth_stencil: self.terrain.ds_lequal.clone(),
            stencil_ref: 0,
            blend: self.states.bs_opaque.clone(),
        };

        self.draw_blend_meshes([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, &d);
        self.draw_lists.terrain_draws = terrain_draws;
        self.draw_lists.draws = draws;
        self.draw_lists.vis_terrain = vis_terrain;
        self.draw_lists.vis = vis;

        // With MSAA the terrain's depth and mark are expanded into the MS depth now: the snowy boxes below mark it too.
        if self.gbuffer.ms.is_some() {
            self.terrain_depth_to_ms();
        }

        // ---- 2. The blend boxes.
        wce_prof!("terrain.from_blend");
        self.gpu_timer.mark("terrain blend boxes");
        let el = [
            element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, true),
            element(c"TEXCOORD", 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 16, true),
            element(c"TEXCOORD", 2, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 32, true),
            element(c"TEXCOORD", 3, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 48, true),
        ];

        let Some(il) = self.layout(&blend_vs, "terrain_box", &el) else { return };
        let acc = self.terrain.acc.iter().map(|a| a.rtv.clone()).collect::<Vec<_>>();
        self.ctx.set_render_targets(&acc, self.gbuffer.dsv.as_ref());
        self.ctx.set_depth_stencil_state(self.terrain.ds_stencil.as_ref(), 2);
        self.ctx.set_blend_state(self.terrain.bs_add.as_ref());
        self.ctx.set_rasterizer_state(self.terrain.rs_front_cull.as_ref());
        self.ctx.set_input_layout(Some(&il));

        // A campaign tile's resolve: the resolve's one campaign switch is global (it skips the weather's snow on the ground).
        let campaign = all.iter().any(|e| matches!(&e.payload, Payload::Terrain(t) if t.material.as_ref().is_some_and(|m| m.campaign)));

        // The boxes in view by material and LF map (a context's placements of one tile share their material): one bind, the boxes as instances.
        // Made with the surface's plan (`terrain_view_jobs`), else here; each group's material and LF from its first terrain.
        let gather =
            wce_foundation::profile::Scope::new(BLEND_GATHER.get_or_init(|| wce_foundation::profile::slot("terrain.blend.gather")));
        let surface_key = self.plan_key(&self.camera.main_view_proj, 0.0, TerrainView::Surface.tag(), false);
        let groups = match self.terrain.surface_boxes.take() {
            Some((key, groups)) if key == surface_key => groups,
            _ => {
                let frustum = Frustum::new(&self.camera.main_view_proj);
                let t = &self.terrain;
                let order = view_order(&t.recs, &t.clusters, &t.cluster_of, TerrainView::Surface, &frustum);
                let params = BoxParams { origin: self.camera.origin, units: self.camera.units, snow };
                gather_boxes(&t.recs, &order, &frustum, &params)
            }
        };
        let mut by_material: Vec<MaterialBoxes> = vec![];
        for g in groups {
            let Some(Payload::Terrain(t)) = self.list_entity(list, g.rec).map(|e| &e.payload) else { continue };
            let Some(m) = &t.material else { continue };
            by_material.push((m.clone(), t.lf.clone(), g.rows, g.snowy));
        }

        drop(gather);
        let u = self.camera.units;
        // The baked materials last: they change the shader once.
        by_material.sort_by_key(|(m, _, _, _)| m.baked);
        let baked_ps = if by_material.iter().any(|(m, _, _, _)| m.baked) {
            self.own_shader("wce_terrain_baked_blend", BAKED_BLEND_PS, "main", "ps_4_0")
        } else {
            None
        };

        let tile = self.tile_params(if campaign { "campaign" } else { "battle" });
        // The constants every material shares, set once (they were rebuilt per material: a map context's 192 tiles spent 11 ms a frame
        // building and comparing the 32 KB mapping array); per material only its four layers' scales change below.
        let cbs = &mut self.cbs;

        // ps_height_map_cb: the values the live game shows (dump of a battle) where the tool has no other source; the far-distance blend
        // and the map-wide normal map are switched off (g_far_tile_distance / g_far_blend_range very large): the tile's own maps are the near
        // field, and the editor has one tile.
        // A campaign's: the details as the game passes them (RenderDoc, camp_attila 2026-11-16: mid (1000, 1000, 3, 0.6), near (200, 20,
        // 0.6, 0), raw, not in the world's units as the texture repeats are); the normal strength and slope from its database's
        // RENDER_PARAMS (ASSUMPTION: not read from the capture).
        if campaign {
            cbs.set_f("ps_height_map_cb", "g_mid_distance_details", &[1000.0, 1000.0, 3.0, 0.6]);
            cbs.set_f("ps_height_map_cb", "g_near_distance_details", &[200.0, 20.0, 0.6, 0.0]);
            cbs.set_f("ps_height_map_cb", "g_mid_distance_normal_strength", &[1.0]);
            cbs.set_f("ps_height_map_cb", "g_mid_distance_slope", &[0.8, 1.5]);
        } else {
            cbs.set_f("ps_height_map_cb", "g_mid_distance_details", &[20.0, 550.0, 3.0, 0.9]);
            cbs.set_f("ps_height_map_cb", "g_near_distance_details", &[200.0, 4.0, 0.6, 0.0]);
            cbs.set_f("ps_height_map_cb", "g_mid_distance_normal_strength", &[2.0]);
            cbs.set_f("ps_height_map_cb", "g_mid_distance_slope", &[0.96, 3.0]);
        }
        cbs.set_f("ps_height_map_cb", "g_channel_offsets", &[0.0; 4]);
        // `ps30_blend`'s normal scales from the tile database (`WARSCAPE::setup_terrain_shader`; the resolve's instance of the buffer, which
        // a battle's dump showed as (1, 1, 1), does not read them).
        cbs.set_f("ps_height_map_cb", "g_normal_scales", &tile.normal_scales);
        cbs.set_f("ps_height_map_cb", "g_blend_gain", &[1.0]);
        cbs.set_f("ps_height_map_cb", "g_far_tile_distance", &[1.0e9]);
        cbs.set_f("ps_height_map_cb", "g_far_blend_range", &[1.0e9, 2.0e9]);
        cbs.set_f("ps_height_map_cb", "g_far_world_write_uv_offset", &[1.0, 1.0, 0.0, 0.0]);
        cbs.set_f("ps_height_map_cb", "g_far_world_read_uv_offset", &[0.0]);
        cbs.set_f("ps_height_map_cb", "g_blend_contrast", &[100.0]);
        cbs.set_f("ps_height_map_cb", "g_lq_infield_blend_range", &[0.0]);
        cbs.set_i("ps_height_map_cb", "g_is_campaign", i32::from(campaign));

        // The (disabled) map-wide normal map's uv.
        cbs.set_f("vs_height_map_cb", "g_world_dimensions", &[1.0e6, 1.0e6]);

        // ps_texture_array_cb: one layer per texture group, its four variations are the slots 4 * layer + 0..3; g_array_section_sizes.z = 0
        // keeps the index at the tile's own. The shader reads `cb3[mapping + 1]` of the cbuffer, whose row 0 is g_light_params_texture_width:
        // that is array element [mapping] (= the layer here): (metres per repeat, outfield scale, mid-distance strength). Element [layer + 1]
        // left layer 0 with a scale of 0 (uv = world / 0: one flat texel).
        cbs.set_f("ps_texture_array_cb", "g_light_params_texture_width", &[16.0]);
        cbs.set_f("ps_texture_array_cb", "g_array_section_sizes", &[1.0, 1.0, 0.0, 0.0]);
        cbs.set_f("ps_texture_array_cb", "g_remapped_season", &[0.0]);
        cbs.set_f("ps_texture_array_cb", "g_climate_change_index", &[0.0]);
        cbs.set_f("ps_texture_array_cb", "g_layer_exempt_groups", &[1.0e6; 4]);
        cbs.set_f("ps_texture_array_cb", "g_sea_texture_index", &[0.0, 0.0]);

        // g_array_mapping[i] = i (a float per 16-byte element), made once.
        static MAPPING: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
        let map = MAPPING.get_or_init(|| (0..2048).flat_map(|i| [i as f32, 0.0, 0.0, 0.0]).collect());
        cbs.set_f("ps_mapping_array", "g_array_mapping", map);
        cbs.set_f("ps_texture_array_cb", "g_blend_pixel_scale_array", &[0.0f32; 400 * 4]);
        // What every material shares, bound once: the shaders, the depth map and the samplers as the blend shader declares them (fn
        // 0x116fd320; filter / address are D3D11 enums): the texture-quality class (vtable 0x11c8bab8, the filter from the texture filtering
        // setting, fn 0x1177f410: anisotropic 2..16 or trilinear) wraps, except s_alpha_map (clamp); s_depth_map and s_light_params are
        // point / clamp; s_normal_array is trilinear / wrap.
        self.upload();
        self.bind(&blend_vs);
        self.bind(&blend_ps);
        null_ps_srvs(&self.ctx, 16);
        let ctx = &self.ctx;
        bind_srv(ctx, &blend_ps, "s_depth_map", self.gbuffer.channels[3].srv.as_ref());
        ps_samplers(ctx, &blend_ps, &self.states.s_wrap_aniso);
        bind_sampler(ctx, &blend_ps, "s_alpha_map", self.states.s_clamp_aniso.as_ref());
        bind_sampler(ctx, &blend_ps, "s_depth_map", self.states.s_clamp_point.as_ref());
        bind_sampler(ctx, &blend_ps, "s_light_params", self.states.s_clamp_point.as_ref());
        bind_sampler(ctx, &blend_ps, "s_normal_array", self.states.s_wrap_linear.as_ref());

        // Every material's boxes in the instance buffer at once (a map context blends hundreds of materials: mapping the buffer per
        // material cost 8 us each), each drawn from its first instance. Their own buffer, grown to fit: a campaign view's boxes outgrew
        // the shared 256 KB one, and each material mapped it again for its own (4 ms a frame, two hundred materials). Should it fail to
        // grow, the shared one a buffer's worth at a time.
        let total = by_material.iter().map(|(_, _, b, _)| b.len() / 16).sum::<usize>();
        if total * 64 > self.terrain.box_inst_bytes {
            let size = (total * 64).next_power_of_two().max(INSTANCE_BYTES);
            self.terrain.box_inst_vb = dynamic_buffer(&self.dev, size, D3D11_BIND_VERTEX_BUFFER);
            self.terrain.box_inst_bytes = if self.terrain.box_inst_vb.is_some() { size } else { 0 };
        }

        let (inst_vb, capacity) = match (&self.terrain.box_inst_vb, &self.terrain.inst_vb) {
            (Some(vb), _) => (vb.clone(), self.terrain.box_inst_bytes / 64),
            (None, Some(vb)) => (vb.clone(), INSTANCE_BYTES / 64),
            (None, None) => return,
        };
        let mut box_first = vec![None; by_material.len()];
        if total <= capacity {
            let all = by_material.iter().flat_map(|(_, _, b, _)| b.iter().copied()).collect::<Vec<f32>>();
            if ctx.map(&inst_vb, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut ms| ms.write(0, &all)) {
                let mut at = 0u32;
                for (k, (_, _, b, _)) in by_material.iter().enumerate() {
                    box_first[k] = Some(at);
                    at += (b.len() / 16) as u32;
                }
            }
        }

        ctx.set_vertex_buffers(0, &[self.terrain.box_vb.clone(), Some(inst_vb.clone())], &[12, 64], &[0, 0]);
        ctx.set_index_buffer(self.terrain.box_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);

        // With MSAA a snowy tile's boxes draw again into the MS depth-stencil alone, so that their mark (bit 0) reaches its samples
        // (the snowy resolve tests it there); the same shader decides which pixels (it discards outside the tile and below the alpha).
        let ms_dsv = self.gbuffer.ms.as_ref().and_then(|m| m.depth.dsv.clone());
        let s1_dsv = self.gbuffer.dsv.clone();
        let draw_boxes = |ctx: &ID3D11DeviceContext, count: u32, first: u32, mark_ms: bool| {
            ctx.draw_indexed_instanced(36, count, 0, 0, first);
            if let (true, Some(dsv)) = (mark_ms, &ms_dsv) {
                ctx.set_render_targets(&[], Some(dsv));
                ctx.draw_indexed_instanced(36, count, 0, 0, first);
                ctx.set_render_targets(&acc, s1_dsv.as_ref());
            }
        };
        let mut baked_world = None;
        // The last constants uploaded for a tile material: most of a map's tiles share their LF's size and their climate's scales, and
        // uploading the 6 KB texture-array cbuffer for each of two thousand tiles cost 30 ms a frame on a campaign map's far view.
        let mut uploaded: Option<([f32; 2], [f32; 16])> = None;
        let _draws = wce_foundation::profile::Scope::new(BLEND_DRAWS.get_or_init(|| wce_foundation::profile::slot("terrain.blend.draws")));
        // A tile material's maps go to their slots in one call over the range they span (eight calls a material, each slot found by its
        // name, were most of the loop's cost); a slot of that range that is no map of theirs keeps what is bound to it now (the depth
        // map, else nothing: every slot was cleared above).
        let tile_slots = TILE_MAPS.map(|name| blend_ps.textures.get(name).copied());
        let tile_first = tile_slots.iter().flatten().min().copied().unwrap_or(0);
        let tile_end = tile_slots.iter().flatten().max().map_or(0, |s| s + 1);
        let mut tile_views: Vec<Option<ID3D11ShaderResourceView>> = vec![None; tile_end.saturating_sub(tile_first) as usize];
        if let Some(&s) = blend_ps.textures.get("s_depth_map")
            && (tile_first..tile_end).contains(&s)
        {
            tile_views[(s - tile_first) as usize] = self.gbuffer.channels[3].srv.clone();
        }

        let tile_scale = self.tile_scale();
        let mut stencil_snow: Option<bool> = None;
        for (k, (m, lf, boxes, snow)) in by_material.into_iter().enumerate() {
            if m.baked && baked_ps.is_none() {
                break;
            }

            // The stencil state when it changes (the snowy tiles' boxes mark theirs).
            if stencil_snow != Some(snow) {
                if snow {
                    self.ctx.set_depth_stencil_state(self.terrain.ds_stencil_snow.as_ref(), 3);
                } else {
                    self.ctx.set_depth_stencil_state(self.terrain.ds_stencil.as_ref(), 2);
                }
                stencil_snow = Some(snow);
            }

            // The LF map's normals, at uv = (x, -z) / g_world_dimensions (wrapping); a flat normal without one.
            let g = self.terrain.mat.get(&m.id);
            let lf_normal = lf
                .as_ref()
                .and_then(|lf| self.terrain.lf.get(&lf.id))
                .and_then(|l| l.normal.srv.clone())
                .or_else(|| g.and_then(|g| g.lf_normal.srv.clone()));
            let world =
                lf.as_ref().filter(|lf| lf.normal.w > 0).map_or([1.0e6, 1.0e6], |lf| [lf.normal_world[0] * u, lf.normal_world[1] * u]);
            match baked_ps.as_ref().filter(|_| m.baked) {
                Some(ps) => {
                    let g = g.cloned().unwrap_or_default();
                    // The first of them: the shader and what they share. They read no scales, and their LF rarely changes.
                    if baked_world != Some(world) {
                        if baked_world.is_none() {
                            self.bind(ps);
                            null_ps_srvs(&self.ctx, 16);
                            bind_srv(&self.ctx, ps, "t_depth", self.gbuffer.channels[3].srv.as_ref());
                            bind_sampler(&self.ctx, ps, "s_point", self.states.s_clamp_point.as_ref());
                            bind_sampler(&self.ctx, ps, "s_clamp", self.states.s_clamp_aniso.as_ref());
                            bind_sampler(&self.ctx, ps, "s_wrap", self.states.s_wrap_aniso.as_ref());
                        }

                        baked_world = Some(world);
                        uploaded = None;
                        self.cbs.set_f("vs_height_map_cb", "g_world_dimensions", &world);
                        self.upload();
                    }

                    let ctx = &self.ctx;
                    bind_srv(ctx, ps, "t_alpha", g.alpha.srv.as_ref());
                    bind_srv(ctx, ps, "t_colour", g.blend.srv.as_ref());
                    bind_srv(ctx, ps, "t_normal", g.normal.srv.as_ref());
                    bind_srv(ctx, ps, "t_lf_normal", lf_normal.as_ref());
                    bind_srv(ctx, ps, "t_light_params", g.light_params.as_ref());
                }

                None => {
                    // The maps in TILE_MAPS' order, into their slots of the bound range: one call for all of them.
                    let maps = [
                        g.and_then(|g| g.alpha.srv.clone()),
                        g.and_then(|g| g.blend.srv.clone()),
                        g.and_then(|g| g.index.srv.clone()),
                        g.and_then(|g| g.normal.srv.clone()),
                        lf_normal,
                        g.and_then(|g| g.light_params.clone()),
                        g.and_then(|g| g.diffuse.srv.clone()),
                        g.and_then(|g| g.normals.srv.clone()),
                    ];
                    for (slot, srv) in tile_slots.iter().zip(maps) {
                        if let Some(s) = slot {
                            tile_views[(s - tile_first) as usize] = srv;
                        }
                    }

                    let mut arr = [0.0f32; 16];
                    for l in 0..4 {
                        arr[l * 4] = super::tiling(m.pixel_scale[l] * tile_scale, super::ORIGIN_REACH * u);
                        arr[l * 4 + 1] = m.outfield_scale[l];
                        arr[l * 4 + 2] = m.mid_strength[l];
                    }

                    // Elements 0 .. 3 (the rest stays zero); uploaded when they or the LF's size change.
                    if uploaded != Some((world, arr)) {
                        self.cbs.set_f("vs_height_map_cb", "g_world_dimensions", &world);
                        self.cbs.set_f("ps_texture_array_cb", "g_blend_pixel_scale_array", &arr);
                        self.upload();
                        uploaded = Some((world, arr));
                    }

                    if !tile_views.is_empty() {
                        self.ctx.ps_set_shader_resources(tile_first, &tile_views);
                    }
                }
            }

            let ctx = &self.ctx;
            if let Some(first) = box_first[k] {
                draw_boxes(ctx, (boxes.len() / 16) as u32, first, snow);
                self.draw_stats.draw_calls += 1;
                continue;
            }

            for chunk in boxes.chunks(capacity * 16) {
                if !ctx.map(&inst_vb, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut ms| ms.write(0, chunk)) {
                    continue;
                }

                draw_boxes(ctx, (chunk.len() / 16) as u32, 0, snow);
                self.draw_stats.draw_calls += 1;
            }
        }

        // ---- 2b. The terrain-blend meshes' own material (`custom_material`): added to the accumulation with the weight 10 * vertex alpha.
        {
            let (terrain_draws, draws) = (std::mem::take(&mut self.draw_lists.terrain_draws), std::mem::take(&mut self.draw_lists.draws));
            let (vis_terrain, vis) = (std::mem::take(&mut self.draw_lists.vis_terrain), std::mem::take(&mut self.draw_lists.vis));
            let d = blend_mesh::BlendDraw {
                dsv: self.gbuffer.dsv.clone(),
                vs: blend_mesh::BLEND_VS,
                ps: blend_mesh::BLEND_MATERIAL_PS,
                targets: self.terrain.acc.iter().map(|a| a.rtv.clone()).collect(),
                depth_stencil: self.terrain.ds_equal.clone(),
                stencil_ref: 0,
                blend: self.terrain.bs_add.clone(),
            };

            self.draw_blend_meshes([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, &d);
            self.draw_lists.terrain_draws = terrain_draws;
            self.draw_lists.draws = draws;
            self.draw_lists.vis_terrain = vis_terrain;
            self.draw_lists.vis = vis;
        }

        // ---- 2c. The custom meshes' own material (`custom_geometry`).
        self.draw_custom_material(&ents);

        // ---- 3. The resolve: the terrain pixels into the G-buffer.
        wce_prof!("terrain.from_resolve");
        self.gpu_timer.mark("terrain resolve");
        let Payload::Terrain(first) = &all[0].payload else { return };
        let Some(m) = first.material.clone() else { return };
        let g = self.terrain.mat.get(&m.id).cloned().unwrap_or_default();
        let el = [
            element(c"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, false),
        ];
        let Some(il) = self.layout(&res_vs, "terrain_resolve", &el) else { return };
        let rtvs = self.gbuffer.scene_rtvs();
        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.terrain.ds_resolve.as_ref(), 2);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_input_layout(Some(&il));

        // A campaign map's season snow: the resolve's first extra layer (its mask's red), the snow group at slots 0..3 of its own array,
        // the mask at the far maps' uv (world xz / g_world_dimensions, v flipped, plus g_far_world_read_uv_offset).
        let snow_layer = if m.campaign { campaign_snow.and_then(|s| self.campaign_snow_layer(s)) } else { None };
        let cbs = &mut self.cbs;
        match &snow_layer {
            Some(l) => {
                cbs.set_f("vs_height_map_cb", "g_world_dimensions", &l.world);
                cbs.set_f("ps_height_map_cb", "g_far_world_read_uv_offset", &[l.offset]);
                // Element 0 of the layers' (metres per repeat, outfield scale, mid-distance strength), read at the mapping's + 1.
                let mut arr = [0.0f32; 8];
                arr[0] = l.repeat;
                (arr[1], arr[2]) = (1.0, 1.0);
                cbs.set_f("ps_texture_array_cb", "g_blend_pixel_scale_array", &arr);
            }

            None => cbs.set_f("vs_height_map_cb", "g_world_dimensions", &[1.0e6, 1.0e6]),
        }

        cbs.set_f("vs_height_map_cb", "g_far_terrain_scale", &[1.0]);
        cbs.set_f("vs_height_map_cb", "g_layer1_texture_index", &[0.0]);
        cbs.set_f("vs_height_map_cb", "g_layer2_texture_index", &[0.0]);
        cbs.set_f("ps_height_map_cb", "g_far_blend_range", &[1.0e9, 2.0e9]);

        // A campaign map's far material, as the game's resolve blends to it (RenderDoc, capture A: g_far_tile_distance 0, the blend from
        // 9 to 37 world units off the eye, read at world xz over the map's size (game units), v down from the north edge, one offset for
        // both axes: the render origin is the map's corner on a campaign map, so 0).
        let far = if m.campaign { campaign_far.and_then(|f| self.campaign_far_srvs(f)) } else { None };
        if let (Some(_), Some(f)) = (&far, campaign_far) {
            let (u, o) = (self.camera.units, self.camera.origin);
            let cbs = &mut self.cbs;
            cbs.set_f("vs_height_map_cb", "g_world_dimensions", &[f.extent[0] * u, f.extent[1] * u]);
            cbs.set_f("ps_height_map_cb", "g_far_world_read_uv_offset", &[(o.x - f.corner[0]) / f.extent[0].max(1e-6)]);
            cbs.set_f("ps_height_map_cb", "g_far_tile_distance", &[0.0]);
            cbs.set_f("ps_height_map_cb", "g_far_blend_range", &[9.0, 37.0]);
        }
        let cbs = &mut self.cbs;
        cbs.set_f("shroud_PS", "g_shroud_enabled", &[if self.shroud.fog_on { 1.0 } else { 0.0 }]);
        self.shift_camera_constants(self.ground_shift());
        self.upload();
        self.bind(&res_vs);
        self.bind(&res_ps);
        null_ps_srvs(&self.ctx, 16);
        // The fog of war darkens the resolved albedo (the shader's `s_shroud`).
        let fog = self.shroud_srv();
        bind_srv(&self.ctx, &res_ps, "s_shroud", fog.as_ref());
        bind_sampler(&self.ctx, &res_ps, "s_shroud", self.states.s_clamp_linear.as_ref());
        let dc = if m.detail_colour.is_empty() { None } else { self.textures.get(&m.detail_colour, false) };
        let dn = if m.detail_normal.is_empty() { None } else { self.textures.get(&m.detail_normal, false) };
        let snow = self.snow_normals_srv();
        let ctx = &self.ctx;
        bind_srv(ctx, &res_ps, "s_albedo_map", self.terrain.acc[0].srv.as_ref());
        bind_srv(ctx, &res_ps, "s_terrain_normal_map", self.terrain.acc[1].srv.as_ref());
        bind_srv(ctx, &res_ps, "s_terrain_gloss_map", self.terrain.acc[2].srv.as_ref());
        bind_srv(ctx, &res_ps, "s_depth_map", self.terrain.viewz.srv.as_ref());
        match &far {
            Some((d, n)) => {
                bind_srv(ctx, &res_ps, "s_far_diffuse_map", d.as_ref());
                bind_srv(ctx, &res_ps, "s_far_normal_map", n.as_ref());
            }

            None => {
                bind_srv(ctx, &res_ps, "s_far_diffuse_map", g.black.srv.as_ref());
                bind_srv(ctx, &res_ps, "s_far_normal_map", g.lf_normal.srv.as_ref());
            }
        }
        bind_srv(ctx, &res_ps, "s_mask_map", snow_layer.as_ref().map_or(g.black.srv.as_ref(), |l| l.mask.as_ref()));
        bind_srv(ctx, &res_ps, "s_snow_normals", snow.as_ref());
        // The resolve reads its diffuse array only for the mask's layers.
        bind_srv(ctx, &res_ps, "t_diffuse_array", snow_layer.as_ref().map_or(g.diffuse.srv.as_ref(), |l| l.array.as_ref()));
        let dc = dc.and_then(|t| t.read().ok().and_then(|t| t.srv.clone())).or_else(|| self.res.white_srv.clone());
        let dn = dn.and_then(|t| t.read().ok().and_then(|t| t.srv.clone())).or_else(|| g.lf_normal.srv.clone());
        bind_srv(ctx, &res_ps, "s_mid_distance_detail_map_colour", dc.as_ref());
        bind_srv(ctx, &res_ps, "s_mid_distance_detail_map_normal", dn.as_ref());
        // The samplers as the terrain shader declares them (fn 0x117000c0): the accumulation maps point / clamp, the detail, far, mask maps
        // and the diffuse array the texture-quality class (anisotropic / wrap); s_snow_normals trilinear / wrap (fn 0x116f7b40). s_shroud
        // is not declared there (clamp linear here: the fog of war, white without one).
        ps_samplers(ctx, &res_ps, &self.states.s_wrap_aniso);
        for n in ["s_albedo_map", "s_terrain_normal_map", "s_terrain_gloss_map", "s_depth_map"] {
            bind_sampler(ctx, &res_ps, n, self.states.s_clamp_point.as_ref());
        }

        bind_sampler(ctx, &res_ps, "s_snow_normals", self.states.s_wrap_linear.as_ref());
        bind_sampler(ctx, &res_ps, "s_shroud", self.states.s_clamp_linear.as_ref());
        ctx.set_vertex_buffers(0, std::slice::from_ref(&self.terrain.resolve_vb), &[24], &[0]);
        ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        // With snow regions: the pixels of the tiles outside them as the weather snows, then those inside at their intensity.
        if let Some(region) = self.snow_region {
            let weather = self.snow_weather;
            self.set_snowing(weather);
            self.ctx.draw(6, 0);
            self.set_snowing(region);
            self.ctx.set_depth_stencil_state(self.terrain.ds_resolve_snow.as_ref(), 3);
            self.draw_stats.draw_calls += 1;
        }

        self.ctx.draw(6, 0);
        self.draw_stats.draw_calls += 1;
        self.shift_camera_constants(Float3::default());
        self.upload();
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
    }

    /// With MSAA (docs/plans/msaa.md): the terrain drew its depth and its stencil mark into the one-sample depth; the game's
    /// `ps_antiresolve_with_fixed_stencil` (resolve_depth_buffer.hlsl) writes that depth into every sample of the MS depth where the mark
    /// is set (it discards elsewhere), where it is nearer than what the meshes left, with the terrain's mark as the stencil reference.
    fn terrain_depth_to_ms(&mut self) {
        let Some(ps) = self.shader(ANTIRESOLVE_DEPTH_PS) else { return };
        let (depth, stencil) = (self.gbuffer.depth.depth_srv.clone(), self.gbuffer.depth.stencil_srv.clone());
        let Some(ms_dsv) = self.gbuffer.ms.as_ref().and_then(|m| m.depth.dsv.clone()) else { return };
        self.ctx.set_render_targets(&[], Some(&ms_dsv));
        self.ctx.set_depth_stencil_state(self.terrain.ds_depth.as_ref(), TERRAIN_STENCIL);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_viewports(&[viewport(0.0, 0.0, self.gbuffer.w as f32, self.gbuffer.h as f32)]);
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "t_depthbuffer", depth.as_ref());
        bind_srv(&self.ctx, &ps, "t_stencilbuffer", stencil.as_ref());
        self.upload();
        self.fullscreen(&ps);
        null_ps_srvs(&self.ctx, 4);
    }

    /// Draws the visible patches of every terrain entity, grouped by size, with a pixel shader into one target.
    pub(crate) fn draw_terrain_surface(
        &mut self,
        ents: &[&wce_scene::render_scene::Entity],
        vs: &GameShader,
        ps: &GameShader,
        rtv: &Option<ID3D11RenderTargetView>,
        ds: &Option<ID3D11DepthStencilState>,
        stencil_ref: u32,
        how: CustomDraw,
    ) {
        self.ctx.set_render_targets(std::slice::from_ref(rtv), self.gbuffer.dsv.as_ref());
        self.ctx.set_depth_stencil_state(ds.as_ref(), stencil_ref);
        let (cull, clip) = (self.camera.main_view_proj, self.camera.cb_view_proj);
        let triangles = self.draw_terrain_patches_with(ents, vs, ps, &cull, &clip, how);
        self.draw_stats.triangles += triangles;
    }

    /// [`Self::draw_terrain_surface`] for the frame's surface (`TerrainView::Surface`): its plan, made ahead (`terrain_view_jobs`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_surface_view(
        &mut self,
        list: &[&wce_scene::render_scene::Entity],
        vs: &GameShader,
        ps: &GameShader,
        rtv: &Option<ID3D11RenderTargetView>,
        ds: &Option<ID3D11DepthStencilState>,
        stencil_ref: u32,
        how: CustomDraw,
    ) {
        self.ctx.set_render_targets(std::slice::from_ref(rtv), self.gbuffer.dsv.as_ref());
        self.ctx.set_depth_stencil_state(ds.as_ref(), stencil_ref);
        let (cull, clip) = (self.camera.main_view_proj, self.camera.cb_view_proj);
        let triangles = self.draw_view_patches(list, TerrainView::Surface, vs, ps, &cull, &clip, 0.0, how);
        self.draw_stats.triangles += triangles;
    }

    /// A new frame: the terrain entities are made ready again the first time a pass asks.
    pub(crate) fn begin_terrain_frame(&mut self) {
        self.terrain.frame += 1;
        self.terrain.prepared.clear();
        self.terrain.surface_boxes = None;
    }

    /// The entity of a slot (`terrain_list_insert`) in the frame's list.
    fn list_entity<'e>(&self, list: &[&'e wce_scene::render_scene::Entity], slot: u32) -> Option<&'e wce_scene::render_scene::Entity> {
        let p = *self.terrain.pos_of_slot.get(slot as usize)?;
        list.get(p as usize).copied()
    }

    /// How many terrains the frame's list holds (made if it isn't yet: `terrain_surface_entities`), without the list of references a pass
    /// that draws no custom mesh doesn't need (made from the ids, 0.07 ms a time).
    fn terrain_list(&mut self, scene: &RenderScene) -> usize {
        match &self.terrain.surface {
            Some((frame, ids)) if *frame == self.terrain.frame => ids.len(),
            _ => self.terrain_surface_entities(scene).len(),
        }
    }

    /// The terrain entities the material pass draws, with their geometry built and placed (once a frame; the other passes take the list).
    fn terrain_surface_entities<'s>(&mut self, scene: &'s RenderScene) -> Vec<&'s wce_scene::render_scene::Entity> {
        wce_prof!("terrain.surface_entities");
        if let Some((frame, ids)) = &self.terrain.surface
            && *frame == self.terrain.frame
        {
            return ids.iter().filter_map(|&id| scene.find(id)).collect();
        }

        // A terrain of the list moved: made again (the list goes by the terrains' changes, not by every change of the scene: a streamed
        // map's props and forests changed it every frame while the camera moved, and each time it was made again).
        match scene.moved_since(&mut self.terrain.moved_at) {
            Some(ids) => {
                let before = self.terrain.moved_ids.len();
                self.terrain.moved_ids.extend(ids.into_iter().filter(|id| self.terrain.rec_of.contains_key(id)));
                if self.terrain.moved_ids.len() > before {
                    self.terrain.moves += 1;
                }
            }
            None => {
                self.terrain.moves += 1;
                self.terrain.surface_from = None;
            }
        }

        self.follow_lf_edits(scene);
        let from = self.surface_from(scene);
        if self.terrain.surface_from.as_ref() == Some(&from)
            && let Some((frame, ids)) = &mut self.terrain.surface
        {
            *frame = self.terrain.frame;
            return ids.iter().filter_map(|&id| scene.find(id)).collect();
        }

        wce_prof!("terrain.surface_entities.made");
        // Whole again when every placement may have changed (another scene, terrains' payloads, the units or the render origin) or the slots
        // have many holes; else only the terrains that came, went or moved, or whose LF was edited under them (`follow_lf_edits`).
        let whole = self.terrain.surface_from.as_ref().is_none_or(|was| {
            was.scene != from.scene || was.terrain_revision != from.terrain_revision || was.units != from.units || was.origin != from.origin
        }) || self.terrain.free_slots.len() * 3 > self.terrain.slot_ids.len().max(64)
            || self.terrain.precs_dead * 2 > self.terrain.precs.len().max(4096);
        if whole {
            self.terrain_list_whole(scene);
        } else {
            self.terrain_list_changes(scene);
        }

        // The live slots in their entities' order: the frame's list, and each slot's place in it.
        let recs = &self.terrain.recs;
        let mut live: Vec<u32> = (0..recs.len() as u32).filter(|&s| !recs[s as usize].dead).collect();
        live.sort_unstable_by_key(|&s| recs[s as usize].id);
        self.terrain.pos_of_slot = vec![u32::MAX; recs.len()];
        let mut ids = Vec::with_capacity(live.len());
        for (pos, &slot) in live.iter().enumerate() {
            self.terrain.pos_of_slot[slot as usize] = pos as u32;
            ids.push(self.terrain.slot_ids[slot as usize]);
        }

        let ents: Vec<&wce_scene::render_scene::Entity> = ids.iter().filter_map(|&id| scene.find(id)).collect();
        self.terrain.surface = Some((self.terrain.frame, ids));
        self.terrain.surface_from = Some(self.surface_from(scene));
        ents
    }

    /// The LF maps' samples edited since the list was made: their normals on the GPU, and the terrains standing on those samples placed
    /// again (their boxes hold the heights under them), the others left as they are.
    fn follow_lf_edits(&mut self, scene: &RenderScene) {
        for lf in self.terrain.surface_lfs.clone() {
            let was = self.terrain.surface_from.as_ref().and_then(|f| f.lfs.iter().find(|l| l.0 == lf.id)).map_or(0, |l| l.1);
            if was == lf.values.revision() {
                continue;
            }

            self.build_lf(&lf);
            let edited = lf.values.changed_since(was).0.map(|r| lf.reach(r));
            let over =
                |lo: [f32; 3], hi: [f32; 3]| edited.is_none_or(|[x0, z0, x1, z1]| lo[0] <= x1 && hi[0] >= x0 && lo[2] <= z1 && hi[2] >= z0);
            let on_it: Vec<EntityId> = self
                .terrain
                .recs
                .iter()
                .filter(|r| !r.dead && r.lf == lf.id)
                .filter(|r| {
                    let b = r.blend;
                    (r.len > 0 && over(r.bmin, r.bmax))
                        || (r.has_blend && over([b[0], b[1], b[2]], [b[3], b[4], b[5]]))
                        || (r.custom && scene.find(r.id).and_then(|e| self.custom_box(e)).is_none_or(|(lo, hi)| over(lo, hi)))
                })
                .map(|r| r.id)
                .collect();
            for id in &on_it {
                if let Some(p) = self.terrain.placed.get_mut(id) {
                    p.lf = u64::MAX;
                }
            }

            self.terrain.moved_ids.extend(on_it);
        }
    }

    /// The frame's list made whole (`terrain_surface_entities`): the slots in the terrains' order, the clusters' cell from their extent.
    fn terrain_list_whole(&mut self, scene: &RenderScene) {
        let t = &mut self.terrain;
        t.recs.clear();
        t.precs.clear();
        t.slot_ids.clear();
        t.free_slots.clear();
        t.cluster_of.clear();
        t.seen.clear();
        t.rec_of.clear();
        t.cluster_at.clear();
        t.clusters.clear();
        t.moved_ids.clear();
        (t.precs_dead, t.cluster_always, t.surface_lfs) = (0, None, vec![]);

        let mut entries = vec![];
        for id in self.terrain.entities.clone() {
            if let Some(entry) = self.terrain_list_entry(scene, id) {
                entries.push((id, entry));
            }
        }

        // The cell: a CLUSTER_GRID-th of the boxes' centres' extent.
        let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (_, (b, _)) in &entries {
            if let Some((lo, hi)) = b {
                let (cx, cz) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[2] + hi[2]));
                (x0, z0, x1, z1) = (x0.min(cx), z0.min(cz), x1.max(cx), z1.max(cz));
            }
        }

        self.terrain.cluster_cell = ((x1 - x0).max(z1 - z0) / CLUSTER_GRID as f32).max(1.0);
        for (id, (b, rec)) in entries {
            self.terrain_list_insert(id, b, rec);
        }
    }

    /// The frame's list from the last (`terrain_surface_entities`): the terrains gone or moved out, those new or moved in.
    fn terrain_list_changes(&mut self, scene: &RenderScene) {
        for id in std::mem::take(&mut self.terrain.moved_ids) {
            if let Some(&slot) = self.terrain.rec_of.get(&id) {
                self.terrain_list_remove(slot);
            }
        }

        self.terrain.seen_mark += 1;
        let mark = self.terrain.seen_mark;
        for id in std::mem::take(&mut self.terrain.entities) {
            self.terrain.entities.push(id);
            match self.terrain.rec_of.get(&id) {
                Some(&slot) => self.terrain.seen[slot as usize] = mark,
                None => {
                    if let Some((b, rec)) = self.terrain_list_entry(scene, id) {
                        let slot = self.terrain_list_insert(id, b, rec);
                        self.terrain.seen[slot as usize] = mark;
                    }
                }
            }
        }

        let gone: Vec<u32> = (0..self.terrain.recs.len() as u32)
            .filter(|&s| !self.terrain.recs[s as usize].dead && self.terrain.seen[s as usize] != mark)
            .collect();
        for slot in gone {
            self.terrain_list_remove(slot);
        }
    }

    /// A terrain made ready and placed (its geometry, its LF made ready the first time the list meets it), and what the views read of it:
    /// its cluster box (its patches, blend box and custom mesh) and its record (`first` set by `terrain_list_insert`). None until placed.
    fn terrain_list_entry(&mut self, scene: &RenderScene, id: EntityId) -> Option<(Option<([f32; 3], [f32; 3])>, TerrainRec)> {
        let e = scene.find(id)?;
        let Payload::Terrain(t) = &e.payload else { return None };
        if let Some(lf) = &t.lf
            && !self.terrain.surface_lfs.iter().any(|l| l.id == lf.id)
        {
            self.terrain.surface_lfs.push(lf.clone());
            self.build_lf(lf);
        }

        self.build_hf(id, t);
        if let Some(m) = &t.custom
            && !self.terrain.custom.contains_key(&m.id)
        {
            self.build_custom(m, self.terrain.material_epoch);
        }

        self.place_terrain(id, &e.world, t);
        let p = self.terrain.placed.get(&id).filter(|p| p.key == hf_key(t))?;
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut add = |a: [f32; 3], b: [f32; 3]| {
            for r in 0..3 {
                (lo[r], hi[r]) = (lo[r].min(a[r]), hi[r].max(b[r]));
            }
        };
        if !p.patches.is_empty() {
            add(p.bmin, p.bmax);
        }
        if let Some((_, b, _)) = p.blend_box {
            add([b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        }
        if let Some((a, b)) = self.custom_box(e) {
            add(a, b);
        }

        let bbox = (lo[0] <= hi[0] && lo.iter().chain(&hi).all(|v| v.is_finite())).then_some((lo, hi));
        let (has_blend, mat, blend, rot) = match (&t.material, p.blend_box) {
            (Some(m), Some((_, b, rot))) => (true, m.id, b, rot),
            _ => (false, 0, [0.0; 6], 0.0),
        };
        let rec = TerrainRec {
            dead: false,
            id,
            has_blend,
            mat,
            blend,
            rot,
            lf: t.lf.as_ref().map_or(0, |lf| lf.id),
            key: p.key,
            step: p.step,
            bmin: p.bmin,
            bmax: p.bmax,
            first: 0,
            len: p.patches.len() as u32,
            lod: p.lod,
            custom: t.custom.is_some(),
            sea_floor: t.sea_floor,
            no_shadow: t.no_shadow,
        };
        Some((bbox, rec))
    }

    /// A terrain into a slot (a free one, else a new one): its record, its patches at the store's end, its cluster (by its box's
    /// centre's cell; the box-less ones' own).
    fn terrain_list_insert(&mut self, id: EntityId, bbox: Option<([f32; 3], [f32; 3])>, mut rec: TerrainRec) -> u32 {
        let t = &mut self.terrain;
        let slot = match t.free_slots.pop() {
            Some(s) => s,
            None => {
                t.recs.push(TerrainRec::default());
                t.slot_ids.push(id);
                t.cluster_of.push(u32::MAX);
                t.seen.push(0);
                (t.recs.len() - 1) as u32
            }
        };

        rec.first = t.precs.len() as u32;
        if let Some(p) = t.placed.get(&id) {
            t.precs.extend_from_slice(&p.patches);
        }

        let s = slot as usize;
        (t.recs[s], t.slot_ids[s]) = (rec, id);
        t.rec_of.insert(id, slot);
        let new_cluster = |clusters: &mut Vec<TerrainCluster>| {
            clusters.push(TerrainCluster::default());
            (clusters.len() - 1) as u32
        };
        let c = match bbox {
            Some((lo, hi)) => {
                let cell = t.cluster_cell.max(1.0);
                let key = (((lo[0] + hi[0]) * 0.5 / cell).floor() as i32, ((lo[2] + hi[2]) * 0.5 / cell).floor() as i32);
                let c = match t.cluster_at.get(&key) {
                    Some(&c) => c,
                    None => {
                        let c = new_cluster(&mut t.clusters);
                        t.cluster_at.insert(key, c);
                        c
                    }
                };
                let cl = &mut t.clusters[c as usize];
                for r in 0..3 {
                    (cl.bmin[r], cl.bmax[r]) = (cl.bmin[r].min(lo[r]), cl.bmax[r].max(hi[r]));
                }
                c
            }
            None => {
                let c = match t.cluster_always {
                    Some(c) => c,
                    None => {
                        let c = new_cluster(&mut t.clusters);
                        t.cluster_always = Some(c);
                        c
                    }
                };
                t.clusters[c as usize].always = true;
                c
            }
        };

        t.clusters[c as usize].ents.push(s);
        t.cluster_of[s] = c;
        slot
    }

    /// A slot freed: out of its cluster (whose box stays as it was until the list is made whole), its patches left in the store.
    fn terrain_list_remove(&mut self, slot: u32) {
        let t = &mut self.terrain;
        let s = slot as usize;
        if t.recs[s].dead {
            return;
        }

        t.rec_of.remove(&t.slot_ids[s]);
        t.precs_dead += t.recs[s].len as usize;
        t.recs[s] = TerrainRec { dead: true, custom: true, ..Default::default() };
        if let Some(cl) = t.clusters.get_mut(t.cluster_of[s] as usize)
            && let Some(at) = cl.ents.iter().position(|&k| k == s)
        {
            cl.ents.swap_remove(at);
        }

        t.cluster_of[s] = u32::MAX;
        t.free_slots.push(slot);
    }

    /// What the frame's terrain list depends on (`terrain_surface_entities`): the scene, its terrains (which, their payloads, their moves),
    /// the LF maps' samples, the camera's units and render origin, the geometry made.
    fn surface_from(&self, scene: &RenderScene) -> SurfaceFrom {
        let o = self.camera.origin;
        SurfaceFrom {
            scene: scene.uid(),
            terrain_revision: scene.terrain_revision(),
            moves: self.terrain.moves,
            entities: self.terrain.entities.iter().fold(0xCBF2_9CE4_8422_2325u64 ^ self.terrain.entities.len() as u64, |h, &id| {
                (h ^ u64::from(id)).wrapping_mul(0x0100_0000_01B3)
            }),
            units: self.camera.units.to_bits(),
            origin: [o.x.to_bits(), o.y.to_bits(), o.z.to_bits()],
            made: self.terrain.made,
            lfs: self.terrain.surface_lfs.iter().map(|lf| (lf.id, lf.values.revision())).collect(),
        }
    }

    /// The entities of `ents` (the frame's list, `terrain_surface_entities`) in the clusters within `cull` (scene units), in the list's
    /// order; all of them when `ents` is some other list.
    pub(crate) fn terrain_in_view<'e>(
        &self,
        ents: &[&'e wce_scene::render_scene::Entity],
        cull: &Float4x4,
    ) -> Vec<&'e wce_scene::render_scene::Entity> {
        let same = self.terrain.surface.as_ref().is_some_and(|(frame, ids)| *frame == self.terrain.frame && ids.len() == ents.len());

        if !same {
            return ents.to_vec();
        }

        let mut pick: Vec<usize> = self
            .terrain
            .clusters
            .iter()
            .filter(|c| c.always || box_in_frustum(cull, c.bmin, c.bmax))
            .flat_map(|c| c.ents.iter().copied())
            .filter_map(|slot| self.terrain.pos_of_slot.get(slot).filter(|&&p| p != u32::MAX).map(|&p| p as usize))
            .collect();
        pick.sort_unstable();
        pick.into_iter().filter_map(|k| ents.get(k).copied()).collect()
    }

    /// The terrain into the bound shadow cascade, as the game casts it: the patches with rigidterrain's `vs30_shadow_new` (geom_new's
    /// placement plus a 9 cm lift past 20 m from the camera) and `ps30_shadow` (clip z / w). `view_proj` (the cascade's, scene units) culls the
    /// patches, `relative` (the same of positions relative to the render origin) draws them. `texel` (scene units, 0 for none): the
    /// cascade's texel, the patches' stride the longest whose cells are at most two of them (the game's campaign cascades take coarser
    /// patches than its main view: capture F, 0.36 - 0.55 M terrain triangles a cascade against 1.62 M). Returns the triangles drawn.
    pub(crate) fn draw_terrain_shadow(&mut self, scene: &RenderScene, view_proj: &Float4x4, relative: &Float4x4, texel: f32) -> u64 {
        // Rome 2's shadow vertex shader is its surface one (the LF window through lf_block_cb, two inputs it never reads).
        let rome2 = self.game == super::game::RenderGame::Rome2;
        // Three Kingdoms': `vs41_shadow_new` (geom_new's inputs), and for `ps30_shadow`, which it has not, the 3K surface's clip z / w.
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        let shaders = if tk {
            (self.shader(super::terrain_3k::SHADOW_VS), self.own_shader("wce_tk_terrain_zw", super::terrain_3k::ZW_PS, "main", "ps_5_0"))
        } else {
            (self.shader(if rome2 { super::terrain_rome2::R2_SHADOW_VS } else { SHADOW_NEW_VS }), self.shader(SHADOW_TERRAIN_PS))
        };
        let (Some(vs), Some(ps)) = shaders else {
            return 0;
        };

        if tk {
            self.cbs.set_f("ps_height_map_cb", "g_lf_height_range", &[0.0, 1.0]);
            self.cbs.set_f("vs_height_map_cb", "g_lf_terrain_z_scale_factor", &[1.0]);
        }

        let count = self.terrain_list(scene);
        let il = if rome2 {
            self.layout(&vs, "terrain_shadow_rome2", &super::terrain_rome2::geom_layout())
        } else {
            self.layout(&vs, "terrain_shadow", &geom_layout())
        };
        let Some(il) = il else { return 0 };
        if count == 0 {
            return 0;
        }

        self.ctx.set_input_layout(Some(&il));
        let clip = game_clip(relative, self.camera.units);
        // No list: the cascades draw no custom mesh.
        let triangles = self.draw_view_patches(&[], TerrainView::Shadow, &vs, &ps, view_proj, &clip, texel, CustomDraw::None);

        // The cascade's matrix back for the objects after (in the scene's game units: the tile content's may differ).
        self.cbs.set_m("camera_VS_PS", "view_projection", game_clip(relative, self.camera.units).data());
        self.upload();
        triangles
    }

    /// Draws the patches of every terrain entity inside `cull` (scene units), grouped by size and stride, into the bound targets; `clip` is the
    /// view-projection the shaders get (game units). Each LF map's terrains are drawn in its frame (see `lf_draw`: the camera constants move
    /// with it and are put back after); the placements of one patch go out as instances of one draw. Returns the triangles drawn.
    fn draw_terrain_patches(
        &mut self,
        ents: &[&wce_scene::render_scene::Entity],
        vs: &GameShader,
        ps: &GameShader,
        cull: &Float4x4,
        clip: &Float4x4,
    ) -> u64 {
        self.draw_terrain_patches_with(ents, vs, ps, cull, clip, CustomDraw::None)
    }

    /// [`Self::draw_terrain_patches`], and the custom meshes of each LF group (`how`): a terrain with a custom mesh has no patches drawn (the
    /// game's tile has none: its mesh is all its geometry), and the material pass draws the meshes alone. For any list of the frame's
    /// terrains (the sea floor's, Rome 2's surface, the custom material); the surface and the cascades go by their view
    /// ([`Self::draw_view_patches`]).
    pub(crate) fn draw_terrain_patches_with(
        &mut self,
        ents: &[&wce_scene::render_scene::Entity],
        vs: &GameShader,
        ps: &GameShader,
        cull: &Float4x4,
        clip: &Float4x4,
        how: CustomDraw,
    ) -> u64 {
        let material_only = matches!(how, CustomDraw::Material);
        // Groups by LF map, in the entities' order.
        let mut groups: Vec<(u64, Vec<&wce_scene::render_scene::Entity>)> = vec![];
        for e in ents {
            let Payload::Terrain(t) = &e.payload else { continue };
            let id = t.lf.as_ref().map_or(0, |lf| lf.id);
            match groups.iter_mut().find(|(lf, _)| *lf == id) {
                Some((_, v)) => v.push(*e),
                None => groups.push((id, vec![*e])),
            }
        }

        let lfs: Vec<u64> = groups.iter().map(|g| g.0).collect();
        let draws: Vec<LfDraw> = lfs.iter().map(|&lf| self.lf_draw_of(lf)).collect();
        let ents_hash = groups
            .iter()
            .flat_map(|(_, g)| g.iter())
            .fold(0xCBF2_9CE4_8422_2325u64, |h, e| (h ^ u64::from(e.id)).wrapping_mul(0x0100_0000_01B3));
        let key = self.plan_key(cull, 0.0, ents_hash, material_only);
        if !self.plan_current(&key) {
            // The frame's records of the entities (`terrain_surface_entities`); one not in the list is left out.
            let recs: Vec<Vec<u32>> =
                groups.iter().map(|(_, g)| g.iter().filter_map(|e| self.terrain.rec_of.get(&e.id).copied()).collect()).collect();
            let params = self.plan_params(cull, 0.0, material_only, TerrainView::Surface);
            let shifts: Vec<[f32; 2]> = draws.iter().map(|d| d.shift).collect();
            let cpu = {
                let _batching =
                    wce_foundation::profile::Scope::new(BATCH_SLOT.get_or_init(|| wce_foundation::profile::slot("terrain.patches.batch")));
                plan_cpu(&self.terrain.recs, &self.terrain.precs, &recs, &shifts, &params)
            };
            wce_prof!("terrain.list.finish");
            self.finish_plan(key, cpu, lfs, vec![]);
        }

        let customs: Vec<Vec<&wce_scene::render_scene::Entity>> = groups.into_iter().map(|(_, g)| g).collect();
        self.draw_planned(&draws, &customs, vs, ps, cull, clip, how)
    }

    /// The patches of the frame's terrains a view sees (`view`: the surface's, without the sea tiles, or a shadow cascade's, without the
    /// terrains that cast none), drawn as [`Self::draw_terrain_patches_with`] draws its list. The view's plan was usually made with the
    /// others' on the loading of the shadow pass (`terrain_view_jobs`); else here. `list`: the frame's terrain list (for the custom
    /// meshes).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_view_patches(
        &mut self,
        list: &[&wce_scene::render_scene::Entity],
        view: TerrainView,
        vs: &GameShader,
        ps: &GameShader,
        cull: &Float4x4,
        clip: &Float4x4,
        texel: f32,
        how: CustomDraw,
    ) -> u64 {
        let key = self.plan_key(cull, texel, view.tag(), false);
        if !self.plan_current(&key) {
            let at = self.terrain.prepared.iter().position(|p| p.key == key);
            let v = match at {
                Some(at) => self.terrain.prepared.swap_remove(at),
                None => {
                    let shifts = self.lf_shifts();
                    let params = self.plan_params(cull, texel, false, view);
                    let _batching = wce_foundation::profile::Scope::new(
                        BATCH_SLOT.get_or_init(|| wce_foundation::profile::slot("terrain.patches.batch")),
                    );
                    let t = &self.terrain;
                    plan_view(&t.recs, &t.precs, &t.clusters, &t.cluster_of, key, view, &shifts, &params, None)
                }
            };
            self.finish_plan(key, v.cpu, v.lfs, v.customs);
        }

        let Some(plan) = &self.terrain.patch_plan else { return 0 };
        let (lfs, customs) = (plan.lfs.clone(), plan.customs.clone());
        let draws: Vec<LfDraw> = lfs.iter().map(|&lf| self.lf_draw_of(lf)).collect();
        let customs: Vec<Vec<&wce_scene::render_scene::Entity>> =
            customs.iter().map(|c| c.iter().filter_map(|&k| self.list_entity(list, k)).collect()).collect();
        self.draw_planned(&draws, &customs, vs, ps, cull, clip, how)
    }

    /// The plans of these views (each a cull and a cascade's texel, 0 for the surface) are made at once, on threads: the patches' culling,
    /// strides and rows read only the frame's records (`TerrainRec`), and the surface's and the four cascades' each walked the frame's
    /// terrains (a fifth of the CPU's frame, one after another). Their draws take them (`draw_view_patches`). In three steps, so that the
    /// shadow pass runs the middle one beside its own culls: these jobs (the main thread's part: the views not planned yet, with the LF
    /// groups' shifts, `lf_draw` making the windows, and what the surface's blend boxes take), the plans (`TerrainPlanner::run`, on the
    /// pool), keeping them (`keep_terrain_views`). None without terrains or views to plan.
    pub(crate) fn terrain_view_jobs<'s>(&mut self, scene: &'s RenderScene, views: &[(TerrainView, Float4x4, f32)]) -> Option<ViewJobs<'s>> {
        if self.terrain_list(scene) == 0 {
            return None;
        }

        let jobs: Vec<(PlanKey, TerrainView, PlanParams)> = views
            .iter()
            .map(|(view, cull, texel)| {
                (self.plan_key(cull, *texel, view.tag(), false), *view, self.plan_params(cull, *texel, false, *view))
            })
            .filter(|(key, _, _)| !self.terrain.prepared.iter().any(|p| p.key == *key))
            .collect();
        if jobs.is_empty() {
            return None;
        }

        let shifts = self.lf_shifts();
        let boxes = BoxParams { origin: self.camera.origin, units: self.camera.units, snow: scene.snow() };
        Some(ViewJobs { jobs, shifts, boxes })
    }

    /// The lowest the terrains go (their boxes) in each slice of a view (from and to its depths), the frame's list made
    /// (`terrain_view_jobs`); none without one there.
    pub(crate) fn lowest_ground<const N: usize>(&self, view: &Float4x4, cam: &Camera, slices: [(f32, f32); N]) -> [Option<f32>; N] {
        let frustum = Frustum::new(view);
        let dir = normalize(cam.target - cam.eye);
        let mut lowest = [None; N];
        for r in self.terrain.recs.iter().filter(|r| !r.dead && r.len > 0 && frustum.contains(r.bmin, r.bmax)) {
            let (lo, hi) = (Float3::new(r.bmin[0], r.bmin[1], r.bmin[2]), Float3::new(r.bmax[0], r.bmax[1], r.bmax[2]));
            let half = (hi - lo) * 0.5;
            let (at, deep) = (dot((lo + hi) * 0.5 - cam.eye, dir), half.x * dir.x.abs() + half.y * dir.y.abs() + half.z * dir.z.abs());
            for ((from, to), low) in slices.iter().zip(&mut lowest) {
                if at + deep >= *from && at - deep <= *to {
                    *low = Some(low.map_or(lo.y, |l: f32| l.min(lo.y)));
                }
            }
        }

        lowest
    }

    /// What the plans are made from: the frame's records and clusters (`TerrainPlanner::run`).
    pub(crate) fn terrain_planner(&self) -> TerrainPlanner<'_> {
        let t = &self.terrain;
        TerrainPlanner { recs: &t.recs, precs: &t.precs, clusters: &t.clusters, cluster_of: &t.cluster_of }
    }

    /// The plans made (`TerrainPlanner::run`) kept for their draws, the surface's blend boxes for the material pass.
    pub(crate) fn keep_terrain_views(&mut self, views: Vec<PreparedView>) {
        for mut v in views {
            if let Some(b) = v.boxes.take() {
                self.terrain.surface_boxes = Some((v.key, b));
            }
            self.terrain.prepared.push(v);
        }
    }

    /// Every LF group's frame shift this frame (`lf_draw`, which makes the windows: the main thread's), by the LF's id (0: none).
    fn lf_shifts(&mut self) -> Vec<(u64, [f32; 2])> {
        let ids: Vec<u64> = std::iter::once(0).chain(self.terrain.surface_lfs.iter().map(|l| l.id)).collect();
        ids.into_iter().map(|id| (id, self.lf_draw_of(id).shift)).collect()
    }

    /// An LF group's draw (`lf_draw`) by the LF's id (0: none, the render origin's frame).
    fn lf_draw_of(&mut self, lf: u64) -> LfDraw {
        let eye = self.terrain.lod_eye;
        match self.terrain.surface_lfs.iter().find(|l| l.id == lf).cloned() {
            Some(map) => {
                wce_prof!("terrain.patches.lf_draw");
                self.lf_draw(&map, eye)
            }
            None => {
                let origin = self.camera.origin;
                LfDraw {
                    srv: self.lf_zero(),
                    n: 2.0,
                    width: 1.0e6,
                    width_z: 1.0e6,
                    scale: 0.0,
                    offset: 0.0,
                    uv_offset: 0.0,
                    shift: [origin.x, origin.z],
                }
            }
        }
    }

    /// What a plan is made for: the frame, the cull matrix, the LOD eye and the cascade's texel, the entities (a list's hash, or a view's
    /// tag), material only.
    fn plan_key(&self, cull: &Float4x4, texel: f32, ents: u64, material_only: bool) -> PlanKey {
        let eye = self.terrain.lod_eye;
        let cull_bits: [u32; 16] = std::array::from_fn(|k| cull.m[k / 4][k % 4].to_bits());
        (self.terrain.frame, cull_bits, [eye.x.to_bits(), eye.y.to_bits(), eye.z.to_bits(), texel.to_bits()], ents, material_only)
    }

    /// Whether the last plan is this key's and its rows are still the uploaded ones (the surface's second pass draws the first's again);
    /// its stats counted again then.
    fn plan_current(&mut self, key: &PlanKey) -> bool {
        let Some(p) = &self.terrain.patch_plan else { return false };
        if p.key != *key || p.upload != self.terrain.patch_uploads {
            return false;
        }

        self.draw_stats.terrain_entities += p.stats[0];
        self.draw_stats.terrain_tested += p.stats[1];
        self.draw_stats.terrain_drawn += p.stats[2];
        true
    }

    /// `view`: Attila's shadow cascades keep the patches past the light box's sunward face (`Frustum::without_near`): they cast with
    /// their depth clamped (`States::rs_shadow_terrain`).
    fn plan_params(&self, cull: &Float4x4, texel: f32, material_only: bool, view: TerrainView) -> PlanParams {
        let frustum = Frustum::new(cull);
        let open = view == TerrainView::Shadow && self.game != super::game::RenderGame::Rome2;
        PlanParams {
            frustum: if open { frustum.without_near() } else { frustum },
            eye: self.terrain.lod_eye,
            px_ratio: self.camera.px_ratio,
            distance: self.camera.distance,
            shadow_texel: texel,
            units: self.camera.units,
            origin_y: self.camera.origin.y,
            material_only,
        }
    }

    /// A plan's GPU side, into `terrain.patch_plan`: each batch's vertices and index buffer, the batches by index buffer, then vertex
    /// buffer (the draws bind each once; the surface's depth pass draws the same plan, its equal test meeting the depth the first pass
    /// wrote in the same order), every row of every group uploaded at once (`patch_inst_vb`, grown to fit).
    fn finish_plan(&mut self, key: PlanKey, cpu: CpuPlan, lfs: Vec<u64>, customs: Vec<Vec<u32>>) {
        let mut planned = Vec::with_capacity(cpu.groups.len());
        for group in &cpu.groups {
            let mut out = Vec::with_capacity(group.len());
            for b in group {
                let Some((vb, base)) = self.terrain.hf.get(&b.key).and_then(|g| g.patches.get(b.patch)).and_then(HfPatch::vertices) else {
                    continue;
                };
                let [cells, cx, cz, rim] = b.dims;
                let (ib, index_count) = self.terrain_grid_ib(cells, cx, cz, b.k, rim);
                let Some(ib) = ib else { continue };
                out.push(PatchBatch { vb, base, ib, format: patch_index_format(cells), index_count, first: b.first, count: b.count });
            }

            out.sort_by_key(|b| (b.ib.as_raw() as usize, b.vb.as_raw() as usize, b.base));
            planned.push(out);
        }

        self.draw_stats.terrain_entities += cpu.stats[0];
        self.draw_stats.terrain_tested += cpu.stats[1];
        self.draw_stats.terrain_drawn += cpu.stats[2];

        // The rows of every group at once, the buffer grown (by powers of two) when they don't fit.
        let bytes = cpu.rows.len() * 4;
        if bytes > self.terrain.patch_inst_bytes {
            let size = bytes.next_power_of_two().max(INSTANCE_BYTES);
            self.terrain.patch_inst_vb = dynamic_buffer(&self.dev, size, D3D11_BIND_VERTEX_BUFFER);
            self.terrain.patch_inst_bytes = if self.terrain.patch_inst_vb.is_some() { size } else { 0 };
        }

        let uploaded = cpu.rows.is_empty()
            || self
                .terrain
                .patch_inst_vb
                .as_ref()
                .is_some_and(|vb| self.ctx.map(vb, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut ms| ms.write(0, &cpu.rows)));
        if !uploaded {
            planned.iter_mut().for_each(Vec::clear);
        }

        self.terrain.patch_uploads += 1;
        self.terrain.patch_plan =
            Some(PatchPlan { key, upload: self.terrain.patch_uploads, groups: planned, stats: cpu.stats, lfs, customs });
    }

    /// The current plan's draws (`terrain.patch_plan`), group by group in its LF's frame (`draws`), and each group's custom meshes
    /// (`customs`, as `how` asks). Returns the triangles drawn.
    #[allow(clippy::too_many_arguments)]
    fn draw_planned(
        &mut self,
        draws: &[LfDraw],
        customs: &[Vec<&wce_scene::render_scene::Entity>],
        vs: &GameShader,
        ps: &GameShader,
        cull: &Float4x4,
        clip: &Float4x4,
        how: CustomDraw,
    ) -> u64 {
        // The patches' input layout as the caller bound it, put back after each group's custom meshes (which bind their own). Not made
        // here: Rome 2's surface shader takes another vertex (`terrain_rome2::geom_layout`), and Attila's elements fail on it.
        let geom_il = match how {
            CustomDraw::Depth(_) => self.ctx.input_layout(),
            _ => None,
        };

        let (units, origin) = (self.camera.units, self.camera.origin);
        let (view, eye_cb) = (self.camera.cb_view, self.camera.cb_eye);
        let plan = self.terrain.patch_plan.take();
        let inst_vb = self.terrain.patch_inst_vb.clone();
        let mut triangles = 0;
        for (k, d) in draws.iter().enumerate() {
            // vs_height_map_cb: the LF window (unorm 0..1 times the map's scale, less its offset, in game units), its size and the world's,
            // the offset that puts it where it is; the high-frequency height comes from the vertices (the instance rows are in game units).
            let [sx, sz] = d.shift;
            let cbs = &mut self.cbs;
            cbs.set_f("vs_height_map_cb", "g_height_map_lf_scale", &[d.scale * units]);
            cbs.set_f("vs_height_map_cb", "g_height_map_hf_scale", &[1.0]);
            cbs.set_f("vs_height_map_cb", "g_height_map_vertical_offset", &[d.offset * units]);
            cbs.set_f("vs_height_map_cb", "g_height_map_dimension", &[d.n, d.n, 1.0 / d.n, 1.0 / d.n]);
            cbs.set_f("vs_height_map_cb", "g_world_dimensions", &[d.width * units, d.width_z * units]);
            cbs.set_f("vs_height_map_cb", "g_lf_uv_offset", &[d.uv_offset]);
            // Rome 2's shader places the window through lf_block_cb's rectangles: uv = (x, z) / size, v = 1 - v, then (u + offset,
            // (1 - v) - offset): Attila's (x / size + offset, 1 - (z / size + offset)). (A mirrored v went unseen on a flat LF.)
            cbs.set_f("lf_block_cb", "g_height_map_dimension", &[d.n, d.n, 1.0 / d.n, 1.0 / d.n]);
            cbs.set_f("lf_block_cb", "g_ws_lf_aabb", &[0.0, 0.0, d.width * units, d.width_z * units]);
            cbs.set_f("lf_block_cb", "g_lf_aabb", &[d.uv_offset, -d.uv_offset, 1.0, 1.0]);
            cbs.set_f("lf_block_cb", "g_normal_lf_aabb", &[0.0, 0.0, 1.0, 1.0]);

            // The camera in the group's frame: world' = world - shift; the camera constants are relative to the render origin.
            let (rx, rz) = (sx - origin.x, sz - origin.z);
            let mut to_world = Float4x4::IDENTITY;
            (to_world.m[0][3], to_world.m[2][3]) = (rx * units, rz * units);
            cbs.set_m("camera_VS_PS", "view_projection", (*clip * to_world).data());
            cbs.set_m("camera_VS_PS", "view", (view * to_world).data());
            cbs.set_f("camera_VS_PS", "camera_position", &[eye_cb.x - rx * units, eye_cb.y, eye_cb.z - rz * units]);
            // The fog of war's bounds in that frame too: the sea floor's shader reads it at its world position (capture Ares: read at
            // the render origin's frame it darkened the shallow sea's sand to a fifth where the fog was clear).
            if let Some(w) = self.shroud.world {
                let (ox, oz) = (-rx * units, -rz * units);
                cbs.set_f("shroud_PS", "g_campaign_world_bounds", &[ox, oz, ox + w[0], oz + w[1]]);
            }
            self.upload();
            self.bind(vs);
            self.bind(ps);
            bind_srv(&self.ctx, vs, "t_low_res_height_map", d.srv.as_ref());
            bind_srv(&self.ctx, vs, "s_low_res_height_map", d.srv.as_ref());
            // Rome 2's shader filters the LF itself (four samples, its own weights): point samples, else every texel edge is a step.
            bind_sampler(&self.ctx, vs, "s_low_res_height_map", self.states.s_clamp_point.as_ref());

            // The batches, sorted by index and vertex buffer: each buffer bound when it changes, a draw a batch.
            let batches = plan.as_ref().and_then(|p| p.groups.get(k)).map_or(&[][..], Vec::as_slice);
            if let Some(inst_vb) = inst_vb.as_ref().filter(|_| !batches.is_empty()) {
                wce_prof!("terrain.patches.draw");
                self.ctx.set_vertex_buffers(1, &[Some(inst_vb.clone())], &[48], &[0]);
                let (mut vb_at, mut ib_at) = (0usize, 0usize);
                for b in batches {
                    let vb_raw = b.vb.as_raw() as usize;
                    if vb_raw != vb_at {
                        self.ctx.set_vertex_buffers(0, &[Some(b.vb.clone())], &[12], &[0]);
                        vb_at = vb_raw;
                    }

                    let ib_raw = b.ib.as_raw() as usize;
                    if ib_raw != ib_at {
                        self.ctx.set_index_buffer(Some(&b.ib), b.format, 0);
                        ib_at = ib_raw;
                    }

                    self.ctx.draw_indexed_instanced(b.index_count, b.count, 0, b.base, b.first);
                    self.draw_stats.draw_calls += 1;
                    triangles += u64::from(b.index_count / 3) * u64::from(b.count);
                }
            }

            if !matches!(how, CustomDraw::None)
                && let Some(group) = customs.get(k).filter(|g| !g.is_empty())
            {
                wce_prof!("terrain.patches.custom");
                triangles += self.draw_custom_meshes(group, how, cull, [sx, sz]);
                if let Some(il) = &geom_il {
                    self.ctx.set_input_layout(Some(il));
                    self.bind(vs);
                }
            }
        }

        self.terrain.patch_plan = plan;

        // The camera as it was, and the fog of war's bounds.
        let cbs = &mut self.cbs;
        cbs.set_m("camera_VS_PS", "view_projection", clip.data());
        cbs.set_m("camera_VS_PS", "view", view.data());
        cbs.set_f("camera_VS_PS", "camera_position", &[eye_cb.x, eye_cb.y, eye_cb.z]);
        if let Some(w) = self.shroud.world {
            cbs.set_f("shroud_PS", "g_campaign_world_bounds", &[0.0, 0.0, w[0], w[1]]);
        }
        self.upload();
        triangles
    }
}

/// The views to plan (`Renderer::terrain_view_jobs`): key, view and parameters each, the LF groups' shifts, the blend boxes' parameters.
pub(crate) struct ViewJobs<'s> {
    jobs: Vec<(PlanKey, TerrainView, PlanParams)>,
    shifts: Vec<(u64, [f32; 2])>,
    boxes: BoxParams<'s>,
}

/// The frame's records and clusters the plans read (`Renderer::terrain_planner`): plain data, shared with the pool's threads.
pub(crate) struct TerrainPlanner<'a> {
    recs: &'a [TerrainRec],
    precs: &'a [PlacedPatch],
    clusters: &'a [TerrainCluster],
    cluster_of: &'a [u32],
}

impl TerrainPlanner<'_> {
    /// The jobs' plans, on the pool (`plan_view`; the surface's with its blend boxes).
    pub(crate) fn run(&self, j: &ViewJobs) -> Vec<PreparedView> {
        let _batching =
            wce_foundation::profile::Scope::new(BATCH_SLOT.get_or_init(|| wce_foundation::profile::slot("terrain.patches.batch")));
        j.jobs
            .par_iter()
            .map(|(key, view, params)| {
                let boxes = (*view == TerrainView::Surface).then_some(&j.boxes);
                plan_view(self.recs, self.precs, self.clusters, self.cluster_of, *key, *view, &j.shifts, params, boxes)
            })
            .collect()
    }
}

/// A view's plan made ahead (`Renderer::terrain_view_jobs`): its key, LF groups and their records with a custom mesh, the plan,
/// and the surface's blend boxes.
pub(crate) struct PreparedView {
    key: PlanKey,
    lfs: Vec<u64>,
    customs: Vec<Vec<u32>>,
    cpu: CpuPlan,
    boxes: Option<Vec<BoxGroup>>,
}

/// What the blend boxes' instances are made with: the render origin, the camera's units, the snow regions.
pub(crate) struct BoxParams<'a> {
    origin: Float3,
    units: f32,
    snow: Option<&'a wce_scene::render_scene::SnowRegions>,
}

/// The blend boxes in view of a material on an LF map, snowy or not (`gather_boxes`): the first terrain's record (its material and LF
/// the group's), the instances.
pub(crate) struct BoxGroup {
    rec: u32,
    snowy: bool,
    rows: Vec<f32>,
}

/// A view's terrains (records, in the list's order): those of the clusters within `frustum`, but the sea tiles (the surface's) or those
/// that cast no shadow (a cascade's).
fn view_order(recs: &[TerrainRec], clusters: &[TerrainCluster], cluster_of: &[u32], view: TerrainView, frustum: &Frustum) -> Vec<u32> {
    let seen: Vec<bool> = clusters.iter().map(|c| c.always || frustum.contains(c.bmin, c.bmax)).collect();
    let mut order: Vec<u32> = (0..recs.len() as u32)
        .filter(|&k| {
            let r = &recs[k as usize];
            if r.dead {
                return false;
            }
            let skip = match view {
                TerrainView::Surface => r.sea_floor,
                TerrainView::Shadow => r.no_shadow,
            };
            !skip && cluster_of.get(k as usize).and_then(|&c| seen.get(c as usize)).copied().unwrap_or(true)
        })
        .collect();
    order.sort_unstable_by_key(|&k| recs[k as usize].id);
    order
}

/// A view's plan (`plan_cpu` over its terrains grouped by LF map, in the order they come), and with `boxes` its blend boxes
/// (`gather_boxes`). Reads only its arguments: made on the pool for several views at once.
#[allow(clippy::too_many_arguments)]
fn plan_view(
    recs: &[TerrainRec],
    precs: &[PlacedPatch],
    clusters: &[TerrainCluster],
    cluster_of: &[u32],
    key: PlanKey,
    view: TerrainView,
    shifts: &[(u64, [f32; 2])],
    params: &PlanParams,
    boxes: Option<&BoxParams>,
) -> PreparedView {
    let order = view_order(recs, clusters, cluster_of, view, &params.frustum);
    let (mut lfs, mut groups, mut customs): (Vec<u64>, Vec<Vec<u32>>, Vec<Vec<u32>>) = (vec![], vec![], vec![]);
    for &k in &order {
        let r = &recs[k as usize];
        let g = match lfs.iter().position(|&l| l == r.lf) {
            Some(g) => g,
            None => {
                lfs.push(r.lf);
                groups.push(vec![]);
                customs.push(vec![]);
                lfs.len() - 1
            }
        };
        groups[g].push(k);
        if r.custom {
            customs[g].push(k);
        }
    }

    let group_shifts: Vec<[f32; 2]> = lfs.iter().map(|lf| shifts.iter().find(|(id, _)| id == lf).map_or([0.0, 0.0], |(_, s)| *s)).collect();
    let cpu = plan_cpu(recs, precs, &groups, &group_shifts, params);
    let boxes = boxes.map(|b| gather_boxes(recs, &order, &params.frustum, b));
    PreparedView { key, lfs, customs, cpu, boxes }
}

/// The blend boxes in view of the terrains `order` (records, in the list's order) by material, LF map and snow (a context's placements of
/// one tile share their material): one bind each, the boxes as instances. An instance: the layer mapping indices (T0), the box corners
/// (T1 min, T2 max, game units), the rotation index of the material's maps and the layer base 0 (T3).
fn gather_boxes(recs: &[TerrainRec], order: &[u32], frustum: &Frustum, p: &BoxParams) -> Vec<BoxGroup> {
    let (o, u) = (p.origin, p.units);
    let mut out: Vec<BoxGroup> = vec![];
    let mut slot: IdMap<(u64, u64, bool), usize> = IdMap::default();
    for &k in order {
        let r = &recs[k as usize];
        let b = r.blend;
        if !r.has_blend || !frustum.contains([b[0], b[1], b[2]], [b[3], b[4], b[5]]) {
            continue;
        }

        let inst = [
            0.0,
            1.0,
            2.0,
            3.0,
            (b[0] - o.x) * u,
            (b[1] - o.y) * u,
            (b[2] - o.z) * u,
            0.0,
            (b[3] - o.x) * u,
            (b[4] - o.y) * u,
            (b[5] - o.z) * u,
            0.0,
            r.rot,
            0.0,
            0.0,
            0.0,
        ];
        // In snow regions: whether the tile's cell (its box's centre) has snow.
        let snowy = p.snow.is_some_and(|s| s.at(0.5 * (b[0] + b[3]), 0.5 * (b[2] + b[5])));
        let key = (r.mat, r.lf, snowy);
        match slot.get(&key) {
            Some(&g) => out[g].rows.extend(inst),
            None => {
                slot.insert(key, out.len());
                out.push(BoxGroup { rec: k, snowy, rows: inst.to_vec() });
            }
        }
    }

    out
}

/// Which of the frame's terrains a view draws (`Renderer::draw_view_patches`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerrainView {
    /// The material pass's surface: all but the sea tiles (`Terrain::sea_floor`, the sea pass's).
    Surface,

    /// A shadow cascade's: all but those that cast none (`Terrain::no_shadow`).
    Shadow,
}

impl TerrainView {
    /// The plan key's entities for the view (a list's are its ids hashed).
    fn tag(self) -> u64 {
        match self {
            Self::Surface => u64::MAX - 1,
            Self::Shadow => u64::MAX - 2,
        }
    }
}

/// A plan's key (`Renderer::plan_key`).
type PlanKey = (u64, [u32; 16], [u32; 4], u64, bool);

/// A terrain of the frame's list as the patch planning reads it, flat and in the list's order (`terrain_surface_entities`): its LF's id,
/// heights buffer, grid step, box, patches (`TerrainGpuState::precs`) and flags. (Read through `placed`, each planning pass of the frame
/// looked every terrain up in a map and then its patches, scattered over the heap.)
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TerrainRec {
    /// A freed slot's: in no view.
    dead: bool,

    /// Its entity: the views take the terrains in their ids' order, the scene's (the slots' would follow the streaming: overlapping tiles
    /// at one depth drew one over the other by it, a little otherwise each run).
    id: EntityId,

    /// Whether it has a material and a blend box, the material's id, the box (world, scene units: min x y z, max x y z) and its rotation
    /// index (`Placed::blend_box`).
    has_blend: bool,
    mat: u64,
    blend: [f32; 6],
    rot: f32,
    lf: u64,
    key: usize,
    step: f32,
    bmin: [f32; 3],
    bmax: [f32; 3],
    first: u32,
    len: u32,
    lod: bool,
    custom: bool,
    sea_floor: bool,
    no_shadow: bool,
}

/// What a plan is made with (`plan_cpu`): the view, the LOD eye, the pixel's angle and an orthographic view's distance, the
/// cascade's texel (0: the main view), the camera's units and render origin's height, material only.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlanParams {
    frustum: Frustum,
    eye: Float3,
    px_ratio: f32,
    distance: Option<f32>,
    shadow_texel: f32,
    units: f32,
    origin_y: f32,
    material_only: bool,
}

/// A plan's CPU side (`plan_cpu`): by group, the batches; the instance rows of all of them; the terrains walked, the patches tested and
/// drawn.
#[derive(Default)]
pub(crate) struct CpuPlan {
    groups: Vec<Vec<CpuBatch>>,
    rows: Vec<f32>,
    stats: [u64; 3],
}

/// A batch of a plan's CPU side: the heights buffer and patch, the patch's (cells, cx, cz, rim) and stride, its rows (first, count).
#[derive(Clone, Copy, Debug)]
struct CpuBatch {
    key: usize,
    patch: usize,
    dims: [i32; 4],
    k: i32,
    first: u32,
    count: u32,
}

/// The patch draws of `groups` (records of `recs`, by LF map, each group drawn in the frame moved by its shift): the patches in the view, a
/// batch for each patch at a stride with its placements' instance rows. Reads only its arguments: the views' plans are made on threads
/// (`Renderer::terrain_view_jobs`).
fn plan_cpu(recs: &[TerrainRec], precs: &[PlacedPatch], groups: &[Vec<u32>], shifts: &[[f32; 2]], p: &PlanParams) -> CpuPlan {
    let PlanParams { frustum, eye, px_ratio, distance, shadow_texel, units, origin_y, material_only } = *p;
    let mut out = CpuPlan::default();
    let mut at: IdMap<(usize, u32), u32> = IdMap::default();
    let mut items: Vec<(u32, [f32; 12])> = vec![];
    for (group, &[sx, sz]) in groups.iter().zip(shifts) {
        // The batches: (heights buffer, patch, size, stride, patches), by vertices, patch size and stride (the flat patches of every buffer
        // share one vertex buffer, `hf_patch_vb`); each patch drawn with its batch and its instance row.
        let mut batches: Vec<(usize, usize, [i32; 4], i32, u32)> = vec![];
        at.clear();
        items.clear();
        let mut last: Option<((usize, u32), u32)> = None;
        for &r in group {
            let Some(t) = recs.get(r as usize) else { continue };
            if material_only || t.custom || t.dead {
                continue;
            }

            out.stats[0] += 1;
            // A terrain of one patch (a campaign tile) is boxed by it: tested once, below.
            if t.len > 1 && !frustum.contains(t.bmin, t.bmax) {
                continue;
            }

            out.stats[1] += u64::from(t.len);
            for pp in &precs[t.first as usize..(t.first + t.len) as usize] {
                if !frustum.contains(pp.bmin, pp.bmax) {
                    continue;
                }

                out.stats[2] += 1;

                // The stride by distance: one more halving of the vertices per doubling past LOD_STEPS grid steps (2 m steps: every 2nd
                // vertex from 512 m, every 4th from 1 km ...), a power of two.
                let (k, rim) = if t.lod {
                    let (lo, hi) = (pp.bmin, pp.bmax);
                    let (dx, dy, dz) =
                        (eye.x.clamp(lo[0], hi[0]) - eye.x, eye.y.clamp(lo[1], hi[1]) - eye.y, eye.z.clamp(lo[2], hi[2]) - eye.z);
                    let dist = (dx * dx + dy * dy + dz * dz).sqrt();
                    let d = dist / (LOD_STEPS * t.step);
                    // The main view's: no coarser than moves the ground by STRIDE_ERROR_PX on the screen (a coarse grid fills the little
                    // hollows, and a marsh's ponds went under the ground). An orthographic view's strides go by the eye's distance as well
                    // (`d`): with one stride for the whole view the seams between a map context's tiles open.
                    let tol = STRIDE_ERROR_PX * distance.unwrap_or(dist) * px_ratio;
                    // A shadow cascade's stride goes by its texel alone (`PlanParams::shadow_texel`): the longest whose cells are at most two
                    // texels (finer cells cast nothing more). By distance too, one tile's placements split into more batches: more draws
                    // than the triangles saved, the frame CPU-bound.
                    let coarse = 2.0 * shadow_texel / t.step;
                    // The main view's strides divide the patch, but on a map context's tile (its rim: `Terrain::rim`): any stride inside
                    // the rim, the rim whole across the edges, the stride bounded by the error too. (Coarse over the rim, a block spread
                    // the skirt's 20-unit drop inward: seams of the ground below along every tile's edge.) A cascade's go up to the
                    // patch's side whatever it is (`terrain_grid_ib` narrows the last blocks); its edges keep every vertex as the main
                    // view's (plain, as the game's cascades are, they cast thin seams of shadow).
                    let shadow = shadow_texel > 0.0;
                    let rim = if shadow { 0 } else { pp.rim };
                    let mut k = 1;
                    while k < pp.cells
                        && 2 * k <= pp.cx.max(pp.cz)
                        && (if shadow { (2 * k) as f32 <= coarse } else { d >= (2 * k) as f32 })
                        && (shadow || rim > 0 || (pp.cx % (2 * k) == 0 && pp.cz % (2 * k) == 0))
                        && (rim == 0 || 2 * k <= pp.cx.max(pp.cz) - 2 * rim)
                        // A tile of several patches (no rim; 3K's campaign tiles, 139 x 139 vertices) by its error too: its grid's outer
                        // ring is the skirt, 20 units down, and a stride past its edge row would ramp the ground from the ring to the next
                        // line kept, the edge sunk under the ground beside it. The error has the ring's drop in it, so the patches along
                        // the edge keep their edge row and the inner ones go as the others.
                        && ((rim == 0 && (shadow || !pp.ringed)) || pp.err.get((2 * k).trailing_zeros() as usize).is_some_and(|&e| e <= tol))
                    {
                        k *= 2;
                    }

                    (k, rim)
                } else {
                    (1, 0)
                };

                // The key: the vertices, then the patch's size (cx, cz < 4096) and the stride (< 256) packed; neighbours mostly share the
                // last one.
                let key = (pp.vb, (((pp.cx * 4096 + pp.cz) as u32) << 8) | k as u32);
                let b = match last {
                    Some((lk, b)) if lk == key => b,
                    _ => {
                        let b = *at.entry(key).or_insert_with(|| {
                            batches.push((t.key, pp.patch, [pp.cells, pp.cx, pp.cz, rim], k, 0));
                            (batches.len() - 1) as u32
                        });
                        last = Some((key, b));
                        b
                    }
                };

                batches[b as usize].4 += 1;

                // Into the group's frame.
                let mut row = pp.row;
                (row[3], row[7], row[11]) = (row[3] - sx * units, row[7] - origin_y * units, row[11] - sz * units);
                items.push((b, row));
            }
        }

        // The rows in batch order (each batch's from its first), each placed once.
        let start = (out.rows.len() / 12) as u32;
        let mut fill: Vec<u32> = Vec::with_capacity(batches.len());
        let mut n = start;
        for b in &batches {
            fill.push(n);
            n += b.4;
        }

        let firsts = fill.clone();
        out.rows.resize(out.rows.len() + items.len() * 12, 0.0);
        for (b, row) in &items {
            let r = &mut fill[*b as usize];
            out.rows[*r as usize * 12..*r as usize * 12 + 12].copy_from_slice(row);
            *r += 1;
        }

        out.groups.push(
            batches
                .into_iter()
                .zip(firsts)
                .map(|((key, patch, dims, k, count), first)| CpuBatch { key, patch, dims, k, first, count })
                .collect(),
        );
    }

    out
}

/// What a frame's terrain list was made from (`surface_from`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct SurfaceFrom {
    scene: usize,
    terrain_revision: u64,
    moves: u64,
    entities: u64,
    units: u32,
    origin: [u32; 3],
    made: u64,
    lfs: Vec<(u64, u64)>,
}

/// Frames between two prunes of the terrain's GPU side while the scene changes (`prepare_terrain_materials`).
const PRUNE_FRAMES: u64 = 30;

/// Clusters a side of the extent of the terrains when the list is made whole: the clusters' cell (`terrain_list_whole`).
const CLUSTER_GRID: usize = 16;

/// Terrain entities near one another (`terrain_list_insert`): their slots and the box around them (scene units; it grows as they come,
/// and is made again with the list).
#[derive(Clone, Debug)]
pub(crate) struct TerrainCluster {
    bmin: [f32; 3],
    bmax: [f32; 3],
    ents: Vec<usize>,

    /// Entities without a box: in every view.
    always: bool,
}

impl Default for TerrainCluster {
    fn default() -> Self {
        Self { bmin: [f32::MAX; 3], bmax: [f32::MIN; 3], ents: vec![], always: false }
    }
}

/// The vertex buffers every flat patch of a size shares (`hf_patch_vb`): the renderer's, shared with its loading threads. (A static
/// once: it held its buffer, so the device, past the renderer, and the device's threads were still running when the process exited.)
#[derive(Clone, Default)]
pub(crate) struct FlatPatches(Arc<std::sync::Mutex<Vec<(i32, ID3D11Buffer)>>>);

// SAFETY: a D3D11 buffer is a free-threaded device child (the device is never made single-threaded); the mutex guards the list.
unsafe impl Send for FlatPatches {}
// SAFETY: as above.
unsafe impl Sync for FlatPatches {}

/// The bytes of one of the pool's buffers (fewer slots a buffer for bigger patches: a campaign tile's 257² vertices take 0.8 MB).
const POOL_BYTES: usize = 64 << 20;

/// The patches' vertices packed into shared vertex buffers, a buffer a patch size holding a fixed number of slots: the draws of a pass
/// bind a buffer once and pick a patch by its first vertex, where a buffer a patch made each draw bind its own (a campaign view's
/// thousands of tiles, CPU-bound on the draws). A slot goes back when its `PoolSlot` is dropped; a buffer with no slot taken goes.
#[derive(Clone, Default)]
pub(crate) struct PatchPool(Arc<std::sync::Mutex<Vec<PoolBuf>>>);

struct PoolBuf {
    cells: i32,
    slots: u32,
    free: Vec<u32>,
    buffer: Option<ID3D11Buffer>,
}

/// A slot of the pool: its buffer and its first vertex.
pub(crate) struct PoolSlot {
    pool: PatchPool,
    at: usize,
    slot: u32,
    buffer: ID3D11Buffer,
    base: i32,
}

impl std::fmt::Debug for PoolSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PoolSlot").field("at", &self.at).field("slot", &self.slot).field("base", &self.base).finish()
    }
}

// SAFETY: as FlatPatches': free-threaded buffers, the mutex guards the list.
unsafe impl Send for PatchPool {}
// SAFETY: as above.
unsafe impl Sync for PatchPool {}
// SAFETY: as above (a slot holds its buffer and the pool).
unsafe impl Send for PoolSlot {}
// SAFETY: as above.
unsafe impl Sync for PoolSlot {}

impl PatchPool {
    /// A free slot for a patch of `cells` a side (a new buffer when the others are full), None when no buffer could be made.
    fn take(&self, dev: &ID3D11Device, cells: i32) -> Option<PoolSlot> {
        let verts = ((cells + 1) * (cells + 1)) as usize;
        let mut bufs = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let at = match bufs.iter().position(|b| b.cells == cells && b.buffer.is_some() && !b.free.is_empty()) {
            Some(at) => at,
            None => {
                let slots = (POOL_BYTES / (verts * 12)).max(1) as u32;
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: slots * (verts * 12) as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_VERTEX_BUFFER as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                    StructureByteStride: 0,
                };
                let buffer = Some(dev.create_buffer(&desc, None).ok()?);
                // Slot 0 taken first (popped from the end).
                let b = PoolBuf { cells, slots, free: (0..slots).rev().collect(), buffer };
                match bufs.iter().position(|b| b.buffer.is_none()) {
                    Some(at) => {
                        bufs[at] = b;
                        at
                    }
                    None => {
                        bufs.push(b);
                        bufs.len() - 1
                    }
                }
            }
        };

        let b = &mut bufs[at];
        let slot = b.free.pop()?;
        Some(PoolSlot { pool: self.clone(), at, slot, buffer: b.buffer.clone()?, base: (slot as usize * verts) as i32 })
    }
}

impl Drop for PoolSlot {
    fn drop(&mut self) {
        let mut bufs = self.pool.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(b) = bufs.get_mut(self.at) else { return };
        b.free.push(self.slot);
        // An empty buffer goes, unless it is its size's last (a tile coming and going at a ring's edge would make it again and again).
        let (cells, empty) = (b.cells, b.free.len() == b.slots as usize);
        if empty && bufs.iter().enumerate().any(|(k, o)| k != self.at && o.cells == cells && o.buffer.is_some()) {
            bufs[self.at].buffer = None;
        }
    }
}

/// A pass's patch draws (`Renderer::finish_plan`): by LF group, the batches with their rows' place in the instance buffer.
pub(crate) struct PatchPlan {
    /// What it was made for (`Renderer::plan_key`), and the upload it made.
    key: PlanKey,
    upload: u64,

    /// Its LF groups' batches, in the order of the pass's groups.
    groups: Vec<Vec<PatchBatch>>,

    /// The terrains walked, the patches tested and drawn (the frame's stats, counted again when it is drawn again).
    stats: [u64; 3],

    /// A view's (`draw_view_patches`): its groups' LF ids and the records among them with a custom mesh.
    lfs: Vec<u64>,
    customs: Vec<Vec<u32>>,
}

/// A patch at a stride: its vertices (the buffer, the first), its index buffer, and its placements' rows in the instance buffer.
struct PatchBatch {
    vb: ID3D11Buffer,
    base: i32,
    ib: ID3D11Buffer,
    format: DXGI_FORMAT,
    index_count: u32,
    first: u32,
    count: u32,
}

/// A tile material's maps as the blend shader names them, in the order the blend pass binds them.
const TILE_MAPS: [&str; 8] =
    ["s_alpha_map", "s_blend_map", "s_index_map", "s_normal_map", "s_lf_normal_map", "s_light_params", "t_diffuse_array", "t_normal_array"];

/// The patch batching's profile slot (a scope ended before the function's end).
static BATCH_SLOT: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();
static BLEND_GATHER: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();
static BLEND_DRAWS: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();

/// Which terrain entities a frame draws (their ids hashed): the materials are brought up to date when these change, not on every structural
/// change of the scene (a campaign's prop models and trees coming and going as the camera moved cost 11 ms a frame).
fn terrain_set_key(ents: &[&wce_scene::render_scene::Entity]) -> u64 {
    ents.iter().fold(0xCBF2_9CE4_8422_2325u64 ^ ents.len() as u64, |h, e| (h ^ u64::from(e.id)).wrapping_mul(0x0100_0000_01B3))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stride a flat patch 4 km away is drawn at, its error large from the first halving on.
    fn stride(ringed: bool, shadow_texel: f32) -> i32 {
        let (bmin, bmax) = ([0.0; 3], [128.0, 0.0, 128.0]);
        let mut err = [1000.0; STRIDE_LEVELS];
        err[0] = 0.0;
        let patch = PlacedPatch { bmin, bmax, cx: 64, cz: 64, patch: 0, row: [0.0; 12], cells: 64, rim: 0, err, ringed, vb: 1 };
        let rec = TerrainRec { step: 2.0, bmin, bmax, len: 2, lod: true, ..Default::default() };
        let params = PlanParams {
            frustum: Frustum([[0.0; 4]; 6]),
            eye: Float3::new(-4000.0, 0.0, 0.0),
            px_ratio: 0.001,
            distance: None,
            shadow_texel,
            units: 1.0,
            origin_y: 0.0,
            material_only: false,
        };
        let plan = plan_cpu(&[rec], &[patch, patch], &[vec![0]], &[[0.0; 2]], &params);
        assert_eq!(plan.groups[0].len(), 1);
        plan.groups[0][0].k
    }

    #[test]
    fn a_skirt_ring_bounds_the_main_views_strides_and_no_cascades() {
        assert_eq!((stride(false, 0.0), stride(true, 0.0)), (8, 1));
        assert_eq!((stride(false, 8.0), stride(true, 8.0)), (8, 8));
    }
}
