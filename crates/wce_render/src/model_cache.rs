//! GPU-side resources the renderer builds from scene payloads: textures by VFS path, rigid models by VFS path, terrain meshes from
//! height grids. Entities name their assets; these caches resolve them (an asset that fails to load is reported once and skipped).
//!
//! Loading is thread safe and can run in the background: [`ModelCache::try_get`] queues a load on the io pool (priority = how close
//! the model is) and gives nothing until it is ready; [`ModelCache::model`] blocks (fixed-step runs, tools that need the bounds now).
//! D3D11 creates buffers and textures from any thread, so the whole job (read, decode, buffers, textures) runs in the worker.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};

use rayon::prelude::*;
use rpfm_lib::files::rigidmodel::materials::{MaterialType, TextureType};
use rpfm_lib::files::rigidmodel::vertices::VertexFormat;
use rpfm_lib::files::rigidmodel::{MeshBlock, RigidModel};
use wce_d3d11::*;
use wce_formats::wsmodel::{WsMaterial, WsModel, XmlMaterial};
use wce_foundation::jobs::{Handle, JobPool, io_pool};
use wce_foundation::log::{self, LogLevel};
use wce_foundation::math::{Float3, Float4x4, normalize};
use wce_foundation::wce_prof;
use wce_scene::model_top::ModelTop;
use wce_scene::render_scene::{
    EntityId, MODEL_BONE_SUFFIX, MODEL_ROPES_SUFFIX, MODEL_SKINNED_SUFFIX, MODEL_SNOW_SUFFIX, Payload, RenderScene, Terrain, TerrainSkin,
};

use crate::renderer::game::RenderGame;
use crate::renderer::xml_material::{MATERIAL_SHADERS, MeshMaterial, Technique, complete, material_shader, technique};
use crate::texture::{Texture, load_dds, load_dds_tail, make_rgba_texture, make_solid_texture, plan_dds_stream};

/// The bytes of an in-pack file, from any thread.
pub type SharedReader = Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>;

/// A texture the cache may replace later (the full mips of a streamed texture arrive in the background).
pub type SharedTexture = Arc<RwLock<Texture>>;

/// The device, shared with the loading threads.
///
/// D3D11 devices are free-threaded (unless created single-threaded, which the editor never does), and so are the device children
/// (buffers, textures, views), whose reference counts are atomic. Only the immediate context is bound to one thread, and it is never
/// shared through these types.
#[derive(Clone, Debug)]
pub struct SharedDevice(pub ID3D11Device);

impl SharedDevice {
    /// The device. Closures must reach it through this method: a closure that names the field captures the bare device, not this wrapper.
    pub fn device(&self) -> &ID3D11Device {
        &self.0
    }
}

// SAFETY: see the type's documentation.
unsafe impl Send for SharedDevice {}
// SAFETY: see the type's documentation.
unsafe impl Sync for SharedDevice {}
// SAFETY: a texture is a free-threaded view and plain data.
unsafe impl Send for Texture {}
// SAFETY: a texture is a free-threaded view and plain data.
unsafe impl Sync for Texture {}

/// The texture slots of the rigid materials, in the order of [`GpuMesh::tex`]: the five of the standard material, then the tiled dirt map's
/// two, then the ambient map's one.
pub const TEX_DIFFUSE: usize = 0;
pub const TEX_SPECULAR: usize = 1;
pub const TEX_GLOSS: usize = 2;
pub const TEX_COLOUR_MASK: usize = 3;
pub const TEX_NORMAL: usize = 4;
pub const TEX_DETAIL: usize = 5;
pub const TEX_ALPHA_MASK: usize = 6;
pub const TEX_AMBIENT: usize = 7;
pub const TEX_SKIN_MASK: usize = 8;
pub const TEX_DECAL_MASK: usize = 9;
pub const TEX_SLOTS: usize = 10;

const TEX_NAMES: [&str; TEX_SLOTS] = [
    "s_diffuse_map",
    "s_specular_colour_map",
    "s_gloss_map",
    "s_colour_mask_map",
    "s_normal_map",
    "s_detail_map",
    "s_alpha_mask",
    "s_ambient_map",
    "s_skin_mask_map",
    "s_decal_mask",
];

impl MeshKind {
    pub fn is_tree(self) -> bool {
        matches!(self, Self::TreeBranch | Self::TreeLeaf | Self::TreeBillboard)
    }
}

/// The Grass vertex format: position (f16 x 4), uv (f32 x 2), normal, tangent and colour (u8 x 4 each; the colour's alpha is how much the
/// vertex sways and sinks with distance: 0 at the roots).
pub const GRASS_STRIDE: u32 = 28;

/// The Tree vertex format: position, LOD position, normal, tangent, bitangent (f16 x 4 each), uv, LOD weights, an unused pair (f16 x 2
/// each), colour and wind weight (f16 x 4). rigidbranchcommon_v3 / rigidleafcommon_v3 draw weight.x * position + weight.y * LOD position.
pub const TREE_STRIDE: u32 = 60;

/// The Billboard vertex format: the quad's corner (f16 x 4: x across, y up, in metres) and uv (f16 x 2).
pub const BILLBOARD_STRIDE: u32 = 12;

/// The Weighted and Cinematic vertex formats (two and four bones), kept as stored for the weighted shaders.
pub const WEIGHTED_STRIDE: u32 = 28;
pub const CINEMATIC_STRIDE: u32 = 32;

/// The Uk8 vertex format of water meshes: position (f16 x 4) and uv (f16 x 2).
pub const WATER_STRIDE: u32 = 12;

/// The normal, tangent and bitangent (blue first) and the colour of a level water vertex.
const LEVEL_FRAME: [u8; 16] = [127, 255, 127, 255, 127, 127, 255, 255, 255, 127, 127, 255, 255, 255, 255, 255];

/// A campaign tree clump's vertex (`MeshKind::CampaignVegetation`): f16 (position, u), f16 (normal, v).
pub const CAMPAIGN_VEGETATION_STRIDE: u32 = 16;

/// A rope's vertex (`rope.hlsl` vs30_main_rigid, f32; docs/re/cloth.md, "Rope drawing"): POSITION0 its node (model space), NORMAL0 the rope's
/// way there, TEXCOORD0 the uv (x across the rope: 0, 1; y the node's own texture coordinate), TEXCOORD1 (how far to the side, signed: the
/// shader turns it to the camera; 1), TEXCOORD2 (the game's parity values; no technique reads them).
pub const ROPE_STRIDE: u32 = 48;

/// Which of the game's rigid shaders draw a mesh (its material type).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshKind {
    /// DefaultMaterial: rigidstandard.
    #[default]
    Standard,

    /// A skinned mesh (loaded with MODEL_SKINNED_SUFFIX, drawn by renderer/skinned.rs): the Weighted materials, `weighted.hlsl`.
    Weighted,

    /// The same with the WeightedSkin materials: the skin entries, whose pixels the skin lighting draws.
    WeightedSkin,

    /// A static mesh with a decal (Decal, DecalDirtmap: shields), loaded with MODEL_SKINNED_SUFFIX: `rigidwithdecalmesh`, `rigidwithdecaldirtmesh`.
    RigidDecal,

    /// TiledDirtmap: rigidtileddirtmapmesh, rigidstandard plus a tiled dirt map (`s_detail_map` at uv * `g_uv2_tile_interval`) faded by an
    /// alpha mask (`s_alpha_mask` at the second uv).
    TiledDirtmap,

    /// TerrainBlend (a building's ground skirt): rigidterrainblend.
    TerrainBlend,

    /// Water (vertex format Uk8, 12 bytes: f16 position, f16 uv): the water planes of lakes and the water of fountains and pools. Drawn by
    /// the water pass with the sea plane's waterplane shaders (they read only the position: the ripples follow world x / z), not as a mesh.
    Water,

    /// Dirtmap (statues, desert rocks): rigidwithdirtmesh, rigidstandard plus a dirt map (`s_decal_dirt_map`, its xy a normal offset and w
    /// the dirt, at uv * `g_uv2_tile_interval` + the instance's POSITION5.yz) faded by `s_decal_dirt_mask` at the uv: darkens the colour
    /// towards (0.03, 0.025, 0.02), dulls the specular and bends the normal.
    Dirtmap,

    /// StandardAmbient (many buildings): rigidambientmapmesh, rigidstandard with the diffuse multiplied by a baked ambient
    /// occlusion map (`s_ambient_map`) at the second uv.
    AmbientMap,

    /// Tree / TreeLeaf meshes (vertex format Tree, [`TREE_STRIDE`] bytes): rigidbranch_v3 / rigidleaf_v3, with their own vertex shaders.
    TreeBranch,
    TreeLeaf,

    /// Grass (vertex format Grass, [`GRASS_STRIDE`] bytes): rigidgrass, drawn by the grass pass from the scene's grass entities.
    Grass,

    /// CampaignVegetation (a campaign's tree clumps; vertex format Uk12 of version 6, [`CAMPAIGN_VEGETATION_STRIDE`] bytes: f16 (position,
    /// u), f16 (normal, v)): `rigidcampaignvegetation.hlsl`, its instance one float4 (x, y, z, angle) in the world's units (the draw set
    /// writes it into POSITION4: `DrawSet::gather`); the shader scales the vertex by 0.4, turns it by the angle and leans it to the camera.
    CampaignVegetation,

    /// TreeBillboardMaterial (vertex format Billboard, [`BILLBOARD_STRIDE`] bytes): a tree's farthest LOD, a quad turned to the camera
    /// showing one of four views (rigidtreebillboard); its diffuse in the diffuse slot, the normal and displacement map in the normal slot.
    TreeBillboard,

    /// A Rope material's chain of nodes ([`ROPE_STRIDE`] bytes), loaded with MODEL_ROPES_SUFFIX: `rope.hlsl`'s rigid technique.
    Rope,

    /// WeightedCloth (a ship's sails, loaded with MODEL_SKINNED_SUFFIX, drawn by renderer/skinned.rs): `weightedcloth.hlsl`. Its bones are
    /// the cloth simulation's; at rest (an identity palette) the vertices are where the file has them.
    WeightedCloth,
}

/// The shader name of a texture slot (`s_diffuse_map`...); empty for other slots.
pub fn gpu_texture_name(slot: usize) -> &'static str {
    TEX_NAMES.get(slot).copied().unwrap_or_default()
}

/// The slot of a material texture's shader name.
pub fn gpu_texture_slot(name: &str) -> Option<usize> {
    TEX_NAMES.iter().position(|n| *n == name)
}

/// A mesh on the GPU.
#[derive(Clone, Debug, Default)]
pub struct GpuMesh {
    pub vb: Option<ID3D11Buffer>,
    pub ib: Option<ID3D11Buffer>,
    pub index_count: u32,
    pub alpha_mode: i32,

    /// Bytes per vertex: 32 (the default static layout), [`TREE_STRIDE`] for trees.
    pub stride: u32,

    pub kind: MeshKind,

    /// A weighted mesh's material has a dirt map (`weightedwithdirt`) or a decal (`weightedwithdecal`), or both (`weightedwithdecaldirt`).
    pub dirt: bool,
    pub decal: bool,

    /// The material's bone (`i_matrix_index`; -1 for none): what carries a static mesh of a skinned model.
    pub bone: i32,

    /// A decal's rectangle in the mesh's uv (`g_decal_uv_rect_coords`, the material's vector 0).
    pub decal_rect: [f32; 4],

    /// The tiled dirt map's repeats per uv unit (the material's floats 0 and 1, `rigid_config_PS.g_uv2_tile_interval`); TiledDirtmap only.
    pub uv2_tile: [f32; 2],

    /// Whether the material shifts its dirt map by the part's random offset, along u and v (its ints 1 and 2, `random_tile_u` / `_v`).
    pub random_tile: [bool; 2],

    /// A tree mesh's three tint colours (its material's vector params 1, 2 and 3; white when absent): the game's
    /// `vegetation_tint_colours.g_tint_colours`, between which the instance's seed picks (RenderDoc captures, docs/re/vegetation.md).
    pub tint: [f32; 12],

    /// The mesh-local origin: a model mesh's pivot (its material's `v_pivot`: the vertices are stored around it), a terrain patch's corner
    /// (half-float positions stay small).
    pub offset: Float3,
    pub has_offset: bool,
    pub tex: [SharedTexture; TEX_SLOTS],

    /// The material of the shader its `.xml.material` names, for a Three Kingdoms mesh the G-buffer pass draws with it
    /// (`renderer::xml_material`); the other passes, and a renderer whose shader doesn't load, draw it by `kind` and `tex`.
    pub own: Option<Arc<MeshMaterial>>,

    /// The VFS path the diffuse texture was loaded from (empty for none): the grass pass derives the seasonal variants from it.
    pub diffuse_path: String,

    /// The material's normal map's path (the climate variants, `Renderer::climate_variant`).
    pub normal_path: String,

    /// Drawn unlit (`rigid_config_PS.g_unlit` 1): a campaign map's skybox (`campaign_maps/<map>/display/skybox/`; RenderDoc,
    /// camp_attila 2026-11-16: the rigid shaders with g_unlit 1, the only draw with it).
    pub unlit: bool,

    /// Its material has a colour mask (texture slot 3, `s_colour_mask_map`) that loads and isn't an engine stand-in: else a weighted mesh
    /// takes the `_no_faction_colour` G-buffer shaders (`WEIGHTED_MESH_V5::technique_type`: slot 3 empty or `m_textures_default`).
    pub colour_mask: bool,

    /// The tessellation displacement map (RMV2 texture type 6, linear), if the material has one: with tessellation on the G-buffer pass
    /// draws the mesh tessellated (the game's `gbuffer_displacement_sm5`).
    pub displacement: Option<SharedTexture>,

    /// The bounds of the vertices (model space, before `offset`).
    pub bmin: Float3,
    pub bmax: Float3,

    /// Loaded as `<file>#snow` (MODEL_SNOW_SUFFIX): drawn with the snow regions' intensity.
    pub snow: bool,

    /// A WeightedCloth mesh's first bone in its model's palette: its vertices index its own material's cloth bones, and a model's sails share
    /// one palette, theirs one after another in the order of the LOD's meshes.
    pub palette_base: u32,

    /// A flag: a `Cloth` block of a model without sails (a campaign wall's or gatehouse's `flag1_lod01`), drawn as a rigid mesh in its
    /// owner's banner colours (`FactionColours::flags_only`; capture V2: the game's draws of Aberffro's).
    pub flag: bool,

    /// A flag's vertex bytes as uploaded (static layout): a vertex cloth instance (`MeshInstance::cloth`) writes its particles into a copy.
    pub cloth_vertices: Option<Arc<Vec<u8>>>,
}

#[derive(Clone, Debug, Default)]
pub struct GpuLod {
    pub meshes: Vec<GpuMesh>,

    /// Used up to this camera distance.
    pub distance: f32,
}

#[derive(Clone, Debug, Default)]
pub struct GpuModel {
    /// The path it was asked for by, without the suffixes of its variants. A `.wsmodel` keeps its own: several share one rigid model,
    /// each with its materials.
    pub path: String,

    /// LOD 0.
    pub meshes: Vec<GpuMesh>,

    /// LOD 0 is used up to this distance (0: always).
    pub distance: f32,

    /// The coarser LODs 1.. (models always have at least one LOD; terrain patches have several index buffers on one vertex buffer).
    pub lods: Vec<GpuLod>,

    /// Of the LOD 0 meshes, with their offsets.
    pub bmin: Float3,
    pub bmax: Float3,

    /// The projected decals of LOD 0 (ProjectedDecal* meshes): drawn by the decal pass, not as meshes.
    pub decals: Vec<ModelDecal>,

    /// LOD 0's solid meshes (not trees, grass or water) seen from above: the editor drapes its polygons over buildings with it.
    pub top: Option<Arc<ModelTop>>,

    /// The material id (the file's) of LOD 0's first mesh: the engine's type of the model for the quality options' LOD switching
    /// (`draw_set::LodQuality`); 0 for none.
    pub material: u16,
}

/// A projected decal mesh of a model: an 8 corner box (ProjectedDecalV3 boxes are turned about y) and the decal's textures by name.
#[derive(Clone, Debug, Default)]
pub struct ModelDecal {
    /// `<texture>_diffuse.dds`, `_normal.dds` / `_parallax.dds` (the material's name, `rigidmodels/buildings/textures/rubble_1`).
    pub texture: String,

