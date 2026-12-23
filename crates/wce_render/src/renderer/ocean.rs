//! The battle sea as the game draws it: the Sea Display's surface with the game's ocean shaders (`ocean.hlsl`, sm_4_0: vs30_main,
//! ps30_main_ultra_water_quality), not waterplane (docs/re/water.md, "The battle sea of a coastal battle": decompiled empire.retail.dll
//! and memory dumps of a coastal battle). The pixel shader puts foam where the water over the ground (from the depth channel) is less
//! than 1.6 m deep (the static foam texture `sea/combined_foam.dds`, two layers scrolling against each other) and whitecaps from the
//! animated foam array.
//!
//! The battle's wind (`RenderSettings::sea_state`, a key of `wind_levels_tables`) picks a row of `sea_surfaces_tables` and its two
//! prebaked surfaces (crate::sea_surface): every frame the sea (256 x 256, a 70 m patch) and swell (128 x 128, 800 m) textures are their
//! frame pair's angles, blended; the whitecap array (a slice per sea frame) is baked once per wind, and `g_foam_anim_data` is the sea's
//! frame pair and blend. Without the files (another game, a broken pack) the surfaces stay flat and there are no whitecaps (logged).
//!
//! ASSUMPTIONS (not traced: the code that fills the engine's radial mesh, fn 0x116e47e0's class, was not found):
//! - The mesh is a grid instead of the game's 80 x 164 radial mesh around the camera: each sea plane is a quadtree whose leaves are
//!   chunks of 32 x 32 cells, split while the camera is nearer than 1.5 times a node's size down to 128 m (4 m cells near the camera,
//!   coarser with distance), nodes outside the view skipped; a finer chunk's edge follows its coarser neighbour's (no cracks). Its
//!   vertices are displaced by the sea and swell heights (the frames' height images, blended like the angles) on the CPU every frame.
//!   (A fixed 4 m grid over the sea bed square was 260 000 vertices a frame; fixed 128 m chunks were 40 000 draws for a map context's
//!   sea: the quadtree keeps a few hundred.)
//!   The game's vertex shader takes a displaced and a rest position, and the surfaces carry heights whose range is in the shader's
//!   constants (`g_vs_sea_info.zw`), but how the engine combines them (and whether it uses the frames' slope images, unused here) is
//!   not known.
//! - The sea bed info texture (`sea_bed_info_texture`, 1024 x 1024 over x, z in [-1024, 1024]: the vertex shader reads red as the ground
//!   height, `r * g_vs_sea_info.y + g_vs_sea_info.x`, -20 .. 5 m) is built from the scene's terrains, as the game's is the ground's height
//!   (grey, `r * 25 - 20`; a RenderDoc capture of a coastal battle, docs/re/water.md). Near the shore the vertex shader flattens the waves into a small ripple, and pushes the sea
//!   4 m down where the ground is above it.
//! - `g_transparency_exponential_scale` (4) and the sea bed range (-20, 25) are the dumps' values; they are not in the tables.

use std::collections::BTreeMap;

use rayon::prelude::*;
use wce_foundation::wce_prof;
use wce_scene::render_scene::{Entity, EntityId, LfMap, Payload, RenderScene, Terrain};

use super::*;
use crate::sea_surface::{FrameAt, SeaRow, SeaSurface, parse_sea_surfaces, parse_wind_levels};
use crate::shader_lib::{bind_sampler, bind_srv};

const OCEAN_VS: &str = "dx11_sm_4_0_ocean.hlsl_vs_vs30_main";

/// A campaign map's sea (`waterplane.hlsl`'s campaign vertex shader: a flat plane, the world position on to the pixel shader).
const CAMPAIGN_SEA_VS: &str = "dx11_sm_3_0_waterplane.hlsl_vs_vs30_main_campaign";

/// Rome 2's (`sm_3_0`; a forward pass).
const R2_OCEAN_VS: &str = "dx11_sm_3_0_ocean.hlsl_vs_vs30_main";

/// The name prefix of Rome 2's shaders with the cascades' shadows (its DX11 path: hardware gather, shader model 5).
const R2_SHADOWS_PREFIX: &str = "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_";

/// Rome 2's campaign sea's normal map (`s_normal`; RenderDoc, Rome 2's campaign capture A).
const R2_CAMPAIGN_SEA_NORMAL: &str = "terrain/textures/common/campaign_water_lf_normal.dds";

/// The campaign sea's surfaces and detail normals (`TERRAIN_SCENE_NODE::register_needed`; `SEA_DISPLAY` not a battle's loads the
/// campaign detail normals), for the sea and the lakes alike (`TERRAIN_SCENE_NODE::set_shader_constants`).
const CAMPAIGN_SEA_SURFACE: &str = "sea/campaign_sea";
const CAMPAIGN_SWELL_SURFACE: &str = "wind_level_4_swell";
const CAMPAIGN_DETAIL_NORMAL: &str = "sea/campaign_water_detail_normal.dds";
const BATTLE_DETAIL_NORMAL: &str = "sea/water_detail_normal.dds";

/// A database table's bytes: the file named after it, or `data__`, as Three Kingdoms' packs name every table's.
fn read_table(files: &dyn Files, table: &str) -> Result<Vec<u8>, String> {
    let named = format!("db/{table}_tables/{table}");
    let path = if files.exists(&named) { named } else { format!("db/{table}_tables/data__") };
    files.read(&path).map_err(|e| format!("{path}: {e}"))
}

/// The sea's pixel shader at a gfx_water_quality level (`sm_4_0`; Rome 2's `sm_3_0`).
fn ocean_ps(quality: i32, rome2: bool) -> String {
    format!("dx11_sm_{}_0_ocean.hlsl_ps_ps30_main_{}_water_quality", if rome2 { 3 } else { 4 }, super::water::water_level(quality))
}

/// Rome 2's sea with the sun's shadows, the variant its lighting uses (hardware gather, shader model 5): the plain one's inputs plus
/// `shadowmap_PS`, `g_tShadowBuffer_SM50` and the baked shadows (out of reach: `g_vBakedShadowmapParams`).
fn r2_ocean_ps_shadows(quality: i32) -> String {
    format!(
        "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_ocean.hlsl_ps_ps30_main_{}_water_quality",
        super::water::water_level(quality)
    )
}

/// The sea bed info texture: its size and the square it covers (the vertex shader's `(x + 1024) / 2048`); the game's is 1024 x 1024
/// (2 m texels; a RenderDoc capture at the lowest graphics settings, docs/re/water.md).
const SEA_BED_SIZE: u32 = 1024;
const SEA_BED_HALF: f32 = 1024.0;

/// The sea bed's terrains are looked up in squares of a grid this many a side (of the texture).
const SEA_BED_GRID: usize = 32;

/// The sea bed's height range (`g_vs_sea_info.xy`) and `g_transparency_exponential_scale`: the dumps' values, not in the tables.
const SEA_BED_RANGE: [f32; 2] = [-20.0, 25.0];

/// How far (game units) the render origin may be from the battle's centre for the sea to be drawn around the centre.
const OCEAN_ORIGIN_REACH: f32 = 8192.0;
const TRANSPARENCY_EXPONENTIAL_SCALE: f32 = 4.0;

/// The sea quadtree: its leaves are `CHUNK_CELLS` cells a side; a node is split while the camera is nearer than `SPLIT_DISTANCE`
/// times its size (game units), down to `MIN_CHUNK` (0.5 m cells). The planes are laid out in `CHUNK_SIZE` squares first.
const CHUNK_SIZE: f32 = 128.0;

/// The smallest leaf: 0.5 m cells within about 24 m of the camera, 1 m to 48, 2 m to 96, 4 m to 192, as the game's radial mesh's rings
/// (0.5 m to 32 m from its centre, 1 m to 64, 2 m to 96, 4 m to 128; RenderDoc, docs/re/water.md). With 4 m cells everywhere near the
/// camera the shore's waterline (where the vertex shader sinks the sea under land) was smeared over 4 m triangles: the sea reached up the
/// beach as a thin, blurred film where the game's edge is sharp.
const MIN_CHUNK: f32 = 16.0;
const CHUNK_CELLS: u32 = 32;
const SPLIT_DISTANCE: f32 = 1.5;

/// How far the waves move the surface up or down at most (game units): the chunks' culling margin.
const WAVE_MARGIN: f32 = 8.0;

/// P0 (displaced position, w 1), P1 (rest position, w 1), TEXCOORD0.x.
const OCEAN_VERTEX: u32 = 36;

