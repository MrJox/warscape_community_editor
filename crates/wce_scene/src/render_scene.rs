//! The shared render and editor scene: a flat set of entities with stable handles.
//!
//! Documents own the truth and publish what they show into it (one layer per open document), the renderer draws it, and picking and
//! selection map back to the document through [`SourceRef`]. It is not serialized and holds no GPU objects: models and textures are
//! named by VFS path and resolved by the renderer's caches.
//!
//! Draw order is insertion order. [`RenderScene::revision`] changes whenever entities, layers or visibility change, so the renderer
//! rebuilds its draw lists only then.

use std::sync::Arc;

use wce_foundation::math::{Float3, Float4x4};

use crate::environment::{EnvironmentParams, blend_environments};

pub type DocumentId = u32;
pub type LayerId = u32;

/// 0 is "none".
pub type EntityId = u32;

/// The element of a document an entity shows (picking -> document element).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SourceRef {
    pub doc: DocumentId,
    pub item: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A rigid model, drawn through the game's rigid shaders.
    MeshInstance,

    /// A skinned model, drawn through the game's weighted shaders with a bone palette.
    SkinnedInstance,

    /// A regular height grid.
    Terrain,

    /// A particle emitter (the weather precipitation stays with the environment for now).
    VfxEmitter,

    /// Lines and triangles: markers, polygons, boxes, grid, gizmos.
    Overlay,

    /// Declared for the cinematic editor.
    CameraRig,

    /// River ribbons and sea / lake planes, drawn by the renderer's water pass.
    Water,

    /// A projected decal, drawn by the renderer's decal pass.
    Decal,

    /// A grass model's patches, drawn by the renderer's grass pass.
    Grass,

    /// A point light, drawn by the renderer's light pass.
    PointLight,

    /// Moving ropes, drawn by the renderer's rope pass.
    Ropes,
}

/// One grass model's patches (rigidgrass, drawn instanced near the camera). Each instance is the rows of its 3x4 world matrix; the entity's
/// own matrix is not used.
#[derive(Clone, Debug, PartialEq)]
pub struct Grass {
    /// VFS path of the .rigid_model_v2.
    pub model: String,
    pub instances: std::sync::Arc<Vec<[f32; 12]>>,
}

/// A point light at the entity's origin (the game's point_light_marker.markers record): it lights the G-buffer inside its radius.
#[derive(Clone, Debug, PartialEq)]
pub struct PointLight {
    /// The tile's colour (argb(r, g, b, a) holds r, g, b, a; the alpha is not used).
    pub colour: [f32; 3],
    pub colour_scale: f32,

    /// Added to colour_scale (the floor of the animated lights).
    pub colour_min: f32,

    /// World units, as the tile stores it.
    pub radius: f32,

    /// WPLFT_SMOOTH ((1 - d / r)^2), else WPLFT_LINEAR (1 - d / r). The game draws a map's lights smooth whatever the tile says.
    pub smooth: bool,

    /// 0 none (LAT_NONE), 1 LAT_RADIUS_SIN, 2 LAT_RADIUS_SIN_SIN: the colour (not the radius) goes as colour_scale * |sin(t * speed.x +
    /// phase)| (times |sin(t * speed.y + phase)| for 2) + colour_min.
    pub animation: u8,

    /// animation_speed_scale (radians per second).
    pub speed: [f32; 2],

    /// The sine's offset in radians.
    pub phase: f32,
}

/// A projected decal: the entity's world matrix maps the unit box (-0.5 .. 0.5) onto the volume it paints, projected along its y axis. The
/// model (rigidmodels/decals/...: that box) names the textures, `<model without extension>_diffuse.dds` and `_normal.dds` / `_parallax.dds`.
#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    /// VFS path of the .rigid_model_v2.
    pub model: String,

    /// The textures repeat over the decal (by its size) instead of stretching once over it.
    pub tiled: bool,
    pub opacity: f32,

    /// The instance's `parallax_scale` (the vanilla tiles use 0.1 .. 0.15 mostly): how far a decal with a `_parallax.dds` map shifts its
    /// textures by the map's height, as the view tilts.
    pub parallax: f32,
}

/// Appended to an animation mesh's path with a bone index (`<file>#bone=K`): only the blocks bound to that bone (their material's
/// `i_matrix_index`), as stored, in the bone's frame. A building's collapse is drawn with one instance per bone.
pub const MODEL_BONE_SUFFIX: &str = "#bone=";

/// `<file>#snow`: the model as it is, its meshes marked to take the snow regions' snow (the renderer files the trees in a snowy cell
/// under it: they draw with the snow's intensity, the others with the weather's).
pub const MODEL_SNOW_SUFFIX: &str = "#snow";

/// Suffix of a model path that keeps a weighted mesh's vertices as stored, for the skinned path ([`SkinnedInstance`]).
pub const MODEL_SKINNED_SUFFIX: &str = "#skinned";

/// Suffix of a model path that is only its ropes (`Rope` materials, a chain of nodes each), drawn by `rope.hlsl`'s rigid technique: a strip
/// turned to the camera along each rope. The rope shader reads the instance's POSITION4.w as its burn: such an instance has it 0, not the
/// rigid materials' opacity (1000). The plain model leaves its ropes out.
pub const MODEL_ROPES_SUFFIX: &str = "#ropes";

/// Ropes in the entity's space (a simulated sail's, `cloth_sim`): a strip turned to the camera along each line of nodes, through `rope.hlsl`'s
/// world technique. Their nodes move every frame ([`RenderScene::update_ropes`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ropes {
    pub lines: Vec<RopeLine>,

    /// The ropes' diffuse and normal maps (VFS paths).
    pub diffuse: String,
    pub normal: String,
}

/// One rope: its nodes in order, their texture coordinates along it (one per node), and its half width (game units).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RopeLine {
    pub nodes: Vec<[f32; 3]>,
    pub v: Vec<f32>,
    pub radius: f32,
}

/// One part of a skinned instance.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedPart {
    /// VFS path of the .rigid_model_v2.
    pub model: String,

    /// rgb, and in `.w` the colour mask channel it applies to (1 to 3). 0: no tint, the mask takes the faction colours; any other: the mask's
    /// other channels stay white.
    pub tint: [f32; 4],

    /// Added to its dirt map's uv, on the axes its material asks a random tile for (the game rolls it per part of each soldier).
    pub dirt_offset: [f32; 2],

    /// The decal's textures (VFS paths of the `.dds`), for the Weighted*Decal* materials.
    pub decal_diffuse: Option<String>,
    pub decal_normal: Option<String>,

    /// The faction colour (0 to 3) each channel of the colour mask takes (`mask0..3`; by default its own).
    pub masks: [u8; 4],

    /// A part that isn't skinned (a shield, a weapon, a crest): the entry of [`SkinnedInstance::bones`] that carries it. Without one its static
    /// meshes follow their material's bone and its weighted ones are skinned; with one, only its static meshes are drawn.
    pub bone: Option<u32>,

    /// Between that bone and the model (3 x 4 rows).
    pub offset: [f32; 12],
}

/// The rows of the identity, as [`SkinnedPart::offset`].
pub const SKINNED_NO_OFFSET: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A skinned model (a unit): meshes sharing one bone palette, through the game's weighted shaders. The entity's matrix places it.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedInstance {
    /// Shared by the men who look the same: a pose a frame for thousands of them copies no path.
    pub parts: std::sync::Arc<Vec<SkinnedPart>>,

    /// Per bone the three rows of its skinning matrix (pose * inverse bind). Instances sharing the same `Arc` share one palette on the GPU.
    pub palette: std::sync::Arc<Vec<[f32; 12]>>,

    /// Per bone the three rows of its pose (model space): what carries the static parts.
    pub bones: std::sync::Arc<Vec<[f32; 12]>>,
    pub casts_shadow: bool,

    /// The material masks' colours (`rigid_faction_colours`).
    pub faction_colours: [[f32; 3]; 4],

    /// What a fight or a fire left on it.
    pub wounds: Wounds,
}

/// Blood, burns and a cut limb on a skinned instance ([`SkinnedInstance::wounds`]): none by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wounds {
    /// How bloodied it is, 0 to 1 (the blood map's threshold in the game's blood shaders).
    pub blood: f32,

    /// How charred it is, 0 to 1. A burning instance shows no blood, unless it is cut.
    pub burn: f32,

    /// The part of it that is gone.
    pub cut: Option<SkinnedCut>,
}

/// A skinned instance drawn without some of its bones: a body without the limb cut off it, or that limb alone.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedCut {
    /// Per bone, [`KEPT_BONE`] or 0 (gone, and with it the static parts it carries).
    pub weights: std::sync::Arc<Vec<f32>>,

    /// A point whose weight (its bones', by their skin weights, at most 1) is under it isn't drawn.
    pub threshold: f32,
}

/// The weight of a bone that stays ([`SkinnedCut::weights`]): the game's, so that a point with any hold on it stays whole.
pub const KEPT_BONE: f32 = 100.0;

#[derive(Clone, Debug, PartialEq)]
pub struct MeshInstance {
    /// VFS path of the .rigid_model_v2 (or one bone's blocks of it: [`MODEL_BONE_SUFFIX`]).
    pub model: String,
    pub casts_shadow: bool,

    /// Use the file's LODs by camera distance and skip it when it is too small to see (the sample map keeps LOD 0 always).
    pub lod: bool,

    /// Per-instance pixel shader inputs of rigidcommon (POSITION4..7); [`DEFAULT_INSTANCE_PARAMS`] is the engine's default.
    pub p4: [f32; 4],
    pub p5: [f32; 4],
    pub p6: [f32; 4],
    pub p7: [f32; 4],

    /// On fire (the engine's render flag 0x200): drawn with its material's fire shader, charred by POSITION6.x (the burn amount).
    pub burning: bool,

    /// Its material masks' colours (`rigid_faction_colours`), a faction's (a campaign army's banner, a settlement's flags); none: white.
    pub faction_colours: Option<FactionColours>,

    /// A vertex cloth (a ship's cloth flag): its model's `Cloth` block drawn where its particles are this frame, with its own textures.
    pub cloth: Option<ClothFrame>,
}

/// A vertex cloth's frame (`RIGID_VERTEX_CLOTH_MESH`, docs/re/cloth.md, "Cloth flags"): the game writes the particles into the vertex buffer
/// every frame, vertex i and its back face's copy i + n at particle i, and keeps the normals and tangents at rest.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothFrame {
    /// Where its particles are (model space).
    pub positions: Arc<Vec<[f32; 3]>>,

    /// Its diffuse replaced by this picture (a faction flag's, composed).
    pub diffuse: Option<Arc<RgbaImage>>,

    /// Its colour mask replaced by this texture (a unit flag's).
    pub mask: Option<String>,
}

/// A picture made by the editor (sRGB RGBA8, rows top to bottom), told from others by its key: two with the same key are the same.
#[derive(Clone, Debug)]
pub struct RgbaImage {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl PartialEq for RgbaImage {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

/// A mesh instance's material masks' colours (`rigid_faction_colours`, linear).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FactionColours {
    pub colours: [[f32; 3]; 4],