    /// Model space: the unit box (-0.5 .. 0.5) onto the decal's box; its axes are the box's edges (columns), y the projection axis.
    pub matrix: Float4x4,
}

/// The box of a decal mesh from its corners. Building models order them 0..3 the top face (0 -> 3 along x, 0 -> 1 along z) and 4..7 the
/// same corners at the bottom (all 176 decal meshes of rigidmodels/buildings/); other orders (the standalone decal models count the corners
/// in binary) give the corners' axis-aligned bounds.
fn decal_box(corners: &[[f32; 3]]) -> Option<Float4x4> {
    if corners.len() != 8 {
        return None;
    }

    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut axes = [sub(corners[3], corners[0]), sub(corners[0], corners[4]), sub(corners[1], corners[0])];
    let len = axes.map(|v| dot(v, v).sqrt());
    let square = (0..3).all(|i| (i + 1..3).all(|j| dot(axes[i], axes[j]).abs() <= 1e-2 * len[i] * len[j]));
    if !square || axes[1][1] <= 0.0 || len.contains(&0.0) {
        let (lo, hi) = corners.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), c| {
            (std::array::from_fn(|k| lo[k].min(c[k])), std::array::from_fn(|k| hi[k].max(c[k])))
        });
        axes = [[hi[0] - lo[0], 0.0, 0.0], [0.0, hi[1] - lo[1], 0.0], [0.0, 0.0, hi[2] - lo[2]]];
    }

    let mut m = Float4x4::IDENTITY;
    for r in 0..3 {
        let c = corners.iter().map(|v| v[r]).sum::<f32>() / 8.0;
        m.m[r] = [axes[0][r], axes[1][r], axes[2][r], c];
    }

    Some(m)
}

// SAFETY: free-threaded buffers and shared textures, and plain data.
unsafe impl Send for GpuMesh {}
// SAFETY: free-threaded buffers and shared textures, and plain data.
unsafe impl Sync for GpuMesh {}

impl GpuMesh {
    /// Whether its material's own shader is water (`renderer::water_3k`): it casts no shadow, and no other pass draws it.
    pub(crate) fn own_water(&self) -> bool {
        self.own.as_ref().is_some_and(|own| technique(own.shader) == Technique::Water)
    }
}

/// Per-instance vertex data, POSITION1..7 of rigidcommon.hlsl vs30_main.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RigidInstance {
    /// POSITION1..3: the rows of the 3x4 world matrix.
    pub world: [[f32; 4]; 3],

    /// POSITION4 -> PS v6 (.y also -> v9.w).
    pub p4: [f32; 4],

    /// POSITION5 -> PS v7 (.w > 0: snow layer).
    pub p5: [f32; 4],

    /// POSITION6 -> PS v8 (.y: damage brighten, .z: desaturate).
    pub p6: [f32; 4],

    /// POSITION7 -> PS v11 (faction colour override, .w = which colour).
    pub p7: [f32; 4],
}

/// An immutable buffer of some bytes.
fn immutable_buffer(dev: &ID3D11Device, bytes: &[u8], bind: D3D11_BIND_FLAG) -> Option<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    dev.create_buffer(&desc, Some(bytes)).ok()
}

// ------------------------------------------------------------------------------------------------ textures

struct TextureInner {
    dev: SharedDevice,
    read: SharedReader,
    cache: Mutex<HashMap<String, Arc<OnceLock<Option<SharedTexture>>>>>,

    /// What is drawn for textures that weren't there, by the cache's keys: when the file comes, they become it.
    stand_ins: Mutex<HashMap<String, Vec<SharedTexture>>>,

    /// When each was last asked for: one fetched every frame and not kept (a sky's, the ground's) is in use though only the cache holds it.
    touched: Mutex<HashMap<String, std::time::Instant>>,
    errors: Mutex<Vec<String>>,

    /// What went to the log already: each problem is logged once.
    logged: Mutex<HashSet<String>>,
    loaded: AtomicUsize,
    streaming: AtomicBool,
    upgrades: Mutex<Vec<(SharedTexture, Texture)>>,
    upgrade_jobs: Mutex<Vec<Handle>>,
    upgrades_inflight: AtomicUsize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl TextureInner {
    /// Logs (once) something that loads but deserves attention; not an error.
    fn warn(&self, message: String) {
        if lock(&self.logged).insert(message.clone()) {
            log::warn(format!("texture {message}"));
        }
    }

    fn error(&self, level: LogLevel, message: String) {
        if lock(&self.logged).insert(message.clone()) {
            log::add(level, format!("texture {message}"));
        }

        let mut errors = lock(&self.errors);
        if errors.len() < 50 {
            errors.push(message);
        }
    }
}

/// Textures by VFS path.
pub struct TextureCache {
    inner: Arc<TextureInner>,
    white: SharedTexture,
    black: SharedTexture,
    flat_normal: SharedTexture,
    rough: SharedTexture,
}

impl TextureCache {
    /// How many textures the cache holds and their estimated video memory (`texture::texture_bytes`).
    pub fn census(&self) -> (usize, u64) {
        let cache = self.inner.cache.lock().map(|c| c.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let mut n = 0;
        let mut bytes = 0;
        for slot in cache {
            if let Some(Some(t)) = slot.get()
                && let Ok(t) = t.read()
            {
                n += 1;
                bytes += crate::texture::texture_bytes(&t, 1);
            }
        }
        (n, bytes)
    }

    pub fn new(dev: &ID3D11Device, read: SharedReader) -> Self {
        let solid = |rgba| Arc::new(RwLock::new(make_solid_texture(dev, rgba)));
        Self {
            inner: Arc::new(TextureInner {
                dev: SharedDevice(dev.clone()),
                read,
                cache: Mutex::new(HashMap::new()),
                stand_ins: Mutex::new(HashMap::new()),
                touched: Mutex::new(HashMap::new()),
                errors: Mutex::new(vec![]),
                logged: Mutex::new(HashSet::new()),
                loaded: AtomicUsize::new(0),
                streaming: AtomicBool::new(false),
                upgrades: Mutex::new(vec![]),
                upgrade_jobs: Mutex::new(vec![]),
                upgrades_inflight: AtomicUsize::new(0),
            }),
            white: solid(0xFFFF_FFFF),
            black: solid(0),

            // DXT5nm style: x in .a, y in .g, both 0.5 is a normal pointing straight up (z is rebuilt).
            flat_normal: solid(0x7FFF_7F7F),
            rough: solid(0xFF00_FF00),
        }
    }

    /// A texture (thread safe; two threads asking for the same file wait for one load); `None` if missing or unreadable.
    ///
    /// While streaming is on, a large DDS file first loads its small mips only; the full texture follows in the background and replaces
    /// the view at the next [`Self::pump`].
    pub fn get(&self, path: &str, srgb: bool) -> Option<SharedTexture> {
        self.get_or_load(path, srgb, false)
    }

    /// [`Self::get`] for a caller with somewhere else to look: a file that isn't there is not logged (the caller reports it with
    /// [`Self::report_missing`] when nothing it tried was there). Files that are there and don't load still are.
    pub fn get_quiet(&self, path: &str, srgb: bool) -> Option<SharedTexture> {
        self.get_or_load(path, srgb, true)
    }

    /// Logs (once per texture) that a texture something needs is in no pack, and what is drawn instead.
    pub fn report_missing(&self, path: &str, needed_by: &str, instead: &str) {
        let path = wce_vfs::normalize(path);
        if lock(&self.inner.logged).insert(path.clone()) {
            log::warn(format!("texture {path}: in no pack (needed by {needed_by}, drawn with {instead})"));
        }
    }

    /// What to draw for a texture that isn't there: a copy of `fallback` that becomes the texture when its file comes.
    fn stand_in(&self, path: &str, srgb: bool, fallback: &SharedTexture) -> SharedTexture {
        let copy = fallback.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let copy = Arc::new(RwLock::new(copy));
        lock(&self.inner.stand_ins).entry(Self::key(path, srgb)).or_default().push(copy.clone());

        // The file came since it was looked for: nobody will say so again.
        self.get_quiet(path, srgb).unwrap_or(copy)
    }

    fn key(path: &str, srgb: bool) -> String {
        format!("{}|{}", wce_vfs::normalize(path), if srgb { "s" } else { "l" })
    }

    fn get_or_load(&self, path: &str, srgb: bool, quiet: bool) -> Option<SharedTexture> {
        let key = Self::key(path, srgb);
        lock(&self.inner.touched).insert(key.clone(), std::time::Instant::now());
        let slot = lock(&self.inner.cache).entry(key).or_default().clone();
        slot.get_or_init(|| self.load(path, srgb, quiet)).clone()
    }

    fn load(&self, path: &str, srgb: bool, quiet: bool) -> Option<SharedTexture> {
        wce_prof!("texture.load");
        let inner = &self.inner;
        let bytes = match (inner.read)(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                if !quiet {
                    inner.error(LogLevel::Warning, format!("{path}: {error}"));
                }

                return None;
            }
        };

        // Stage one: only the small mips, from the tail of the file. When they don't load, the whole file is tried below.
        let header = &bytes[..bytes.len().min(148)];
        let plan = plan_dds_stream(header, bytes.len(), 256);
        if plan.width > 0 && !(plan.width.is_power_of_two() && plan.height.is_power_of_two()) {
            inner.warn(format!("{path}: {} x {} is not a power of two (slower to sample and to stream)", plan.width, plan.height));
        }

        let first = (inner.streaming.load(Ordering::Relaxed) && plan.ok)
            .then(|| load_dds_tail(inner.dev.device(), header, &bytes[plan.tail_offset..], &plan, srgb))
            .and_then(|tail| {
                tail.map_err(|error| inner.error(LogLevel::Warning, format!("{path}: streamed mips: {error} (loaded whole)"))).ok()
            });
        if let Some(first) = first {
            let first = Arc::new(RwLock::new(first));
            inner.loaded.fetch_add(1, Ordering::Relaxed);
            inner.upgrades_inflight.fetch_add(1, Ordering::AcqRel);
            let (job_inner, target, path) = (inner.clone(), first.clone(), path.to_owned());

            // After every model load that is queued.
            let handle = io_pool().post(
                move || {
                    wce_prof!("texture.upgrade");
                    // Counted down whatever happens: `upgrades_pending` is waited on.
                    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        load_dds(job_inner.dev.device(), &bytes, srgb).map_err(|e| e.to_string())
                    }))
                    .unwrap_or_else(|panic| Err(format!("panicked: {}", panic_text(panic.as_ref()))));
                    match loaded {
                        Ok(full) => lock(&job_inner.upgrades).push((target, full)),
                        Err(error) => job_inner.error(LogLevel::Error, format!("{path}: {error} (stays at its small mips)")),
                    }

                    job_inner.upgrades_inflight.fetch_sub(1, Ordering::AcqRel);
                },
                JobPool::current_priority() + 1.0e6,
            );

            lock(&inner.upgrade_jobs).push(handle);
            return Some(first);
        }

        wce_prof!("texture.create");
        match load_dds(inner.dev.device(), &bytes, srgb) {
            Ok(texture) => {
                inner.loaded.fetch_add(1, Ordering::Relaxed);
                Some(Arc::new(RwLock::new(texture)))
            }

            Err(error) => {
                inner.error(LogLevel::Error, format!("{path}: {error}"));
                None
            }
        }
    }

    /// A texture's file changed or came: what draws with it, or with a stand-in for it, gets the new one in place. True when that can't be
    /// done, or it can't be read any more: the models that need it have to be made again.
    fn file_changed(&self, path: &str) -> bool {
        let mut again = false;
        for srgb in [true, false] {
            let key = Self::key(path, srgb);
            let mut cache = lock(&self.inner.cache);
            let Some(slot) = cache.get(&key) else { continue };
            let file = (self.inner.read)(path).ok().and_then(|bytes| load_dds(self.inner.dev.device(), &bytes, srgb).ok());
            match (slot.get().cloned().flatten(), file) {
                (Some(texture), Some(file)) => *texture.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = file,
                (None, Some(file)) => {
                    let stand_ins = lock(&self.inner.stand_ins).remove(&key).unwrap_or_default();
                    for t in &stand_ins {
                        *t.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = file.clone();
                    }

                    again |= stand_ins.is_empty();
                    match stand_ins.into_iter().next() {
                        Some(t) => _ = cache.insert(key, Arc::new(OnceLock::from(Some(t)))),
                        None => _ = cache.remove(&key),
                    }
                }

                // Still not there.
                (None, None) => {}
                (Some(_), None) => {
                    cache.remove(&key);
                    again = true;
                }
            }
        }

        again
    }

    pub fn set_streaming(&self, on: bool) {
        self.inner.streaming.store(on, Ordering::Relaxed);
    }

    /// Swaps in the full textures that arrived. Call it on the thread that draws, once per frame.
    pub fn pump(&self) {
        let ready = std::mem::take(&mut *lock(&self.inner.upgrades));
        for (target, full) in ready {
            let mut target = target.write().unwrap_or_else(|poisoned| poisoned.into_inner());
            target.srv = full.srv;
            target.width = full.width;
            target.height = full.height;
            target.mips = full.mips;
        }
    }

    /// Drops the textures only the cache holds (no model's material, no terrain, no upgrade in flight) that were not asked for in `idle`:
    /// their GPU memory goes back. One asked for again loads again; ones that failed or are loading stay. Returns how many went.
    pub fn evict_unreferenced(&self, idle: std::time::Duration) -> usize {
        let now = std::time::Instant::now();
        let mut touched = lock(&self.inner.touched);
        let mut cache = lock(&self.inner.cache);
        let before = cache.len();
        cache.retain(|key, slot| {
            let held = Arc::strong_count(slot) > 1 || slot.get().is_none_or(|t| t.as_ref().is_none_or(|t| Arc::strong_count(t) > 1));
            held || touched.get(key).is_some_and(|t| now.duration_since(*t) <= idle)
        });
        touched.retain(|key, _| cache.contains_key(key));
        before - cache.len()
    }

    pub fn upgrades_pending(&self) -> usize {
        self.inner.upgrades_inflight.load(Ordering::Acquire)
    }

    pub fn white(&self) -> SharedTexture {
        self.white.clone()
    }

    pub fn black(&self) -> SharedTexture {
        self.black.clone()
    }

    pub fn flat_normal(&self) -> SharedTexture {
        self.flat_normal.clone()
    }

    /// A Three Kingdoms surface map of a rough surface without metal: metalness, roughness, none, occlusion.
    pub fn rough(&self) -> SharedTexture {
        self.rough.clone()
    }

    /// What a fallback texture is, in words.
    fn solid_name(&self, t: &SharedTexture) -> &'static str {
        if Arc::ptr_eq(t, &self.white) {
            "white"
        } else if Arc::ptr_eq(t, &self.black) {
            "black"
        } else if Arc::ptr_eq(t, &self.flat_normal) {
            "a flat normal"
        } else {
            "a fallback"
        }
    }

    pub fn errors(&self) -> Vec<String> {
        lock(&self.inner.errors).clone()
    }

    pub fn loaded(&self) -> usize {
        self.inner.loaded.load(Ordering::Relaxed)
    }
}