/// A sea plane in chunks (game units).
struct OceanPlane {
    version: u64,
    x0: f32,
    z0: f32,
    y: f32,
    nx: u32,
    nz: u32,
    cw: f32,
    ch: f32,
}

/// A chunk to draw this frame: its vertices' first index in the frame's buffer.
struct OceanChunk {
    base: u32,
}

/// A node of a sea plane's quadtree: its rectangle (game units).
#[derive(Clone, Copy)]
struct SeaNode {
    x0: f32,
    z0: f32,
    w: f32,
    h: f32,
}

impl SeaNode {
    fn children(&self) -> [SeaNode; 4] {
        let (w, h) = (self.w * 0.5, self.h * 0.5);
        [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(dx, dz)| SeaNode { x0: self.x0 + dx, z0: self.z0 + dz, w, h })
    }

    /// Whether it is split: the camera nearer than SPLIT_DISTANCE times its size (to its rectangle at the sea's height).
    fn splits(&self, eye: Float3, y: f32) -> bool {
        let size = self.w.max(self.h);
        let (dx, dz) = ((self.x0 - eye.x).max(eye.x - self.x0 - self.w).max(0.0), (self.z0 - eye.z).max(eye.z - self.z0 - self.h).max(0.0));
        size > MIN_CHUNK && (dx * dx + dz * dz + (eye.y - y) * (eye.y - y)).sqrt() < SPLIT_DISTANCE * size
    }

    fn contains(&self, x: f32, z: f32) -> bool {
        x >= self.x0 && x < self.x0 + self.w && z >= self.z0 && z < self.z0 + self.h
    }
}

/// The width of the leaf of a quadtree (`root`) holding a point, if the point is in it.
fn leaf_width_at(root: SeaNode, x: f32, z: f32, eye: Float3, y: f32) -> Option<f32> {
    let mut n = root;
    if !n.contains(x, z) {
        return None;
    }

    while n.splits(eye, y) {
        n = n.children().into_iter().find(|c| c.contains(x, z))?;
    }

    Some(n.w)
}

/// A chunk's vertices to make: its corner, cell size, cells a side, height and per edge (west, east,
/// south, north) how many of its cells one of the neighbour's spans.
#[derive(Clone, Debug, PartialEq)]
struct ChunkJob {
    x0: f32,
    z0: f32,
    sx: f32,
    sz: f32,
    cells: u32,
    y: f32,
    edges: [u32; 4],
}

/// The index list of a chunk of `cells` x `cells` cells.
fn chunk_indices(cells: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity((cells * cells * 6) as usize);
    for j in 0..cells {
        for i in 0..cells {
            let a = j * (cells + 1) + i;
            let b = a + cells + 1;
            out.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }

    out
}

/// A chunk's vertices (P0 displaced, P1 at rest, TEXCOORD0.x 0): `height` at each, except on an edge next to a coarser chunk, where a
/// vertex between two of the neighbour's is moved onto the first of them (its triangles there collapse): the edge is then the
/// neighbour's segments exactly. A vertex left between them, even on their line, was a T-junction, and its pixels a dashed crack the
/// sea bed showed through (Rome 2's capture A: a white line over the sea west of Neapolis).
fn chunk_vertices(job: &ChunkJob, out: &mut [f32], surfaces: &[(&SeaSurface, FrameAt)]) {
    let cells = job.cells;
    let side = cells as usize + 1;
    let snap = |on: bool, k: u32, r: u32| {
        let r = r.min(cells);
        (on && r > 1 && !k.is_multiple_of(r)).then(|| k - k % r)
    };

    // The surfaces' heights at the chunk's grid points: a vertex moved along an edge stands on another of them.
    let xs = (0..=cells).map(|i| job.x0 + i as f32 * job.sx).collect::<Vec<_>>();
    let zs = (0..=cells).map(|j| job.z0 + j as f32 * job.sz).collect::<Vec<_>>();
    let mut heights = vec![0.0f32; side * side];
    for (surface, at) in surfaces {
        surface.add_heights(*at, &xs, &zs, &mut heights);
    }

    for (j, row) in (0..=cells).zip(out.chunks_exact_mut(side * 9)) {
        for (i, v) in (0..=cells).zip(row.chunks_exact_mut(9)) {
            let (si, sj) = snap(i == 0, j, job.edges[0])
                .or_else(|| snap(i == cells, j, job.edges[1]))
                .map(|j| (i, j))
                .or_else(|| snap(j == 0, i, job.edges[2]).or_else(|| snap(j == cells, i, job.edges[3])).map(|i| (i, j)))
                .unwrap_or((i, j));
            let (x, z, h) = (xs[si as usize], zs[sj as usize], heights[sj as usize * side + si as usize]);
            v.copy_from_slice(&[x, job.y + h, z, 1.0, x, job.y, z, 1.0, 0.0]);
        }
    }
}

/// What a terrain gives the sea bed (`Terrain::ground_at`): its heights, LF map, grid and matrix. The buffers are held, so the same buffer
/// is the same ground: a paint stroke publishes the terrain again every dab with the heights it had (rebuilding the sea bed each time cost
/// a millisecond a frame).
struct SeaBedGround {
    id: EntityId,
    heights: Arc<Vec<f32>>,
    lf: Option<Arc<LfMap>>,
    shape: [u32; 21],
}

impl SeaBedGround {
    fn of(e: &Entity, t: &Terrain) -> Self {
        let mut shape = [0u32; 21];
        for (k, v) in e.world.m.iter().flatten().chain(&[t.origin_x, t.origin_z, t.step]).enumerate() {
            shape[k] = v.to_bits();
        }

        (shape[19], shape[20]) = (t.nx as u32, t.nz as u32);
        Self { id: e.id, heights: t.heights.clone(), lf: t.lf.clone(), shape }
    }

    fn same(&self, o: &Self) -> bool {
        let lf = match (&self.lf, &o.lf) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };

        lf && Arc::ptr_eq(&self.heights, &o.heights) && self.shape == o.shape
    }

    /// The samples a side.
    fn samples(&self) -> [usize; 2] {
        [self.shape[19] as usize, self.shape[20] as usize]
    }

    /// The scene bounds (x and z, the lowest then the highest) of the samples `i`, `j` (first and last).
    fn bounds(&self, i: [usize; 2], j: [usize; 2]) -> ([f32; 2], [f32; 2]) {
        let v = |k: usize| f32::from_bits(self.shape[k]);
        let (x, z) = (i.map(|i| v(16) + i as f32 * v(18)), j.map(|j| v(17) + j as f32 * v(18)));
        let (mut a, mut b) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (x, z) in [(x[0], z[0]), (x[1], z[0]), (x[0], z[1]), (x[1], z[1])] {
            let (wx, wz) = (v(0) * x + v(2) * z + v(3), v(8) * x + v(10) * z + v(11));
            (a[0], a[1], b[0], b[1]) = (a[0].min(wx), a[1].min(wz), b[0].max(wx), b[1].max(wz));
        }

        (a, b)
    }

    /// The samples (x0, z0, x1, z1, all included) whose heights differ from `o`'s (`Some(None)`: none); `None` when it differs in more
    /// than its heights.
    fn changed(&self, o: &Self) -> Option<Option<[usize; 4]>> {
        if self.same(o) {
            return Some(None);
        }

        let same_heights = Self { id: self.id, heights: o.heights.clone(), lf: self.lf.clone(), shape: self.shape };
        let nx = self.shape[19] as usize;
        if !same_heights.same(o) || self.heights.len() != o.heights.len() || nx == 0 {
            return None;
        }

        let rows = self.heights.par_chunks(nx).zip(o.heights.par_chunks(nx)).enumerate();
        Some(
            rows.filter_map(|(z, (a, b))| {
                let differs = |(p, q): (&f32, &f32)| p.to_bits() != q.to_bits();
                let first = a.iter().zip(b).position(differs)?;
                let last = a.iter().zip(b).rposition(differs)?;
                Some([first, z, last, z])
            })
            .reduce_with(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        )
    }
}

/// A wind's sea: the table row, the surfaces, their textures and the whitecaps.
struct SeaAssets {
    row: SeaRow,
    sea: Arc<SeaSurface>,
    swell: Arc<SeaSurface>,
    sea_tex: (ID3D11Texture2D, ID3D11ShaderResourceView),
    swell_tex: (ID3D11Texture2D, ID3D11ShaderResourceView),
    whitecaps: Option<ID3D11ShaderResourceView>,

    /// The frame pairs the textures hold (written again when the time moves on), the ones `texels` are of, and the texels (sea, swell).
    uploaded: Option<(FrameAt, FrameAt)>,
    made: Option<(FrameAt, FrameAt)>,
    texels: [Vec<u16>; 2],
}

/// The surfaces' texels at a time, to make on any thread.
pub(crate) struct SeaTexels {
    sea: Arc<SeaSurface>,
    swell: Arc<SeaSurface>,
    at: (FrameAt, FrameAt),
    texels: [Vec<u16>; 2],
}

impl SeaTexels {
    pub(crate) fn fill(&mut self) {
        let [sea, swell] = &mut self.texels;
        self.sea.angle_texels_into(self.at.0, sea);
        self.swell.angle_texels_into(self.at.1, swell);
    }
}

#[derive(Default)]
pub(crate) struct OceanGpu {
    planes: BTreeMap<EntityId, OceanPlane>,

    /// The render origin the planes, the chunks and the sea bed are relative to (game units relative to it, as the shaders get them).
    origin: Float3,

    /// The frame's chunk vertices (dynamic, grown when needed), and a chunk's index buffer and index count.
    vb: Option<ID3D11Buffer>,
    vb_floats: usize,
    ib: Option<(ID3D11Buffer, u32)>,

    /// The sea of `sea_state` (None when it could not be loaded: flat surfaces), and the key it was loaded for.
    sea: Option<SeaAssets>,
    sea_state: Option<String>,

    /// The keys of `wind_levels_tables`, in their sort order (read once).
    winds: Option<Vec<String>>,
    sea_bed: Option<ID3D11ShaderResourceView>,

    /// Its texture and texels: a brush stroke makes again those over the heights it changed.
    sea_bed_tex: Option<ID3D11Texture2D>,
    sea_bed_texels: Vec<f32>,

    /// What the sea bed was built from: the scene's address and the sea's origin, and the terrains' ground, in the scene's order.
    sea_bed_key: (usize, u32, u32, u32),
    sea_bed_ground: Vec<SeaBedGround>,

    /// The scene (address, revision) and the sea's origin the sea bed was last checked for: unchanged, nothing is looked at.
    sea_bed_quick: (usize, u64, u32, u32, u32),

    /// The flat chunks (no surfaces displace them) the vertex buffer holds, as laid out.
    flat_jobs: Option<Vec<ChunkJob>>,

    /// The game units per scene unit the grids and the sea bed were built with (both are in game units).
    units: f32,

    /// Neutral sea / swell surfaces (0.5: no tilt) and an empty whitecap array.
    neutral: Option<ID3D11ShaderResourceView>,
    no_foam: Option<ID3D11ShaderResourceView>,
    clear: Option<ID3D11ShaderResourceView>,
}

/// A dynamic R16G16 texture the CPU writes every frame.
fn dynamic_rg16(dev: &ID3D11Device, n: u32) -> Option<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let td = D3D11_TEXTURE2D_DESC {
        Width: n,
        Height: n,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE as u32,
        MiscFlags: 0,
    };

    let tex = dev.create_texture_2d(&td, None).ok()?;
    let srv = dev.create_shader_resource_view(&tex, None).ok()?;
    Some((tex, srv))
}