    /// On its model's flags only (`GpuMesh::flag`), the rest white: a settlement's walls (capture V2: the walls white, their flags the
    /// owner's).
    pub flags_only: bool,
}

/// POSITION4..7 of an instance with nothing special: zero, except the opacity in POSITION4.w. rigidstandard's gbuffer_alpha_test multiplies
/// the diffuse alpha by floor(w) * 0.001 before testing it against 0.5, so 0 there discards every pixel of alpha-tested meshes; 1000 is opaque.
pub const DEFAULT_INSTANCE_PARAMS: [f32; 16] = [0.0, 0.0, 0.0, 1000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];

impl Default for MeshInstance {
    fn default() -> Self {
        let p = |i: usize| std::array::from_fn(|k| DEFAULT_INSTANCE_PARAMS[i * 4 + k]);
        Self {
            model: String::new(),
            casts_shadow: true,
            lod: false,
            p4: p(0),
            p5: p(1),
            p6: p(2),
            p7: p(3),
            burning: false,
            faction_colours: None,
            cloth: None,
        }
    }
}

/// A colour image over the terrain (the tile tool's baked ground colour): it replaces the tiled diffuse. It covers the world rectangle
/// `[x0, x0 + w_m] x [z0, z0 + h_m]` (before the entity's transform), sRGB RGBA8, rows along +z. `id` changes with the content.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainSkin {
    pub x0: f64,
    pub z0: f64,
    pub w_m: f64,
    pub h_m: f64,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub id: u64,

    /// `rgba` differs from that of the skin id given only in this rectangle of pixels (x0, y0, x1, y1; end exclusive): a dab of a ground
    /// types stroke, written into the patches' pieces of it by a renderer that has that id's skin (the geometry is kept).
    pub dirty: Option<(u64, [u32; 4])>,
}

impl Default for TerrainSkin {
    fn default() -> Self {
        Self { x0: 0.0, z0: 0.0, w_m: 1.0, h_m: 1.0, w: 0, h: 0, rgba: vec![], id: 0, dirty: None }
    }
}

/// An RGBA8 image of the terrain material, row 0 at the rectangle's lowest z (u along +x).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainImage {
    pub w: u32,
    pub h: u32,

    /// Shared: a height stroke only replaces the normal map.
    pub rgba: Option<Arc<Vec<u8>>>,
}

/// The game's own terrain colour pipeline: the per-tile maps and the texture set its shaders (rigidterrain ps30_blend and
/// ps30_terrain_to_gbuffer_ss) read, in the layout of BOB's blend.dds / index.dds / normal.dds. Texture slot = 4 * group + variation
/// of the tile entry's TEXTURE_GROUP (red, green, blue, alpha).
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainMaterial {
    /// `blend` holds the ground's colour itself (square roots of linear colour, the mid-distance strength in alpha; a map context's ground
    /// ring), drawn without the climate's texture arrays: `index`, `diffuse` and `normal_tex` are empty.
    pub baked: bool,

    /// The rectangle the maps cover (the tile with its border), in the terrain entity's frame: the entity's rotation about y and its
    /// translation place it, not its scale (the tile tool's z scale is already in it); the blend shader turns the maps with the rotation.
    pub x0: f64,
    pub z0: f64,
    pub x1: f64,
    pub z1: f64,

    /// The vertical extent of the box that draws it, around the terrain's own heights (the renderer adds the entity's lift and the LF under it).
    pub y0: f64,
    pub y1: f64,

    /// r g b a = the weights of the four groups (sum 1).
    pub blend: TerrainImage,

    /// r g b a = per group the selector of its four variations: (weighted mean variation) / 3.
    pub index: TerrainImage,

    /// .a = x, .g = z of the surface normal * 0.5 + 0.5 (the two-channel normal the shader reads as .wy); follows the heights.
    pub normal: TerrainImage,

    /// .r = the tile's weight where tiles overlap (the game's final_alpha: it feathers a tile's border into its neighbours'); none is 1
    /// everywhere.
    pub alpha: TerrainImage,

    /// Changes when `normal` does (the rest of the material is reused then).
    pub normal_id: u64,

    /// `normal` differs from that of the normal id given only in this rectangle of pixels (x0, y0, x1, y1; end exclusive): a dab of a
    /// height stroke, written there by a renderer that has that id's map.
    pub normal_dirty: Option<(u64, [u32; 4])>,

    /// Changes when `blend` and `index` do (a paint stroke).
    pub blend_id: u64,

    /// The maps differ from those of the blend id given only in this rectangle of pixels (x0, y0, x1, y1; end exclusive): a renderer that
    /// has that id's maps writes the rectangle (a dab of a stroke) instead of the whole maps.
    pub blend_dirty: Option<(u64, [u32; 4])>,

    /// Pack paths per slot; empty is a neutral slice.
    pub diffuse: [String; 16],
    pub normal_tex: [String; 16],

    /// Metres per repeat per group (g_blend_pixel_scale_array[].x), its .y, and .z (mid_distance_strength).
    pub pixel_scale: [f32; 4],
    pub outfield_scale: [f32; 4],
    pub mid_strength: [f32; 4],

    /// s_light_params per slot.
    pub smoothness: [f32; 16],
    pub reflectivity: [f32; 16],

    /// The climate's medium_detail_map_colour / _normal.
    pub detail_colour: String,
    pub detail_normal: String,

    /// A campaign tile: the terrain resolve runs with `g_is_campaign` (the campaign map has no snow on the ground from the weather).
    pub campaign: bool,

    /// Three Kingdoms' ground as its own blend pass (`ps40_blend8_battle`) takes it; the fields above have it in Attila's form, for a
    /// renderer without that pass.
    pub three_kingdoms: Option<Arc<TkGround>>,

    /// Changes with the content.
    pub id: u64,
}

/// A 3K tile's ground as its blend pass (`rigidterrain`'s `ps40_blend8_battle`) reads it in a RenderDoc capture of a battle: its blend maps
/// (the eight textures' weights, r g b a of each) and per texture its slice of the battle's arrays and its row of
/// `g_blend_pixel_scale_array` (the instance's TEXCOORD0/1 and TEXCOORD5/6).
#[derive(Clone, Debug, PartialEq)]
pub struct TkGround {
    pub blend0: TerrainImage,
    pub blend1: TerrainImage,
    pub slices: [u32; 8],
    pub params: [u32; 8],

    /// The tile's own `normal.dds` and `overlay_color.dds` (the blend's `t_normal_map` / `t_overlay_color_map`), as the files are. Without
    /// the first the material's `normal` is taken (a tile whose heights were edited).
    pub normal_dds: Option<Arc<Vec<u8>>>,
    pub overlay_dds: Option<Arc<Vec<u8>>>,

    /// The climate's mid-distance detail maps (pack paths; empty: none): `t_mid_distance_detail_map_colour` /
    /// `t_mid_distance_normal_roughness_occlusion`.
    pub detail_colour: String,
    pub detail_normal: String,

    /// The battle's arrays as they were when this tile was added (they only grow: the newest any tile holds has every slice).
    pub array: Arc<TkArray>,
}

/// The battle's texture arrays and its rows of blend parameters. `id`: this snapshot's own in the process, higher than an older one's.
#[derive(Debug, Default, PartialEq)]
pub struct TkArray {
    /// Per slice a base colour and a normal / roughness / occlusion file.
    pub slices: Vec<(String, String)>,

    /// Per row `g_blend_pixel_scale_array`'s four floats (near repeat m, far repeat m, mid-distance strength, 0), then
    /// `g_near_and_mid_distance_params`' four.
    pub params: Vec<[f32; 8]>,
    pub id: u64,
}

impl Default for TerrainMaterial {
    fn default() -> Self {
        Self {
            x0: 0.0,
            z0: 0.0,
            x1: 1.0,
            z1: 1.0,
            y0: -100.0,
            y1: 1000.0,
            baked: false,
            blend: TerrainImage::default(),
            index: TerrainImage::default(),
            alpha: TerrainImage::default(),
            normal: TerrainImage::default(),
            normal_id: 0,
            normal_dirty: None,
            blend_id: 0,
            three_kingdoms: None,
            blend_dirty: None,
            diffuse: Default::default(),
            normal_tex: Default::default(),
            pixel_scale: [40.1; 4],
            outfield_scale: [1200.1; 4],
            mid_strength: [1.0; 4],
            smoothness: [0.0; 16],
            reflectivity: [0.0; 16],
            detail_colour: String::new(),
            detail_normal: String::new(),
            campaign: false,
            id: 0,
        }
    }
}

/// A regular grid of heights: vertex (i, j) is at x = origin_x + i * step, z = origin_z + j * step, y = heights[j * nx + i] (before the
/// entity's world transform, which may turn it about y). The interim material tiles one diffuse texture every `tile_metres` and shades with
/// the game's rigid G-buffer shader.
#[derive(Clone, Debug, PartialEq)]
pub struct Terrain {
    pub nx: i32,
    pub nz: i32,
    pub origin_x: f32,
    pub origin_z: f32,
    pub step: f32,

    /// nx * nz; empty is flat at 0. The tile's own (high-frequency) heights; the placements of one tile share the buffer, and the renderer
    /// keeps one copy of its geometry per buffer.
    pub heights: Arc<Vec<f32>>,
    pub diffuse: String,
    pub tile_metres: f32,

    /// Receiver only.
    pub casts_shadow: bool,

    /// A material terrain that casts no shadow (a campaign map's distant blocks: hundreds of them, past where the cascades reach).
    pub no_shadow: bool,

    /// Patches of 64 x 64 cells switch to coarser index buffers with distance.
    pub lod: bool,

    /// Cells along each edge of the grid that a coarser stride keeps at full resolution across the edge (a map context's tile: its
    /// skirt and the border it overlaps its neighbours with), 0 for none. Coarse over them, a block spread the skirt's drop inward.
    pub rim: i32,

    /// When set, each patch gets its piece of this image instead of the tiled diffuse (the debug views of the tile maps).
    pub skin: Option<Arc<TerrainSkin>>,

    /// When set, the ground is drawn by the game's terrain shaders (the legacy patches stay for picking, shadows and the environment cube).
    pub material: Option<Arc<TerrainMaterial>>,

    /// When set, the game's terrain shaders add this map's low-frequency heights to `heights` by world position (as the game adds its
    /// map-wide LF to a tile's own), and its normals to the material's.
    pub lf: Option<Arc<LfMap>>,

    /// Also as the legacy patches (picking, the environment cube, a scene without the material pass); a map context's ground is not.
    pub legacy: bool,

    /// A custom-mesh tile's geometry (the cliffs): with the material, drawn by the game's custom terrain shaders instead of the height
    /// patches (the game's tile has no patches then), on the LF as they are.
    pub custom: Option<Arc<CustomTerrainMesh>>,

    /// A campaign map's sea tile on the sea's LF: drawn by the game's sea geometry pass (`ps_sea_geom`: one texture, an up normal) after
    /// the terrain's, not by the terrain's own passes (its blend, its resolve).
    pub sea_floor: bool,

    /// Its material's blend box is another entity's, which covers it: none of its own (a campaign cliff's floor, under its tile's box:
    /// drawn by both, the tile's layers weighed twice against the cliff's own albedo, and the ground's colour came through on the cliff
    /// faces; capture F, the game's one box a tile).
    pub no_blend_box: bool,

    /// Triangles under which Three Kingdoms' ground is left out, so that what is lower than it is seen: a city's canals. In world
    /// coordinates, as a [`Water`]'s vertices; they lie a little over the ground, which still covers them where it is in front.
    pub cuts: Arc<Vec<[Float3; 3]>>,

    /// Change it when the heights or the texture change: the renderer rebuilds the mesh.
    pub version: u64,
}