impl Drop for TextureCache {
    fn drop(&mut self) {
        for handle in lock(&self.inner.upgrade_jobs).drain(..) {
            if io_pool().cancel(handle) {
                self.inner.upgrades_inflight.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ models

/// The load state of a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum State {
    #[default]
    Absent,
    Queued,
    Loading,
    Ready,
    Failed,
}

#[derive(Default)]
struct Entry {
    state: State,
    model: Option<Arc<GpuModel>>,
    handle: Handle,

    /// When it was last asked for (`try_get`, `peek`, `model`): one ready but not in a draw list yet is not idle.
    touched: Option<std::time::Instant>,
}

struct ModelInner {
    game: RenderGame,
    dev: SharedDevice,
    read: SharedReader,
    textures: Arc<TextureCache>,
    models: Mutex<HashMap<String, Entry>>,
    done: Condvar,
    pending: AtomicUsize,
    revision: AtomicU64,

    /// Changes whenever loaded models are dropped as their files changed.
    dropped: AtomicU64,
    errors: Mutex<Vec<String>>,

    /// The files whose bytes are these now instead of the reader's ([`ModelCache::replace_file`]), by lower-case path, and how often one came.
    replaced: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    replacements: AtomicU64,

    /// The caches using these models (`ModelCache::new` and every `sharing`); the queued loads are cancelled with the last one. The loads
    /// themselves hold the `Arc` too, so its count does not tell.
    owners: AtomicUsize,

    /// The last collapse meshes split by bone (`bone_split`), oldest first.
    bone_splits: Mutex<std::collections::VecDeque<(String, BoneSplitCell)>>,

    /// The defaults of `renderer::xml_material::MATERIAL_SHADERS` (`shader_defaults`), and the other material shaders logged.
    shader_defaults: [OnceLock<Option<XmlMaterial>>; MATERIAL_SHADERS.len()],
    shaders_logged: Mutex<HashSet<String>>,
}

/// A collapse mesh split by bone, made by the first load that asks (the others wait for it).
type BoneSplitCell = Arc<OnceLock<Result<Arc<BoneSplit>, String>>>;

/// How many split collapse meshes are kept: a collapse's bones load together, and the next step's meanwhile.
const BONE_SPLITS_KEPT: usize = 4;

/// A building collapse's mesh split by bone, decoded once for all its bones' models (`<file>#bone=K`): The Dawnless Days' Deeping Wall
/// has 619 bones in a 5.5 MB mesh, and decoding the whole file for each bone took far longer than the collapse waits for its fragments.
struct BoneSplit {
    /// The rigid model's path when the file was a `.wsmodel` (`read_model`).
    geometry: Option<String>,

    /// The model with no blocks.
    empty: RigidModel,

    /// Per bone (the material's `i_matrix_index`), per LOD, its blocks.
    blocks: HashMap<i32, Vec<Vec<MeshBlock>>>,
}

// SAFETY: the texture cache only holds free-threaded GPU objects behind locks.
unsafe impl Send for TextureCache {}
// SAFETY: the texture cache only holds free-threaded GPU objects behind locks.
unsafe impl Sync for TextureCache {}

/// The rigid models of the packs, and the terrain meshes of the scene.
pub struct ModelCache {
    inner: Arc<ModelInner>,
    terrain: BTreeMap<EntityId, TerrainGpu>,

    /// Which entity's patches are made from a heights buffer, layout, version and skin (`terrain`'s placements of one tile share them):
    /// found at once instead of by a walk over every slot for each entity (quadratic as a map context's tiles come in).
    terrain_by_source: HashMap<(usize, u64, u64, u64), EntityId>,
}

/// The texture a material gives a slot, or a fallback.
/// The path a material texture loads from: where the material says, else under the same name next to the model.
/// Whether a model is a campaign map's skybox (`campaign_maps/<map>/display/skybox/campaign_skybox.rigid_model_v2`, which the game
/// loads by that path, fn 0x10afd250, and draws unlit).
pub fn is_campaign_skybox(path: &str) -> bool {
    let p = path.replace('\\', "/").to_lowercase();
    p.starts_with("campaign_maps/") && p.contains("/display/skybox/")
}

/// The engine's stand-ins for the art tools' placeholder textures (the material resolver fn 0x1186c880, first match wins, `\name` or
/// `/name` anywhere in the path): test_gray -> default_grey, test_black / test_mask / test_gloss -> default_black, test_white ->
/// default_white (with `_srgb` for a colour slot), flatnormal -> default_normal. The placeholders' own files are not what the game draws
/// (flatnormal.dds is an RGB normal, which the shaders' .wy decode turns sideways).
fn engine_default(path: &str, srgb: bool) -> Option<String> {
    let lower = path.to_lowercase();
    let has = |name: &str| lower.contains(&format!("/{name}")) || lower.contains(&format!("\\{name}"));
    let named = |base: &str| if srgb { format!("commontextures/{base}_srgb.dds") } else { format!("commontextures/{base}.dds") };
    if has("test_gray") {
        Some(named("default_grey"))
    } else if has("test_black") || has("test_mask") {
        Some(named("default_black"))
    } else if has("test_white") {
        Some(named("default_white"))
    } else if has("test_gloss") {
        Some(named("default_black"))
    } else if has("flatnormal") {
        Some("commontextures/default_normal.dds".to_owned())
    } else {
        None
    }
}

/// A material texture's path, the engine's stand-in for a placeholder (when it loads) taking its place.
fn material_path(
    textures: &TextureCache,
    material: &rpfm_lib::files::rigidmodel::materials::Material,
    kind: TextureType,
    srgb: bool,
) -> Option<String> {
    // Some files root their paths (`/variantmeshes/...`: the naval weapons'); the game finds them all the same.
    let path = material
        .textures()
        .iter()
        .find(|t| *t.tex_type() == kind)
        .map(|t| t.path().replace('\\', "/").trim_start_matches('/').to_owned())?;
    Some(engine_default(&path, srgb).filter(|d| textures.get_quiet(d, srgb).is_some()).unwrap_or(path))
}

/// Where else a material's texture is looked for, in order: as a `.dds` where it says, then its name next to the model, as it is and
/// as a `.dds`. The campaign's fauna name `.tga` files of an art folder no pack has (`campaign_deer_male`:
/// `variantmeshes/_variantmodels/deer/bodyparts/deer/tex/deer_diffuse.tga`, `deer_gloss_map` without an extension); the game draws
/// them brown: the packs have `deer_diffuse.dds` beside the model.
fn texture_candidates(model: &str, path: &str) -> Vec<String> {
    let dds = |p: &str| {
        let (stem, ext) = p.rsplit_once('.').filter(|(_, e)| !e.contains('/')).unwrap_or((p, ""));
        (!ext.eq_ignore_ascii_case("dds")).then(|| format!("{stem}.dds"))
    };
    let mut out: Vec<String> = dds(path).into_iter().collect();
    // A path the Assembly Kit's exporter left absolute (`e:/.../assembly_kit/working_data/variantmeshes/...`: TDD's Rohan tunics' colour
    // mask, Rohan helmet 3, the orcs' accessories and hair; the materials survey, 2026-12-09): the packs have the file below
    // `working_data`. ASSUMPTION: the game finds it there too (not traced; the modders shipped the file at that path).
    if let Some(at) = path.to_ascii_lowercase().find("/working_data/") {
        let rest = &path[at + "/working_data/".len()..];
        out.push(rest.to_owned());
        out.extend(dds(rest));
    }
    if let Some((dir, _)) = model.rsplit_once('/') {
        let local = format!("{dir}/{}", path.rsplit_once('/').map_or(path, |(_, n)| n));
        let local_dds = dds(&local);
        out.push(local);
        out.extend(local_dds);
    }
    out
}

fn material_texture_path(
    textures: &TextureCache,
    model: &str,
    material: &rpfm_lib::files::rigidmodel::materials::Material,
    kind: TextureType,
) -> Option<String> {
    let (kind, _) = pbr_kind(material, kind, true);
    let path = material_path(textures, material, kind, true)?;
    if textures.get_quiet(&path, true).is_some() {
        return Some(path);
    }

    texture_candidates(model, &path).into_iter().find(|c| textures.get_quiet(c, true).is_some())
}

/// The texture a slot takes from a physically based material (Three Kingdoms' RMV2 7 / 8: `BaseColor`, `MaterialMap`, docs/re/
/// three_kingdoms_renderer.md, "Models") that lacks the older type: the diffuse slot its base colour (sRGB), the specular slot its
/// material map (linear: metalness, roughness...). The older type where the material has it.
fn pbr_kind(material: &rpfm_lib::files::rigidmodel::materials::Material, kind: TextureType, srgb: bool) -> (TextureType, bool) {
    let has = |k: TextureType| material.textures().iter().any(|t| *t.tex_type() == k);
    match kind {
        TextureType::Diffuse if !has(TextureType::Diffuse) && has(TextureType::BaseColor) => (TextureType::BaseColor, true),
        TextureType::Specular if !has(TextureType::Specular) && has(TextureType::MaterialMap) => (TextureType::MaterialMap, false),
        _ => (kind, srgb),
    }
}

/// A material's tint colours: its vector params 1, 2 and 3 (the trees' leaf and branch materials have them), white for a missing one.
fn tree_tint(material: &rpfm_lib::files::rigidmodel::materials::Material) -> [f32; 12] {
    let mut tint = [1.0; 12];
    for (id, v) in material.params_vector4df32() {
        if let Ok(k @ 0..=2) = usize::try_from(id - 1) {
            tint[k * 4..k * 4 + 4].copy_from_slice(&[v.x, v.y, v.z, v.w]);
        }
    }

    tint
}

/// The materials of a `.wsmodel`: (part, LOD, material), with their shader's defaults where it is drawn (`renderer::xml_material`).
type XmlMaterials = Vec<(usize, usize, XmlMaterial)>;

/// A material texture; one that isn't where the material says is looked for under the same name next to the model (the `default` grass
/// models name the rome_atlantic folder's textures, which are only in their own folder).
fn material_texture(
    textures: &TextureCache,
    model: &str,
    material: &rpfm_lib::files::rigidmodel::materials::Material,
    kind: TextureType,
    srgb: bool,
    fallback: SharedTexture,
) -> SharedTexture {
    let (kind, srgb) = pbr_kind(material, kind, srgb);
    let Some(path) = material_path(textures, material, kind, srgb) else { return fallback };
    textures
        .get_quiet(&path, srgb)
        .or_else(|| texture_candidates(model, &path).into_iter().find_map(|c| textures.get_quiet(&c, srgb)))
        .unwrap_or_else(|| {
            textures.report_missing(&path, &format!("{model}, {kind:?}"), textures.solid_name(&fallback));
            textures.stand_in(&path, srgb, &fallback)
        })
}

/// A material of a skinned model's own: its mesh kind, whether it has a dirt map and whether it has a decal; `None` for the others.
fn weighted_material(material: MaterialType) -> Option<(MeshKind, bool, bool)> {
    Some(match material {
        MaterialType::Weighted => (MeshKind::Weighted, false, false),
        MaterialType::WeightedDirtmap => (MeshKind::Weighted, true, false),
        MaterialType::WeightedDecal => (MeshKind::Weighted, false, true),
        MaterialType::WeightedDecalDirtmap => (MeshKind::Weighted, true, true),
        MaterialType::WeightedSkin => (MeshKind::WeightedSkin, false, false),
        MaterialType::WeightedSkinDirtmap => (MeshKind::WeightedSkin, true, false),
        MaterialType::WeightedSkinDecal => (MeshKind::WeightedSkin, false, true),
        MaterialType::WeightedSkinDecalDirtmap => (MeshKind::WeightedSkin, true, true),
        // `weightedcloth` samples a dirt map and mask (`s_decal_dirt_map`, `s_decal_dirt_mask`): the material's, black without.
        MaterialType::WeightedCloth => (MeshKind::WeightedCloth, true, false),
        MaterialType::Decal => (MeshKind::RigidDecal, false, true),
        MaterialType::DecalDirtmap => (MeshKind::RigidDecal, true, true),
        _ => return None,
    })
}

/// Poses an animation's mesh in its first frame (anim_pose.rs): a weighted mesh by its bones' skinning matrices, a rigid one by its bone
/// (the material's matrix index, else the first bone). Without the animation file the mesh stays as stored.
fn pose_first_frame(model: &mut RigidModel, stem: &str, read: &SharedReader) {
    let Ok(anim) = read(&format!("{stem}.anim")) else { return };
    let Some(pose) = crate::anim_pose::first_frame(&anim) else {
        log::warn(format!("{stem}.anim: not an animation this reads (drawn unposed)"));
        return;
    };

    let binds = read(&format!("{stem}.bone_inv_trans_mats")).ok().and_then(|b| crate::anim_pose::inverse_binds(&b));
    let skin = crate::anim_pose::skin_matrices(&pose, binds.as_deref());
    if skin.is_empty() {
        return;
    }

    let dir = |m: &Float4x4, v: [f32; 3]| [0, 1, 2].map(|r| m.m[r][0] * v[0] + m.m[r][1] * v[1] + m.m[r][2] * v[2]);
    for lod in model.lods_mut() {
        for block in lod.mesh_blocks_mut() {
            let format = *block.material().vertex_format();
            let weighted = matches!(format, VertexFormat::Weighted | VertexFormat::Cinematic);
            let bone = usize::try_from(*block.material().i_matrix_index()).ok().filter(|&b| b < skin.len()).unwrap_or(0);
            for v in block.mesh_mut().vertices_mut() {
                let m = if weighted {
                    let (idx, w) = (*v.bone_indices(), <[f32; 4]>::from(v.skinning_weights(format)));
                    let mut m = Float4x4 { m: [[0.0; 4]; 4] };
                    let mut total = 0.0;
                    for k in 0..4 {
                        let Some(b) = skin.get(usize::from(idx[k])).filter(|_| w[k] > 0.0) else { continue };
                        for r in 0..4 {
                            for c in 0..4 {
                                m.m[r][c] += w[k] * b.m[r][c];
                            }
                        }

                        total += w[k];
                    }

                    if total <= 0.0 { skin[0] } else { m }
                } else {
                    skin[bone]
                };

                let p = v.position_mut();
                let q = m.transform_point(Float3::new(p.x, p.y, p.z));
                (p.x, p.y, p.z) = (q.x, q.y, q.z);
                for which in 0..3 {
                    let n = match which {
                        0 => v.normal_mut(),
                        1 => v.tangent_mut(),
                        _ => v.bitangent_mut(),
                    };

                    // rpfm gives the direction bytes in file order, z y x of the position's axes (the game binds them B8G8R8A8).
                    let d = dir(&m, [n.z, n.y, n.x]);
                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
                    (n.z, n.y, n.x) = (d[0] / len, d[1] / len, d[2] / len);
                }
            }
        }
    }
}

/// The cloth meshes' bone counts (their `palette_base` as made) turned into their first bones, one after another.
fn palette_bases(meshes: &mut [GpuMesh]) {
    let mut next = 0;
    for m in meshes.iter_mut().filter(|m| m.kind == MeshKind::WeightedCloth) {
        let count = m.palette_base;
        m.palette_base = next;
        next += count;
    }
}

/// A rope's strip as the game builds it (`FUN_1189a3e0`, docs/re/cloth.md, "Rope drawing"): per node two vertices, the first at u 0 and
/// `+radius`, the second at u 1 and `-radius`, v the node's texture coordinate (its file `uk_1`; `vs`, one per node), the way the mean of the
/// segments' directions on each side. Then the triangles (the game's strip as a list) and the bounds (the nodes, widened by the radius).
/// `None` for fewer than two nodes or a `vs` of another length.
pub(crate) fn rope_geometry(nodes: &[[f32; 3]], vs: &[f32], radius: f32) -> Option<(Vec<u8>, Vec<u16>, [f32; 3], [f32; 3])> {
    if nodes.len() < 2 || nodes.len() * 2 > usize::from(u16::MAX) || vs.len() != nodes.len() {
        return None;
    }

    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];

    // Each segment's direction; (1, 0, 0) for one too short.
    let dirs: Vec<[f32; 3]> = nodes
        .windows(2)
        .map(|w| {
            let d = sub(w[1], w[0]);
            let l2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if l2 <= 0.001 {
                [1.0, 0.0, 0.0]
            } else {
                let l = l2.sqrt();
                [d[0] / l, d[1] / l, d[2] / l]
            }
        })
        .collect();
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let mut vertices = Vec::with_capacity(nodes.len() * 2 * ROPE_STRIDE as usize);
    for (k, p) in nodes.iter().enumerate() {
        // The ends take their segment's way, the others the mean of their two (not normalised).
        let way = match k {
            0 => dirs[0],
            k if k == nodes.len() - 1 => dirs[k - 1],
            k => std::array::from_fn(|a| (dirs[k - 1][a] + dirs[k][a]) * 0.5),
        };

        let parity = if k % 2 == 0 { 1.0 } else { 0.0 };
        for (u, side, t2) in [(0.0f32, radius, [1.0, parity]), (1.0, -radius, [0.0, parity])] {
            for f in [p[0], p[1], p[2], way[0], way[1], way[2], u, vs[k], side, 1.0, t2[0], t2[1]] {
                vertices.extend_from_slice(&f.to_le_bytes());
            }
        }

        for a in 0..3 {
            lo[a] = lo[a].min(p[a] - radius);
            hi[a] = hi[a].max(p[a] + radius);
        }
    }

    let mut indices = Vec::with_capacity((nodes.len() - 1) * 6);
    for k in 0..nodes.len() as u16 - 1 {
        let (a, b, c, d) = (2 * k, 2 * k + 1, 2 * k + 2, 2 * k + 3);
        indices.extend_from_slice(&[a, c, b, b, c, d]);
    }

    Some((vertices, indices, lo, hi))
}

/// The state a mesh's name gives: 2 of `piece01_destruct02_lod01`.
fn mesh_state(name: &str) -> Option<u32> {
    let (_, state) = name.split_once("destruct")?;
    let end = state.find(|c: char| !c.is_ascii_digit()).unwrap_or(state.len());
    state[..end].parse().ok()
}

/// Leaves a model the meshes of its intact state, the lowest: 120 models of Three Kingdoms (118 props) hold the destroyed state's beside
/// them. The materials, which name their meshes by number, follow.
fn keep_intact_state(model: &mut RigidModel, materials: &mut XmlMaterials) {
    let state = |b: &MeshBlock| mesh_state(b.material().name());
    let Some(intact) = model.lods().iter().flat_map(|l| l.mesh_blocks()).filter_map(state).min() else { return };
    for (l, lod) in model.lods_mut().iter_mut().enumerate() {
        let out = |b: &MeshBlock| state(b).is_some_and(|s| s != intact);
        let left_out: Vec<usize> = lod.mesh_blocks().iter().enumerate().filter(|(_, b)| out(b)).map(|(i, _)| i).collect();
        lod.mesh_blocks_mut().retain(|b| !out(b));
        materials.retain(|(part, of, _)| *of != l || !left_out.contains(part));
        for (part, ..) in materials.iter_mut().filter(|(_, of, _)| *of == l) {
            *part -= left_out.iter().filter(|gone| **gone < *part).count();
        }
    }
}

/// LOD 0's solid meshes from above (the material types drawn as static meshes), with their pivots.
fn model_top(model: &RigidModel) -> Option<ModelTop> {
    wce_prof!("model.top");
    let lod = model.lods().first()?;
    let mut tris = vec![];
    for block in lod.mesh_blocks() {
        let (mesh, material) = (block.mesh(), block.material());
        let solid = matches!(
            mesh.material_type(),
            MaterialType::DefaultMaterial
                | MaterialType::TiledDirtmap
                | MaterialType::TerrainBlend
                | MaterialType::Dirtmap
                | MaterialType::StandardAmbient
                | MaterialType::Weighted
        );
        if !solid {
            continue;
        }

        let pivot = Float3::new(material.v_pivot().x, material.v_pivot().y, material.v_pivot().z);
        let at = |i: usize| {
            mesh.vertices().get(i).map(|v| {
                let p = v.position();
                Float3::new(p.x, p.y, p.z) + pivot
            })
        };
        for t in mesh.indices().as_chunks::<3>().0 {
            if let (Some(a), Some(b), Some(c)) = (at(t[0] as usize), at(t[1] as usize), at(t[2] as usize)) {
                tris.push([a, b, c]);
            }
        }
    }

    ModelTop::from_triangles(&tris)
}

impl ModelInner {
    /// Reads a rigid model. A `.wsmodel` (Three Kingdoms) gives the rigid model its `<geometry>` names, with the textures of its
    /// `<materials>` over the model's own, that model's path, and the materials.
    fn read_model(&self, file: &str) -> Result<(Option<String>, RigidModel, XmlMaterials), String> {
        let read = |path: &str| {
            wce_prof!("model.read");
            self.read_file(path)
        };
        let bytes = read(file)?;
        let (geometry, materials, bytes) = if WsModel::is(&bytes) {
            let ws = WsModel::parse(bytes).map_err(|error| format!("{file}: {error}"))?;
            let (geometry, bytes) = wsmodel_mesh(file, ws.geometry, read)?;
            (Some(geometry), ws.materials, bytes)
        } else {
            (None, self.materials_beside(file), bytes)
        };

        let mut model = {
            wce_prof!("model.parse");
            wce_formats::rigid_model::decode(&bytes).map_err(|error| format!("rmv2: {error}"))?
        };

        let mut materials = wsmodel_materials(&materials, self.read.as_ref());
        for (part, lod, material) in &mut materials {
            let block = model.lods_mut().get_mut(*lod).and_then(|l| l.mesh_blocks_mut().get_mut(*part));
            if let Some(block) = block {
                for (kind, path) in material_type_textures(material) {
                    put_texture(block.material_mut().textures_mut(), kind, &path);
                }
            }

            if let Some(defaults) = self.shader_defaults(&material.shader) {
                *material = complete(std::mem::take(material), defaults);
            }
        }

        if self.game == RenderGame::ThreeKingdoms {
            keep_intact_state(&mut model, &mut materials);
        }

        Ok((geometry, model, materials))
    }

    /// The defaults of a material shader that is drawn (`shaders/<name>.xml`), read once; `None` for the others, and for one whose file
    /// can't be read: its models are drawn as their rigid models' materials.
    fn shader_defaults(&self, shader: &str) -> Option<&XmlMaterial> {
        let row = material_shader(shader).filter(|_| self.game == RenderGame::ThreeKingdoms)?;
        self.shader_defaults[row]
            .get_or_init(|| {
                let file = format!("shaders/{shader}.xml");
                (self.read)(&file)
                    .and_then(XmlMaterial::parse_graph)
                    .inspect_err(|error| log::warn(format!("{file}: {error}; its models are drawn without their shader")))
                    .ok()
            })
            .as_ref()
    }

    /// A mesh's material for its own shader, when that shader is drawn: the shader counts then, not the rigid model's material type. A
    /// shader that isn't drawn is logged (once) for a mesh this leaves without its colour. A group of materials (`.xml.matgroup`) names
    /// none itself, and its mesh keeps the rigid model's textures.
    fn own_material(&self, mesh: &GpuMesh, material: &XmlMaterial, model: &str) -> Option<Arc<MeshMaterial>> {
        if !matches!(mesh.kind, MeshKind::Standard | MeshKind::Water) {
            return None;
        }

        if self.shader_defaults(&material.shader).is_some() {
            return MeshMaterial::load(material, model, &self.textures);
        }

        let colour = material_type_textures(material).iter().any(|(kind, _)| *kind == TextureType::BaseColor);
        if !colour && !material.shader.is_empty() && lock(&self.shaders_logged).insert(material.shader.clone()) {
            log::warn(format!("shaders/{}.xml.shader is not drawn: {model} (and others with it) have no colour", material.shader));
        }

        None
    }

    /// The materials of a Three Kingdoms building piece or prop placed by its rigid model: of the `.wsmodel` beside it, as the game takes
    /// them (`3k_global_prop_crane_01`'s own textures name files that are not in the packs). Most of the game's buildings have one (1,298
    /// of 1,693); the others keep the rigid model's own, and so does one whose `.wsmodel` is for another rigid model (the campaign's trees
    /// in their seasons), whose parts they count.
    fn materials_beside(&self, file: &str) -> Vec<WsMaterial> {
        let stem = file.strip_suffix(".rigid_model_v2").filter(|_| file.starts_with("rigidmodels/"));
        let Some(stem) = stem.filter(|_| self.game == RenderGame::ThreeKingdoms) else { return vec![] };
        let beside = format!("{stem}.wsmodel");
        let Ok(bytes) = (self.read)(&beside) else { return vec![] };
        WsModel::parse(bytes).map(|ws| if ws.geometry == file { ws.materials } else { vec![] }).unwrap_or_else(|error| {
            log::warn(format!("{beside}: {error}; the model's own materials are used"));
            vec![]
        })
    }

    /// A collapse mesh split by bone, decoded once: the last `BONE_SPLITS_KEPT` are kept, and loads of the same file wait for one decode.
    fn bone_split(&self, file: &str) -> Result<Arc<BoneSplit>, String> {
        let cell = {
            let mut kept = self.bone_splits.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((_, c)) = kept.iter().find(|(f, _)| f == file) {
                c.clone()
            } else {
                let c = BoneSplitCell::default();
                kept.push_back((file.to_owned(), c.clone()));
                if kept.len() > BONE_SPLITS_KEPT {
                    kept.pop_front();
                }
                c
            }
        };

        cell.get_or_init(|| {
            let (geometry, mut empty, _) = self.read_model(file)?;
            let lods = empty.lods().len();
            let mut blocks = HashMap::<i32, Vec<Vec<MeshBlock>>>::new();
            for (l, lod) in empty.lods_mut().iter_mut().enumerate() {
                for block in std::mem::take(lod.mesh_blocks_mut()) {
                    let per = blocks.entry(*block.material().i_matrix_index()).or_insert_with(|| vec![vec![]; lods]);
                    per[l].push(block);
                }
            }

            Ok(Arc::new(BoneSplit { geometry, empty, blocks }))
        })
        .clone()
    }

    /// Builds a model on any thread; `None` when it has no drawable standard meshes at LOD 0.
    fn build(&self, path: &str) -> Result<Option<GpuModel>, String> {
        wce_prof!("model.build");

        // `<file>#skinned`: the same model, its weighted vertices as stored (MODEL_SKINNED_SUFFIX).
        let (path, skinned) = match path.strip_suffix(MODEL_SKINNED_SUFFIX) {
            Some(p) => (p, true),
            None => (path, false),
        };

        // `<file>#ropes`: its ropes only (MODEL_ROPES_SUFFIX).
        let (path, ropes) = match path.strip_suffix(MODEL_ROPES_SUFFIX) {
            Some(p) => (p, true),
            None => (path, false),
        };

        // `<file>#snow`: the same model, marked (MODEL_SNOW_SUFFIX).
        let (path, snow) = match path.strip_suffix(MODEL_SNOW_SUFFIX) {
            Some(p) => (p, true),
            None => (path, false),
        };

        // `<file>#bone=K`: the blocks of one bone of an animation's mesh, unposed (a building's collapse, MODEL_BONE_SUFFIX).
        let (file, bone) = match path.split_once(MODEL_BONE_SUFFIX) {
            Some((file, k)) => (file, Some(k.parse::<i32>().map_err(|_| format!("bad bone '{k}'"))?)),
            None => (path, None),
        };

        // One bone's blocks are drawn as stored, in the bone's frame (its collapse's mesh decoded once for all its bones), by their rigid
        // model's materials.
        let (geometry_path, mut model, materials) = if let Some(bone) = bone {
            let split = self.bone_split(file)?;
            let mut model = split.empty.clone();
            if let Some(per) = split.blocks.get(&bone) {
                for (lod, blocks) in model.lods_mut().iter_mut().zip(per) {
                    lod.mesh_blocks_mut().extend(blocks.iter().cloned());
                }
            }
            (split.geometry.clone(), model, vec![])
        } else {
            self.read_model(file)?
        };
        // Its textures beside it and an `_anim` stem go by the rigid model's path; the model itself by the one asked for.
        let asked = path;
        let path: &str = geometry_path.as_deref().unwrap_or(path);

        // A mesh that only exists as an animation (anim_pose.rs) is drawn in its first frame.
        if bone.is_none()
            && let Some(stem) = path.strip_suffix(".rigid_model_v2").filter(|s| s.ends_with("_anim") && !skinned)
        {
            pose_first_frame(&mut model, stem, &self.read);
        }

        // Versions 1 and 3 hold nothing the game draws (the Greek agora's untextured StandardV4 / BurningFrameV3 / RainV3 blocks): nothing, quietly.
        if wce_formats::rigid_model::placeholder_version(*model.version()) {
            return Ok(None);
        }

        if !wce_formats::rigid_model::drawn_version(*model.version()) {
            return Err(format!("rmv2: version {} (expected 5 to 8)", model.version()));
        }

        // A model without LODs is a blank placeholder (a 140-byte header: Attila's `ap_ruin_blank_part`, Rome's `roman_wall_12` and other
        // wall pieces its settlements name): nothing to draw, as in the game; not an error.
        if model.lods().is_empty() {
            return Ok(None);
        }

        // A model with sails (`WeightedCloth`) has its `Cloth` blocks for the simulation (`cloth_sim`); without, they are flags.
        let flags = !model.lods().iter().any(|l| l.mesh_blocks().iter().any(|b| *b.mesh().material_type() == MaterialType::WeightedCloth));
        let make_mesh = |block: &rpfm_lib::files::rigidmodel::MeshBlock| self.mesh_of(path, block, ropes, skinned, snow, flags);

        let mut gm = GpuModel {
            path: asked.to_owned(),
            bmin: Float3::new(1e30, 1e30, 1e30),
            bmax: Float3::new(-1e30, -1e30, -1e30),
            material: model.lods().first().and_then(|l| l.mesh_blocks().first()).map_or(0, |b| *b.mesh().material_type() as u16),
            ..Default::default()
        };

        // LOD 0's projected decals.
        if let Some(lod) = model.lods().first() {
            for block in lod.mesh_blocks() {
                let decal = matches!(
                    block.mesh().material_type(),
                    MaterialType::ProjectedDecal
                        | MaterialType::ProjectedDecalV2
                        | MaterialType::ProjectedDecalV3
                        | MaterialType::ProjectedDecalV4
                );
                // Three Kingdoms' decal models (`rigidmodels/decals/...`): one block of no vertices over the unit box (its bounds -0.5 ..
                // 0.5), named as the model, its textures beside it: the decal's box is the model's own space.
                let box_decal = self.game == RenderGame::ThreeKingdoms && path.to_lowercase().contains("/decals/");
                if !decal && box_decal && block.mesh().vertices().is_empty() {
                    gm.decals.push(ModelDecal { texture: block.material().name().to_owned(), matrix: Float4x4::IDENTITY });
                    continue;
                }

                if !decal {
                    continue;
                }

                let corners: Vec<[f32; 3]> = block
                    .mesh()
                    .vertices()
                    .iter()
                    .map(|v| {
                        let p = v.position();
                        [p.x, p.y, p.z]
                    })
                    .collect();
                if let Some(matrix) = decal_box(&corners) {
                    gm.decals.push(ModelDecal { texture: block.material().name().to_owned(), matrix });
                }
            }
        }

        for (l, lod) in model.lods().iter().enumerate() {
            let with_own = |part: usize, mut mesh: GpuMesh| {
                let material = materials.iter().find(|(p, of, _)| (*p, *of) == (part, l));
                mesh.own = material.and_then(|(.., material)| self.own_material(&mesh, material, asked));
                if mesh.own.is_some() {
                    mesh.kind = MeshKind::Standard;
                }

                mesh
            };
            let mut meshes = lod
                .mesh_blocks()
                .iter()
                .enumerate()
                .filter_map(|(part, block)| make_mesh(block).map(|mesh| with_own(part, mesh)))
                .collect::<Vec<_>>();
            palette_bases(&mut meshes);
            if meshes.is_empty() {
                // A model of decals only (its boxes give the bounds).
                if l == 0 && !gm.decals.is_empty() {
                    for d in &gm.decals {
                        let r = (0..3).map(|c| (0..3).map(|k| d.matrix.m[k][c] * d.matrix.m[k][c]).sum::<f32>().sqrt()).sum::<f32>() * 0.5;
                        let c = Float3::new(d.matrix.m[0][3], d.matrix.m[1][3], d.matrix.m[2][3]);
                        gm.bmin = Float3::new(gm.bmin.x.min(c.x - r), gm.bmin.y.min(c.y - r), gm.bmin.z.min(c.z - r));
                        gm.bmax = Float3::new(gm.bmax.x.max(c.x + r), gm.bmax.y.max(c.y + r), gm.bmax.z.max(c.z + r));
                    }

                    continue;
                }

                if l == 0 {
                    return Ok(None);
                }

                continue;
            }

            if l == 0 {
                for g in &meshes {
                    let (lo, hi) = (g.bmin + g.offset, g.bmax + g.offset);
                    gm.bmin = Float3::new(gm.bmin.x.min(lo.x), gm.bmin.y.min(lo.y), gm.bmin.z.min(lo.z));
                    gm.bmax = Float3::new(gm.bmax.x.max(hi.x), gm.bmax.y.max(hi.y), gm.bmax.z.max(hi.z));
                }

                gm.meshes = meshes;
                gm.distance = *lod.visibility_distance();
            } else {
                gm.lods.push(GpuLod { meshes, distance: *lod.visibility_distance() });
            }
        }

        if !gm.meshes.is_empty() {
            gm.top = model_top(&model).map(Arc::new);
        }

        Ok(Some(gm))
    }

    /// A mesh block of the model at `path` on the GPU: its vertices and indices, bounds, material and textures. `ropes`: the ropes
    /// only; `skinned`: the weighted vertices as stored; `snow`: marked for the snow. `None` for a block not drawn that way.
    fn mesh_of(
        &self,
        path: &str,
        block: &rpfm_lib::files::rigidmodel::MeshBlock,
        ropes: bool,
        skinned: bool,
        snow: bool,
        flags: bool,
    ) -> Option<GpuMesh> {
        let textures = &self.textures;
        let (mesh, material) = (block.mesh(), block.material());
        if ropes || *mesh.material_type() == MaterialType::Rope {
            return if ropes && *mesh.material_type() == MaterialType::Rope { self.rope_mesh(path, material) } else { None };
        }

        let weighted = weighted_material(*mesh.material_type());
        let (dirt, decal) = weighted.map_or((false, false), |(_, dirt, decal)| (dirt, decal));
        let (kind, format) = match (mesh.material_type(), material.vertex_format()) {
            (_, f @ (VertexFormat::Weighted | VertexFormat::Cinematic | VertexFormat::Static)) if skinned && weighted.is_some() => {
                (weighted?.0, *f)
            }
            // A default material on skinned vertices (`rohan_chainmail_skirt_long_over_scale`, 22 meshes in TDD; the materials survey,
            // 2026-12-09): the weighted shaders, which read the same textures. ASSUMPTION: the game's choice for it isn't traced.
            (MaterialType::DefaultMaterial, f @ (VertexFormat::Weighted | VertexFormat::Cinematic)) if skinned => (MeshKind::Weighted, *f),
            (MaterialType::DefaultMaterial | MaterialType::Dirtmap, VertexFormat::Static) if skinned => {
                (if *mesh.material_type() == MaterialType::Dirtmap { MeshKind::Dirtmap } else { MeshKind::Standard }, VertexFormat::Static)
            }
            _ if skinned => return None,
            (MaterialType::DefaultMaterial, VertexFormat::Static) => (MeshKind::Standard, VertexFormat::Static),
            (MaterialType::Cloth, VertexFormat::Static) if flags => (MeshKind::Standard, VertexFormat::Static),
            (MaterialType::TiledDirtmap, VertexFormat::Static) => (MeshKind::TiledDirtmap, VertexFormat::Static),
            // Three Kingdoms has no shader for the type: these rocks, cliffs and canals name their own (`own_material`), or are drawn as
            // the other meshes are.
            (MaterialType::TerrainBlend, VertexFormat::Static) if self.game == RenderGame::ThreeKingdoms => {
                (MeshKind::Standard, VertexFormat::Static)
            }
            (MaterialType::TerrainBlend, VertexFormat::Static) => (MeshKind::TerrainBlend, VertexFormat::Static),
            (MaterialType::Dirtmap, VertexFormat::Static) => (MeshKind::Dirtmap, VertexFormat::Static),
            (MaterialType::StandardAmbient, VertexFormat::Static) => (MeshKind::AmbientMap, VertexFormat::Static),

            // Posed on the CPU (pose_first_frame): drawn as a static mesh.
            (MaterialType::Weighted, VertexFormat::Weighted) => (MeshKind::Standard, VertexFormat::Static),
            (MaterialType::Tree, VertexFormat::Tree) => (MeshKind::TreeBranch, VertexFormat::Tree),
            (MaterialType::TreeLeaf, VertexFormat::Tree) => (MeshKind::TreeLeaf, VertexFormat::Tree),
            (MaterialType::TreeBillboardMaterial, VertexFormat::Billboard) => (MeshKind::TreeBillboard, VertexFormat::Billboard),
            (MaterialType::Grass, VertexFormat::Grass) => (MeshKind::Grass, VertexFormat::Grass),
            // Three Kingdoms' city canals: with the frame their shader reads, which the file leaves out.
            (MaterialType::Water, VertexFormat::Uk8) if self.game == RenderGame::ThreeKingdoms => (MeshKind::Water, VertexFormat::Static),
            (MaterialType::Water, VertexFormat::Uk8) => (MeshKind::Water, VertexFormat::Uk8),
            // A Three Kingdoms campaign's river (`terrain/campaigns/<map>/models/river_<n>`: f32 x 4 position, two UVs, a frame): drawn as
            // water, its position and first UV in the water's layout.
            (_, VertexFormat::River) => (MeshKind::Water, VertexFormat::Uk8),
            // A campaign's tree clumps: their own vertices and shaders (`rigidcampaignvegetation.hlsl`).
            (MaterialType::CampaignVegetation, VertexFormat::Uk12) => (MeshKind::CampaignVegetation, VertexFormat::Uk12),
            _ => return None,
        };

        if mesh.vertices().is_empty() || mesh.indices().is_empty() {
            return None;
        }

        // A 3K river's pivot is its place in the world, where its prop stands (`prop_models`: none here, or its bounds lay twice as far).
        let pivot = if *material.vertex_format() == VertexFormat::River {
            Float3::default()
        } else {
            Float3::new(material.v_pivot().x, material.v_pivot().y, material.v_pivot().z)
        };

        // The static material types share the default layout; trees have theirs. Written back as rpfm_lib reads them: the file's bytes.
        let stride = match format {
            VertexFormat::Tree => TREE_STRIDE,
            VertexFormat::Billboard => BILLBOARD_STRIDE,
            VertexFormat::Grass => GRASS_STRIDE,
            VertexFormat::Uk8 => WATER_STRIDE,
            VertexFormat::Uk12 => CAMPAIGN_VEGETATION_STRIDE,
            VertexFormat::Weighted | VertexFormat::Cinematic => skinned_stride(self.game, format),
            _ => 32,
        };
        let write_version = if self.game == RenderGame::ThreeKingdoms && matches!(format, VertexFormat::Weighted | VertexFormat::Cinematic)
        {
            8
        } else {
            6
        };

        // A campaign tree clump's vertex (version 6 `Uk12`: f16 (position, u), (normal, v)) is written back as the file has it, the
        // layout its vertex shader reads (RenderDoc, capture A: POSITION0 and NORMAL f16 x 4, 16 bytes).
        let mut vertices = Vec::with_capacity(mesh.vertices().len() * stride as usize);
        for vertex in mesh.vertices() {
            let mtype = if format == VertexFormat::Static { MaterialType::DefaultMaterial } else { *mesh.material_type() };
            vertex.write(&mut vertices, write_version, format, mtype).ok()?;
            if *material.vertex_format() == VertexFormat::Uk8 && format == VertexFormat::Static {
                let frame = vertices.len() - LEVEL_FRAME.len();
                vertices[frame..].copy_from_slice(&LEVEL_FRAME);
            }
        }

        if vertices.len() != mesh.vertices().len() * stride as usize {
            return None;
        }

        let indices = mesh.indices().iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>();
        let vb = immutable_buffer(self.dev.device(), &vertices, D3D11_BIND_VERTEX_BUFFER)?;
        let ib = immutable_buffer(self.dev.device(), &indices, D3D11_BIND_INDEX_BUFFER)?;

        // The bounds come from the vertices: the file's are not trusted (a culling sphere that is too small drops visible geometry).
        // A tree vertex is drawn somewhere between its two positions (f16 at bytes 0 and 8): both count.
        let (mut lo, mut hi) = ([1e30f32; 3], [-1e30f32; 3]);
        let half = |v: &[u8], at: usize| half_to_float(u16::from_le_bytes([v[at], v[at + 1]]));
        let mut grow = |p: [f32; 3]| {
            for (a, v) in p.into_iter().enumerate() {
                lo[a] = lo[a].min(v);
                hi[a] = hi[a].max(v);
            }
        };

        if format == VertexFormat::Tree {
            for v in vertices.chunks_exact(stride as usize) {
                grow([half(v, 0), half(v, 2), half(v, 4)]);
                grow([half(v, 8), half(v, 10), half(v, 12)]);
            }
        } else if format == VertexFormat::Billboard {
            // The quad turns around the vertical axis: as far in z as in x.
            for v in vertices.chunks_exact(stride as usize) {
                let (x, y) = (half(v, 0), half(v, 2));
                grow([x, y, x]);
                grow([-x, y, -x]);
            }
        } else {
            for vertex in mesh.vertices() {
                let p = vertex.position();
                grow([p.x, p.y, p.z]);
            }
        }

        // A billboard's normal and displacement map is named after its diffuse; Three Kingdoms' materials name theirs.
        let normal = if kind == MeshKind::TreeBillboard && self.game != RenderGame::ThreeKingdoms {
            material
                .textures()
                .iter()
                .find(|t| *t.tex_type() == TextureType::Diffuse)
                .and_then(|t| {
                    t.path().strip_suffix("_billboard_diffuse.dds").map(|base| format!("{base}_billboard_normal_and_displacement.dds"))
                })
                .and_then(|normal| {
                    textures.get_quiet(&normal, false).or_else(|| {
                        textures.report_missing(&normal, &format!("{path}, billboard normal"), "a flat normal");
                        None
                    })
                })
                .unwrap_or_else(|| textures.flat_normal())
        } else {
            material_texture(textures, path, material, TextureType::Normal, false, textures.flat_normal())
        };

        Some(GpuMesh {
            vb: Some(vb),
            ib: Some(ib),
            index_count: mesh.indices().len() as u32,
            alpha_mode: material.params_i32().iter().find(|(id, _)| *id == 0).map_or(0, |(_, v)| *v),
            stride,
            kind,
            dirt,
            decal,
            bone: *material.i_matrix_index(),
            decal_rect: material
                .params_vector4df32()
                .iter()
                .find(|(id, _)| *id == 0)
                .map_or([0.0, 0.0, 1.0, 1.0], |(_, v)| [v.x, v.y, v.z, v.w]),
            uv2_tile: if dirt || matches!(kind, MeshKind::TiledDirtmap | MeshKind::Dirtmap) {
                [0, 1].map(|id| material.params_f32().iter().find(|(i, _)| *i == id).map_or(1.0, |(_, v)| *v))
            } else {
                [0.0; 2]
            },
            random_tile: [1, 2]
                .map(|id| (dirt || kind == MeshKind::Dirtmap) && material.params_i32().iter().any(|(i, v)| *i == id && *v != 0)),
            tint: tree_tint(material),
            offset: pivot,
            has_offset: pivot != Float3::default(),
            own: None,
            tex: [
                material_texture(textures, path, material, TextureType::Diffuse, true, textures.white()),
                material_texture(textures, path, material, TextureType::Specular, true, textures.black()),
                // sRGB, as the game samples it: its G-buffer holds the gloss map's x (channel 1 .w) and y (channel 2 .w) linearised
                // (RenderDoc captures of Rome against the editor's, docs/re/renderer.md); read linear they were 5 to 10 x too high.
                material_texture(textures, path, material, TextureType::GlossMap, true, textures.black()),
                material_texture(textures, path, material, TextureType::Mask, false, textures.black()),
                normal,
                // TEX_DETAIL / TEX_ALPHA_MASK: the tiled dirt map and its mask, or a Dirtmap mesh's dirt map (linear: a normal offset and
                // the dirt amount) and dirt mask.
                if kind == MeshKind::Dirtmap || dirt {
                    material_texture(textures, path, material, TextureType::DecalDirtmap, false, textures.black())
                } else {
                    material_texture(textures, path, material, TextureType::TilingDirtUV2, true, textures.white())
                },
                if kind == MeshKind::Dirtmap || dirt {
                    material_texture(textures, path, material, TextureType::DecalDirtmask, false, textures.black())
                } else {
                    material_texture(textures, path, material, TextureType::DirtAlphaMask, false, textures.white())
                },
                material_texture(textures, path, material, TextureType::AmbientOcclusion, false, textures.white()),
                if kind == MeshKind::WeightedSkin {
                    material_texture(textures, path, material, TextureType::SkinMask, false, textures.black())
                } else {
                    textures.black()
                },
                if decal {
                    material_texture(textures, path, material, TextureType::DecalMask, false, textures.black())
                } else {
                    textures.black()
                },
            ],
            diffuse_path: material_texture_path(textures, path, material, TextureType::Diffuse).unwrap_or_default(),
            normal_path: material
                .textures()
                .iter()
                .find(|t| *t.tex_type() == TextureType::Normal)
                .map(|t| t.path().replace('\\', "/"))
                .unwrap_or_default(),
            unlit: is_campaign_skybox(path),
            colour_mask: material_texture_path(textures, path, material, TextureType::Mask)
                .is_some_and(|p| !p.starts_with("commontextures/default_")),
            displacement: material
                .textures()
                .iter()
                .any(|t| *t.tex_type() == TextureType::Displacement)
                .then(|| material_texture(textures, path, material, TextureType::Displacement, false, textures.black())),
            bmin: Float3::new(lo[0], lo[1], lo[2]),
            bmax: Float3::new(hi[0], hi[1], hi[2]),
            snow,

            // Its bone count for now: [`palette_bases`] makes it the first bone.
            palette_base: if kind == MeshKind::WeightedCloth { material.cloth_bones().len() as u32 } else { 0 },
            flag: *mesh.material_type() == MaterialType::Cloth,
            cloth_vertices: (*mesh.material_type() == MaterialType::Cloth && format == VertexFormat::Static).then(|| Arc::new(vertices)),
        })
    }

    /// A Rope material's strip: two vertices per node, across the rope; the material's `uk_1` (about 0.03) its half width, the nodes' `uk_1`
    /// their texture coordinate along it (docs/re/cloth.md, "Rope drawing").
    fn rope_mesh(&self, path: &str, material: &rpfm_lib::files::rigidmodel::materials::Material) -> Option<GpuMesh> {
        let rope = material.rope();
        let nodes: Vec<[f32; 3]> = rope
            .nodes()
            .iter()
            .map(|n| {
                let p = n.position();
                [p.x, p.y, p.z]
            })
            .collect();
        let vs: Vec<f32> = rope.nodes().iter().map(|n| *n.texture_v()).collect();
        let (vertices, indices, lo, hi) = rope_geometry(&nodes, &vs, *rope.radius())?;
        let vb = immutable_buffer(self.dev.device(), &vertices, D3D11_BIND_VERTEX_BUFFER)?;
        let ib = immutable_buffer(
            self.dev.device(),
            &indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>(),
            D3D11_BIND_INDEX_BUFFER,
        )?;
        let textures = &self.textures;
        let pivot = Float3::new(material.v_pivot().x, material.v_pivot().y, material.v_pivot().z);
        Some(GpuMesh {
            vb: Some(vb),
            ib: Some(ib),
            index_count: indices.len() as u32,
            alpha_mode: 1,
            stride: ROPE_STRIDE,
            kind: MeshKind::Rope,
            dirt: false,
            decal: false,
            bone: -1,
            decal_rect: [0.0, 0.0, 1.0, 1.0],
            uv2_tile: [0.0; 2],
            random_tile: [false; 2],
            tint: [1.0; 12],
            offset: pivot,
            has_offset: pivot != Float3::default(),
            own: None,
            tex: [
                material_texture(textures, path, material, TextureType::Diffuse, true, textures.white()),
                textures.black(),
                textures.black(),
                textures.black(),
                material_texture(textures, path, material, TextureType::Normal, false, textures.flat_normal()),
                textures.white(),
                textures.white(),
                textures.white(),
                textures.black(),
                textures.black(),
            ],
            diffuse_path: material_texture_path(textures, path, material, TextureType::Diffuse).unwrap_or_default(),
            normal_path: String::new(),
            unlit: false,
            colour_mask: false,
            displacement: None,
            bmin: Float3::new(lo[0], lo[1], lo[2]),
            bmax: Float3::new(hi[0], hi[1], hi[2]),
            snow: false,
            palette_base: 0,
            flag: false,
            cloth_vertices: None,
        })
    }

    fn read_file(&self, file: &str) -> Result<Vec<u8>, String> {
        let replaced = lock(&self.replaced).get(&file_key(file)).cloned();
        replaced.map_or_else(|| (self.read)(file), |bytes| Ok(bytes.to_vec()))
    }

    fn finish(&self, path: &str, model: Option<GpuModel>) {
        let mut models = lock(&self.models);
        let entry = models.entry(path.to_owned()).or_default();
        entry.state = if model.is_some() { State::Ready } else { State::Failed };
        entry.model = model.map(Arc::new);
        self.pending.fetch_sub(1, Ordering::AcqRel);
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.done.notify_all();
    }

    /// Builds the model and settles its entry, whatever happens: a panic in a decoder (a broken or modded file) fails the model instead of
    /// leaving it Loading, which `model` and `wait_all` would wait on for ever.
    fn build_and_finish(&self, path: &str) {
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.build(path)))
            .unwrap_or_else(|panic| Err(format!("panicked: {}", panic_text(panic.as_ref()))));
        let model = match built {
            Ok(model) => model,
            Err(error) => {
                log::error(format!("model {path}: {error}"));
                lock(&self.errors).push(format!("{path}: {error}"));
                None
            }
        };

        self.finish(path, model);
    }