/// The whitecap array: a slice per frame, RG8.
fn whitecap_array(dev: &ID3D11Device, n: u32, slices: &[u8]) -> Option<ID3D11ShaderResourceView> {
    let size = (n * n * 2) as usize;
    let count = slices.len() / size;
    let td = D3D11_TEXTURE2D_DESC {
        Width: n,
        Height: n,
        MipLevels: 1,
        ArraySize: count as u32,
        Format: DXGI_FORMAT_R8G8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };

    let init = slices.chunks_exact(size).map(|s| InitData::new(s, n * 2)).collect::<Vec<_>>();
    let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8_UNORM,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
        ..Default::default()
    };
    sd.Anonymous.Texture2DArray.MipLevels = 1;
    sd.Anonymous.Texture2DArray.ArraySize = count as u32;
    dev.create_texture_2d(&td, Some(&init)).and_then(|tex| dev.create_shader_resource_view(&tex, Some(&sd))).ok()
}

/// Writes rows of texels into a dynamic texture.
fn write_rows(ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, texels: &[u16], row_texels: usize) {
    let Ok(mut m) = ctx.map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0) else { return };
    let pitch = m.row_pitch();
    for (y, row) in texels.chunks_exact(row_texels).enumerate() {
        m.write(y * pitch, row);
    }
}

impl Renderer {
    /// The game shaders' constant buffers as the last frame left them (for comparisons with the game's: a memory dump, a capture).
    pub fn constant_buffers(&self) -> &crate::cbuffers::ConstantBuffers {
        &self.cbs
    }

    /// How far the battle sea's waves lift its surface at a scene point (scene units, at the last frame's time): the sea and swell
    /// surfaces, as the ocean's chunks are displaced. `None` while no sea is drawn (no sea plane, or its surfaces not loaded).
    pub fn sea_wave_height(&self, x: f32, z: f32) -> Option<f32> {
        let sea = self.water.ocean.sea.as_ref().filter(|_| !self.water.ocean.planes.is_empty())?;
        let (u, o, t) = (self.camera.units.max(1e-6), self.water.ocean.origin, self.clock.last_time.max(0.0));
        let (gx, gz) = ((x - o.x) * u, (z - o.z) * u);
        Some((sea.sea.height_at(sea.sea.frame_at(t), gx, gz) + sea.swell.height_at(sea.swell.frame_at(t), gx, gz)) / u)
    }

    /// The battle winds a sea can be drawn with (`wind_levels_tables`, in its order; empty without the table).
    pub fn sea_states(&mut self) -> Vec<String> {
        if self.water.ocean.winds.is_none() {
            let winds = read_table(&*self.files, "wind_levels").ok().and_then(|b| parse_wind_levels(&b)).unwrap_or_default();
            self.water.ocean.winds = Some(winds.into_iter().map(|w| w.key).collect());
        }

        self.water.ocean.winds.clone().unwrap_or_default()
    }

    /// The sea surface (a key of `sea_surfaces_tables`, e.g. `wind_level_2`) a battle wind uses; `None` without the table or the row.
    pub fn sea_surface_of(&self, wind: &str) -> Option<String> {
        let winds = read_table(&*self.files, "wind_levels").ok().and_then(|b| parse_wind_levels(&b))?;
        winds.into_iter().find(|w| w.key == wind).map(|w| w.sea_surface).filter(|s| !s.is_empty())
    }

    /// The sea of the settings' wind: the table rows, the two surfaces, their textures and the whitecaps (once per wind). A campaign
    /// map's sea has its own surfaces whatever the weather (`TERRAIN_SCENE_NODE::register_needed`: `sea/campaign_sea` and
    /// `wind_level_4_swell`), when the packs have them; the row stays the wind's (the campaign's own values are set at the draw).
    fn ocean_sea_state(&mut self, campaign: bool) {
        let campaign = campaign && self.files.exists(CAMPAIGN_SEA_SURFACE);
        let wind = self.settings.sea_state.clone();
        let key = if campaign { format!("{wind} (campaign)") } else { wind.clone() };
        if self.water.ocean.sea_state.as_deref() == Some(key.as_str()) {
            return;
        }

        wce_prof!("render.ocean_sea_state");
        self.water.ocean.sea_state = Some(key.clone());
        self.water.ocean.sea = None;
        let files = self.files.clone();
        let read = |path: &str| files.read(path).map_err(|e| format!("{path}: {e}"));
        let load = || -> Result<(SeaRow, SeaSurface, SeaSurface), String> {
            let winds = parse_wind_levels(&read_table(&*files, "wind_levels")?).ok_or("wind_levels_tables: not read")?;
            let wind = winds.iter().find(|w| w.key == wind).ok_or_else(|| format!("no wind level '{wind}'"))?;
            let rows = parse_sea_surfaces(&read_table(&*files, "sea_surfaces")?).ok_or("sea_surfaces_tables: not read")?;
            let row =
                rows.into_iter().find(|r| r.key == wind.sea_surface).ok_or_else(|| format!("no sea surface '{}'", wind.sea_surface))?;
            let (sea, swell) = if campaign {
                (CAMPAIGN_SEA_SURFACE.to_owned(), CAMPAIGN_SWELL_SURFACE.to_owned())
            } else {
                (format!("{}_sea", row.key), format!("{}_swell", row.key))
            };
            let sea = SeaSurface::parse(&read(&sea)?).ok_or_else(|| format!("{sea}: not a sea surface"))?;
            let swell = SeaSurface::parse(&read(&swell)?).ok_or_else(|| format!("{swell}: not a sea surface"))?;
            Ok((row, sea, swell))
        };

        let (row, sea, swell) = match load() {
            Ok(loaded) => loaded,
            Err(error) => {
                self.error(format!("sea '{key}': {error} (the sea is drawn flat)"));
                return;
            }
        };

        let (Some(sea_tex), Some(swell_tex)) = (dynamic_rg16(&self.dev, sea.n as u32), dynamic_rg16(&self.dev, swell.n as u32)) else {
            return;
        };
        let whitecaps =
            if row.foam_enabled { whitecap_array(&self.dev, sea.n as u32, &sea.foam_slices(row.foam_decay_rate)) } else { None };
        self.water.ocean.sea = Some(SeaAssets {
            row,
            sea: Arc::new(sea),
            swell: Arc::new(swell),
            sea_tex,
            swell_tex,
            whitecaps,
            uploaded: None,
            made: None,
            texels: [vec![], vec![]],
        });
    }