/// A custom-mesh tile's mesh (`custom_mesh.cs2` in the kit, BOB's `custom_mesh.rigid_model_v2` in the packs: material type CustomTerrain).
/// The game's `vs30_custom_geom` draws a vertex at (x, 2 y, -z) of its position (game units), on the LF like the terrain's patches; its
/// tile's frame has z towards the map's south, the scene's towards the north: in the scene a vertex is at (x, CUSTOM_TERRAIN_Y * y,
/// depth + z) of its tile's frame (the map's placements say so: a cliff's plateau meets the land tiles south of it, its foot the sea's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomTerrainMesh {
    /// Unique per mesh (the renderer keeps its buffers by it).
    pub id: u64,

    /// The levels of detail, finest first; each is drawn up to its distance from the eye (scene units), the last beyond.
    pub lods: Vec<CustomTerrainLod>,

    /// The albedo texture (`s_albedo_map`, a pack path).
    pub albedo: String,

    /// The tile's extent along z (scene units).
    pub depth: f32,

    /// The drawn mesh's box in the tile's frame (scene units, before the LF): min x y z, max x y z.
    pub bounds: [f32; 6],

    /// Scene units per unit of a vertex's stored y ([`CUSTOM_TERRAIN_Y`]; Rome 2's campaign cliffs twice that,
    /// `MapFacts::campaign_custom_y_milli`).
    pub y_scale: f32,
}

impl CustomTerrainMesh {
    /// The mesh with its stored y taken `y_scale` scene units a unit (its box's y too).
    #[must_use]
    pub fn with_y_scale(mut self, y_scale: f32) -> Self {
        let k = y_scale / self.y_scale;
        let (lo, hi) = (self.bounds[1] * k, self.bounds[4] * k);
        (self.bounds[1], self.bounds[4]) = (lo.min(hi), lo.max(hi));
        self.y_scale = y_scale;
        self
    }
}

/// Scene units per unit of a custom terrain vertex's stored y. ASSUMPTION: the stored x, z are scene units (a 2 x 2 tile's mesh spans
/// 0 .. 256) and y is too, the shader's doubling being what the game's rows do to x and z (scene -> game units): the packed tile's
/// `hf_height_map.data` (gameplay heights, game units, a sample a scene unit) is 2 y.
pub const CUSTOM_TERRAIN_Y: f32 = 1.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomTerrainLod {
    pub distance: f32,
    pub vertices: Arc<Vec<CustomTerrainVertex>>,
    pub indices: Arc<Vec<u32>>,
}

/// A vertex as the game's CustomTerrain vertex holds it: the position as stored, the normal and the material weight as the bytes of
/// `N0` (z, y, x of `n * 0.5 + 0.5`, then the weight: the shader reads them swizzled), the texture coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CustomTerrainVertex {
    pub position: [f32; 3],
    pub normal: [u8; 4],

    /// The bytes of `N1` and `N2`, BOB's tangent frame (the directions of the normal map's x and y on the mesh): Rome 2's
    /// `ps30_custom_geom_mat` turns its normal map by them. [`CUSTOM_FLAT_FRAME`] where the source has none (the kit's CS2).
    pub frame: [u8; 8],
    pub uv: [f32; 2],
}

/// `N1` and `N2` of a vertex without a tangent frame: a flat unit vector (+z) with weight 0 each.
pub const CUSTOM_FLAT_FRAME: [u8; 8] = [255, 127, 127, 0, 255, 127, 127, 0];

impl Default for Terrain {
    fn default() -> Self {
        Self {
            nx: 2,
            nz: 2,
            origin_x: -1.0,
            origin_z: -1.0,
            step: 2.0,
            heights: Arc::default(),
            diffuse: "terrain/textures/battle/default/grass/0_su_diffuse.dds".to_owned(),
            tile_metres: 8.0,
            casts_shadow: false,
            no_shadow: false,
            lod: false,
            rim: 0,
            skin: None,
            material: None,
            lf: None,
            legacy: true,
            custom: None,
            sea_floor: false,
            no_blend_box: false,
            cuts: Arc::default(),
            version: 0,
        }
    }
}

/// An LF map's samples, shared by every terrain on the map and edited in place (the Terrain tool's brushes): a revision that moves with
/// every edit and the samples changed since the renderer last took them (`take_dirty`), so that it updates only those on the GPU.
///
/// Its own samples, or a map's shared grid (`SampleGrid`: the Terrain tool's model edits them, the scene reads them; a campaign map's
/// 375 MB once instead of three times), read rows upside down when the map's rows run the other way (the LF's row 0 is its north edge,
/// the scene's sample row 0 its lowest z).
#[derive(Debug)]
pub struct LfSamples {
    store: LfStore,
    revision: std::sync::atomic::AtomicU64,
    dirty: std::sync::Mutex<Option<[i32; 4]>>,

    /// What each of the last edits changed, the newest last.
    log: std::sync::Mutex<std::collections::VecDeque<[i32; 4]>>,
}

/// How many edits the samples remember: more than come between two frames.
const LF_LOG_LIMIT: usize = 256;

fn joined(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

#[derive(Debug)]
enum LfStore {
    Own(std::sync::RwLock<Vec<u16>>),
    Shared { grid: Arc<wce_foundation::samples::SampleGrid>, flip: bool },
}

impl Default for LfSamples {
    fn default() -> Self {
        Self {
            store: LfStore::Own(std::sync::RwLock::default()),
            revision: Default::default(),
            dirty: Default::default(),
            log: Default::default(),
        }
    }
}

/// The samples to read, row by row as the map has them (`LfMap::nx` a row): indexed like a slice.
pub enum LfRead<'a> {
    Own(std::sync::RwLockReadGuard<'a, Vec<u16>>),
    Shared { v: wce_foundation::samples::GridRead<'a>, w: usize, h: usize, flip: bool },
}

impl LfRead<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::Own(v) => v.len(),
            Self::Shared { v, .. } => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Sample row `j` (`nx` samples a row: the map's).
    pub fn row(&self, j: usize, nx: usize) -> &[u16] {
        match self {
            Self::Own(v) => &v[j * nx..(j + 1) * nx],
            Self::Shared { v, w, h, flip } => {
                let r = if *flip { h - 1 - j } else { j };
                &v[r * w..(r + 1) * w]
            }
        }
    }
}

impl std::ops::Index<usize> for LfRead<'_> {
    type Output = u16;

    fn index(&self, k: usize) -> &u16 {
        match self {
            Self::Own(v) => &v[k],
            Self::Shared { v, w, h, flip } => {
                if *flip {
                    let (j, i) = (k / w, k % w);
                    &v[(h - 1 - j) * w + i]
                } else {
                    &v[k]
                }
            }
        }
    }
}

impl LfSamples {
    pub fn new(values: Vec<u16>) -> Arc<Self> {
        Arc::new(Self { store: LfStore::Own(std::sync::RwLock::new(values)), ..Default::default() })
    }

    /// A map's shared samples, its rows read upside down when `flip`.
    pub fn shared(grid: Arc<wce_foundation::samples::SampleGrid>, flip: bool) -> Arc<Self> {
        Arc::new(Self { store: LfStore::Shared { grid, flip }, ..Default::default() })
    }

    /// Whether these are `grid`'s samples.
    pub fn shares(&self, grid: &Arc<wce_foundation::samples::SampleGrid>) -> bool {
        matches!(&self.store, LfStore::Shared { grid: g, .. } if Arc::ptr_eq(g, grid))
    }

    /// The samples, row by row (`LfMap::nx` a row).
    pub fn read(&self) -> LfRead<'_> {
        match &self.store {
            LfStore::Own(v) => LfRead::Own(v.read().unwrap_or_else(std::sync::PoisonError::into_inner)),
            LfStore::Shared { grid, flip } => {
                LfRead::Shared { v: grid.read(), w: grid.width() as usize, h: grid.height() as usize, flip: *flip }
            }
        }
    }

    /// Changes samples: `f` gets them all (row by row, `nx` a row); `rect` (i0, j0, i1, j1, end exclusive) is what it changed. Samples of
    /// their own only (a shared grid is changed by its owner, then [`Self::touched`]).
    pub fn edit(&self, rect: [i32; 4], f: impl FnOnce(&mut [u16])) {
        if let LfStore::Own(v) = &self.store {
            let mut v = v.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            f(&mut v);
        }

        self.touched(rect);
    }

    /// Samples changed by their owner (i0, j0, i1, j1, end exclusive; the map's rows): the revision moves on, the renderer updates them.
    pub fn touched(&self, rect: [i32; 4]) {
        let mut d = self.dirty.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *d = Some(d.map_or(rect, |o| joined(o, rect)));
        let mut log = self.log.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if log.len() == LF_LOG_LIMIT {
            log.pop_front();
        }
        log.push_back(rect);
        self.revision.fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Moves on with every edit (0: never edited).
    pub fn revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The rectangle of the samples changed since a revision (i0, j0, i1, j1, end exclusive; empty: none), and the revision they are at now;
    /// no rectangle: it is not remembered, any may have.
    pub fn changed_since(&self, revision: u64) -> (Option<[i32; 4]>, u64) {
        let log = self.log.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = self.revision();
        let edits = now.checked_sub(revision).and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= log.len());
        (edits.map(|n| log.iter().rev().take(n).copied().reduce(joined).unwrap_or_default()), now)
    }

    /// The samples changed since the last call (i0, j0, i1, j1, end exclusive).
    pub fn take_dirty(&self) -> Option<[i32; 4]> {
        self.dirty.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }
}

/// A map's low-frequency heights in world space (the game's `t_low_res_height_map`): sample (i, j) at x = x0 + i * step, z = z0 + j * dz()
/// (`step_z`, else `step`), its height `values[j * nx + i] / 65535 * scale - offset` (scene units), bilinear between samples and clamped
/// at the edges.
#[derive(Clone, Debug, Default)]
pub struct LfMap {
    pub x0: f32,
    pub z0: f32,
    pub step: f32,

    /// The z step when it is not `step` (0: `step`): a campaign map's LF in the game's world, 2 / sqrt 3 longer north to south.
    pub step_z: f32,
    pub nx: i32,
    pub nz: i32,

    /// The samples (shared: an edit shows on every terrain on the map).
    pub values: Arc<LfSamples>,
    pub scale: f32,
    pub offset: f32,

    /// Its normals as the blend shader reads `s_lf_normal_map`: at uv = (x, -z) / `normal_world`, wrapping (the image is the map's normals
    /// laid around a torus of that size); .a = x, .g = -z of the unit normal * 0.5 + 0.5. `normal_k` samples a side of a texel. The image is
    /// as the map was made: the renderer works out the texels of edited samples itself (`normal_texel`).
    pub normal: TerrainImage,
    pub normal_world: [f32; 2],
    pub normal_k: i32,

    /// Changes with the content (an edit in place keeps it: `values`' revision says).
    pub id: u64,
}

/// Two LF maps are the same map (their samples are compared by what they are, not by value).
impl PartialEq for LfMap {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id && Arc::ptr_eq(&self.values, &o.values)
    }
}

impl LfMap {
    /// The z step (`step_z`, else `step`).
    pub fn dz(&self) -> f32 {
        if self.step_z > 0.0 { self.step_z } else { self.step }
    }

    fn value_in(&self, v: &LfRead<'_>, i: i32, j: i32) -> f32 {
        f32::from(v[(j.clamp(0, self.nz - 1) * self.nx + i.clamp(0, self.nx - 1)) as usize])
    }