    /// The load job.
    fn run(&self, path: &str) {
        {
            let mut models = lock(&self.models);
            let Some(entry) = models.get_mut(path) else { return };

            // A blocking model() call took it.
            if entry.state != State::Queued {
                return;
            }

            entry.state = State::Loading;
        }

        self.build_and_finish(path);
    }
}

/// A model path as files are told apart: lower case, forward slashes, without what follows a `#` (`MODEL_SKINNED_SUFFIX` and the like).
pub(crate) fn file_key(path: &str) -> String {
    path.split('#').next().unwrap_or(path).replace('\\', "/").to_lowercase()
}

impl ModelCache {
    /// A cache for another renderer that shares this one's models (and their textures): only the scene's terrain GPU data is its own.
    pub fn sharing(&self) -> Self {
        self.inner.owners.fetch_add(1, Ordering::AcqRel);
        Self { inner: self.inner.clone(), terrain: BTreeMap::new(), terrain_by_source: HashMap::new() }
    }

    pub fn new(dev: &ID3D11Device, read: SharedReader, textures: Arc<TextureCache>, game: RenderGame) -> Self {
        Self {
            inner: Arc::new(ModelInner {
                game,
                dev: SharedDevice(dev.clone()),
                read,
                textures,
                models: Mutex::new(HashMap::new()),
                done: Condvar::new(),
                pending: AtomicUsize::new(0),
                revision: AtomicU64::new(1),
                dropped: AtomicU64::new(0),
                errors: Mutex::new(vec![]),
                replaced: Mutex::new(HashMap::new()),
                replacements: AtomicU64::new(0),
                owners: AtomicUsize::new(1),
                shader_defaults: Default::default(),
                shaders_logged: Mutex::new(HashSet::new()),
                bone_splits: Mutex::new(std::collections::VecDeque::new()),
            }),
            terrain: BTreeMap::new(),
            terrain_by_source: HashMap::new(),
        }
    }