    /// The surfaces' texels of this frame to make beside the shadow pass's culls (`keep_sea_texels` takes them back): none while no sea is
    /// drawn, or when its textures hold them already.
    pub(crate) fn sea_texels(&mut self) -> Option<SeaTexels> {
        let t = self.clock.last_time.max(0.0);
        let o = &mut self.water.ocean;
        let s = o.sea.as_mut().filter(|_| !o.planes.is_empty())?;
        let at = (s.sea.frame_at(t), s.swell.frame_at(t));
        (s.uploaded != Some(at) && s.made != Some(at)).then(|| {
            s.made = None;
            SeaTexels { sea: s.sea.clone(), swell: s.swell.clone(), at, texels: std::mem::take(&mut s.texels) }
        })
    }

    pub(crate) fn keep_sea_texels(&mut self, made: Option<SeaTexels>) {
        if let (Some(m), Some(s)) = (made, &mut self.water.ocean.sea) {
            (s.made, s.texels) = (Some(m.at), m.texels);
        }
    }

    /// The origin of the sea's positions (scene units): the battle's centre, as the game's world origin, where its shaders put the sea bed
    /// info texture's square (x, z in [-1024, 1024] game units: the shore's foam and the waves' flattening within it, none outside); the
    /// render origin when the camera is far from the battle (a map context's other places), where the battle's frame loses precision.
    fn ocean_origin(&self, scene: &RenderScene) -> Float3 {
        let o = self.camera.origin;
        let [cx, cz] = scene.battle_centre;
        let far = OCEAN_ORIGIN_REACH / self.camera.units;
        if (o.x - cx).abs() > far || (o.z - cz).abs() > far { o } else { Float3::new(cx, o.y, cz) }
    }

    /// The sea bed info texture of the scene's terrains over it (rebuilt when they change).
    fn ocean_sea_bed(&mut self, scene: &RenderScene) {
        // The texture covers game units; the terrains are in scene units. The terrains over it (a map context has hundreds, most farther).
        let (u, o) = (self.camera.units, self.ocean_origin(scene));

        // Nothing in the scene changed and the sea is where it was: the texture stands, without going over every entity (a map view has
        // 300 000 of them: 1 to 2 ms a frame).
        let quick = (scene.uid(), scene.content_revision(), o.x.to_bits(), o.y.to_bits(), o.z.to_bits());
        if self.water.ocean.sea_bed.is_some() && self.water.ocean.sea_bed_quick == quick {
            return;
        }

        self.water.ocean.sea_bed_quick = quick;
        let half = SEA_BED_HALF / u;
        let over = |e: &Entity, t: &wce_scene::render_scene::Terrain| {
            let m = &e.world.m;
            let (x1, z1) = (t.origin_x + (t.nx - 1) as f32 * t.step, t.origin_z + (t.nz - 1) as f32 * t.step);
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for (x, z) in [(t.origin_x, t.origin_z), (x1, t.origin_z), (t.origin_x, z1), (x1, z1)] {
                let (wx, wz) = (m[0][0] * x + m[0][2] * z + m[0][3], m[2][0] * x + m[2][2] * z + m[2][3]);
                (lo[0], lo[1], hi[0], hi[1]) = (lo[0].min(wx), lo[1].min(wz), hi[0].max(wx), hi[1].max(wz));
            }

            // Around the render origin.
            hi[0] >= o.x - half && lo[0] <= o.x + half && hi[1] >= o.z - half && lo[1] <= o.z + half
        };

        let terrains = KindIndex::entities(&self.kinds.terrain, scene)
            .into_iter()
            .filter(|e| scene.drawable(e))
            .filter_map(|e| match &e.payload {
                // A custom-mesh tile's own terrain is not its ground (its heights draw nothing; its floor is a terrain of its own).
                Payload::Terrain(t) if t.custom.is_none() => Some((e, t)),
                _ => None,
            })
            .filter(|(e, t)| over(e, t))
            .collect::<Vec<_>>();
        let key = (scene.uid(), o.x.to_bits(), o.y.to_bits(), o.z.to_bits());
        let ground = terrains.iter().map(|(e, t)| SeaBedGround::of(e, t)).collect::<Vec<_>>();
        let before = std::mem::take(&mut self.water.ocean.sea_bed_ground);
        let same_ground = ground.len() == before.len() && ground.iter().zip(&before).all(|(a, b)| a.id == b.id && a.same(b));
        if self.water.ocean.sea_bed.is_some() && self.water.ocean.sea_bed_key == key && same_ground {
            self.water.ocean.sea_bed_ground = before;
            return;
        }

        wce_prof!("render.ocean_sea_bed");
        let n = SEA_BED_SIZE as usize;
        let texel = 2.0 * SEA_BED_HALF / SEA_BED_SIZE as f32;
        let [lo, range] = SEA_BED_RANGE;

        // The terrains over each square of a coarse grid, in their order (the first that covers a texel is its ground, as over the whole
        // list): a map view has hundreds over the texture, and testing each at each texel took 200 to 300 ms whenever its chunks changed.
        let side = n / SEA_BED_GRID;
        let mut grid: Vec<Vec<usize>> = vec![vec![]; SEA_BED_GRID * SEA_BED_GRID];
        // The texels (first and last, x then z) that the samples `i`, `j` (first and last) of a terrain may reach.
        let texels_of = |g: &SeaBedGround, i: [usize; 2], j: [usize; 2]| {
            let (a, b) = g.bounds(i, j);

            // Texel columns and rows whose centres the bounds may hold (a texel's margin either side for rounding), as squares.
            let cell = |v: f32, origin: f32| (((v - origin) * u + SEA_BED_HALF) / texel).floor();
            let span = |a: f32, b: f32, origin: f32| {
                let (c0, c1) = (cell(a, origin) - 1.0, cell(b, origin) + 1.0);
                (c1 >= 0.0 && c0 < n as f32).then(|| (c0.max(0.0) as usize, c1.min(n as f32 - 1.0) as usize))
            };

            Some((span(a[0], b[0], o.x)?, span(a[1], b[1], o.z)?))
        };

        let all_of = |g: &SeaBedGround| {
            let [nx, nz] = g.samples();
            texels_of(g, [0, nx - 1], [0, nz - 1])
        };
        for (k, g) in ground.iter().enumerate() {
            let Some(((i0, i1), (j0, j1))) = all_of(g) else { continue };
            for j in j0 / side..=j1 / side {
                for i in i0 / side..=i1 / side {
                    grid[j * SEA_BED_GRID + i].push(k);
                }
            }
        }

        // The LF maps under the terrains (most share one): each row reads their samples' lock once, not once a texel from every thread
        // (that contention was most of the build).
        let mut lfs: Vec<&std::sync::Arc<wce_scene::render_scene::LfMap>> = vec![];
        let lf_of: Vec<Option<usize>> = terrains
            .iter()
            .map(|(_, t)| {
                let lf = t.lf.as_ref()?;
                Some(lfs.iter().position(|l| std::sync::Arc::ptr_eq(l, lf)).unwrap_or_else(|| {
                    lfs.push(lf);
                    lfs.len() - 1
                }))
            })
            .collect();

        // What differs from the last time: the texels over the heights a brush stroke's step changed (the whole again was 4 ms), and over
        // the terrains that came, went or were replaced (a streamed map's chunks: 10 ms of a frame as the camera moved).
        let kept = self.water.ocean.sea_bed.is_some()
            && self.water.ocean.sea_bed_tex.is_some()
            && self.water.ocean.sea_bed_texels.len() == n * n
            && self.water.ocean.sea_bed_key == key;
        let mut rects: Vec<((usize, usize), (usize, usize))> = vec![((0, n - 1), (0, n - 1))];
        if kept {
            rects.clear();
            let mut old = before.iter().peekable();
            for g in &ground {
                while let Some(gone) = old.next_if(|b| b.id < g.id) {
                    rects.extend(all_of(gone));
                }

                match old.next_if(|b| b.id == g.id) {
                    None => rects.extend(all_of(g)),
                    Some(b) => match g.changed(b) {
                        Some(None) => {}
                        // A sample is read a cell to each side of it.
                        Some(Some([x0, z0, x1, z1])) => {
                            let [nx, nz] = g.samples();
                            let (i, j) = ([x0.saturating_sub(1), (x1 + 1).min(nx - 1)], [z0.saturating_sub(1), (z1 + 1).min(nz - 1)]);
                            rects.extend(texels_of(g, i, j));
                        }
                        None => rects.extend(all_of(b).into_iter().chain(all_of(g))),
                    },
                }
            }

            rects.extend(old.filter_map(all_of));
        }

        let mut data = std::mem::take(&mut self.water.ocean.sea_bed_texels);
        data.resize(n * n, 0.0);
        data.par_chunks_mut(n).enumerate().for_each(|(j, row)| {
            // The row's columns to make, each once.
            let mut spans: Vec<(usize, usize)> = rects.iter().filter(|(_, (j0, j1))| (*j0..=*j1).contains(&j)).map(|r| r.0).collect();
            if spans.is_empty() {
                return;
            }

            spans.sort_unstable();
            let z = -SEA_BED_HALF + (j as f32 + 0.5) * texel;
            let reads: Vec<_> = lfs.iter().map(|l| l.values.read()).collect();
            let mut next = 0;
            for (i0, i1) in spans {
                for i in next.max(i0)..=i1 {
                    let x = -SEA_BED_HALF + (i as f32 + 0.5) * texel;
                    let near = &grid[(j / side) * SEA_BED_GRID + i / side];
                    let h = near
                        .iter()
                        .find_map(|&k| {
                            let (e, t) = terrains[k];
                            t.ground_in(&e.world, x / u + o.x, z / u + o.z, lf_of[k].map(|l| &reads[l]))
                        })
                        .map_or(lo, |h| (h - o.y) * u);
                    row[i] = ((h - lo) / range).clamp(0.0, 1.0);
                }

                next = next.max(i1 + 1);
            }
        });

        if let (true, Some(tex)) = (kept, &self.water.ocean.sea_bed_tex) {
            // Each piece, or the whole at once when they come to more.
            let texels = |r: &((usize, usize), (usize, usize))| (r.0.1 + 1 - r.0.0) * (r.1.1 + 1 - r.1.0);
            if rects.iter().map(texels).sum::<usize>() >= n * n {
                rects = vec![((0, n - 1), (0, n - 1))];
            }

            for &((i0, i1), (j0, j1)) in &rects {
                let at = D3D11_BOX { left: i0 as u32, top: j0 as u32, front: 0, right: i1 as u32 + 1, bottom: j1 as u32 + 1, back: 1 };
                let from = bytemuck::cast_slice(&data[j0 * n + i0..=j1 * n + i1]);
                let _ = self.ctx.update_subresource(tex, 0, Some(&at), from, SEA_BED_SIZE * 4, 0);
            }
        } else {
            let td = D3D11_TEXTURE2D_DESC {
                Width: SEA_BED_SIZE,
                Height: SEA_BED_SIZE,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let tex = self.dev.create_texture_2d(&td, Some(&[InitData::new(bytemuck::cast_slice(&data), SEA_BED_SIZE * 4)])).ok();
            self.water.ocean.sea_bed = tex.as_ref().and_then(|t| self.dev.create_shader_resource_view(t, None).ok());
            self.water.ocean.sea_bed_tex = tex;
        }

        self.water.ocean.sea_bed_texels = data;
        self.water.ocean.sea_bed_key = key;
        self.water.ocean.sea_bed_ground = ground;
    }

    /// The neutral inputs that stand in for what is not traced yet.
    fn ocean_neutral(&mut self) {
        let o = &mut self.water.ocean;
        if o.neutral.is_none() {
            // f16 0.5: an angle of 0 after the shader's (x - 0.5) * 2 pi.
            let half = 0x3800u16.to_le_bytes();
            o.neutral = solid_srv(&self.dev, DXGI_FORMAT_R16G16B16A16_FLOAT, &[half, half, half, half].concat());
            o.clear = solid_srv(&self.dev, DXGI_FORMAT_R8G8B8A8_UNORM, &[0, 0, 0, 0]);
        }

        if o.no_foam.is_none() {
            let td = D3D11_TEXTURE2D_DESC {
                Width: 1,
                Height: 1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };

            let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
                ..Default::default()
            };
            sd.Anonymous.Texture2DArray.MipLevels = 1;
            sd.Anonymous.Texture2DArray.ArraySize = 1;
            o.no_foam = self
                .dev
                .create_texture_2d(&td, Some(&[InitData::new(&[0u8; 4], 4)]))
                .and_then(|tex| self.dev.create_shader_resource_view(&tex, Some(&sd)))
                .ok();
        }
    }