    /// The height at a world point (scene units), from the samples `v` (a `values.read()`).
    pub fn height_in(&self, v: &LfRead<'_>, x: f32, z: f32) -> f32 {
        if self.nx < 1 || self.nz < 1 || v.is_empty() {
            return -self.offset;
        }

        let fi = ((x - self.x0) / self.step).clamp(0.0, (self.nx - 1) as f32);
        let fj = ((z - self.z0) / self.dz()).clamp(0.0, (self.nz - 1) as f32);
        let (i, j) = (fi.floor() as i32, fj.floor() as i32);
        let (u, t) = (fi - i as f32, fj - j as f32);
        let a = self.value_in(v, i, j) + (self.value_in(v, i + 1, j) - self.value_in(v, i, j)) * u;
        let b = self.value_in(v, i, j + 1) + (self.value_in(v, i + 1, j + 1) - self.value_in(v, i, j + 1)) * u;
        (a + (b - a) * t) / 65535.0 * self.scale - self.offset
    }

    /// The height at a world point (scene units).
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        self.height_in(&self.values.read(), x, z)
    }

    /// The lowest and highest height over a world rectangle (its samples and the ones around it).
    pub fn range(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> (f32, f32) {
        let values = self.values.read();
        if self.nx < 1 || self.nz < 1 || values.is_empty() {
            return (-self.offset, -self.offset);
        }

        let i = |x: f32| (((x - self.x0) / self.step).floor() as i32).clamp(0, self.nx - 1);
        let j = |z: f32| (((z - self.z0) / self.dz()).floor() as i32).clamp(0, self.nz - 1);
        let (i0, i1) = (i(x0.min(x1)), (i(x0.max(x1)) + 1).min(self.nx - 1));
        let (j0, j1) = (j(z0.min(z1)), (j(z0.max(z1)) + 1).min(self.nz - 1));
        let (mut lo, mut hi) = (u16::MAX, 0u16);
        for jj in j0..=j1 {
            for &v in &values.row(jj as usize, self.nx as usize)[i0 as usize..=i1 as usize] {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }

        let h = |v: u16| f32::from(v) / 65535.0 * self.scale - self.offset;
        (h(lo), h(hi))
    }

    /// The ground whose heights read the samples `rect` (i0, j0, i1, j1, end exclusive): x0, z0, x1, z1 (without end past the map's edge,
    /// where the edge's samples go on; nothing for no samples).
    pub fn reach(&self, [i0, j0, i1, j1]: [i32; 4]) -> [f32; 4] {
        if i0 >= i1 || j0 >= j1 {
            return [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        }

        let lo = |i: i32, at: f32, step: f32| if i <= 0 { f32::MIN } else { at + (i - 1) as f32 * step };
        let hi = |i: i32, n: i32, at: f32, step: f32| if i >= n { f32::MAX } else { at + i as f32 * step };
        [lo(i0, self.x0, self.step), lo(j0, self.z0, self.dz()), hi(i1, self.nx, self.x0, self.step), hi(j1, self.nz, self.z0, self.dz())]
    }

    /// The normal map's size in texels (`normal_k` samples a side of one).
    pub fn normal_size(&self) -> (i32, i32) {
        let k = self.normal_k.max(1);
        ((self.nx + k - 1) / k, (self.nz + k - 1) / k)
    }

    /// Texel (c, r) of the normal map from the samples `v`: its centre wraps to a point of the map (x = u * world, z = -v * world, give or
    /// take whole turns), the normal from the heights' central differences one texel apart; RGBA bytes as `normal` holds them.
    pub fn normal_texel(&self, v: &LfRead<'_>, c: i32, r: i32) -> [u8; 4] {
        let k = self.normal_k.max(1);
        let (w, h) = self.normal_size();
        let (s, sz) = (self.step * k as f32, self.dz() * k as f32);
        let (wx, wz) = (w as f32 * s, h as f32 * sz);
        let (u, t) = ((c as f32 + 0.5) / w as f32, (r as f32 + 0.5) / h as f32);
        let x = self.x0 + (u * wx - self.x0).rem_euclid(wx);
        let z = self.z0 + (-t * wz - self.z0).rem_euclid(wz);
        let dx = (self.height_in(v, x + s, z) - self.height_in(v, x - s, z)) / (2.0 * s);
        let dz = (self.height_in(v, x, z + sz) - self.height_in(v, x, z - sz)) / (2.0 * sz);
        let l = (dx * dx + dz * dz + 1.0).sqrt();
        let q = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
        [255, q(dz / l), 0, q(-dx / l)]
    }

    /// The normal map's texel column and row that a sample (i, j) lies in.
    pub fn normal_texel_of(&self, i: i32, j: i32) -> (i32, i32) {
        let k = self.normal_k.max(1);
        let (w, h) = self.normal_size();
        let (s, sz) = (self.step * k as f32, self.dz() * k as f32);
        let (wx, wz) = (w as f32 * s, h as f32 * sz);
        let (x, z) = (self.x0 + i as f32 * self.step, self.z0 + j as f32 * self.dz());
        (((x.rem_euclid(wx) / s) as i32).clamp(0, w - 1), (((-z).rem_euclid(wz) / sz) as i32).clamp(0, h - 1))
    }
}

impl Terrain {
    /// A flat square of two triangles.
    pub fn flat(half_size: f32, diffuse: &str, tile_metres: f32) -> Self {
        Self {
            origin_x: -half_size,
            origin_z: -half_size,
            step: half_size * 2.0,
            diffuse: diffuse.to_owned(),
            tile_metres,
            ..Default::default()
        }
    }

    pub fn height_at(&self, i: i32, j: i32) -> f32 {
        if self.heights.is_empty() { 0.0 } else { self.heights[j as usize * self.nx as usize + i as usize] }
    }

    /// The ground's height at a world point under the entity's world matrix (its own heights plus the LF map's), `None` off its grid.
    pub fn ground_at(&self, world: &Float4x4, x: f32, z: f32) -> Option<f32> {
        match &self.lf {
            Some(lf) => self.ground_in(world, x, z, Some(&lf.values.read())),
            None => self.ground_in(world, x, z, None),
        }
    }

    /// [`Self::ground_at`] with its LF map's samples read already (`lf`: a `values.read()` of [`Self::lf`]; many lookups in a row take
    /// the lock once, not once a point from every thread).
    pub fn ground_in(&self, world: &Float4x4, x: f32, z: f32, lf: Option<&LfRead<'_>>) -> Option<f32> {
        // The inverse of the matrix's xz part (a turn about y and a scale).
        let m = &world.m;
        let (a, b, c, d) = (m[0][0], m[0][2], m[2][0], m[2][2]);
        let det = a * d - b * c;
        if det.abs() < 1e-12 || self.nx < 2 || self.nz < 2 {
            return None;
        }

        let (px, pz) = (x - m[0][3], z - m[2][3]);
        let (lx, lz) = ((d * px - b * pz) / det, (a * pz - c * px) / det);
        let (fi, fj) = ((lx - self.origin_x) / self.step, (lz - self.origin_z) / self.step);
        if fi < 0.0 || fj < 0.0 || fi > (self.nx - 1) as f32 || fj > (self.nz - 1) as f32 {
            return None;
        }

        let (i, j) = ((fi.floor() as i32).min(self.nx - 2).max(0), (fj.floor() as i32).min(self.nz - 2).max(0));
        let (u, v) = (fi - i as f32, fj - j as f32);
        let h = |a: i32, b: i32| self.height_at(a, b);
        let local = (h(i, j) * (1.0 - u) + h(i + 1, j) * u) * (1.0 - v) + (h(i, j + 1) * (1.0 - u) + h(i + 1, j + 1) * u) * v;
        let lf = match (&self.lf, lf) {
            (Some(map), Some(v)) => map.height_in(v, x, z),
            (Some(map), None) => map.height_at(x, z),
            (None, _) => 0.0,
        };

        Some(local * m[1][1] + m[1][3] + lf)
    }
}

/// A placed effect: `vfx/<effect>.xml` at the entity's world matrix (rotation and position), drawn by the particle system.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VfxEmitter {
    pub effect: String,

    /// The effect's scale (the tile's scale / unit_scale, as BOB writes the markers).
    pub scale: f32,

    /// The triangles (three points, metres, in the entity's frame) its emitters that emit from a mesh (`AllowEmitFromMesh`) spawn on: a
    /// building's `VOLUMETRIC_EFFECT` (the particle system's mesh emission).
    pub mesh: Option<EmitMesh>,

    /// Started by an event rather than placed (a building's collapse or the bursts of its new level): its emitters end at their
    /// `LifeTime` even where the effect says `InfiniteLife`, as the effects other effects start do (wce_render's particles,
    /// docs/re/buildings.md "Collapses between levels").
    pub started: bool,
}

/// Triangles an effect emits from: per triangle its three points (x y z each).
pub type EmitMesh = std::sync::Arc<Vec<[f32; 9]>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayVertex {
    pub p: Float3,

    /// 0xAABBGGRR as a little-endian u32, i.e. bytes r, g, b, a.
    pub rgba: u32,
}

/// The entries of a scene's overlay colour table (`RenderScene::overlay_slots`).
pub const OVERLAY_SLOTS: usize = 256;

/// A vertex colour that stands for an entry of the scene's overlay colour table, read when it is drawn: what uses one changes colour by
/// the table alone, without touching its geometry. Alpha 0 and these green and blue bytes (the overlay shader's `SLOT_`) say so: such a
/// vertex would otherwise not show. Keep the colour as it is: a changed alpha turns it into a plain colour.
pub fn overlay_slot(slot: usize) -> u32 {
    debug_assert!(slot < OVERLAY_SLOTS);
    slot as u32 | 0xAB << 8 | 0xCD << 16
}

/// An overlay colour from 0..1 channels.
pub fn overlay_colour(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let q = |v: f32| {
        if v <= 0.0 {
            0
        } else if v >= 1.0 {
            255
        } else {
            (v * 255.0 + 0.5) as u32
        }
    };
    q(r) | (q(g) << 8) | (q(b) << 16) | (q(a) << 24)
}

/// A flat shape (x, z in the world) painted on whatever surface the view shows at its place: the ground, a wall, a roof, a tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceShape {
    /// A convex four-sided area in either direction (a triangle: its last corner twice). It tints the surface: the colour at the brightness
    /// the picture has there, shadows and detail kept (the other shapes keep their own colour).
    Fill { corners: [[f32; 2]; 4], rgba: u32 },

    /// A straight stretch of an edge, `half` metres to each side: `middle` along its middle, fading to nothing at its sides, and a line at
    /// least a pixel wide along it. It is cut at each end along `across` (from the end to its left: the normal, or a turn's mitre), so
    /// that stretches sharing an end and its `across` meet without a gap or an overlap.
    Ribbon { ends: [[f32; 2]; 2], across: [[f32; 2]; 2], half: f32, middle: u32, line: u32 },

    /// At least a pixel wide.
    Disc { centre: [f32; 2], radius: f32, rgba: u32 },
}

/// An immediate-style batch: `lines` are vertex pairs (1 px wide), `triangles` vertex triples (alpha blended).
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub lines: Vec<OverlayVertex>,
    pub triangles: Vec<OverlayVertex>,

    /// Painted on the visible surfaces, under the overlays' lines and triangles (the entity's transform does not move them; never picked).
    pub surface: Vec<SurfaceShape>,

    /// Against the scene depth; false draws on top.
    pub depth_test: bool,

    /// Picked in screen space (distance to a line, inside a triangle).
    pub pickable: bool,

    /// Not shown: drawn only into the selection outline's mask. The shapes that stand for selected items without a mesh of their own (a
    /// tile's markers), which the outline goes around like a selected mesh.
    pub selection_mask: bool,

    /// The renderer keeps it in a GPU buffer of its own (as it does any big overlay): changing, adding or removing it writes only that
    /// buffer, not the one the other overlays share. For an overlay made in pieces that come and go (the building technology's map cells).
    pub own_buffer: bool,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            lines: vec![],
            triangles: vec![],
            surface: vec![],
            depth_test: true,
            pickable: true,
            selection_mask: false,
            own_buffer: false,
        }
    }
}