    pub fn textures(&self) -> &Arc<TextureCache> {
        &self.inner.textures
    }

    /// The `.xml.material` of a surface that is no model's (`Water::material`), for its own shader; `None`, logged, when the file can't
    /// be read or its shader isn't drawn.
    pub(crate) fn surface_material(&self, path: &str) -> Option<Arc<MeshMaterial>> {
        let read = |path: &str| {
            let material = XmlMaterial::parse(self.inner.read_file(path)?)?;
            let defaults = self.inner.shader_defaults(&material.shader);
            let defaults = defaults.ok_or_else(|| format!("its shader {:?} is not drawn", material.shader))?;
            Ok(MeshMaterial::load(&complete(material, defaults), path, &self.inner.textures))
        };
        read(path).unwrap_or_else(|error: String| {
            log::warn(format!("{path}: {error}; what it is on is left out"));
            None
        })
    }

    /// Blocking: the model (loading it now, or waiting for the load in flight); `None` when the file has no drawable standard meshes
    /// or can't be read.
    pub fn model(&self, path: &str) -> Option<Arc<GpuModel>> {
        let inner = &self.inner;
        let mut models = lock(&inner.models);
        loop {
            let entry = models.entry(path.to_owned()).or_default();
            entry.touched = Some(std::time::Instant::now());
            match entry.state {
                State::Ready => return entry.model.clone(),
                State::Failed => return None,
                State::Loading => {
                    models = inner.done.wait(models).unwrap_or_else(|poisoned| poisoned.into_inner());
                }

                State::Absent | State::Queued => {
                    if entry.state == State::Queued {
                        io_pool().cancel(entry.handle);
                    } else {
                        inner.pending.fetch_add(1, Ordering::AcqRel);
                    }

                    entry.state = State::Loading;
                    drop(models);
                    inner.build_and_finish(path);
                    models = lock(&inner.models);
                }
            }
        }
    }