    /// Draws the sea planes of the scene with the ocean shaders, into the same targets as the other water (the G-buffer channels 1 .. 3 and
    /// the lit colour), stencil 1. The caller has made the refraction copy and set the depth-stencil state.
    /// A campaign lake's pixel shader inputs (`waterplane.hlsl` ps30_campaign_lake: the campaign sea's less the overlay), as the sea's.
    pub(crate) fn bind_campaign_lake_inputs(&self, ps: &GameShader, colour_map: &str) {
        let srv = |t: Option<crate::model_cache::SharedTexture>| t.and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
        let detail = srv(self.textures.get(CAMPAIGN_DETAIL_NORMAL, false))
            .or_else(|| srv(self.textures.get(BATTLE_DETAIL_NORMAL, false)))
            .or_else(|| self.res.black_srv.clone());
        let colour = srv(self.textures.get(colour_map, false)).or_else(|| self.res.white_srv.clone());
        let o = &self.water.ocean;
        let (sea_srv, swell_srv) =
            o.sea.as_ref().map_or((o.neutral.clone(), o.neutral.clone()), |s| (Some(s.sea_tex.1.clone()), Some(s.swell_tex.1.clone())));
        let env = self.env_srv();
        let ctx = &self.ctx;
        ps_samplers(ctx, ps, &self.states.s_wrap_linear);
        for s in ["refraction_texture_sampler", "s_lf_colour", "s_shroud"] {
            bind_sampler(ctx, ps, s, self.states.s_clamp_linear.as_ref());
        }

        bind_srv(ctx, ps, "s_lf_colour", colour.as_ref());
        bind_srv(ctx, ps, "detail_normal_sampler", detail.as_ref());
        bind_srv(ctx, ps, "sea_surface_sampler", sea_srv.as_ref());
        bind_srv(ctx, ps, "swell_surface_sampler", swell_srv.as_ref());
        bind_srv(ctx, ps, "s_environment", env.as_ref());
        bind_srv(ctx, ps, "refraction_texture_sampler", self.water.refr.srv.as_ref());
        bind_srv(ctx, ps, "s_shroud", self.shroud_srv().as_ref());
    }