impl Overlay {
    /// Whether nothing of it is drawn.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.triangles.is_empty() && self.surface.is_empty()
    }

    pub fn line(&mut self, a: Float3, b: Float3, rgba: u32) {
        self.lines.push(OverlayVertex { p: a, rgba });
        self.lines.push(OverlayVertex { p: b, rgba });
    }

    pub fn triangle(&mut self, a: Float3, b: Float3, c: Float3, rgba: u32) {
        self.triangles.extend([a, b, c].map(|p| OverlayVertex { p, rgba }));
    }

    /// A triangle with a colour per corner (blended across it; table entries too, `overlay_slot`).
    pub fn triangle_colours(&mut self, p: [Float3; 3], rgba: [u32; 3]) {
        self.triangles.extend((0..3).map(|i| OverlayVertex { p: p[i], rgba: rgba[i] }));
    }

    /// A box's six faces as triangles.
    pub fn box_solid(&mut self, lo: Float3, hi: Float3, rgba: u32) {
        let c = |i: usize| {
            Float3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z })
        };
        for [a, b, d, e] in [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]] {
            self.triangle(c(a), c(b), c(d), rgba);
            self.triangle(c(a), c(d), c(e), rgba);
        }
    }

    pub fn box_wire(&mut self, lo: Float3, hi: Float3, rgba: u32) {
        self.box_wire_transformed(&Float4x4::IDENTITY, lo, hi, rgba);
    }

    /// An oriented box: its corners go through `m`.
    pub fn box_wire_transformed(&mut self, m: &Float4x4, lo: Float3, hi: Float3, rgba: u32) {
        let c = [
            Float3::new(lo.x, lo.y, lo.z),
            Float3::new(hi.x, lo.y, lo.z),
            Float3::new(hi.x, lo.y, hi.z),
            Float3::new(lo.x, lo.y, hi.z),
            Float3::new(lo.x, hi.y, lo.z),
            Float3::new(hi.x, hi.y, lo.z),
            Float3::new(hi.x, hi.y, hi.z),
            Float3::new(lo.x, hi.y, hi.z),
        ]
        .map(|p| m.transform_point(p));

        for i in 0..4 {
            self.line(c[i], c[(i + 1) % 4], rgba);
            self.line(c[4 + i], c[4 + (i + 1) % 4], rgba);
            self.line(c[i], c[4 + i], rgba);
        }
    }

    pub fn polygon_outline(&mut self, points: &[Float3], closed: bool, rgba: u32) {
        for pair in points.windows(2) {
            self.line(pair[0], pair[1], rgba);
        }

        if closed && points.len() > 2 {
            self.line(points[points.len() - 1], points[0], rgba);
        }
    }
}

/// Placeholder for the cinematic editor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraRig {}

/// A water vertex: the river vertex shader's input, P0 = (x, y, z, across), P1 = (u, v, flow, fade); the sea plane's vertex shader
/// reads only the position.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,

    /// River: metres from the centre line (the shader's P0.w); sea: 0.
    pub across: f32,

    /// River: u = metres across (centre 0), v = metres along the spline; sea: world x, z.
    pub u: f32,
    pub v: f32,

    /// The river's flow speed there (the spline point's flow_speed).
    pub flow: f32,

    /// alpha_fade of the river's ends (0..1), 1 for the sea; the game's pixel shader doesn't read it.
    pub fade: f32,
}

/// A water surface as a triangle mesh in world coordinates (the renderer draws the vertices as they are: the entity's world matrix is not
/// applied, keep it the identity), drawn with the game's
/// shaders (rigidriver for a river, waterplane for the sea or lake plane; Three Kingdoms' with its material's).
#[derive(Clone, Debug, PartialEq)]
pub struct Water {
    pub verts: Vec<WaterVertex>,

    /// A triangle list.
    pub indices: Vec<u32>,

    /// False: the sea / lake plane.
    pub river: bool,

    /// The river points' foam_amount, averaged (kept for the editor; the game's river shader has no foam).
    pub foam: f32,

    /// The `.xml.material` of a flat surface of Three Kingdoms' (`river` true): standing water, the dark in a mine's pit. None for a
    /// river: the renderer draws them all with the battle rivers' material.
    pub material: Option<String>,

    /// Change it when the mesh changes.
    pub version: u64,
}

impl Default for Water {
    fn default() -> Self {
        Self { verts: vec![], indices: vec![], river: true, foam: 0.1, material: None, version: 0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    MeshInstance(MeshInstance),
    Ropes(Ropes),
    SkinnedInstance(SkinnedInstance),
    Terrain(Terrain),
    VfxEmitter(VfxEmitter),
    Overlay(Overlay),
    CameraRig(CameraRig),
    Water(Water),
    Decal(Decal),
    Grass(Grass),
    PointLight(PointLight),
}

impl Payload {
    pub fn kind(&self) -> Kind {
        match self {
            Self::MeshInstance(_) => Kind::MeshInstance,
            Self::SkinnedInstance(_) => Kind::SkinnedInstance,
            Self::Terrain(_) => Kind::Terrain,
            Self::VfxEmitter(_) => Kind::VfxEmitter,
            Self::Overlay(_) => Kind::Overlay,
            Self::CameraRig(_) => Kind::CameraRig,
            Self::Water(_) => Kind::Water,
            Self::Decal(_) => Kind::Decal,
            Self::Grass(_) => Kind::Grass,
            Self::PointLight(_) => Kind::PointLight,
            Self::Ropes(_) => Kind::Ropes,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: EntityId,
    pub layer: LayerId,
    pub world: Float4x4,
    pub source: SourceRef,
    pub visible: bool,

    /// Not pickable (an inactive layer's instances).
    pub locked: bool,

    /// Not a thing of the world: a preview of what a click would place. Drawn, but nothing stands on it or bumps into it.
    pub transient: bool,
    pub payload: Payload,
}

impl Entity {
    pub fn kind(&self) -> Kind {
        self.payload.kind()
    }
}

/// The name of the layer a map context's neighbours are put on (the renderer leaves them out of what only the battle has: Rome 2's
/// baked shadows).
pub const CONTEXT_LAYER: &str = "map context";

/// The layer of a campaign map's props (the renderer draws them by the game's reach from the eye; `draw_set::CampaignTrees`).
pub const CAMPAIGN_PROP_LAYER: &str = "campaign props";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub id: LayerId,
    pub doc: DocumentId,
    pub name: String,
    pub visible: bool,

    /// Not pickable.
    pub locked: bool,
    pub order: i32,
}

/// Which environment lights the scene. The active weather document's environment wins; otherwise the tile tool's picker result
/// applies; otherwise the game profile's default (all handled by whoever fills the slot).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnvironmentSlot {
    pub active: Option<EnvironmentParams>,

    /// The cross-fade partner.
    pub blend: Option<EnvironmentParams>,

    /// 0: active, 1: blend.
    pub blend_t: f32,
    pub owner: DocumentId,
}

impl EnvironmentSlot {
    /// The active environment (or the defaults), cross-faded with the blend partner when blend_t > 0.
    pub fn resolved(&self) -> EnvironmentParams {
        let a = self.active.clone().unwrap_or_default();
        match (&self.active, &self.blend) {
            (Some(_), Some(blend)) if self.blend_t > 0.0 => blend_environments(&a, blend, self.blend_t),
            _ => a,
        }
    }
}

/// An index entry of an entity id without an entity.
const NONE: u32 = u32::MAX;

/// Moved-entity log entries kept while nobody follows the log.
const MOVED_LOG_LIMIT: usize = 1 << 20;

/// Forgets the older half of a full log: nobody followed it that far back, and who reads it every frame misses nothing.
fn trim_log(log: &mut Vec<EntityId>, base: &mut u64) {
    if log.len() > MOVED_LOG_LIMIT {
        let half = log.len() / 2;
        log.drain(..half);
        *base += half as u64;
    }
}

/// A structural change of the scene that a consumer can follow without starting over (see [`RenderScene::structure_since`]); entities
/// added are not logged (their ids follow the last one seen).
#[derive(Clone, Debug, PartialEq)]
pub enum StructureChange {
    /// The entities with these ids went.
    Removed(std::ops::Range<EntityId>),

    /// An entity's payload was replaced by another kind or another one of its kind.
    Payload(EntityId),

    /// Anything else (visibility, layers, a cleared layer): start over.
    Other,
}

/// The ids of the scene's entities of the kinds that are looked for every frame, each list in the scene's order. It follows the scene's
/// structure log: a scene with a map context has over a million entities, and a walk over them (one per kind, or one per change) cost
/// milliseconds.
#[derive(Debug, Default)]
pub struct KindIndex {
    scene: usize,
    cursor: u64,
    next: EntityId,
    pub water: Vec<EntityId>,
    pub lights: Vec<EntityId>,
    pub terrain: Vec<EntityId>,
    pub ropes: Vec<EntityId>,
    pub overlays: Vec<EntityId>,
}

impl KindIndex {
    /// Brings the lists up to date (the same index for the same scene from frame to frame).
    pub fn refresh(&mut self, scene: &RenderScene) {
        let log = scene.structure_since(&mut self.cursor).filter(|_| self.scene == scene.uid());
        match log.filter(|l| l.iter().all(|c| !matches!(c, StructureChange::Other))) {
            Some(log) => {
                for c in log {
                    match c {
                        StructureChange::Removed(r) => self.drop_range(&r),
                        // One still to be added below is added as it is now.
                        StructureChange::Payload(id) if id < self.next => {
                            self.drop_range(&(id..id + 1));
                            if let Some(list) = scene.find(id).and_then(|e| self.list_of(&e.payload)) {
                                let at = list.partition_point(|&x| x < id);
                                list.insert(at, id);
                            }
                        }
                        _ => {}
                    }
                }
            }

            None => {
                self.scene = scene.uid();
                self.next = 0;
                self.lists().into_iter().for_each(Vec::clear);
            }
        }

        // The entities added since: their ids follow, and the scene keeps them in id order.
        let all = scene.entities();
        for e in &all[all.partition_point(|e| e.id < self.next)..] {
            if let Some(list) = self.list_of(&e.payload) {
                list.push(e.id);
            }
        }

        self.next = scene.next_id();
    }

    /// The entities of a list that still exist, in the scene's order.
    pub fn entities<'s>(ids: &[EntityId], scene: &'s RenderScene) -> Vec<&'s Entity> {
        ids.iter().filter_map(|&id| scene.find(id)).collect()
    }

    fn lists(&mut self) -> [&mut Vec<EntityId>; 5] {
        [&mut self.water, &mut self.lights, &mut self.terrain, &mut self.ropes, &mut self.overlays]
    }

    fn list_of(&mut self, payload: &Payload) -> Option<&mut Vec<EntityId>> {
        match payload {
            Payload::Water(_) => Some(&mut self.water),
            Payload::PointLight(_) => Some(&mut self.lights),
            Payload::Terrain(_) => Some(&mut self.terrain),
            Payload::Ropes(_) => Some(&mut self.ropes),
            Payload::Overlay(_) => Some(&mut self.overlays),
            _ => None,
        }
    }