    /// Not blocking: the model when it is ready; otherwise queues the load (smaller priorities load first) and gives nothing.
    pub fn try_get(&self, path: &str, priority: f32) -> Option<Arc<GpuModel>> {
        let mut models = lock(&self.inner.models);
        let entry = models.entry(path.to_owned()).or_default();
        entry.touched = Some(std::time::Instant::now());
        match entry.state {
            State::Ready => entry.model.clone(),
            State::Absent => {
                entry.state = State::Queued;
                self.inner.pending.fetch_add(1, Ordering::AcqRel);
                let (inner, job_path) = (self.inner.clone(), path.to_owned());
                entry.handle = io_pool().post(move || inner.run(&job_path), priority);
                None
            }

            State::Queued => {
                io_pool().set_priority(entry.handle, priority);
                None
            }

            State::Loading | State::Failed => None,
        }
    }

    pub fn state(&self, path: &str) -> State {
        lock(&self.inner.models).get(path).map_or(State::Absent, |entry| entry.state)
    }

    /// The model if it is ready, without queueing anything, and its state (Absent counts as still to come).
    pub fn peek(&self, path: &str) -> (Option<Arc<GpuModel>>, State) {
        lock(&self.inner.models).get_mut(path).map_or((None, State::Absent), |entry| {
            entry.touched = Some(std::time::Instant::now());
            (entry.model.clone().filter(|_| entry.state == State::Ready), entry.state)
        })
    }

    /// Drops the ready models nothing else holds (no draw list, no preview) that were not asked for in `idle`: their GPU memory (and their
    /// textures', with `TextureCache::evict_unreferenced`) goes back. One asked for again loads again. Failed and loading ones stay.
    /// Returns how many went.
    pub fn evict_idle(&self, idle: std::time::Duration) -> usize {
        let now = std::time::Instant::now();
        let mut models = lock(&self.inner.models);
        let before = models.len();
        models.retain(|_, e| {
            let unused = e.model.as_ref().is_some_and(|m| Arc::strong_count(m) == 1);
            !(e.state == State::Ready && unused && e.touched.is_none_or(|t| now.duration_since(t) > idle))
        });
        before - models.len()
    }