    pub(crate) fn draw_ocean(&mut self, scene: &RenderScene, seas: &[&Entity]) -> bool {
        let seas =
            seas.iter().copied().filter(|e| matches!(&e.payload, Payload::Water(w) if !w.river) && scene.drawable(e)).collect::<Vec<_>>();
        if seas.is_empty() {
            return false;
        }

        // Rome 2's ocean (sm_3_0 ocean.hlsl) is a forward pass: the lit colour only, its constants and textures named otherwise
        // (docs/re/rome2_renderer.md, "Sea"); the same chunks and surfaces.
        let rome2 = self.game == super::game::RenderGame::Rome2;
        let quality = if rome2 { super::rome2_water(self.settings.water_quality, true) } else { self.settings.water_quality };
        let ocean_ps = ocean_ps(quality, rome2);
        let ps = match rome2 && self.rome2_shadows_on() {
            true => self.shader(&r2_ocean_ps_shadows(quality)).or_else(|| self.shader(&ocean_ps)),
            false => self.shader(&ocean_ps),
        };
        // A campaign map's sea: the game's campaign water (`waterplane.hlsl`, vs30_main_campaign / ps30_campaign_<quality>_water_quality),
        // flat, coloured from the map's lf_sea_colour; on the same chunks (their rest positions). Rome 2's is a forward pass of its own
        // (lit, fogged, the cascades and the baked shadows, the cloud shade, the LF's height; RenderDoc, Rome 2's campaign capture A,
        // the sea's draw: `ps30_campaign_high_water_quality` at gfx_water_quality 5), the variant with shadows when they are on.
        let campaign = scene.campaign_sea.clone().and_then(|c| {
            let vs = self.shader(CAMPAIGN_SEA_VS)?;
            let level = super::water::water_level(quality);
            let ps = match rome2 {
                true if self.rome2_shadows_on() => self
                    .shader(&format!("{R2_SHADOWS_PREFIX}waterplane.hlsl_ps_ps30_campaign_{level}_water_quality"))
                    .or_else(|| self.shader(&format!("dx11_sm_3_0_waterplane.hlsl_ps_ps30_campaign_{level}_water_quality")))?,
                _ => self.shader(&format!("dx11_sm_3_0_waterplane.hlsl_ps_ps30_campaign_{level}_water_quality"))?,
            };
            Some((c, vs, ps))
        });
        let (vs, ps) = match &campaign {
            Some((_, vs, ps)) => (vs.clone(), ps.clone()),
            None => {
                let (Some(vs), Some(ps)) = (self.shader(if rome2 { R2_OCEAN_VS } else { OCEAN_VS }), ps) else { return false };
                (vs, ps)
            }
        };
        let f4 = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let layout = if campaign.is_some() {
            self.layout(&vs, "campaign_sea", &[element(c"POSITION", 0, f4, 0, 16, false)])
        } else {
            let el = [
                element(c"POSITION", 0, f4, 0, 0, false),
                element(c"POSITION", 1, f4, 0, 16, false),
                element(c"TEXCOORD", 0, DXGI_FORMAT_R32_FLOAT, 0, 32, false),
            ];
            self.layout(&vs, if rome2 { "ocean_rome2" } else { "ocean" }, &el)
        };
        let Some(layout) = layout else { return false };

        wce_prof!("render.ocean");
        let u = self.camera.units;
        if self.water.ocean.units != u {
            self.water.ocean.units = u;
            self.water.ocean.planes.clear();
            self.water.ocean.sea_bed = None;
        }

        // The campaign water reads no sea bed (68 to 118 ms to build it again as the camera moved over the campaign map).
        if campaign.is_none() {
            self.ocean_sea_bed(scene);
        }
        self.ocean_neutral();
        self.ocean_sea_state(campaign.is_some());

        // The planes' chunk layouts, made again when a plane's version (or the sea's origin) moves on.
        let o = self.ocean_origin(scene);
        if self.water.ocean.origin != o {
            self.water.ocean.origin = o;
            self.water.ocean.planes.clear();
        }

        let mut keep = BTreeMap::new();
        for e in &seas {
            let Payload::Water(w) = &e.payload else { continue };
            if let Some(p) = self.water.ocean.planes.remove(&e.id).filter(|p| p.version == w.version) {
                keep.insert(e.id, p);
                continue;
            }

            let (mut x0, mut z0, mut x1, mut z1, mut y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN, 0.0);
            for v in &w.verts {
                let (x, z) = (v.x - o.x, v.z - o.z);
                (x0, z0, x1, z1, y) = (x0.min(x), z0.min(z), x1.max(x), z1.max(z), v.y - o.y);
            }

            // In game units, as the ocean shaders' distances and the sea bed texture.
            let (x0, z0, x1, z1) = (x0 * u, z0 * u, x1 * u, z1 * u);
            if x1 <= x0 || z1 <= z0 {
                continue;
            }

            let (nx, nz) = (((x1 - x0) / CHUNK_SIZE).ceil().max(1.0) as u32, ((z1 - z0) / CHUNK_SIZE).ceil().max(1.0) as u32);
            keep.insert(
                e.id,
                OceanPlane { version: w.version, x0, z0, y: y * u, nx, nz, cw: (x1 - x0) / nx as f32, ch: (z1 - z0) / nz as f32 },
            );
        }

        self.water.ocean.planes = keep;
        if self.water.ocean.ib.is_none() {
            let idx = chunk_indices(CHUNK_CELLS);
            let bytes = idx.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>();
            self.water.ocean.ib = immutable_buffer(&self.dev, &bytes, D3D11_BIND_INDEX_BUFFER).map(|ib| (ib, idx.len() as u32));
        }

        // The surfaces at this frame's time: their textures.
        let t = self.clock.last_time.max(0.0);
        let at = self.water.ocean.sea.as_ref().map(|s| (s.sea.frame_at(t), s.swell.frame_at(t)));
        if let (Some(s), Some((sea_at, swell_at))) = (&mut self.water.ocean.sea, at)
            && s.uploaded != Some((sea_at, swell_at))
        {
            wce_prof!("render.ocean_surfaces");
            s.uploaded = Some((sea_at, swell_at));
            if s.made != s.uploaded {
                s.made = s.uploaded;
                s.sea.angle_texels_into(sea_at, &mut s.texels[0]);
                s.swell.angle_texels_into(swell_at, &mut s.texels[1]);
            }

            write_rows(&self.ctx, &s.sea_tex.0, &s.texels[0], s.sea.n * 2);
            write_rows(&self.ctx, &s.swell_tex.0, &s.texels[1], s.swell.n * 2);
        }

        // The chunks in view, their levels by distance, and their vertices displaced by the surfaces' heights.
        let frustum = crate::draw_set::Frustum::from_view_projection(&self.camera.view_proj);
        let eye = (self.camera.eye - o) * u;
        let mut jobs = vec![];
        let mut chunks = vec![];
        let mut floats = 0usize;
        for p in self.water.ocean.planes.values() {
            let root = SeaNode { x0: p.x0, z0: p.z0, w: p.cw * p.nx as f32, h: p.ch * p.nz as f32 };
            let mut stack = vec![root];
            while let Some(n) = stack.pop() {
                let r = 0.5 * (n.w * n.w + n.h * n.h + 4.0 * WAVE_MARGIN * WAVE_MARGIN).sqrt();
                if frustum.outside(&[(n.x0 + 0.5 * n.w) / u + o.x, p.y / u + o.y, (n.z0 + 0.5 * n.h) / u + o.z], r / u) {
                    continue;
                }

                if n.splits(eye, p.y) {
                    stack.extend(n.children());
                    continue;
                }

                // Per edge (west, east, south, north): how many of this chunk's cells one of the neighbour's spans (the neighbour leaf at
                // the edge's middle; a larger one spans the whole edge).
                let (step, half) = (0.25 * MIN_CHUNK / CHUNK_CELLS as f32, (0.5 * n.w, 0.5 * n.h));
                let ratio = |x: f32, z: f32| {
                    leaf_width_at(root, x, z, eye, p.y).filter(|&w| w > n.w * 1.001).map_or(1, |w| (w / n.w).round() as u32)
                };
                let edges = [
                    ratio(n.x0 - step, n.z0 + half.1),
                    ratio(n.x0 + n.w + step, n.z0 + half.1),
                    ratio(n.x0 + half.0, n.z0 - step),
                    ratio(n.x0 + half.0, n.z0 + n.h + step),
                ];

                let cells = CHUNK_CELLS;
                chunks.push(OceanChunk { base: (floats / 9) as u32 });
                jobs.push(ChunkJob { x0: n.x0, z0: n.z0, sx: n.w / cells as f32, sz: n.h / cells as f32, cells, y: p.y, edges });
                floats += ((cells + 1) * (cells + 1) * 9) as usize;
            }
        }

        // The surfaces only (the textures beside them are not shared across threads). The campaign water reads the rest positions
        // alone: its chunks are not displaced (sampling the surfaces for nothing was a millisecond a frame).
        let sea = self.water.ocean.sea.as_ref().map(|s| (&*s.sea, &*s.swell)).zip(at).filter(|_| campaign.is_none());

        // Flat chunks laid out as last frame are in the buffer already (a still camera over a campaign map).
        let same = sea.is_none() && self.water.ocean.flat_jobs.as_ref() == Some(&jobs) && self.water.ocean.vb.is_some();
        if floats > self.water.ocean.vb_floats {
            let size = floats.next_power_of_two().max(1 << 16);
            self.water.ocean.vb = dynamic_buffer(&self.dev, size * 4, D3D11_BIND_VERTEX_BUFFER);
            self.water.ocean.vb_floats = if self.water.ocean.vb.is_some() { size } else { 0 };
        }

        let mut written = floats == 0;
        if floats > 0
            && !same
            && let Some(vb) = &self.water.ocean.vb
            && let Ok(mut map) = self.ctx.map(vb, 0, D3D11_MAP_WRITE_DISCARD, 0)
        {
            wce_prof!("render.ocean_chunks");
            let surfaces = sea.map_or(vec![], |((sea, swell), (sea_at, swell_at))| vec![(sea, sea_at), (swell, swell_at)]);

            // Straight into the mapped buffer (a vector of a few megabytes made, zeroed and copied each frame was 0.4 ms), on the threads.
            let fill = |verts: &mut [f32]| {
                let mut parts = vec![];
                let mut rest = verts;
                for job in &jobs {
                    let (head, tail) = rest.split_at_mut(((job.cells + 1) * (job.cells + 1) * 9) as usize);
                    parts.push((job, head));
                    rest = tail;
                }

                parts.into_par_iter().for_each(|(job, out)| chunk_vertices(job, out, &surfaces));
            };

            match map.get_mut(..floats * 4).and_then(|b| bytemuck::try_cast_slice_mut::<u8, f32>(b).ok()) {
                Some(verts) => fill(verts),
                None => {
                    let mut verts = vec![0.0f32; floats];
                    fill(&mut verts);
                    map.write(0, &verts);
                }
            }

            written = true;
        }

        if !same {
            self.water.ocean.flat_jobs = (sea.is_none() && written).then(|| jobs.clone());
        }

        // Without the sea's files: the calm row's values (the dumps').
        let row = self.water.ocean.sea.as_ref().map(|s| s.row.clone()).unwrap_or_else(|| SeaRow {
            froth_distortion_speed: 0.35,
            froth_distortion_amount: 0.05,
            sea_decay: 0.0006,
            detail_normal: [7.8, 6.8, 15.8, 5.0],
            ..Default::default()
        });

        let tile = self.tile_params("campaign");
        let (sea_uv, swell_uv, heights) = self.water.ocean.sea.as_ref().map_or((1.0 / 70.0, 1.0 / 800.0, [0.0, 0.0]), |s| {
            (1.0 / s.sea.patch, 1.0 / s.swell.patch, [s.sea.height_min, s.sea.height_max - s.sea.height_min])
        });

        let info = [SEA_BED_RANGE[0], SEA_BED_RANGE[1], heights[0], heights[1]];
        let foam_anim = match (&self.water.ocean.sea, at) {
            (Some(s), Some((sea_at, _))) if s.whitecaps.is_some() => [sea_at.frame as f32, sea_at.next as f32, sea_at.blend, 0.0],
            _ => [0.0; 4],
        };

        // The campaign water's own values (RenderDoc, capture A: the sea's and the lakes' draws alike; not a weather's sea row): froth
        // 1 / 1, the lowest trough 1, the detail normals' repeats 1 / 1 and speeds 1.2 / 1.2. Its foam animation's frames (45, 46, 0.87
        // there) not traced: none.
        let mut row = row;
        let mut detail = row.detail_normal_constants();
        if campaign.is_some() {
            (row.froth_distortion_speed, row.froth_distortion_amount, row.wave_trough_y_value) = (1.0, 1.0, 1.0);
            detail = [1.0, 1.0, 1.2, 1.2];
        }
        let cbs = &mut self.cbs;
        cbs.set_f("ocean_VS", "g_sea_decay", &[row.sea_decay]);
        cbs.set_f("ocean_VS", "g_sea_uv_scale", &[sea_uv]);
        cbs.set_f("ocean_VS", "g_swell_uv_scale", &[swell_uv]);
        cbs.set_f("ocean_VS", "g_vs_sea_info", &info);
        cbs.set_f("ocean_VS", "g_vs_sea_bed_info", &info);
        cbs.set_f("ocean_PS", "g_ps_sea_bed_info", &info);
        cbs.set_f("ocean_PS", "g_detail_normal_uv_scale1", &[detail[0]]);
        cbs.set_f("ocean_PS", "g_detail_normal_uv_scale2", &[detail[1]]);
        cbs.set_f("ocean_PS", "g_detail_normal_uv_speed1", &[detail[2]]);
        cbs.set_f("ocean_PS", "g_detail_normal_uv_speed2", &[detail[3]]);
        cbs.set_f("OceanSharedConstants", "g_froth_distortion_speed", &[row.froth_distortion_speed]);
        cbs.set_f("OceanSharedConstants", "g_froth_distortion_amount", &[row.froth_distortion_amount]);
        cbs.set_f("OceanSharedConstants", "g_lowest_wave_trough_y_pos", &[row.wave_trough_y_value]);
        cbs.set_f("OceanSharedConstants", "g_ps_sea_info", &info);
        cbs.set_f("OceanSharedConstants", "g_detail_normal_uv_scale1", &[detail[0]]);
        cbs.set_f("OceanSharedConstants", "g_detail_normal_uv_scale2", &[detail[1]]);
        cbs.set_f("OceanSharedConstants", "g_detail_normal_uv_speed1", &[detail[2]]);
        cbs.set_f("OceanSharedConstants", "g_detail_normal_uv_speed2", &[detail[3]]);
        cbs.set_f("OceanSharedConstants", "g_transparency_exponential_scale", &[TRANSPARENCY_EXPONENTIAL_SCALE]);
        cbs.set_f("OceanSharedConstants", "g_foam_anim_data", &foam_anim);
        // The campaign water's: the map's size (game units) for its colour map, the surfaces' repeats, no shroud, no overlay transform;
        // its world matrix moves the chunks (the sea's frame) into the frame of the map's south-west corner, where the camera goes too.
        let mut sea_shift = self.ocean_origin(scene) - self.camera.origin;
        if let Some((c, _, _)) = &campaign {
            let o = self.ocean_origin(scene);
            let corner = Float3::new(c.corner[0], o.y, c.corner[1]);
            let mut world = Float4x4::IDENTITY;
            (world.m[0][3], world.m[2][3]) = ((o.x - corner.x) * u, (o.z - corner.z) * u);
            let cbs = &mut self.cbs;
            cbs.set_m("waterplane_VS", "g_world", world.data());
            // The overlay's camera in the sea's frame (the map corner's).
            let ovp = self.overlay_for(corner - self.camera.origin).map_or(Float4x4::IDENTITY, |o| o.0);
            let cbs = &mut self.cbs;
            cbs.set_m("waterplane_VS", "g_overlay_view_projection", ovp.data());
            cbs.set_f("campaign_CB", "g_wp_world_size", &[c.size[0] * u, c.size[1] * u]);
            // The game's campaign values (RenderDoc, camp_attila 2026-11-16, the sea draw; the campaign world's units): the surfaces'
            // repeats, the refraction, the transparency and the surfaces' repeats from the tile database (`tile_params`: 35, the lakes 30, 0.1), the sea info.
            cbs.set_f("campaign_CB", "g_wp_normal_scales", &[15.0, 15.0, 2.0, 2.0]);
            cbs.set_f("campaign_CB", "g_refraction_offset", &[-0.2]);
            cbs.set_f("campaign_CB", "g_refraction_scale", &[4.1]);
            cbs.set_f("campaign_ocean_cb", "g_sea_uv_scale", &[tile.campaign_sea_uv_scale]);
            cbs.set_f("campaign_ocean_cb", "g_swell_uv_scale", &[tile.campaign_sea_uv_scale]);
            cbs.set_f("OceanSharedConstants", "g_transparency_exponential_scale", &[tile.campaign_sea_transparency]);
            // A 1 x 1 sea bed (0, 0), the surfaces' extents (capture A's -3.482, 6.983: `sea/campaign_sea`'s).
            cbs.set_f("OceanSharedConstants", "g_ps_sea_info", &[0.0, 0.0, heights[0], heights[1]]);
            cbs.set_f("shroud_PS", "g_shroud_enabled", &[if self.shroud.fog_on { 1.0 } else { 0.0 }]);
            // Rome 2's cloud shade over the sea: uv = world (x, z) * 0.01 + the moving offset (the capture's (0.555, 0.886, 0.01,
            // 0.998); the w no shader reads).
            cbs.set_f("campaign_CB", "cloud_shade_params", &[self.cloud_shade[0], self.cloud_shade[1], 0.01, 0.998]);
            sea_shift = corner - self.camera.origin;
        }

        // Three Kingdoms' sea reads the environment as a cube array.
        let environment = if ps.textures.contains_key("t_environment_array") { self.set_environment_3k() } else { None };
        self.upload();

        let rtvs = if rome2 {
            vec![self.gbuffer.scene_hdr_rtv()]
        } else {
            self.gbuffer.scene_rtvs()[..3].iter().cloned().chain([self.gbuffer.scene_hdr_rtv()]).collect()
        };
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.water.ds.as_ref(), 1);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.bind(&vs);
        self.bind(&ps);