    fn drop_range(&mut self, r: &std::ops::Range<EntityId>) {
        for list in self.lists() {
            let (a, b) = (list.partition_point(|&x| x < r.start), list.partition_point(|&x| x < r.end));
            list.drain(a..b.max(a));
        }
    }
}

/// A scene's identity for the caches made from it (the renderer's draw lists, terrain, decals ...): unique in the process, a clone gets
/// its own. Its address is not one: a scene made where another was dropped (a thumbnail job's) had the same, and with the same revisions
/// it was taken for the old one.
#[derive(Debug)]
struct SceneUid(u64);

impl SceneUid {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Clone for SceneUid {
    fn clone(&self) -> Self {
        Self::new()
    }
}

/// The wind-blown cloth of a Rome 2 army's standard (`army_banner_flag_<weight>`, a `TextureComboVertexWind` model of the 3D UI), as the
/// game draws it after its tone map (RenderDoc, capture A, events 8623 and 8631: `rigidtextureblendwind` `vs30_main` /
/// `ps30_3dui_dynamic_hdr`): its layers blended over each other by `texture_blend_PS`, lit, fogged and tone mapped by the shader itself.
#[derive(Clone, Debug, PartialEq)]
pub struct BannerCloth {
    /// Its instance (scene units, unturned: the model's units are the world's).
    pub world: Float4x4,
    pub model: String,

    /// The layers 0 .. 5: the cloth (`flag_<weight>_diffuse`), the faction's emblem (`mon_banner`), the strength's band
    /// (`army_banner_strength`), the outline (`army_banner_border_<weight>`), two status icons (unseen: their alpha 0).
    pub layers: [String; 6],

    /// The cloth's normal map (`flag_<weight>_normal`).
    pub normal: String,

    /// The layers' colours (linear): the faction's banner's primary for the cloth, its secondary for the band and the icons.
    pub colours: [[f32; 3]; 6],

    /// How far up the cloth the strength's band reaches (`texture2_blend_height.y`: 0.0225 a unit).
    pub strength: f32,

    /// The wind's phase (`texture_scale.wind_offset`, the army's own).
    pub wind_offset: f32,
}

/// The scene.
#[derive(Clone, Debug)]
pub struct RenderScene {
    uid: SceneUid,
    layers: Vec<Layer>,
    entities: Vec<Entity>,

    /// Entity id -> position in `entities` (ids are handed out in sequence and never reused).
    index: Vec<u32>,
    next_layer: LayerId,
    next_entity: EntityId,
    revision: u64,
    content: u64,
    poses: u64,
    structure: u64,
    terrain_rev: u64,
    overlay_rev: u64,

    /// The overlays whose payload or matrix changed (not structurally), and the log position of overlay_log[0].
    overlay_log: Vec<EntityId>,
    overlay_base: u64,
    moved_log: Vec<EntityId>,

    /// The log position of moved_log[0].
    moved_base: u64,

    /// The mesh instances whose burn changed (`update_burn`), and the log position of the first.
    burn_log: Vec<EntityId>,
    burn_base: u64,

    /// Moves of placed effects (`update_emitter`).
    emitters_moved: u64,

    /// The moves of placed effects whose particles go with them (`carry_emitter`): the scene's units, and the log position of the first.
    carried_log: Vec<(EntityId, Float3)>,
    carried_base: u64,

    /// The structural changes since `structure_base` (see [`StructureChange`]).
    structure_log: Vec<StructureChange>,
    structure_base: u64,

    pub environment: EnvironmentSlot,

    /// `sp`, `su`, `au` or `wi`: trees and grass draw their season's diffuse (`<name>_<season>_diffuse...`) where there is one; empty for
    /// the plain ones.
    pub vegetation_season: String,

    /// The ground's climate (`ROME_Med` ...): Rome 2's buildings draw its texture variants (`<name>_<climate>_diffuse...`) where there are,
    /// Three Kingdoms' rocks the textures its asset variation database has for it.
    pub climate: String,

    /// How the battle's frame is turned in this scene (degrees about the vertical; the battle's +z, its north, is the scene's (sin, cos) of
    /// it): the environment's world directions (the sun, the wind, the ambient cube's sides) are turned by it. 0 for a tile alone; a tile
    /// at a map placement is turned as the map turns it (in-game captures: 180 degrees at a coast placement).
    pub world_yaw: f32,

    /// Game units per scene unit. A tile's scene is the battle world at 1 / unit_scale (half metres horizontally, its models halved), but the
    /// game draws in its own units, two per scene unit (a settlement tile is 2048 of them; `RENDER_PARAMS` `unit_scale` 2), and its shaders'
    /// world-space values (terrain texture repeats, detail and fade distances, fog, decal tiling...) are in those. The renderer scales the
    /// world it gives the shaders by this; the scene and the editor stay in scene units. 1: the scene is in game units.
    pub game_units: f32,

    /// Game units per scene unit of the tile content (the terrain and its resolve, the tiles' grass); 0: `game_units`. A campaign map's
    /// tiles are drawn in their database's `unit_scale` (0.2: its texture repeats, 620, and detail distances, 1000, are in those), while
    /// its models, sky, fog, shadows and the lighting spheres are in the campaign world's (a cell 0.33391: `campaign_props_max_distance`
    /// 60, `campaign_sky_scale` 37.5 around a camera in that world).
    pub terrain_units: f32,

    /// The world's z over the scene's documents' (0 or 1: none): a campaign map's 2 / sqrt 3, the game's hex world longer north to south.
    /// Its ground's matrices carry it (S = diag(1, 1, z_stretch) after their turn), its models only at their positions; what reads the
    /// ground's own rectangles (the blend boxes) takes it off first.
    pub z_stretch: f32,

    /// The height of the sea (scene units): 0 unless the scene is drawn relative to something else (a map context draws the map relative to
    /// the open tile, and puts this a little above its sea: Frame::bias_y). The shaders get heights relative to it, as the game's are to its
    /// sea at 0 (the terrain lifts land and lowers sea bed by the sign of that height).
    pub sea_level: f32,

    /// The overlay colour table (`overlay_slot`): r, g, b, a in 0..1. Read every frame; no revision follows it.
    pub overlay_slots: [[f32; 4]; OVERLAY_SLOTS],

    /// The battle's centre (x, z; scene units): the game's world origin, above which it renders the environment cube (EnvMapGen, 50 m over
    /// the ground there). A tile's centre; (0, 0) for a scene drawn around its own origin.
    pub battle_centre: [f32; 2],

    /// The scene is a campaign map: the shaders' campaign switches (`g_is_campaign`: the decals skip the weather's snow, as the
    /// terrain does) and the campaign's shadow settings.
    pub campaign: bool,

    /// A campaign map's sky inputs: no sky cube nor environment cube is made; `s_sky` is the engine's white cube and `s_environment`
    /// the map's `cubemap.dds` (the skybox model itself is an entity of the tool's, kept at the camera).
    pub campaign_sky: Option<CampaignSky>,

    /// A campaign map's shroud plane (over the map's land LF; revealed: the map's edges only).
    pub campaign_shroud: Option<CampaignShroud>,

    /// A campaign map's lines in its overlay (the borders, the trade routes), drawn after its rivers.
    pub campaign_lines: Option<Arc<CampaignLines>>,

    /// Rome 2's armies' standards' cloths ([`BannerCloth`]), drawn after the tone map as the game's 3D UI.
    pub banner_cloths: Vec<BannerCloth>,

    /// A campaign map's sea colour (its `lf_sea_colour.dds`): the sea planes are drawn with the game's campaign water shader, which
    /// colours the water from it. None: the battle's ocean.
    pub campaign_sea: Option<CampaignSea>,

    /// A campaign map's season snow: the terrain resolve's extra layer from the season's `snow_mask_<season>.dds` (none: no snow).
    pub campaign_snow: Option<CampaignSnow>,

    /// A campaign map's far material: what the terrain resolve blends to from 9 to 37 world units off the eye, as the game's (none: off).
    pub campaign_far: Option<std::sync::Arc<CampaignFar>>,

    /// Where the ground, buildings, decals and trees take snow, and how much (a map context's season snow map; none: the weather's alone).
    /// Set with [`Self::set_snow`].
    snow: Option<SnowRegions>,
    ground_overlay: Option<GroundOverlay>,
}

/// A campaign map's season snow, as the game's terrain resolve draws it (docs/re/terrain.md, "Snow"): where the season's snow mask (an L8
/// DDS over the map's cells, row 0 the north edge) is above 0 the resolve lays the `snow` texture group over the ground, its variation
/// (mask - 0.25) * 4. The mask covers the frame rectangle from its south-west corner (x, z; scene units) over `size`.
/// A campaign map's far material (`s_far_diffuse_map`, `s_far_normal_map`): `size` texels a side over the map's rectangle, row 0 its
/// north edge; RGBA8 each (the colour's square root, its detail byte; the normal's x in alpha, its up component in green).
#[derive(Clone, Debug, Default)]
pub struct CampaignFar {
    pub id: u64,
    pub size: u32,
    pub diffuse: std::sync::Arc<Vec<u8>>,
    pub normal: std::sync::Arc<Vec<u8>>,

    /// The map's south-west corner and size (scene units).
    pub corner: [f32; 2],
    pub extent: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct CampaignSnow {
    pub mask: String,
    pub corner: [f32; 2],
    pub size: [f32; 2],

    /// The snow group's folder (`terrain/textures/campaign/default/snow`), its variations `<v>_<season>_diffuse.dds`.
    pub group: String,
    pub season: String,

    /// The group's `blend_pixel_scale` (the climate's texture list), as a material layer's.
    pub pixel_scale: f32,
}

/// A campaign map's sky (`campaign_maps/<map>/display/skybox/`, fn 0x10afd250).
#[derive(Clone, Debug, PartialEq)]
pub struct CampaignSky {
    /// `cubemap.dds`: `s_environment`.
    pub environment: String,
}

/// A campaign map's shroud plane: the land LF it is draped over (its low-res map made from it).
#[derive(Clone, Debug)]
pub struct CampaignShroud {
    pub lf: Arc<LfMap>,

    /// A faction's fog of war (`s_shroud`; docs/formats/campaign_shroud.md); none: revealed (the editor's default, decision 2).
    pub fog: Option<Arc<ShroudMap>>,
}

/// A campaign fog of war texture as the game builds it: A8, `width` x `height` bytes, row 0 the map's south edge, 64 hidden, 128
/// explored, 255 visible, blurred; its content (2 texels a world unit) inside a padding of `uv_offset` of each side.
#[derive(Debug, Default)]
pub struct ShroudMap {
    /// Changes with the content (the renderer uploads it again then).
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A campaign map's overlay lines (`campaignborder.hlsl`): chains of cubic Béziers drawn flat into the overlay, each a strip of 16
/// columns a curve (the curve's `ts`), two vertices a column at -+ `half_width` across, `u` = the curve's uv offset + scale * t.
/// Positions are game units from the map's south-west corner (the render origin of a campaign map), x east, z north.
#[derive(Clone, Debug, Default)]
pub struct CampaignLines {
    /// Changes with the content (the renderer rebuilds its buffers then).
    pub id: u64,
    pub lines: Vec<OverlayLine>,
}

/// One chain: its texture (a packs path), colour (`g_border_colour_a`), half width, length and start / end fade lengths
/// (`g_length`, `g_start_length`, `g_end_length`).
#[derive(Clone, Debug)]
pub struct OverlayLine {
    pub texture: String,
    pub colour: [f32; 4],
    pub half_width: f32,
    pub length: f32,
    pub fades: [f32; 2],
    pub curves: Vec<OverlayCurve>,