    /// Files changed (normalized paths): their models are loaded again when next asked for, and their textures are drawn as they are now.
    pub fn files_changed(&self, paths: &[String]) {
        let mut all = false;
        for path in paths.iter().filter(|p| p.ends_with(".dds")) {
            all |= self.inner.textures.file_changed(path);
        }

        let mut models = lock(&self.inner.models);
        let before = models.len();
        // One being loaded now is left: it is counted and waited for.
        models.retain(|path, entry| {
            let changed = all || paths.contains(&wce_vfs::normalize(path));
            !changed || !matches!(entry.state, State::Ready | State::Failed)
        });
        if models.len() != before {
            self.inner.dropped.fetch_add(1, Ordering::AcqRel);
            self.inner.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Changes whenever [`Self::files_changed`] dropped a model: what was built with the models has to ask for them again.
    pub fn dropped(&self) -> u64 {
        self.inner.dropped.load(Ordering::Acquire)
    }

    /// Re-ranks a queued load.
    pub fn set_priority(&self, path: &str, priority: f32) {
        if let Some(entry) = lock(&self.inner.models).get(path)
            && entry.state == State::Queued
        {
            io_pool().set_priority(entry.handle, priority);
        }
    }

    /// Queued and loading models.
    pub fn pending(&self) -> usize {
        self.inner.pending.load(Ordering::Acquire)
    }

    /// Changes whenever a load finishes.
    pub fn revision(&self) -> u64 {
        self.inner.revision.load(Ordering::Acquire)
    }

    /// The file's bytes are these from now on: its models that were loaded load again (blocking, so nothing drawn goes missing meanwhile),
    /// and the draw lists follow ([`ModelCache::replacements`]).
    pub fn replace_file(&self, path: &str, bytes: Vec<u8>) {
        let (inner, key) = (&self.inner, file_key(path));
        lock(&inner.replaced).insert(key.clone(), Arc::new(bytes));
        lock(&inner.bone_splits).retain(|(file, _)| file_key(file) != key);
        let mut models = lock(&inner.models);

        // A load under way may have read the old bytes: it finishes first.
        while models.iter().any(|(p, e)| e.state == State::Loading && file_key(p) == key) {
            models = inner.done.wait(models).unwrap_or_else(|poisoned| poisoned.into_inner());
        }

        // A queued load reads the new bytes.
        let mut again = vec![];
        models.retain(|p, e| {
            let stale = matches!(e.state, State::Ready | State::Failed) && file_key(p) == key;
            if stale {
                again.push(p.clone());
            }
            !stale
        });
        drop(models);
        for p in again {
            self.model(&p);
        }

        inner.replacements.fetch_add(1, Ordering::AcqRel);
    }

    /// Changes whenever a file's bytes are replaced: what holds models takes them anew.
    pub fn replacements(&self) -> u64 {
        self.inner.replacements.load(Ordering::Acquire)
    }

    /// Blocks until nothing is pending.
    pub fn wait_all(&self) {
        let mut models = lock(&self.inner.models);
        while self.inner.pending.load(Ordering::Acquire) != 0 {
            models = self.inner.done.wait(models).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    pub fn errors(&self) -> Vec<String> {
        lock(&self.inner.errors).clone()
    }

    /// The terrain patches of a terrain entity; the patches whose heights changed are rebuilt when the payload's version moves on, the
    /// patches whose piece of the skin changed get that piece again.
    pub fn terrain(&mut self, id: EntityId, t: &Terrain) -> Option<&TerrainGpu> {
        wce_prof!("terrain.update");
        let layout = layout_hash(t);
        let skin_id = t.skin.as_ref().map_or(0, |s| s.id);
        let valid = t.nx >= 2 && t.nz >= 2 && (t.heights.is_empty() || t.heights.len() == t.nx as usize * t.nz as usize) && t.step > 0.0;
        if self.terrain.get(&id).is_some_and(|slot| slot.layout == layout && slot.version == t.version && slot.skin_id == skin_id) {
            return self.terrain.get(&id);
        }

        if !valid {
            self.terrain.remove(&id);
            return None;
        }

        // Another entity with the same heights buffer (the placements of one tile in a map context): its patches.
        let source = (Arc::as_ptr(&t.heights) as usize, layout, t.version, skin_id);
        if let Some(same) = self
            .terrain_by_source
            .get(&source)
            .and_then(|other| self.terrain.get(other))
            .filter(|slot| {
                Arc::ptr_eq(&slot.heights, &t.heights) && slot.layout == layout && slot.version == t.version && slot.skin_id == skin_id
            })
            .cloned()
        {
            self.terrain.insert(id, same);
            return self.terrain.get(&id);
        }

        let (px, pz) = ((t.nx - 1 + CELLS - 1) / CELLS, (t.nz - 1 + CELLS - 1) / CELLS);
        let same_layout = self.terrain.get(&id).is_some_and(|slot| slot.layout == layout && slot.patches_x == px && slot.patches_z == pz);
        if !same_layout {
            let count = (px * pz) as usize;
            self.terrain.insert(
                id,
                TerrainGpu {
                    patches_x: px,
                    patches_z: pz,
                    patches: (0..count).map(|_| Arc::new(GpuModel::default())).collect(),
                    skins: vec![None; count],
                    ..Default::default()
                },
            );
        }

        let diffuse = self.inner.textures.get(&t.diffuse, true);
        let textures = self.inner.textures.clone();
        let (dev, game) = (self.inner.dev.clone(), self.inner.game);
        let tg = self.terrain.get_mut(&id)?;
        if tg.skins.len() != tg.patches.len() {
            tg.skins.resize(tg.patches.len(), None);
        }

        // The patches that changed: all on a new layout, otherwise the ones whose heights (plus the margin the normals read) differ. The
        // same buffer is the same heights (a paint stroke): the slot holds it, so it cannot have been written or freed since.
        let same_heights = same_layout && Arc::ptr_eq(&tg.heights, &t.heights);
        let dirty = (0..tg.patches.len())
            .into_par_iter()
            .map(|p| {
                if same_heights {
                    return false;
                }

                if !same_layout || t.heights.is_empty() || tg.heights.len() != t.heights.len() {
                    return true;
                }

                let (pi, pj) = ((p % px as usize) as i32, (p / px as usize) as i32);
                let (i0, i1) = ((pi * CELLS - 1).max(0) as usize, ((pi + 1) * CELLS + 1).min(t.nx - 1) as usize);
                let (j0, j1) = ((pj * CELLS - 1).max(0) as usize, ((pj + 1) * CELLS + 1).min(t.nz - 1) as usize);
                let nx = t.nx as usize;
                (j0..=j1).any(|j| {
                    t.heights[j * nx + i0..=j * nx + i1]
                        .iter()
                        .zip(&tg.heights[j * nx + i0..=j * nx + i1])
                        .any(|(a, b)| a.to_bits() != b.to_bits())
                })
            })
            .collect::<Vec<_>>();

        let built = (0..tg.patches.len())
            .into_par_iter()
            .filter(|&p| dirty[p])
            .map(|p| {
                let (pi, pj) = ((p % px as usize) as i32, (p / px as usize) as i32);
                (p, build_patch(game, dev.device(), t, diffuse.clone(), &textures, pi, pj))
            })
            .collect::<Vec<_>>();

        // Only the skin's pixels changed (its place and size are the layout): the patches whose piece of it a dab touched get their piece
        // again on the geometry they have (a ground types stroke rebuilt every patch of the tile each dab). Without the dab's rectangle
        // (another bake, or a renderer that missed a skin) every piece.
        let reskinned = match &t.skin {
            Some(s) if same_layout && tg.skin_id != s.id && s.w > 1 && s.h > 1 => {
                let rect = s.dirty.filter(|(from, _)| *from == tg.skin_id).map(|(_, r)| r);
                (0..tg.patches.len())
                    .into_par_iter()
                    .filter(|&p| !dirty[p])
                    .filter_map(|p| {
                        let window = skin_window(t, s, (p % px as usize) as i32, (p / px as usize) as i32);
                        if rect.is_some_and(|r| !skin_window_reads(s, window, r)) {
                            return None;
                        }

                        let texture = make_rgba_texture(dev.device(), window.2 as u32, window.3 as u32, &skin_piece(s, window), true);
                        let skin = texture.srv.is_some().then(|| Arc::new(RwLock::new(texture)));
                        let mut model = (*tg.patches[p]).clone();
                        let diffuse = skin.clone().or_else(|| diffuse.clone()).unwrap_or_else(|| textures.white());
                        for mesh in model.meshes.iter_mut().chain(model.lods.iter_mut().flat_map(|l| l.meshes.iter_mut())) {
                            mesh.tex[TEX_DIFFUSE] = diffuse.clone();
                        }

                        Some((p, model, skin))
                    })
                    .collect::<Vec<_>>()
            }

            _ => vec![],
        };

        for (p, model, skin) in reskinned {
            tg.patches[p] = Arc::new(model);
            tg.skins[p] = skin;
        }

        let mut failed = false;
        for (p, result) in built {
            match result {
                Some((model, skin)) => {
                    tg.patches[p] = Arc::new(model);
                    tg.skins[p] = skin;
                }

                None => failed = true,
            }
        }

        tg.heights = t.heights.clone();
        tg.layout = layout;
        tg.version = t.version;
        tg.skin_id = skin_id;
        self.terrain_by_source.insert(source, id);
        if failed {
            log::error("terrain: a patch could not be created");
            lock(&self.inner.errors).push("terrain: a patch could not be created".to_owned());
        }

        self.terrain.get(&id)
    }

    /// Drops the terrain meshes of entities that no longer exist.
    pub fn prune_terrain(&mut self, scene: &RenderScene) {
        self.terrain.retain(|id, _| scene.find(*id).is_some_and(|e| matches!(e.payload, Payload::Terrain(_))));
        let terrain = &self.terrain;
        self.terrain_by_source.retain(|_, id| terrain.contains_key(id));
    }
}

/// What a caught panic said.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default()
}

impl Drop for ModelCache {
    /// The last cache of these models cancels their queued loads; while another shares them (a preview's renderer dropped, the main one
    /// kept), the loads it waits for go on.
    fn drop(&mut self) {
        if self.inner.owners.fetch_sub(1, Ordering::AcqRel) != 1 {
            return;
        }

        let mut models = lock(&self.inner.models);
        for entry in models.values_mut().filter(|entry| entry.state == State::Queued) {
            if io_pool().cancel(entry.handle) {
                entry.state = State::Failed;
                self.inner.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ terrain

/// Patch size in cells: local half-float positions and UVs stay small.
const CELLS: i32 = 64;

/// One terrain entity on the GPU: patches of 64 x 64 cells, each a model of its own (own bounds, LODs that share the vertex buffer),
/// so they are culled and detailed one by one.
#[derive(Clone, Debug, Default)]
pub struct TerrainGpu {
    pub patches: Vec<Arc<GpuModel>>,

    /// The patches' pieces of the payload's skin (the meshes use them).
    pub skins: Vec<Option<SharedTexture>>,

    // What the patches were built from.
    pub layout: u64,
    pub version: u64,
    pub patches_x: i32,
    pub patches_z: i32,

    /// The payload's heights, to find the patches a new payload changed (and the entities that share them).
    pub heights: Arc<Vec<f32>>,

    /// The id of the skin the pieces were cut from (0: none).
    pub skin_id: u64,
}

fn mix64(h: u64, v: u64) -> u64 {
    h ^ (v.wrapping_add(0x9E37_79B9_7F4A_7C15).wrapping_add(h << 6).wrapping_add(h >> 2))
}

/// What the patches' geometry depends on besides the heights: the skin's place and size (its uvs), not its pixels (`TerrainGpu::skin_id`).
fn layout_hash(t: &Terrain) -> u64 {
    let mut h = t.diffuse.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3));
    h = mix64(h, (t.nx as u64).wrapping_mul(65537).wrapping_add(t.nz as u64));
    for f in [t.origin_x, t.origin_z, t.step, t.tile_metres] {
        h = mix64(h, u64::from(f.to_bits()));
    }

    h = mix64(h, t.heights.len() as u64);
    h = mix64(h, u64::from(t.lod));
    let Some(s) = &t.skin else { return mix64(h, 0) };
    for f in [s.x0, s.z0, s.w_m, s.h_m] {
        h = mix64(h, f.to_bits());
    }

    mix64(h, (u64::from(s.w) << 32 | u64::from(s.h)).wrapping_add(1))
}

/// A patch's piece of the skin (`build_patch`): the texels (i0, j0, w, h) under its cells and one more on every side, as texels of the
/// image (the ones past its edges repeat the edge texels).
fn skin_window(t: &Terrain, s: &TerrainSkin, pi: i32, pj: i32) -> (i32, i32, i32, i32) {
    let (ci0, cj0) = (pi * CELLS, pj * CELLS);
    let (ci1, cj1) = ((ci0 + CELLS).min(t.nx - 1), (cj0 + CELLS).min(t.nz - 1));
    let (w, h) = (ci1 - ci0 + 1, cj1 - cj0 + 1);
    let (x0, z0) = (t.origin_x + ci0 as f32 * t.step, t.origin_z + cj0 as f32 * t.step);
    let (dx, dz) = (s.w_m / f64::from(s.w), s.h_m / f64::from(s.h));
    let (px0, pz0) = (f64::from(x0), f64::from(z0));
    let px1 = f64::from(x0) + f64::from(w - 1) * f64::from(t.step);
    let pz1 = f64::from(z0) + f64::from(h - 1) * f64::from(t.step);
    let i0 = ((px0 - s.x0) / dx).floor() as i32 - 1;
    let j0 = ((pz0 - s.z0) / dz).floor() as i32 - 1;
    let i1 = ((px1 - s.x0) / dx).ceil() as i32 + 1;
    let j1 = ((pz1 - s.z0) / dz).ceil() as i32 + 1;
    (i0, j0, (i1 - i0).max(2), (j1 - j0).max(2))
}

/// Whether a piece of the skin reads a texel of the rectangle (x0, y0, x1, y1; end exclusive).
fn skin_window_reads(s: &TerrainSkin, (i0, j0, w, h): (i32, i32, i32, i32), r: [u32; 4]) -> bool {
    let (sw, sh) = (s.w as i32, s.h as i32);
    let (a0, a1) = (i0.clamp(0, sw - 1), (i0 + w - 1).clamp(0, sw - 1));
    let (b0, b1) = (j0.clamp(0, sh - 1), (j0 + h - 1).clamp(0, sh - 1));
    a0 < r[2] as i32 && r[0] as i32 <= a1 && b0 < r[3] as i32 && r[1] as i32 <= b1
}

/// A piece of the skin as an image of its own, row by row.
fn skin_piece(s: &TerrainSkin, (i0, j0, w, h): (i32, i32, i32, i32)) -> Vec<u8> {
    let stride = s.w as usize * 4;
    let mut out = vec![0u8; w as usize * h as usize * 4];
    for (j, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
        let sj = (j0 + j as i32).clamp(0, s.h as i32 - 1) as usize;
        let src = &s.rgba[sj * stride..(sj + 1) * stride];
        for (i, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let si = (i0 + i as i32).clamp(0, s.w as i32 - 1) as usize * 4;
            px.copy_from_slice(&src[si..si + 4]);
        }
    }

    out
}

/// A half float as a float (exact).
pub fn half_to_float(h: u16) -> f32 {
    let (s, e, m) = (u32::from(h >> 15) & 1, u32::from(h >> 10) & 31, u32::from(h) & 1023);
    let bits = match e {
        0 if m == 0 => s << 31,
        0 => return if s != 0 { -1.0 } else { 1.0 } * m as f32 * (1.0 / 16_777_216.0),
        31 => (s << 31) | 0x7F80_0000 | (m << 13),
        _ => (s << 31) | ((e + 112) << 23) | (m << 13),
    };

    f32::from_bits(bits)
}

/// A float as a half float, truncating, flushing what would be subnormal to zero, as the C++ terrain mesh did.
fn to_half(f: f32) -> u16 {
    let x = f.to_bits();
    let (sign, exp, man) = (((x >> 16) & 0x8000) as u16, (x >> 23) & 0xFF, x & 0x7F_FFFF);
    if exp == 0 {
        return sign;
    }

    let e = exp as i32 - 127 + 15;
    if e >= 31 {
        return sign | 0x7C00;
    }

    if e <= 0 {
        return sign;
    }

    sign | ((e as u16) << 10) | (man >> 13) as u16
}

/// STANDARD_RIGID_MESH_VERTEX: half4 pos, half4 uv, BGRA8 normal / tangent / bitangent, BGRA8 colour.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Vertex0 {
    pos: [u16; 4],
    uv: [u16; 4],
    normal: [u8; 4],
    tangent: [u8; 4],
    bitangent: [u8; 4],
    colour: [u8; 4],
}

/// Memory order B, G, R, A -> shader x = R, y = G, z = B.
fn pack_vec(x: f32, y: f32, z: f32) -> [u8; 4] {
    let q = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
    [q(z), q(y), q(x), 255]
}

/// The rigid model of a `.wsmodel` and its path: the one its `<geometry>` names, else the one beside the file. Six of the game's name one
/// that no pack has (`3k_prop_global_bananas_bunch_01_midripe`) and have a good one beside them.
pub(crate) fn wsmodel_mesh(
    file: &str,
    geometry: String,
    read: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(String, Vec<u8>), String> {
    let error = match read(&geometry) {
        Ok(bytes) => return Ok((geometry, bytes)),
        Err(error) => error,
    };
    let beside = file.strip_suffix(".wsmodel").map(|stem| format!("{stem}.rigid_model_v2"));
    beside.and_then(|path| read(&path).ok().map(|bytes| (path, bytes))).ok_or(error)
}

/// Puts a `.wsmodel`'s texture in place of the rigid model's own, also of the older type that [`pbr_kind`] would take before it.
fn put_texture(textures: &mut Vec<rpfm_lib::files::rigidmodel::materials::Texture>, kind: TextureType, path: &str) {
    let older = match kind {
        TextureType::BaseColor => TextureType::Diffuse,
        TextureType::MaterialMap => TextureType::Specular,
        _ => kind,
    };
    textures.retain(|t| ![kind, older].contains(t.tex_type()));
    let mut t = rpfm_lib::files::rigidmodel::materials::Texture::default();
    t.set_tex_type(kind);
    t.set_path(path.to_owned());
    textures.push(t);
}

/// The materials a `.wsmodel` gives the meshes. One that can't be read leaves the model's own.
fn wsmodel_materials(materials: &[WsMaterial], read: &(dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync)) -> XmlMaterials {
    let parsed = |m: &WsMaterial| read(&m.path).ok().and_then(|bytes| XmlMaterial::parse(bytes).ok());
    materials.iter().filter_map(|m| Some((m.part, m.lod, parsed(m)?))).collect()
}

/// The textures of a material that its rigid model's material type draws, as the model's texture types: `s_xml_base_colour` (or
/// `s_xml_diffuse`) the base colour, `s_xml_normal`, `s_xml_mask`, `s_xml_surface_map` the material map. The other slots (noise, dither,
/// shroud, roughness mask) and the parameters are only used by a material's own shader (`renderer::xml_material`).
fn material_type_textures(material: &XmlMaterial) -> Vec<(TextureType, String)> {
    let kind = |slot: &str| match slot {
        "s_xml_base_colour" | "s_xml_diffuse" => Some(TextureType::BaseColor),
        "s_xml_normal" => Some(TextureType::Normal),
        "s_xml_mask" => Some(TextureType::Mask),
        "s_xml_surface_map" => Some(TextureType::MaterialMap),
        _ => None,
    };
    material.textures.iter().filter_map(|(slot, path)| Some((kind(slot)?, path.clone()))).collect()
}

/// The size of a skinned vertex on the GPU. Three Kingdoms' weighted vertex shaders read RMV2 8's layout, a colour after Attila's
/// elements; a model of an older version gets it with a zero colour.
pub(crate) fn skinned_stride(game: RenderGame, format: VertexFormat) -> u32 {
    let stride = if format == VertexFormat::Weighted { WEIGHTED_STRIDE } else { CINEMATIC_STRIDE };
    if game == RenderGame::ThreeKingdoms { stride + 4 } else { stride }
}

/// The slope of a row of `n` heights at the vertex `i`, by its neighbours `step` metres on either side. With a `ring` the outermost
/// vertices are a skirt hanging below the ground's edge: the slope is the ground's inside it, one-sided at the edge.
fn slope(height: impl Fn(i32) -> f32, n: i32, i: i32, step: f32, ring: bool) -> f32 {
    if !ring || n < 4 {
        return (height(i + 1) - height(i - 1)) / (2.0 * step);
    }

    let i = i.clamp(1, n - 2);
    let (a, b) = ((i - 1).max(1), (i + 1).min(n - 2));
    (height(b) - height(a)) / ((b - a) as f32 * step)
}

fn axis_positions(cells: i32, stride: i32) -> Vec<i32> {
    let mut p = (0..cells).step_by(stride as usize).collect::<Vec<_>>();
    p.push(cells);
    p
}

/// One patch: a vertex buffer of (cells + 1)^2 vertices plus a skirt around it, and an index buffer per LOD (stride 1, 2, 4...).
fn build_patch(
    game: RenderGame,
    dev: &ID3D11Device,
    t: &Terrain,
    diffuse: Option<SharedTexture>,
    tex: &TextureCache,
    pi: i32,
    pj: i32,
) -> Option<(GpuModel, Option<SharedTexture>)> {
    let tile = if t.tile_metres > 0.0 { t.tile_metres } else { 8.0 };
    let height = |i: i32, j: i32| t.height_at(i.clamp(0, t.nx - 1), j.clamp(0, t.nz - 1));
    // Three Kingdoms: a map context's ground has a skirt ring (`Terrain::rim`). Lit by the ring's drop, its edges are dark dashes.
    let ring = game == RenderGame::ThreeKingdoms && t.rim > 0 && t.nx > 3 && t.nz > 3;
    let (ci0, cj0) = (pi * CELLS, pj * CELLS);
    let (ci1, cj1) = ((ci0 + CELLS).min(t.nx - 1), (cj0 + CELLS).min(t.nz - 1));
    let (w, h) = (ci1 - ci0 + 1, cj1 - cj0 + 1);
    let (mut miny, mut maxy) = (1e30f32, -1e30f32);
    for j in cj0..=cj1 {
        for i in ci0..=ci1 {
            let y = height(i, j);
            miny = miny.min(y);
            maxy = maxy.max(y);
        }
    }

    let (x0, z0) = (t.origin_x + ci0 as f32 * t.step, t.origin_z + cj0 as f32 * t.step);
    let (u0, v0) = (x0 / tile - (x0 / tile).floor(), z0 / tile - (z0 / tile).floor());

    // The skin: this patch's rectangle of the image (one texel more on every side, edge texels repeated) becomes the patch's own
    // texture, uv 0..1 across it.
    let (mut sk_i0, mut sk_j0, mut sk_w, mut sk_h) = (0i32, 0i32, 0i32, 0i32);
    let (mut sk_dx, mut sk_dz) = (1.0f64, 1.0f64);
    let mut skin_out = None;
    if let Some(s) = t.skin.as_ref().filter(|s| s.w > 1 && s.h > 1) {
        sk_dx = s.w_m / f64::from(s.w);
        sk_dz = s.h_m / f64::from(s.h);
        let window = skin_window(t, s, pi, pj);
        (sk_i0, sk_j0, sk_w, sk_h) = window;
        let texture = make_rgba_texture(dev, sk_w as u32, sk_h as u32, &skin_piece(s, window), true);
        if texture.srv.is_some() {
            skin_out = Some(Arc::new(RwLock::new(texture)));
        }
    }

    let (wu, hu) = (w as usize, h as usize);
    let grid = wu * hu;
    let mut v = vec![Vertex0::default(); grid + 2 * wu + 2 * hu];
    for j in 0..h {
        for i in 0..w {
            let (gi, gj) = (ci0 + i, cj0 + j);
            let (xl, zl) = (i as f32 * t.step, j as f32 * t.step);
            let vx = &mut v[j as usize * wu + i as usize];
            vx.pos = [to_half(xl), to_half(height(gi, gj) - miny), to_half(zl), to_half(1.0)];
            match (&skin_out, &t.skin) {
                (Some(_), Some(skin)) => {
                    let (xw, zw) = (f64::from(x0) + f64::from(xl), f64::from(z0) + f64::from(zl));
                    vx.uv[0] = to_half(((xw - skin.x0 - f64::from(sk_i0) * sk_dx) / (f64::from(sk_w) * sk_dx)) as f32);
                    vx.uv[1] = to_half(((zw - skin.z0 - f64::from(sk_j0) * sk_dz) / (f64::from(sk_h) * sk_dz)) as f32);
                }

                _ => {
                    vx.uv[0] = to_half(u0 + xl / tile);
                    vx.uv[1] = to_half(v0 + zl / tile);
                }
            }

            let (ri, rj) = if ring { (gi.clamp(1, t.nx - 2), gj.clamp(1, t.nz - 2)) } else { (gi, gj) };
            let dhdx = slope(|i| height(i, rj), t.nx, gi, t.step, ring);
            let dhdz = slope(|j| height(ri, j), t.nz, gj, t.step, ring);
            let n = normalize(Float3::new(-dhdx, 1.0, -dhdz));
            let tg = normalize(Float3::new(1.0, dhdx, 0.0));
            let bt = normalize(Float3::new(0.0, dhdz, 1.0));
            vx.normal = pack_vec(n.x, n.y, n.z);
            vx.tangent = pack_vec(tg.x, tg.y, tg.z);
            vx.bitangent = pack_vec(bt.x, bt.y, bt.z);
            vx.colour = [255; 4];
        }
    }

    // Skirts hang under the border vertices (south, north, west, east), so the cracks between patches of different detail stay closed.
    let depth = (t.step * 4.0).max(1.0);
    let south = grid as u32;
    let (north, west) = (south + w as u32, south + 2 * w as u32);
    let east = west + h as u32;
    let mut lowered = |from: usize, to: usize| {
        v[to] = v[from];
        v[to].pos[1] = to_half(half_to_float(v[from].pos[1]) - depth);
    };

    for i in 0..wu {
        lowered(i, south as usize + i);
        lowered((hu - 1) * wu + i, north as usize + i);
    }

    for j in 0..hu {
        lowered(j * wu, west as usize + j);
        lowered(j * wu + wu - 1, east as usize + j);
    }

    let bytes = v
        .iter()
        .flat_map(|vx| {
            let mut out = [0u8; 32];
            for (k, p) in vx.pos.iter().chain(&vx.uv).enumerate() {
                out[k * 2..k * 2 + 2].copy_from_slice(&p.to_le_bytes());
            }

            out[16..20].copy_from_slice(&vx.normal);
            out[20..24].copy_from_slice(&vx.tangent);
            out[24..28].copy_from_slice(&vx.bitangent);
            out[28..32].copy_from_slice(&vx.colour);
            out
        })
        .collect::<Vec<_>>();

    let vb = immutable_buffer(dev, &bytes, D3D11_BIND_VERTEX_BUFFER)?;
    let diffuse = skin_out.clone().or(diffuse).unwrap_or_else(|| tex.white());
    let base = GpuMesh {
        vb: Some(vb),
        ib: None,
        index_count: 0,
        alpha_mode: 0,
        stride: 32,
        kind: MeshKind::Standard,
        dirt: false,
        decal: false,
        bone: -1,
        decal_rect: [0.0; 4],
        uv2_tile: [0.0; 2],
        random_tile: [false; 2],
        tint: [1.0; 12],
        offset: Float3::new(x0, miny, z0),
        has_offset: x0 != 0.0 || miny != 0.0 || z0 != 0.0,
        own: None,
        tex: [
            diffuse,
            tex.black(),
            tex.black(),
            tex.black(),
            tex.flat_normal(),
            tex.white(),
            tex.white(),
            tex.white(),
            tex.black(),
            tex.black(),
        ],
        diffuse_path: String::new(),
        normal_path: String::new(),
        unlit: false,
        colour_mask: false,
        displacement: None,
        bmin: Float3::default(),
        bmax: Float3::new((w - 1) as f32 * t.step, maxy - miny, (h - 1) as f32 * t.step),
        snow: false,
        palette_base: 0,
        flag: false,
        cloth_vertices: None,
    };

    let cells = (ci1 - ci0).max(cj1 - cj0);
    let max_lods = if t.lod { 5 } else { 1 };
    let patch_m = CELLS as f32 * t.step;
    let mut out = GpuModel { path: "(terrain patch)".to_owned(), ..Default::default() };
    let (mut lod, mut stride) = (0, 1);
    while lod < max_lods && (lod == 0 || stride < cells) {
        let (xs, zs) = (axis_positions(w - 1, stride), axis_positions(h - 1, stride));
        let mut idx = Vec::<u16>::with_capacity((xs.len() - 1) * (zs.len() - 1) * 6 + (xs.len() + zs.len()) * 12);
        for j in 0..zs.len() - 1 {
            for i in 0..xs.len() - 1 {
                let a = (zs[j] * w + xs[i]) as u16;
                let b = (zs[j + 1] * w + xs[i]) as u16;
                let c = (zs[j + 1] * w + xs[i + 1]) as u16;
                let e = (zs[j] * w + xs[i + 1]) as u16;
                idx.extend([a, b, c, a, c, e]);
            }
        }

        // Both windings: no back-face culling decision for the skirt.
        let mut strip = |pos: &[i32], border: &dyn Fn(i32) -> i32, skirt_base: u32| {
            for k in 0..pos.len() - 1 {
                let (b0, b1) = (border(pos[k]) as u16, border(pos[k + 1]) as u16);
                let (s0, s1) = ((skirt_base + pos[k] as u32) as u16, (skirt_base + pos[k + 1] as u32) as u16);
                idx.extend([b0, b1, s1, b0, s1, s0, b0, s1, b1, b0, s0, s1]);
            }
        };

        strip(&xs, &|i| i, south);
        strip(&xs, &|i| (h - 1) * w + i, north);
        strip(&zs, &|j| j * w, west);
        strip(&zs, &|j| j * w + (w - 1), east);

        let ib = immutable_buffer(dev, &idx.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>(), D3D11_BIND_INDEX_BUFFER)?;
        let mesh = GpuMesh { ib: Some(ib), index_count: idx.len() as u32, ..base.clone() };
        let last = lod + 1 >= max_lods || stride * 2 >= cells;
        let distance = if last { 0.0 } else { patch_m * 1.5 * (1 << lod) as f32 };
        if lod == 0 {
            out.meshes.push(mesh);
            out.distance = distance;
        } else {
            out.lods.push(GpuLod { meshes: vec![mesh], distance });
        }

        if last {
            break;
        }

        lod += 1;
        stride *= 2;
    }

    out.bmin = Float3::new(x0, miny, z0);
    out.bmax = Float3::new(x0 + (w - 1) as f32 * t.step, maxy, z0 + (h - 1) as f32 * t.step);
    Some((out, skin_out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wsmodel_names_its_parts_material_textures() {
        use rpfm_lib::files::rigidmodel::materials::TextureType;
        let at = |part, lod, path: &str| super::WsMaterial { part, lod, path: path.to_owned() };
        let materials = [at(1, 0, "rigidmodels/campaign/m.xml.material"), at(0, 2, "rigidmodels/campaign/missing.xml.material")];
        let material = r#"<material><textures>
    <texture><slot version="2">s_xml_base_colour</slot><source>RigidModels/T/base_colour.dds</source></texture>
    <texture><slot version="2">s_xml_noise</slot><source>commontextures/noise.dds</source></texture>
    <texture><slot version="2">s_xml_normal</slot><source>RigidModels/T/Normal.dds</source></texture>
  </textures></material>"#;
        let read = |p: &str| -> Result<Vec<u8>, String> {
            if p == "rigidmodels/campaign/m.xml.material" { Ok(material.as_bytes().to_vec()) } else { Err(format!("{p}: none")) }
        };
        let out = super::wsmodel_materials(&materials, &read);
        let out: Vec<_> = out.iter().map(|(part, lod, m)| (*part, *lod, super::material_type_textures(m))).collect();
        assert_eq!(
            out,
            vec![(
                1,
                0,
                vec![
                    (TextureType::BaseColor, "rigidmodels/t/base_colour.dds".to_owned()),
                    (TextureType::Normal, "rigidmodels/t/normal.dds".to_owned())
                ]
            )]
        );
    }

    #[test]
    fn a_wsmodels_texture_replaces_the_models_of_either_type() {
        use rpfm_lib::files::rigidmodel::materials::TextureType;
        let mut textures = vec![];
        for (kind, path) in [
            (TextureType::Diffuse, "own"),
            (TextureType::Normal, "own_normal"),
            (TextureType::BaseColor, "a"),
            (TextureType::BaseColor, "b"),
        ] {
            super::put_texture(&mut textures, kind, path);
        }
        let left: Vec<_> = textures.iter().map(|t| (*t.tex_type(), t.path().as_str())).collect();
        assert_eq!(left, [(TextureType::Normal, "own_normal"), (TextureType::BaseColor, "b")]);
    }

    #[test]
    fn a_props_destroyed_state_is_left_out() {
        use rpfm_lib::files::rigidmodel::{Lod, MeshBlock, RigidModel};
        let lod = |names: &[&str]| {
            let mut lod = Lod::default();
            for name in names {
                let mut block = MeshBlock::default();
                block.material_mut().set_name((*name).to_owned());
                lod.mesh_blocks_mut().push(block);
            }
            lod
        };
        let left = |lods: Vec<Lod>| {
            let mut model = RigidModel::default();
            model.set_lods(lods);
            super::keep_intact_state(&mut model, &mut vec![]);
            model.lods().iter().map(|l| l.mesh_blocks().iter().map(|b| b.material().name().clone()).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        assert_eq!(
            left(vec![lod(&["piece01_destruct01_lod01", "rope", "piece01_destruct02_lod01"]), lod(&["piece01_destruct02_lod03"])]),
            [vec!["piece01_destruct01_lod01", "rope"], vec![]]
        );
        // A piece of a building in its destroyed state has a file of its own.
        assert_eq!(left(vec![lod(&["piece01_destruct02_lod01", "destruct"])]), [["piece01_destruct02_lod01", "destruct"]]);

        // The materials name the meshes by number.
        let mut model = RigidModel::default();
        model.set_lods(vec![lod(&["a_destruct02", "a_destruct01", "b_destruct02", "rope"]), lod(&["a_destruct01", "rope"])]);
        let at = |part, lod, shader: &str| (part, lod, super::XmlMaterial { shader: shader.to_owned(), ..Default::default() });
        let mut materials = vec![at(0, 0, "a2"), at(1, 0, "a1"), at(2, 0, "b2"), at(3, 0, "rope"), at(1, 1, "rope")];
        super::keep_intact_state(&mut model, &mut materials);
        let materials: Vec<_> = materials.iter().map(|(part, lod, m)| (*part, *lod, m.shader.as_str())).collect();
        assert_eq!(materials, [(0, 0, "a1"), (1, 0, "rope"), (1, 1, "rope")]);
    }

    #[test]
    fn a_wsmodel_without_its_mesh_takes_the_one_beside_it() {
        let read = |p: &str| match p {
            "a/door.rigid_model_v2" | "b/jar.rigid_model_v2" => Ok(p.as_bytes().to_vec()),
            _ => Err(format!("{p}: none")),
        };
        let mesh = |file: &str, geometry: &str| super::wsmodel_mesh(file, geometry.to_owned(), read).map(|(path, _)| path);
        assert_eq!(mesh("b/jar.wsmodel", "a/door.rigid_model_v2").unwrap(), "a/door.rigid_model_v2");
        assert_eq!(mesh("b/jar.wsmodel", "c/cup.rigid_model_v2").unwrap(), "b/jar.rigid_model_v2");
        assert_eq!(mesh("b/cup.wsmodel", "c/cup.rigid_model_v2").unwrap_err(), "c/cup.rigid_model_v2: none");
    }

    /// The skinned pass batches by the path: two looks of one mesh must not have the same.
    #[cfg(windows)]
    #[test]
    fn two_wsmodels_of_one_mesh_are_two_models() {
        use rpfm_lib::files::rigidmodel::{Lod, MeshBlock, RigidModel};
        use rpfm_lib::files::{EncodeableExtraData, rigidmodel::materials::MaterialType};
        use wce_d3d11::*;

        // a decal's mesh: no vertices, so no shaders or buffers
        let mut block = MeshBlock::default();
        block.mesh_mut().set_material_type(MaterialType::DefaultMaterial);
        block.mesh_mut().shader_params_mut().set_data(vec![0; 32]);
        block.material_mut().set_sz_padding(vec![0; 124]);
        let mut lod = Lod::default();
        lod.set_mesh_blocks(vec![block]);
        let mut model = RigidModel::default();
        model.set_version(8);
        model.set_lods(vec![lod]);
        let mut mesh = vec![];
        rpfm_lib::files::Encodeable::encode(&mut model, &mut mesh, &None::<EncodeableExtraData>).unwrap();

        let read = move |p: &str| match p {
            "a/bay.wsmodel" | "a/grey.wsmodel" => {
                Ok(b"<model><geometry>rigidmodels/decals/horse.rigid_model_v2</geometry></model>".to_vec())
            }
            "rigidmodels/decals/horse.rigid_model_v2" => Ok(mesh.clone()),
            _ => Err(format!("{p}: none")),
        };
        let read: super::SharedReader = std::sync::Arc::new(read);
        let mut dev = None;
        // SAFETY: a valid output pointer; WARP needs no window or physical GPU.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                0,
                Some([D3D_FEATURE_LEVEL_11_0].as_ptr()),
                1,
                D3D11_SDK_VERSION as u32,
                Some(&mut dev),
                None,
                None,
            )
            .ok()
            .unwrap();
        }
        let dev = dev.unwrap();
        let textures = std::sync::Arc::new(super::TextureCache::new(&dev, read.clone()));
        let models = super::ModelCache::new(&dev, read, textures, super::RenderGame::ThreeKingdoms);
        let path = |p: &str| models.model(p).unwrap_or_else(|| panic!("{p}: {:?}", models.errors())).path.clone();
        assert_eq!([path("a/bay.wsmodel"), path("a/grey.wsmodel")], ["a/bay.wsmodel", "a/grey.wsmodel"]);
    }

    #[test]
    fn a_skirt_ring_does_not_tilt_the_ground() {
        // a ground rising 1 a metre, 2 metres a step, its first and last vertices the skirt
        let heights = [-20.0f32, 2.0, 4.0, 6.0, 8.0, -20.0];
        let h = |i: i32| heights[i.clamp(0, 5) as usize];
        let along = |ring| (0..6).map(|i| super::slope(h, 6, i, 2.0, ring)).collect::<Vec<_>>();
        assert_eq!(along(true), [1.0; 6]);
        assert_eq!(along(false), [5.5, 6.0, 1.0, 1.0, -6.5, -7.0]);
    }

    #[test]
    fn three_kingdoms_skinned_vertices_have_a_colour() {
        use super::{RenderGame, VertexFormat, skinned_stride};
        let of = |game| (skinned_stride(game, VertexFormat::Weighted), skinned_stride(game, VertexFormat::Cinematic));
        assert_eq!((of(RenderGame::Attila), of(RenderGame::Rome2), of(RenderGame::ThreeKingdoms)), ((28, 32), (28, 32), (32, 36)));
    }

    #[test]
    fn a_texture_is_looked_for_as_dds_and_beside_its_model() {
        let model = "rigidmodels/campaign/fauna/campaign_deer_male.rigid_model_v2";
        assert_eq!(
            super::texture_candidates(model, "variantmeshes/deer/tex/deer_diffuse.tga"),
            [
                "variantmeshes/deer/tex/deer_diffuse.dds",
                "rigidmodels/campaign/fauna/deer_diffuse.tga",
                "rigidmodels/campaign/fauna/deer_diffuse.dds"
            ]
        );
        assert_eq!(
            super::texture_candidates(model, "a/deer_gloss_map"),
            ["a/deer_gloss_map.dds", "rigidmodels/campaign/fauna/deer_gloss_map", "rigidmodels/campaign/fauna/deer_gloss_map.dds"]
        );
        assert_eq!(super::texture_candidates(model, "a/b.dds"), ["rigidmodels/campaign/fauna/b.dds"]);
    }

    use super::{ROPE_STRIDE, rope_geometry};

    fn floats(v: &[u8], vertex: usize) -> Vec<f32> {
        v[vertex * ROPE_STRIDE as usize..(vertex + 1) * ROPE_STRIDE as usize]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    }

    #[test]
    fn a_rope_is_a_strip_across_its_nodes() {
        let nodes = [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
        let (v, i, lo, hi) = rope_geometry(&nodes, &[2.0, 0.5, -1.0], 0.05).expect("a strip");
        assert_eq!((v.len(), i.len()), (6 * ROPE_STRIDE as usize, 12));
        assert_eq!(&i[..6], &[0, 2, 1, 1, 2, 3]);

        // Each node twice: u 0 at +r, u 1 at -r, v the node's own; the way the mean of the two segments' directions.
        let (a, b, last) = (floats(&v, 2), floats(&v, 3), floats(&v, 5));
        assert_eq!((&a[..3], &a[6..10], &b[6..10]), (&[0.0, 0.0, 1.0][..], &[0.0, 0.5, 0.05, 1.0][..], &[1.0, 0.5, -0.05, 1.0][..]));
        assert_eq!(&a[3..6], &[0.0, 0.5, 0.5], "the mean, not normalised");
        assert_eq!((&floats(&v, 0)[3..6], &last[3..6]), (&[0.0, 0.0, 1.0][..], &[0.0, 1.0, 0.0][..]), "the ends: their segment's way");
        assert_eq!((last[7], &floats(&v, 0)[10..12], &a[10..12]), (-1.0, &[1.0, 1.0][..], &[1.0, 0.0][..]));
        assert_eq!((lo, hi), ([-0.05, -0.05, -0.05], [0.05, 1.05, 1.05]));
        assert!(rope_geometry(&[[0.0; 3]], &[0.0], 0.05).is_none());
        assert!(rope_geometry(&nodes, &[0.0], 0.05).is_none(), "a v per node");
    }
}