        let srv = |t: Option<crate::model_cache::SharedTexture>| t.and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
        let detail_file = if campaign.is_some() { CAMPAIGN_DETAIL_NORMAL } else { BATTLE_DETAIL_NORMAL };
        let detail = srv(self.textures.get(detail_file, false))
            .or_else(|| srv(self.textures.get(BATTLE_DETAIL_NORMAL, false)))
            .or_else(|| self.res.black_srv.clone());
        let foam = srv(self.textures.get("sea/combined_foam.dds", false)).or_else(|| self.res.black_srv.clone());
        let ctx = &self.ctx;
        let o = &self.water.ocean;

        // Samplers as the engine declares them (docs/re/samplers.tsv, the ocean material fn 0x116e1f20): trilinear, the foam / surfaces /
        // detail normals wrapped, the overlays and the sea bed clamped; the depth channel and the refraction as the other water passes.
        bind_sampler(ctx, &vs, "sea_bed_info_texture_sampler", self.states.s_clamp_linear.as_ref());
        bind_srv(ctx, &vs, "sea_bed_info_texture_sampler", o.sea_bed.as_ref());
        ps_samplers(ctx, &ps, &self.states.s_wrap_linear);
        for s in ["colour_overlay_texture_sampler", "ui_colour_overlay_texture_sampler", "refraction_texture_sampler"] {
            bind_sampler(ctx, &ps, s, self.states.s_clamp_linear.as_ref());
        }