    /// The last curve's column at t = 1 is drawn (the game's chains end there).
    pub close_end: bool,

    /// Narrowed when the camera is close (an external border's: `BORDERS_RENDER_DATA::draw`).
    pub narrows: bool,
}

/// One cubic Bézier of a line: its control points (x, z), its 16 columns' t, its uv offset and scale.
#[derive(Clone, Copy, Debug)]
pub struct OverlayCurve {
    pub cp: [[f32; 2]; 4],
    pub ts: [f32; 16],
    pub uv: [f32; 2],
}

/// A campaign map's sea colour map: the texture (a packs path) and the frame rectangle it covers, from its south-west corner (x, z; scene
/// units; the texture's bottom left) over `size` east and north (scene units).
#[derive(Clone, Debug, PartialEq)]
pub struct CampaignSea {
    pub colour: String,
    pub corner: [f32; 2],
    pub size: [f32; 2],
}

/// A picture laid over the ground in the editor's view (the Terrain tool's map layers; never in the game view): a frame point's texel is
/// `to_texel * (x, z, 1)`, RGBA texels row by row; `id` changes whenever the picture does (the renderer uploads it again then).
#[derive(Clone, Debug)]
pub struct GroundOverlay {
    pub to_texel: [[f32; 3]; 2],
    pub w: u32,
    pub h: u32,
    pub rgba: Arc<Vec<u8>>,
    pub id: u64,

    /// 0 .. 1.
    pub opacity: f32,

    /// The layer it belongs to (the map view's): drawn while that layer is there and visible.
    pub layer: LayerId,
}

impl GroundOverlay {
    /// The same picture where it was, as strong (the texels are not compared: the id says).
    fn same(&self, o: &Self) -> bool {
        self.id == o.id
            && self.w == o.w
            && self.h == o.h
            && self.to_texel == o.to_texel
            && self.opacity == o.opacity
            && self.layer == o.layer
    }
}

/// The cells of a map that have snow: a frame point's cell is `to_cell * (x, z, 1)`; one byte per cell (non-zero: snow), row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct SnowRegions {
    pub to_cell: [[f32; 3]; 2],
    pub w: u32,
    pub h: u32,
    pub cells: Arc<Vec<u8>>,

    /// The snowing intensity the snowy cells are drawn with (the shaders' g_snowing_intensity; 0 .. 1).
    pub amount: f32,
}

impl SnowRegions {
    /// Whether the cell under a frame point has snow.
    pub fn at(&self, x: f32, z: f32) -> bool {
        let m = &self.to_cell;
        let (cx, cy) = ((m[0][0] * x + m[0][1] * z + m[0][2]).floor(), (m[1][0] * x + m[1][1] * z + m[1][2]).floor());
        cx >= 0.0 && cy >= 0.0 && (cx as u32) < self.w && (cy as u32) < self.h && self.cells[(cy as u32 * self.w + cx as u32) as usize] != 0
    }
}

impl Default for RenderScene {
    fn default() -> Self {
        Self {
            uid: SceneUid::new(),
            layers: vec![],
            entities: vec![],
            index: vec![],
            next_layer: 1,
            next_entity: 1,
            revision: 1,
            content: 1,
            poses: 1,
            structure: 1,
            terrain_rev: 1,
            overlay_rev: 1,
            overlay_log: vec![],
            overlay_base: 0,
            moved_log: vec![],
            moved_base: 0,
            burn_log: vec![],
            emitters_moved: 0,
            carried_log: vec![],
            carried_base: 0,
            burn_base: 0,
            structure_log: vec![],
            structure_base: 0,
            environment: EnvironmentSlot::default(),
            vegetation_season: String::new(),
            climate: String::new(),
            world_yaw: 0.0,
            game_units: 1.0,
            terrain_units: 0.0,
            z_stretch: 1.0,
            sea_level: 0.0,
            overlay_slots: [[0.0; 4]; OVERLAY_SLOTS],
            battle_centre: [0.0, 0.0],
            campaign: false,
            campaign_sky: None,
            campaign_shroud: None,
            campaign_lines: None,
            banner_cloths: vec![],
            campaign_sea: None,
            campaign_snow: None,
            campaign_far: None,
            snow: None,
            ground_overlay: None,
        }
    }
}

impl RenderScene {
    pub fn add_layer(&mut self, doc: DocumentId, name: &str) -> LayerId {
        let id = self.next_layer;
        self.next_layer += 1;
        self.layers.push(Layer { id, doc, name: name.to_owned(), visible: true, locked: false, order: self.layers.len() as i32 });
        self.touch();
        id
    }