        bind_sampler(ctx, &ps, "gbuffer_channel_4_sampler", self.states.s_clamp_point.as_ref());
        bind_srv(ctx, &ps, "detail_normal_sampler", detail.as_ref());
        let (sea_srv, swell_srv) =
            o.sea.as_ref().map_or((o.neutral.clone(), o.neutral.clone()), |s| (Some(s.sea_tex.1.clone()), Some(s.swell_tex.1.clone())));
        let whitecaps = o.sea.as_ref().and_then(|s| s.whitecaps.clone()).or_else(|| o.no_foam.clone());
        bind_srv(ctx, &ps, "sea_surface_sampler", sea_srv.as_ref());
        bind_srv(ctx, &ps, "swell_surface_sampler", swell_srv.as_ref());
        // A campaign sea's depth is the terrain's, not its sea floor's (`TerrainGpuState::sea_zw`).
        let depth = if campaign.is_some() && self.terrain.sea_zw_frame == self.terrain.frame && self.gbuffer.ms.is_none() {
            self.terrain.sea_zw.srv.clone()
        } else {
            self.gbuffer.depth_srv()
        };
        bind_srv(ctx, &ps, "gbuffer_channel_4_sampler", depth.as_ref());
        let env_cube = self.env_srv();
        bind_srv(ctx, &ps, "s_environment", env_cube.as_ref());
        bind_srv(ctx, &ps, "t_environment_array", environment.as_ref());
        self.bind_tk_sh(&ps);
        bind_srv(ctx, &ps, "refraction_texture_sampler", self.water.refr.srv.as_ref());
        // The naval effects' foam (`pass_sea_overlay`), else nothing (alpha 0: the sea's own foam).
        let overlay = self.particles.sea_overlay().cloned().or_else(|| o.clear.clone());
        bind_srv(ctx, &ps, "colour_overlay_texture_sampler", overlay.as_ref());
        bind_srv(ctx, &ps, "ui_colour_overlay_texture_sampler", o.clear.as_ref());
        bind_srv(ctx, &ps, "g_foam_anim_texture", whitecaps.as_ref());
        bind_srv(ctx, &ps, "g_static_foam_texture", foam.as_ref());

        // Rome 2's names: the sky cube, the foam texture; its planar reflection (the mirrored sky, `render_water_reflection`).
        bind_srv(ctx, &ps, "s_sky", env_cube.as_ref());
        bind_srv(ctx, &ps, "combined_foam_texture_sampler", foam.as_ref());
        let reflection = self.water_reflection_srv();
        bind_srv(ctx, &ps, "reflection_texture_sampler", reflection.as_ref());
        bind_sampler(ctx, &ps, "sea_bed_info_texture_sampler", self.states.s_clamp_linear.as_ref());
        bind_srv(ctx, &ps, "sea_bed_info_texture_sampler", o.sea_bed.as_ref());
        bind_srv(ctx, &ps, "g_tShadowBuffer_SM50", self.shadow_map.srv.as_ref());
        bind_sampler(ctx, &ps, "sShadowBuffer_SM50", self.states.s_shadow_cmp.as_ref());
        // Three Kingdoms' sea is the variant with shadows (`three_kingdoms_shader_names`): with the slot empty it is all shade near by.
        let cascades = self.tk_shadow_atlas();
        for name in ["t_dynamic_shadows", "t_static_shadows"] {
            bind_srv(ctx, &ps, name, cascades.as_ref());
        }

        self.bind_baked_shadow(&ps);
        if let Some((c, _, _)) = &campaign {
            let colour = srv(self.textures.get(&c.colour, false)).or_else(|| self.res.white_srv.clone());
            let fog = self.shroud_srv();
            let ctx = &self.ctx;
            for s in ["s_lf_colour", "s_overlay", "s_shroud"] {
                bind_sampler(ctx, &ps, s, self.states.s_clamp_linear.as_ref());
            }

            bind_srv(ctx, &ps, "s_lf_colour", colour.as_ref());
            let ov = self.overlay.srv.clone().filter(|_| self.overlay.view_proj.is_some()).or_else(|| self.res.opaque_black_srv.clone());
            bind_srv(ctx, &ps, "s_overlay", ov.as_ref());
            bind_srv(ctx, &ps, "s_shroud", fog.as_ref());

            // Rome 2's other inputs (its capture A's sea draw): the sea's normal map, the cloud shade, the reflection and refraction,
            // the sky cube (`s_sky`) beside the environment cube, and the map's LF heights (`s_lf_height`, read at the colour map's uv).
            if rome2 {
                let normal = srv(self.textures.get(R2_CAMPAIGN_SEA_NORMAL, false)).or_else(|| self.res.black_srv.clone());
                let cloud = srv(self.textures.get(super::CLOUD_SHADE_TEXTURE, false)).or_else(|| self.res.white_srv.clone());
                // `s_lf_height` is not the LF: a mask the engine makes at load (4064 x 2882 R16), 0 over the whole Mediterranean, soft
                // white blobs at the map's edges and specks over the land (capture A); the shader fades the water's colour out where its
                // square root passes 0.45 - 0.68. Black: the sea everywhere (the raw LF, about 0.15, dimmed the sea to a sixth).
                // DEVIATION: the edges' blobs are not made.
                let height = self.res.black_srv.clone();
                let (sky, reflection) = (self.sky_srv(), self.water_reflection_srv());
                let ctx = &self.ctx;
                for s in ["s_normal", "cloud_shade_sampler"] {
                    bind_sampler(ctx, &ps, s, self.states.s_wrap_linear.as_ref());
                }
                for s in ["s_lf_height", "s_sky", "s_environment", "s_terrain_reflection"] {
                    bind_sampler(ctx, &ps, s, self.states.s_clamp_linear.as_ref());
                }
                bind_sampler(ctx, &ps, "s_terrain_refraction", self.states.s_clamp_point.as_ref());
                bind_srv(ctx, &ps, "s_normal", normal.as_ref());
                bind_srv(ctx, &ps, "cloud_shade_sampler", cloud.as_ref());
                bind_srv(ctx, &ps, "s_lf_height", height.as_ref());
                bind_srv(ctx, &ps, "s_sky", sky.as_ref());
                bind_srv(ctx, &ps, "s_terrain_reflection", reflection.as_ref());
                bind_srv(ctx, &ps, "s_terrain_refraction", self.water.refr.srv.as_ref());
            }
        }

        // The camera (and the cascades) in the sea's frame for its draws (a campaign sea's: the map corner's), the view's again after.
        self.shift_camera_constants(sea_shift);
        self.upload();
        let o = &self.water.ocean;
        if o.vb.is_some()
            && let Some((ib, count)) = &o.ib
        {
            self.ctx.set_vertex_buffers(0, std::slice::from_ref(&o.vb), &[OCEAN_VERTEX], &[0]);
            self.ctx.set_index_buffer(Some(ib), DXGI_FORMAT_R32_UINT, 0);
            for c in &chunks {
                self.ctx.draw_indexed(*count, 0, c.base as i32);
                self.draw_stats.draw_calls += 1;
            }
        }

        self.shift_camera_constants(Float3::default());
        self.upload();
        null_ps_srvs(&self.ctx, 16);
        true
    }
}