    /// Removes a layer and every entity in it.
    pub fn remove_layer(&mut self, id: LayerId) {
        self.clear_layer(id);
        self.layers.retain(|l| l.id != id);
        self.touch();
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn set_layer_visible(&mut self, id: LayerId, visible: bool) {
        if let Some(l) = self.layer_mut(id)
            && l.visible != visible
        {
            l.visible = visible;
            self.touch();
        }
    }

    pub fn reserve(&mut self, n: usize) {
        self.entities.reserve(n);
        self.index.reserve(n);
    }

    /// The id the next added entity gets.
    pub fn next_id(&self) -> EntityId {
        self.next_entity
    }

    pub fn add(&mut self, layer: LayerId, world: Float4x4, payload: Payload, source: SourceRef) -> EntityId {
        let id = self.next_entity;
        self.next_entity += 1;
        if self.index.len() <= id as usize {
            self.index.resize(id as usize + 1, NONE);
        }

        self.index[id as usize] = self.entities.len() as u32;
        self.entities.push(Entity { id, layer, world, source, visible: true, locked: false, transient: false, payload });

        // Not logged: an entity added has an id past the last one a consumer saw.
        self.revision += 1;
        self.content += 1;
        self.structure += 1;
        self.overlay_rev += 1;
        id
    }

    pub fn find(&self, id: EntityId) -> Option<&Entity> {
        self.index.get(id as usize).filter(|&&at| at != NONE).map(|&at| &self.entities[at as usize])
    }

    /// An entity to edit in place; call [`Self::touch`] afterwards (`update_*` do both).
    pub fn find_mut(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.index.get(id as usize).filter(|&&at| at != NONE).map(|&at| &mut self.entities[at as usize])
    }

    /// Moves an entity: logged for [`Self::moved_since`], no structural change.
    pub fn update_world(&mut self, id: EntityId, world: Float4x4) {
        let Some(e) = self.find_mut(id) else { return };
        e.world = world;
        let overlay = matches!(e.payload, Payload::Overlay(_));
        self.revision += 1;
        if overlay {
            self.log_overlay(id);
        } else {
            self.content += 1;
        }

        trim_log(&mut self.moved_log, &mut self.moved_base);
        self.moved_log.push(id);
    }

    /// Moves an entity every frame (a ship on the waves, an oar rowing): logged for [`Self::moved_since`] as [`Self::update_world`], but without
    /// a new revision, which what follows it (the sea bed, the terrain list, the baked shadows, the placed effects) would go over the scene
    /// for. Not for what those depend on: terrains, effects.
    pub fn update_world_quiet(&mut self, id: EntityId, world: Float4x4) {
        self.poses += 1;
        let Some(e) = self.find_mut(id) else { return };
        e.world = world;
        trim_log(&mut self.moved_log, &mut self.moved_base);
        self.moved_log.push(id);
    }

    /// An entity's size as it pops in, every frame: as [`Self::update_world_quiet`], with a tree's untilted matrix (`rows`: its POSITION5..7),
    /// logged for [`Self::burn_since`].
    pub fn update_size(&mut self, id: EntityId, world: Float4x4, rows: Option<[[f32; 4]; 3]>) {
        self.update_world_quiet(id, world);
        let (Some(rows), Some(Payload::MeshInstance(mi))) = (rows, self.find_mut(id).map(|e| &mut e.payload)) else { return };
        [mi.p5, mi.p6, mi.p7] = rows;
        self.log_burn(id);
    }

    fn log_burn(&mut self, id: EntityId) {
        trim_log(&mut self.burn_log, &mut self.burn_base);
        self.burn_log.push(id);
    }

    /// Moves a placed effect (one on a soldier's bone, every frame): as [`Self::update_world_quiet`], and [`Self::emitter_revision`] moves
    /// on, which the particles alone follow.
    pub fn update_emitter(&mut self, id: EntityId, world: Float4x4) {
        self.emitters_moved += 1;
        self.update_world_quiet(id, world);
    }

    /// Moves a placed effect with all it has in the air, as an editor's drag does ([`Self::update_emitter`]: what it has let out stays).
    pub fn carry_emitter(&mut self, id: EntityId, world: Float4x4) {
        let Some(was) = self.find(id).map(|e| e.world) else { return };
        let by = |row: usize| world.m[row][3] - was.m[row][3];
        if self.carried_log.len() > MOVED_LOG_LIMIT {
            self.carried_base += self.carried_log.len() as u64;
            self.carried_log.clear();
        }

        self.carried_log.push((id, Float3::new(by(0), by(1), by(2))));
        self.update_emitter(id, world);
    }

    /// The effects carried since `cursor` and how far (one may be there more than once); none for a cursor that is not this scene's.
    pub fn carried_since(&self, cursor: &mut u64) -> &[(EntityId, Float3)] {
        let end = self.carried_base + self.carried_log.len() as u64;
        let start = *cursor;
        *cursor = end;
        if start < self.carried_base || start > end { &[] } else { &self.carried_log[(start - self.carried_base) as usize..] }
    }

    /// Changes when a placed effect moved ([`Self::update_emitter`]).
    pub fn emitter_revision(&self) -> u64 {
        self.emitters_moved
    }

    /// A mesh instance's burn (its POSITION6): logged for [`Self::burn_since`], no change of anything else, so the renderer keeps its draws
    /// (a fire's char moves many times a second).
    pub fn update_burn(&mut self, id: EntityId, p6: [f32; 4]) {
        let Some(Payload::MeshInstance(mi)) = self.find_mut(id).map(|e| &mut e.payload) else { return };
        mi.p6 = p6;
        self.log_burn(id);
    }

    /// The mesh instances whose burn (or size: [`Self::update_size`]) changed since `cursor`, as [`Self::moved_since`].
    pub fn burn_since(&self, cursor: &mut u64) -> Option<Vec<EntityId>> {
        let end = self.burn_base + self.burn_log.len() as u64;
        let start = *cursor;
        *cursor = end;
        if start < self.burn_base || start > end {
            return None;
        }

        Some(self.burn_log[(start - self.burn_base) as usize..].to_vec())
    }

    /// A skinned entity's pose, every frame while it animates: its matrix and its instance. Nothing moves on: the renderer reads these every
    /// frame, and what follows `revision` (the sea bed, the terrain's list, the baked shadows) goes over the scene when it does and shows
    /// no soldier. The first pose of another kind of entity goes through [`Self::update_payload`], which lists it.
    pub fn update_pose(&mut self, id: EntityId, world: Float4x4, instance: SkinnedInstance) {
        self.poses += 1;
        let Some(e) = self.find_mut(id) else { return };
        e.world = world;
        if matches!(e.payload, Payload::SkinnedInstance(_)) {
            e.payload = Payload::SkinnedInstance(instance);
        } else {
            self.update_payload(id, Payload::SkinnedInstance(instance));
        }
    }

    /// A vertex cloth's particles, every frame: as [`Self::update_world_quiet`] (the renderer reads them every frame), nothing else changes.
    pub fn update_cloth(&mut self, id: EntityId, world: Float4x4, positions: Arc<Vec<[f32; 3]>>) {
        let Some(Payload::MeshInstance(MeshInstance { cloth: Some(cloth), .. })) = self.find_mut(id).map(|e| &mut e.payload) else {
            return;
        };
        cloth.positions = positions;
        self.update_world_quiet(id, world);
    }

    /// Moving ropes' nodes, every frame: as [`Self::update_pose`], without anything moving on (the renderer reads them every frame).
    pub fn update_ropes(&mut self, id: EntityId, world: Float4x4, ropes: Ropes) {
        let Some(e) = self.find_mut(id) else { return };
        e.world = world;
        if matches!(e.payload, Payload::Ropes(_)) {
            e.payload = Payload::Ropes(ropes);
        } else {
            self.update_payload(id, Payload::Ropes(ropes));
        }
    }

    /// Replaces an entity's payload. An overlay replacing an overlay changes nothing the renderer's draw set keeps, and a terrain replacing
    /// a terrain only changes the terrain revision.
    pub fn update_payload(&mut self, id: EntityId, payload: Payload) {
        let Some(e) = self.find_mut(id) else { return };
        let overlay_only = matches!((&e.payload, &payload), (Payload::Overlay(_), Payload::Overlay(_)));
        let terrain_only = matches!((&e.payload, &payload), (Payload::Terrain(_), Payload::Terrain(_)));
        e.payload = payload;
        if overlay_only {
            self.revision += 1;
            self.log_overlay(id);
        } else if terrain_only {
            self.revision += 1;
            self.content += 1;
            self.terrain_rev += 1;
        } else {
            self.log_structure(StructureChange::Payload(id));
        }
    }

    /// The entities whose world matrix changed since `cursor` (start from 0, pass the same variable again); `None` when the log no
    /// longer reaches back that far (rebuild everything then). Afterwards `cursor` is the log's end.
    /// The structural changes since `cursor` (start from 0, pass the same variable again), as [`Self::moved_since`]: `None` when the log no
    /// longer reaches back that far (start over then).
    pub fn structure_since(&self, cursor: &mut u64) -> Option<Vec<StructureChange>> {
        let end = self.structure_base + self.structure_log.len() as u64;
        let start = *cursor;
        *cursor = end;
        if start < self.structure_base || start > end {
            return None;
        }

        Some(self.structure_log[(start - self.structure_base) as usize..].to_vec())
    }

    fn log_structure(&mut self, change: StructureChange) {
        self.revision += 1;
        self.content += 1;
        self.structure += 1;
        self.overlay_rev += 1;

        // Nobody is following: forget the old entries.
        if self.structure_log.len() > MOVED_LOG_LIMIT {
            self.structure_base += self.structure_log.len() as u64;
            self.structure_log.clear();
        }

        self.structure_log.push(change);
    }

    fn log_overlay(&mut self, id: EntityId) {
        self.overlay_rev += 1;
        if self.overlay_log.len() > MOVED_LOG_LIMIT {
            self.overlay_base += self.overlay_log.len() as u64;
            self.overlay_log.clear();
        }

        self.overlay_log.push(id);
    }

    /// The overlays whose payload or matrix changed since `cursor`, as [`Self::moved_since`] (structural changes are not in it: see
    /// [`Self::structure_revision`]).
    pub fn overlays_changed_since(&self, cursor: &mut u64) -> Option<Vec<EntityId>> {
        let end = self.overlay_base + self.overlay_log.len() as u64;
        let start = *cursor;
        *cursor = end;
        if start < self.overlay_base || start > end {
            return None;
        }

        Some(self.overlay_log[(start - self.overlay_base) as usize..].to_vec())
    }

    pub fn moved_since(&self, cursor: &mut u64) -> Option<Vec<EntityId>> {
        let end = self.moved_base + self.moved_log.len() as u64;
        let start = *cursor;
        *cursor = end;
        if start < self.moved_base || start > end {
            return None;
        }

        Some(self.moved_log[(start - self.moved_base) as usize..].to_vec())
    }

    fn reindex(&mut self) {
        self.index.fill(NONE);
        for (i, e) in self.entities.iter().enumerate() {
            if self.index.len() <= e.id as usize {
                self.index.resize(e.id as usize + 1, NONE);
            }

            self.index[e.id as usize] = i as u32;
        }
    }

    /// Removes an entity, logged as that removal ([`Self::remove_range`]): what follows the scene's structure drops it instead of reading
    /// everything again (a campaign map's layout guide is replaced at each step of the camera, and a change of anything read the camera's
    /// obstacle boxes again, 100 ms with the forests ahead).
    pub fn remove(&mut self, id: EntityId) {
        self.remove_range(id..id + 1);
    }

    /// Removes the entities with ids in `ids` (one pass, for many entities added in a row); logged as that removal, not as a change of
    /// anything (the renderer's draws and overlays follow it instead of being built again: a wall's columns are placed again this way
    /// every frame a building moves).
    pub fn remove_range(&mut self, ids: std::ops::Range<EntityId>) {
        self.remove_ranges(std::slice::from_ref(&ids));
    }

    /// Removes these entities, as the ranges of ids they make ([`Self::remove_ranges`]).
    pub fn remove_ids(&mut self, ids: &[EntityId]) {
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        let mut ranges: Vec<std::ops::Range<EntityId>> = vec![];
        for id in sorted {
            match ranges.last_mut() {
                Some(r) if r.end == id => r.end = id + 1,
                _ => ranges.push(id..id + 1),
            }
        }

        self.remove_ranges(&ranges);
    }

    /// Removes the entities with ids in any of `ranges` (one pass for all: a streamed map context drops several chunks a frame).
    pub fn remove_ranges(&mut self, ranges: &[std::ops::Range<EntityId>]) {
        let mut sorted: Vec<std::ops::Range<EntityId>> = ranges.iter().filter(|r| !r.is_empty()).cloned().collect();
        if sorted.is_empty() {
            return;
        }

        sorted.sort_by_key(|r| r.start);
        // From the first that goes on: the entities before it stay where they are (a building's columns are placed again, at the end, at
        // each step of its drag; walking a city's 100 000 entities for them was a millisecond).
        let first = self.entities.partition_point(|e| e.id < sorted[0].start);
        let mut to = first;
        for from in first..self.entities.len() {
            let id = self.entities[from].id;
            let at = sorted.partition_point(|r| r.start <= id);
            if at > 0 && sorted[at - 1].contains(&id) {
                self.index[id as usize] = NONE;
                continue;
            }

            if to != from {
                self.entities.swap(to, from);
                self.index[id as usize] = to as u32;
            }

            to += 1;
        }

        if to != self.entities.len() {
            self.entities.truncate(to);
            for r in sorted {
                self.log_structure(StructureChange::Removed(r));
            }
        }
    }

    /// A layer's entities follow a renumbering of their document's items: `map` gives an entity's new item, those it has none for are
    /// removed (logged as that). Nothing else changes, so the renderer keeps what it built.
    pub fn renumber_sources(&mut self, layer: LayerId, map: impl Fn(u64) -> Option<u64>) {
        let mut gone = vec![];
        for e in self.entities.iter_mut().filter(|e| e.layer == layer) {
            match map(e.source.item) {
                Some(item) => e.source.item = item,
                None => gone.push(e.id..e.id + 1),
            }
        }

        self.remove_ranges(&gone);
    }

    /// Keeps the layer, drops its entities.
    pub fn clear_layer(&mut self, id: LayerId) {
        self.retain_entities(|e| e.layer != id);
    }

    /// [`Self::clear_layer`], but one entity stays (a terrain whose meshes are expensive to rebuild).
    pub fn clear_layer_except(&mut self, id: LayerId, keep: EntityId) {
        self.retain_entities(|e| e.layer != id || e.id == keep);
    }

    fn retain_entities(&mut self, keep: impl Fn(&Entity) -> bool) {
        let before = self.entities.len();
        self.entities.retain(keep);
        if self.entities.len() != before {
            self.reindex();
            self.touch();
        }
    }

    pub fn clear(&mut self) {
        self.entities.clear();
        self.index.clear();
        self.layers.clear();
        self.touch();
    }

    /// Every entity in draw order (insertion order); hidden ones included, see [`Self::drawable`].
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// The entities that show one element of a document (a building has one entity per model piece), in draw order.
    pub fn entities_of(&self, source: SourceRef) -> Vec<EntityId> {
        self.entities.iter().filter(|e| e.source == source).map(|e| e.id).collect()
    }

    /// A visible entity in a visible layer.
    pub fn drawable(&self, e: &Entity) -> bool {
        e.visible && self.layer(e.layer).is_some_and(|l| l.visible)
    }

    /// An entity of a visible layer that picking may hit.
    pub fn pickable(&self, e: &Entity) -> bool {
        e.visible && !e.locked && self.layer(e.layer).is_some_and(|l| l.visible && !l.locked)
    }

    /// The scene's identity for caches made from it (with its revisions): unique in the process, never reused, a clone's its own.
    pub fn uid(&self) -> usize {
        self.uid.0 as usize
    }

    /// Changes with everything.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes with everything but what an overlay shows or where it is (an outline, a handle, the markers near the camera): for what is
    /// made of the scene's own content (its decals, effects, sea bed), which goes over every entity when this moves on.
    pub fn content_revision(&self) -> u64 {
        self.content
    }

    /// Changes with what is set every frame while it animates ([`Self::update_pose`], [`Self::update_world_quiet`]), which moves nothing else
    /// on: for what is made of the soldiers' poses.
    pub fn pose_revision(&self) -> u64 {
        self.poses
    }

    /// Changes only when entities, layers, visibility or a payload change (not for a moved entity), so a consumer that keeps derived
    /// data (the renderer's draw set) can patch moved entities instead of rebuilding.
    pub fn structure_revision(&self) -> u64 {
        self.structure
    }

    /// Changes when the payload of a terrain entity (its heights) is replaced: the renderer rebuilds only its terrain draw items then.
    pub fn terrain_revision(&self) -> u64 {
        self.terrain_rev
    }

    /// Changes when what the overlays draw may have changed: an overlay's payload or matrix, or anything structural (entities, layers,
    /// visibility). Not for a terrain payload or a moved mesh, so the renderer's overlay cache survives a brush stroke or a dragged building.
    pub fn overlay_revision(&self) -> u64 {
        self.overlay_rev
    }

    pub fn touch(&mut self) {
        self.log_structure(StructureChange::Other);
    }

    /// Where snow lies (the draws are made again: their snow flags follow it).
    pub fn snow(&self) -> Option<&SnowRegions> {
        self.snow.as_ref()
    }

    pub fn ground_overlay(&self) -> Option<&GroundOverlay> {
        self.ground_overlay.as_ref()
    }

    /// Lays a picture over the ground (none: takes it off). Not a structural change: the draw sets stay.
    pub fn set_ground_overlay(&mut self, o: Option<GroundOverlay>) {
        let same = match (&self.ground_overlay, &o) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };

        if !same {
            self.ground_overlay = o;
            self.revision += 1;
        }
    }

    pub fn set_snow(&mut self, snow: Option<SnowRegions>) {
        if self.snow != snow {
            self.snow = snow;
            self.log_structure(StructureChange::Other);
        }
    }

    /// Whether a frame point takes snow: inside the snow regions when there are some, everywhere otherwise (the weather decides).
    pub fn snowy_at(&self, x: f32, z: f32) -> bool {
        self.snow.as_ref().is_none_or(|s| s.at(x, z))
    }
}
