//! Skinned models: the units, through the game's weighted shaders (docs/plans/units.md).
//!
//! `weightedcommon.hlsl` reads its bones from a float texture, `t_animation_map`: a bone is 3 texels, the rows of its 3x4 skinning matrix, at
//! `instance offset + 3 * bone`. The shader wraps that index at `g_animation_texture_width` and then adds 1 and 2 without wrapping, so a bone
//! must not cross a line's end: [`PALETTE_WIDTH`] is a multiple of 3 and every palette starts on one. The engine keeps a ring of such textures
//! (`WEIGHTED_MESH_ANIMATION_TEXTURE_CACHE`); here one dynamic texture, written once a frame, the instances sharing a palette sharing it.
//!
//! Rome II's `weightedcommon` (its own `fxc/`) samples the palette instead (`s_animation_map`, a texture and a sampler): texel `3 * bone + row`
//! of the line in TEXCOORD3.x, at `u = texel * g_animation_texture_width.y` (1 / width) and `v = line * g_animation_texture_height.y`
//! (1 / height). It has no offset along the line: each palette (and each sail's part of one) starts a line of its own, the width a power of
//! two ([`ROME2_PALETTE_WIDTH`]) so that `texel / width` is exact (2026-11-12: bound as Attila's, its bones read zero and every skinned mesh
//! collapsed to a point: the units showed their shields and weapons only).
//!
//! The instances are the entities' own small list, not the draw set's items: they change every frame and there are few. Nothing is culled yet,
//! neither by the camera nor by the shadow cascades: the clipper does it.
//!
//! Three Kingdoms' weighted shaders (`dx11_weighted.hlsl ... vs40_main[_4_bones]`) read their instances from a raw buffer, not from
//! vertex streams: a 188-byte record at `instance_data_byte_offset + 188 * SV_InstanceID` of `b_instance_data` (t2): the world rows at
//! 0, the previous frame's at 48, at 96 `.x` the palette's first texel, at 180 `.y` the previous frame's (the rest is the pixel
//! shader's, zero here: [`TK_RECORD`]). Their vertices are RMV2 8's, a colour (COLOR0) after Attila's layout. The palette is Attila's:
//! a bone is 3 texels from the first texel plus 3 times its index, wrapped at `g_animation_texture_width.x` (disassembly of
//! `vs40_main_4_bones`).
//!
//! The parts that aren't skinned (shields, weapons, crests: static meshes on a bone) are drawn here too, through the rigid shaders with instances
//! of their own: each part has its faction colours and decal, which the draw set's batches don't carry.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rayon::prelude::*;
use wce_d3d11::*;
use wce_foundation::math::{Float3, Float4x4, length};
use wce_foundation::wce_prof;
use wce_scene::render_scene::{
    DEFAULT_INSTANCE_PARAMS, Entity, EntityId, KEPT_BONE, MODEL_SKINNED_SUFFIX, Payload, RenderScene, SkinnedCut, SkinnedInstance,
    SkinnedPart, Wounds,
};

use super::{
    DIRT_BURN_GBUFFER_ALPHA_PS, DIRT_BURN_GBUFFER_PS, DIRT_GBUFFER_ALPHA_PS, DIRT_GBUFFER_PS, FIRE_GBUFFER_ALPHA_PS, FIRE_GBUFFER_PS,
    FIRE_MAP, RIGID_GBUFFER_ALPHA_PS, RIGID_GBUFFER_PS, RIGID_VS, Renderer, SHADOW_PS as RIGID_SHADOW_PS, SHADOW_VS as RIGID_SHADOW_VS,
    SKIN_STENCIL, dynamic_buffer, element, ps_samplers, rigid_layout,
};
use crate::draw_set::{Frustum, ShadowReach};
use crate::model_cache::{CINEMATIC_STRIDE, GpuMesh, GpuModel, MeshKind, RigidInstance, WEIGHTED_STRIDE};
use crate::shader_lib::{GameShader, bind_srv};

/// The palette texture's width in texels: 512 bones per line, more than any skeleton has.
pub(crate) const PALETTE_WIDTH: usize = 1536;

/// Rome II's palette width: a line a palette, 682 bones at most.
const ROME2_PALETTE_WIDTH: usize = 2048;

/// The lines of a new palette texture, doubled when more are needed.
const PALETTE_LINES: usize = 64;

/// The weighted vertex shaders of the two vertex formats.
const VS_2_BONES: &str = "dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_main";
const VS_4_BONES: &str = "dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_main_4_bones";

/// The ones that drop the points of a cut limb, which the engine takes with the blood shaders. Its shadow ones
/// (`vs30_shadow_dismember`) do not cut, so a cut body keeps its whole shadow.
const VS_2_BONES_CUT: &str = "dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_main_dismember";
const VS_4_BONES_CUT: &str = "dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_main_4_bones_dismember";
const SHADOW_VS_2_BONES: &str = "dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_shadow";
const SHADOW_VS_4_BONES: &str = "dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_shadow_4_bones";
const SHADOW_PS: &str = "dx11_sm_3_0_weightedcommon.hlsl_ps_ps30_shadow";

/// The blood shaders' map (`s_decal_blood_map`): where blood shows as the amount rises.
const BLOOD_MAP: &str = "commontextures/bloodmap.dds";

/// How strongly a burning man's embers glow (the engine's constant).
const BURN_GLOW: f32 = 0.5;

/// Three Kingdoms' for the casters without an alpha test (its [`SHADOW_PS`] discards by the base colour's alpha).
const TK_SHADOW_NOCLIP_PS: &str = "dx11_weighted.hlsl_enable_shadows_sm_5_0__ps_ps40_shadow_noclip";

/// The vertex stride of a two-bone mesh (`VertexFormat::Weighted`) and of a four-bone one (`Cinematic`).
const STRIDE_2_BONES: u32 = WEIGHTED_STRIDE;
const STRIDE_4_BONES: u32 = CINEMATIC_STRIDE;

/// One instance: TEXCOORD0..7 of the weighted vertex shaders.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SkinnedGpuInstance {
    /// TEXCOORD0..2: the rows of the 3x4 world matrix.
    world: [[f32; 4]; 3],

    /// TEXCOORD3: .x the palette's first texel, .y the blood amount, .zw added to the dirt map's uv.
    palette: [f32; 4],

    /// TEXCOORD4 to 5: passed to the pixel shader; 0 leaves the colour and gloss alone. The engine's (`WEIGHTED_MESH_V5::add_matrix_instance`):
    /// TEXCOORD4 decal index, alpha, selection and hidden highlight; TEXCOORD5 the count of bone weights after the
    /// palette ([`wce_scene::render_scene::SkinnedCut`]; 0: whole) and their threshold, damage,
    /// burn.
    params: [[f32; 4]; 2],

    /// TEXCOORD6: the tint, rgb and in `.w` the colour mask channel it applies to (1 to 3; 0: none).
    tint: [f32; 4],

    /// TEXCOORD7: .x the burn amount, .y its glow.
    extra: [f32; 4],
}

/// The variation of a material's shaders an instance takes (the engine's render flags 0x400 and 0x200).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Look {
    #[default]
    Plain,
    Blood,
    Burn,
}

impl Look {
    /// A cut one the blood shaders, which alone drop the points cut off; else burning wins, as in the engine.
    fn of(w: &Wounds) -> Self {
        if w.cut.is_none() && w.burn > 0.0 {
            Self::Burn
        } else if w.cut.is_some() || w.blood > 0.0 {
            Self::Blood
        } else {
            Self::Plain
        }
    }
}

/// What the instances of a part's meshes share, but for the LOD: one draw a mesh. In the order of the draws: by the model's path, not its
/// address, so that the draw order (blended parts) is the same in every run of the editor, and a scripted shot or a movie gives the same
/// pixels each time.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct PartKey<'a> {
    path: &'a str,

    /// The faction colours' bits.
    faction: [[u32; 3]; 4],
    casts_shadow: bool,
    look: Look,
    decal: [Option<&'a str>; 2],
}

/// A part's look on some soldiers: [`PartKey`], and its model.
struct PartLook<'a> {
    key: PartKey<'a>,
    model: Arc<GpuModel>,
    faction: [[f32; 3]; 4],

    /// Its place among the frame's paths, and among its keys: the order of the draws without comparing paths.
    path_rank: usize,
    rank: usize,

    /// [`model_reach`].
    reach: f32,
}

/// The instances of a part's meshes at a LOD among some of the soldiers: a mesh has only skinned ones or only rigid ones.
struct PartInstances {
    /// Into the frame's [`PartLook`]s.
    look: usize,
    lod: usize,
    crowd: usize,
    meshes: Vec<(Vec<SkinnedGpuInstance>, Vec<RigidInstance>)>,
}

/// `out` filled with the pieces, one after the other, on the pool.
fn join_pieces<T: Copy + Send + Sync + bytemuck::Zeroable>(out: &mut Vec<T>, pieces: &[&[T]]) {
    out.resize(pieces.iter().map(|p| p.len()).sum(), T::zeroed());
    let mut rest = out.as_mut_slice();
    let mut places = Vec::with_capacity(pieces.len());
    for p in pieces {
        let (place, after) = std::mem::take(&mut rest).split_at_mut(p.len());
        places.push((place, *p));
        rest = after;
    }

    places.into_par_iter().with_min_len(64).for_each(|(place, p)| place.copy_from_slice(p));
}

/// Rows of bones to put in the palette texture from a texel on, and the cut's weights after them.
struct PaletteRows<'a> {
    at: usize,
    bones: &'a [[f32; 12]],
    cut: Option<&'a SkinnedCut>,
}

impl PaletteRows<'_> {
    /// The texels they take (the next palette on a bone's start again).
    fn len(bones: usize, cut: bool) -> usize {
        if cut { (bones * 3 + bones.div_ceil(4)).next_multiple_of(3) } else { bones * 3 }
    }

    /// Over `texels`, theirs.
    fn write(&self, texels: &mut [[f32; 4]]) {
        let (rows, rest) = texels.split_at_mut(self.bones.len() * 3);
        rows.copy_from_slice(bytemuck::cast_slice(self.bones));
        if let Some(c) = self.cut {
            // Four a texel.
            let weight = |b: usize| c.weights.get(b).copied().unwrap_or(KEPT_BONE);
            let weights = self.bones.len().div_ceil(4);
            for (t, texel) in rest.iter_mut().enumerate() {
                *texel = if t < weights { std::array::from_fn(|k| weight(t * 4 + k)) } else { [0.0; 4] };
            }
        }
    }
}

/// The most soldiers a thread takes at a time.
const SOLDIERS_AT_ONCE: usize = 96;

/// The soldiers `at` their places, in their order, by crowds: [`SOLDIERS_AT_ONCE`] at most, the next one's begun where a soldier stands
/// far from the last (another unit, another rank), once a crowd has half of that.
fn crowds_of(at: &[[f32; 3]]) -> Vec<std::ops::Range<usize>> {
    let mut out = vec![];
    let mut first = 0;
    for i in 1..=at.len() {
        let far = || (0..3).map(|k| (at[i][k] - at[i - 1][k]).powi(2)).sum::<f32>() > 12.0 * 12.0;
        if i == at.len() || i - first >= SOLDIERS_AT_ONCE || (i - first >= SOLDIERS_AT_ONCE / 2 && far()) {
            out.push(first..i);
            first = i;
        }
    }

    out
}

/// The instances of one mesh, in a row of the instance buffer.
#[derive(Clone)]
struct Run {
    model: Arc<GpuModel>,

    /// 0: the model's LOD 0, n: its coarser LOD n - 1.
    lod: usize,
    mesh: usize,
    faction: [[f32; 3]; 4],
    casts_shadow: bool,
    look: Look,

    /// The decal's textures (`SkinnedPart`), for a mesh with a decal.
    decal: [Option<String>; 2],
    /// Whose they are, crowd by crowd: into [`SkinnedDraws::pieces`].
    pieces: std::ops::Range<usize>,
}

/// A run's instances of one crowd.
#[derive(Clone, Copy)]
struct Piece {
    crowd: usize,
    first: u32,
    count: u32,
}

/// The soldiers a thread took at once: the sphere no point of theirs is out of, in the scene. What a view doesn't reach isn't drawn in it.
#[derive(Clone, Copy)]
struct Crowd {
    centre: [f32; 3],
    radius: f32,

    /// The highest any of them reaches.
    top: f32,
}

impl Crowd {
    /// Around spheres.
    fn around(spheres: impl Iterator<Item = ([f32; 3], f32)>) -> Self {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (at, r) in spheres {
            for k in 0..3 {
                lo[k] = lo[k].min(at[k] - r);
                hi[k] = hi[k].max(at[k] + r);
            }
        }

        let half: [f32; 3] = std::array::from_fn(|k| (hi[k] - lo[k]) * 0.5);
        Self { centre: std::array::from_fn(|k| (hi[k] + lo[k]) * 0.5), radius: half.iter().map(|h| h * h).sum::<f32>().sqrt(), top: hi[1] }
    }
}

/// The most a matrix's 3x3 lengthens a vector (rows of 4; never less than it does): its longest column for a turn and a scale, else its
/// Frobenius norm.
fn stretch(m: &[f32]) -> f32 {
    let column = |c: usize| [m[c], m[4 + c], m[8 + c]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let c = [column(0), column(1), column(2)];
    let squares = c.map(|v| dot(v, v));
    let longest = squares[0].max(squares[1]).max(squares[2]);
    let square = [(0, 1), (0, 2), (1, 2)].iter().all(|&(a, b)| dot(c[a], c[b]).abs() <= longest * 1e-3);
    // A hair over: the columns are square to a thousandth.
    if square { (longest * 1.003).sqrt() } else { squares.iter().sum::<f32>().sqrt() }
}

/// How far from its bone's place, and how lengthened, a pose carries a point: the most over its bones.
fn pose_reach(bones: &[[f32; 12]]) -> (f32, f32) {
    bones
        .iter()
        .fold((0.0, 0.0), |(far, long), b| (f32::max(far, (b[3] * b[3] + b[7] * b[7] + b[11] * b[11]).sqrt()), f32::max(long, stretch(b))))
}

/// The farthest a model's vertices are from its origin, at any LOD.
fn model_reach(model: &GpuModel) -> f32 {
    let meshes = model.meshes.iter().chain(model.lods.iter().flat_map(|l| &l.meshes));
    let far = meshes.map(|m| {
        let corner = |lo: f32, hi: f32| lo.abs().max(hi.abs());
        let c = Float3::new(corner(m.bmin.x, m.bmax.x), corner(m.bmin.y, m.bmax.y), corner(m.bmin.z, m.bmax.z));
        length(c) + length(m.offset)
    });
    far.fold(0.0, f32::max)
}

impl Run {
    fn mesh(&self) -> &GpuMesh {
        match self.lod {
            0 => &self.model.meshes[self.mesh],
            l => &self.model.lods[l - 1].meshes[self.mesh],
        }
    }
}

/// The skinned entities and what they drew last.
#[derive(Default)]
pub(crate) struct SkinnedDraws {
    /// The skinned entities, and the scene's structure they were listed at.
    ids: Vec<EntityId>,
    scene_id: usize,
    revision: u64,

    palette: Option<ID3D11Texture2D>,
    palette_srv: Option<ID3D11ShaderResourceView>,
    palette_lines: usize,
    palette_width: usize,

    /// The runs' instances by crowd, and the crowds.
    pieces: Vec<Piece>,
    crowds: Vec<Crowd>,

    /// What the runs and the buffers were made of: the scene and its revisions, the view's place; none: to make again.
    made_of: Option<(usize, u64, u64, u64, [u32; 7])>,

    /// The LODs of choice when they were made.
    lods: crate::draw_set::LodChoice,

    /// The models they are of, by the cache's path.
    models: Vec<(String, Arc<GpuModel>)>,

    /// The palettes' texels, kept for the next frame's (ten megabytes with twenty cohorts).
    texels: Vec<[f32; 4]>,

    /// The instances, kept likewise.
    placed: (Vec<SkinnedGpuInstance>, Vec<RigidInstance>),
    instances: Option<ID3D11Buffer>,
    capacity: usize,
    rigid_instances: Option<ID3D11Buffer>,
    rigid_capacity: usize,
    runs: Vec<Run>,

    /// Three Kingdoms: the instance records (`TK_RECORD` bytes each) and their raw view.
    tk_records: Option<ID3D11Buffer>,
    tk_records_srv: Option<ID3D11ShaderResourceView>,
    tk_capacity: usize,
}

/// The size of a Three Kingdoms weighted instance record.
const TK_RECORD: usize = 188;

/// A Three Kingdoms instance record of an instance: the world rows (now and the previous frame), the palette's first texel (now and
/// the previous frame), the rest zero.
fn tk_record(i: &SkinnedGpuInstance) -> [u8; TK_RECORD] {
    let mut r = [0u8; TK_RECORD];
    let mut put = |at: usize, v: f32| r[at..at + 4].copy_from_slice(&v.to_le_bytes());
    for (k, row) in i.world.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            put(k * 16 + c * 4, *v);
            put(48 + k * 16 + c * 4, *v);
        }
    }
    put(96, i.palette[0]);
    put(184, i.palette[0]);
    r
}

/// A mesh's vertices are skinned (else it is a static mesh on a bone).
fn is_skinned(m: &GpuMesh) -> bool {
    matches!(m.kind, MeshKind::Weighted | MeshKind::WeightedSkin | MeshKind::WeightedCloth)
}

fn matrix_of(rows: &[f32; 12]) -> Float4x4 {
    let mut m = Float4x4::IDENTITY;
    for (r, row) in m.m.iter_mut().take(3).enumerate() {
        row.copy_from_slice(&rows[r * 4..r * 4 + 4]);
    }

    m
}

/// The input layout of a vertex format (from the shaders' code and the file's layout): the bytes of the bone indices and weights are read
/// BGRA, as normals are, so `v1.zyx` are the file's bytes 0, 1, 2.
fn layout_of(stride: u32) -> Vec<InputElement> {
    let (f16x4, f16x2, bytes, f32x4) =
        (DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT);
    let mut el = if stride == STRIDE_2_BONES {
        vec![
            element(c"POSITION", 0, f16x4, 0, 0, false),
            element(c"POSITION", 1, bytes, 0, 8, false),
            element(c"POSITION", 2, bytes, 0, 12, false),
            element(c"POSITION", 3, f16x2, 0, 16, false),
            element(c"POSITION", 4, bytes, 0, 20, false),
            element(c"POSITION", 5, bytes, 0, 24, false),
        ]
    } else {
        vec![
            element(c"POSITION", 0, f16x4, 0, 0, false),
            element(c"POSITION", 1, bytes, 0, 8, false),
            element(c"POSITION", 2, bytes, 0, 12, false),
            element(c"POSITION", 3, bytes, 0, 16, false),
            element(c"POSITION", 4, f16x2, 0, 20, false),
            element(c"POSITION", 5, bytes, 0, 24, false),
            element(c"POSITION", 6, bytes, 0, 28, false),
        ]
    };

    el.extend((0..8).map(|i| element(c"TEXCOORD", i, f32x4, 1, i * 16, true)));
    el
}

/// Three Kingdoms' input layout (`model_cache::skinned_stride`: 32 bytes for two bones, 36 for four): Attila's vertex elements, then
/// COLOR0; no instance stream (the instances are records: [`TK_RECORD`]).
fn layout_of_three_kingdoms(stride: u32) -> Vec<InputElement> {
    let attila = if stride == STRIDE_2_BONES + 4 { STRIDE_2_BONES } else { STRIDE_4_BONES };
    let mut el = layout_of(attila);
    // without the eight instance TEXCOORDs Attila's layouts end with
    el.truncate(el.len() - 8);
    el.push(element(c"COLOR", 0, DXGI_FORMAT_B8G8R8A8_UNORM, 0, attila, false));
    el
}

/// The G-buffer pixel shader of a mesh: its material's family and, for skin, the entry the skin lighting reads (`_skin`; the engine takes
/// `_skin_slm` only when the device turns stencil writes off), `_noclip` for the materials that aren't alpha-tested
/// (`WEIGHTED_MESH_V5::technique_type`), and `_no_faction_colour` for a mesh without a colour mask of its own (slot 3 empty or the engine's
/// stand-in: [`GpuMesh::colour_mask`]; docs/re/units.md).
///
/// Bloodied and burning ones have families of their own. The burn ones with a decal have no skin entry: burning skin goes without its
/// decal (**ASSUMPTION**: which one the engine takes isn't traced).
fn gbuffer_ps(m: &GpuMesh, look: Look) -> String {
    // A sail: `weightedcloth`, which has no dirt or decal variants: it always samples its dirt map and mask (the mesh's `dirt`), and its
    // damage and fire maps (bound in `draw_skinned_gbuffer`).
    if m.kind == MeshKind::WeightedCloth {
        let noclip = if m.alpha_mode == 1 { "" } else { "_noclip" };
        let faction = if m.colour_mask { "" } else { "_no_faction_colour" };
        return format!("dx11_sm_3_0_weightedcloth.hlsl_ps_ps30_gbuffer{noclip}{faction}");
    }

    let decal = m.decal && !(look == Look::Burn && m.kind == MeshKind::WeightedSkin);
    let family = match (m.dirt, decal, look) {
        (false, false, Look::Plain) => "weighted",
        (false, false, _) => "weightedwith",
        (true, false, _) => "weightedwithdirt",
        (false, true, _) => "weightedwithdecal",
        (true, true, _) => "weightedwithdecaldirt",
    };
    let variation = match look {
        Look::Plain => "",
        Look::Blood => "blood",
        Look::Burn => "burn",
    };

    let skin = if m.kind == MeshKind::WeightedSkin { "_skin" } else { "" };
    let noclip = if m.alpha_mode == 1 { "" } else { "_noclip" };
    let faction = if m.colour_mask { "" } else { "_no_faction_colour" };
    format!("dx11_sm_3_0_{family}{variation}.hlsl_ps_ps30_gbuffer{skin}{noclip}{faction}")
}

/// The G-buffer pixel shader of a static mesh on a bone. A material with neither dirt nor decal has no blood shader: it stays clean.
fn rigid_ps(m: &GpuMesh, look: Look) -> String {
    let alpha = m.alpha_mode == 1;
    let variation = match look {
        Look::Plain => "",
        Look::Blood => "blood",
        Look::Burn => "burn",
    };
    let entry = if alpha { "ps30_gbuffer_alpha_test" } else { "ps30_gbuffer" };
    match (m.kind, m.dirt, look, alpha) {
        (MeshKind::RigidDecal, true, _, _) => format!("dx11_sm_3_0_rigidwithdecaldirt{variation}mesh.hlsl_ps_{entry}"),
        (MeshKind::RigidDecal, false, _, _) => format!("dx11_sm_3_0_rigidwithdecal{variation}mesh.hlsl_ps_{entry}"),
        (MeshKind::Dirtmap, _, Look::Blood, _) => format!("dx11_sm_3_0_rigidwithdirtbloodmesh.hlsl_ps_{entry}"),
        (MeshKind::Dirtmap, _, Look::Burn, false) => DIRT_BURN_GBUFFER_PS.to_owned(),
        (MeshKind::Dirtmap, _, Look::Burn, true) => DIRT_BURN_GBUFFER_ALPHA_PS.to_owned(),
        (MeshKind::Dirtmap, _, Look::Plain, false) => DIRT_GBUFFER_PS.to_owned(),
        (MeshKind::Dirtmap, _, Look::Plain, true) => DIRT_GBUFFER_ALPHA_PS.to_owned(),
        (_, _, Look::Burn, false) => FIRE_GBUFFER_PS.to_owned(),
        (_, _, Look::Burn, true) => FIRE_GBUFFER_ALPHA_PS.to_owned(),
        (_, _, _, false) => RIGID_GBUFFER_PS.to_owned(),
        (_, _, _, true) => RIGID_GBUFFER_ALPHA_PS.to_owned(),
    }
}

/// A part's dirt map offset on the axes the mesh's material asks for one.
fn dirt_offset(m: &GpuMesh, offset: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| if m.random_tile[i] { offset[i] } else { 0.0 })
}

/// The lines `texels` take in the palette texture.
#[cfg(test)]
fn lines_of(texels: usize) -> usize {
    lines_in(texels, PALETTE_WIDTH)
}

fn lines_in(texels: usize, width: usize) -> usize {
    texels.div_ceil(width)
}

impl Renderer {
    /// Writes the frame's palettes and instances (before the first pass that draws them). `eye` is the view's: `self.camera` may still be the environment
    /// cube's here, every fourth frame, and the LODs picked from it put all the soldiers at their distance from the battle's centre for that frame.
    pub(crate) fn prepare_skinned(&mut self, scene: &RenderScene, eye: Float3) {
        let scene_id = scene.uid();
        if self.skinned.scene_id != scene_id || self.skinned.revision != scene.structure_revision() {
            self.skinned.scene_id = scene_id;
            self.skinned.revision = scene.structure_revision();
            self.skinned.ids = scene.entities().iter().filter(|e| matches!(e.payload, Payload::SkinnedInstance(_))).map(|e| e.id).collect();
        }

        if self.skinned.ids.is_empty() {
            self.skinned.runs.clear();
            return;
        }

        wce_prof!("render.skinned_prepare");
        // Nobody moved, nor the view (their LODs): the last frame's palettes and instances are still in their buffers.
        let (units, o) = (self.camera.units, self.camera.origin);
        let view = [eye.x, eye.y, eye.z, o.x, o.y, o.z, units].map(f32::to_bits);
        let made_of = (scene_id, scene.structure_revision(), scene.content_revision(), scene.pose_revision(), view);
        if self.skinned.lods != self.settings.lods {
            self.skinned.lods.clone_from(&self.settings.lods);
            self.skinned.made_of = None;
        }

        if !self.settings.deterministic && self.skinned.made_of == Some(made_of) && self.skinned_models_kept() {
            self.set_palette_size();
            return;
        }

        self.skinned.made_of = None;
        self.skinned.runs.clear();
        // Fixed-step runs: every part's model is asked for, then waited on (as the mesh draws do), so a part never shows a frame
        // later in one run than in another (the Cinematic tool's movies, scripted shots).
        if self.settings.deterministic {
            for &id in &self.skinned.ids {
                if let Some(e) = scene.find(id)
                    && let Payload::SkinnedInstance(s) = &e.payload
                    && scene.drawable(e)
                {
                    for part in s.parts.iter() {
                        self.models.try_get(&format!("{}{MODEL_SKINNED_SUFFIX}", part.model), 0.0);
                    }
                }
            }

            self.models.wait_all();
        }

        let rome2 = self.game == super::game::RenderGame::Rome2;
        let soldiers: Vec<(&Entity, &SkinnedInstance, f32)> = self
            .skinned
            .ids
            .iter()
            .filter_map(|&id| scene.find(id))
            .filter_map(|e| match &e.payload {
                Payload::SkinnedInstance(s) if scene.drawable(e) && !s.palette.is_empty() => {
                    // The file's LOD distances are in game units.
                    let pos = Float3::new(e.world.m[0][3], e.world.m[1][3], e.world.m[2][3]);
                    Some((e, s, length(pos - eye) * units))
                }
                _ => None,
            })
            .collect();

        // Each look of a part once a frame, numbered: a crew's men share a few dozen over thousands of parts, and the men in step share one
        // list of parts.
        let mut found: HashMap<&str, Option<Arc<GpuModel>>> = HashMap::new();
        let mut looks: Vec<PartLook> = vec![];
        let mut look_of: HashMap<PartKey, usize> = HashMap::new();
        // By list of parts and what its men have besides: a look a part (none: its model isn't there yet).
        let mut kits: Vec<Vec<Option<usize>>> = vec![];
        let mut kit_of: HashMap<(usize, [[u32; 3]; 4], bool, Look), usize> = HashMap::new();
        let mut worn: Vec<usize> = Vec::with_capacity(soldiers.len());
        for (_, s, distance) in &soldiers {
            // Rome II's own shaders weren't looked at for these: its men stay as they are.
            let look = if rome2 { Look::Plain } else { Look::of(&s.wounds) };
            let colours = s.faction_colours.map(|c| c.map(f32::to_bits));
            worn.push(*kit_of.entry((Arc::as_ptr(&s.parts) as usize, colours, s.casts_shadow, look)).or_insert_with(|| {
                let of_part = |part: &SkinnedPart| {
                    (part.masks.map(|m| s.faction_colours[usize::from(m)]), part.masks.map(|m| colours[usize::from(m)]))
                };
                kits.push(
                    s.parts
                        .iter()
                        .map(|part| {
                            let path = part.model.as_str();
                            let model = found
                                .entry(path)
                                .or_insert_with(|| self.models.try_get(&format!("{path}{MODEL_SKINNED_SUFFIX}"), *distance))
                                .as_ref()?;
                            let (faction, bits) = of_part(part);
                            let decal = [part.decal_diffuse.as_deref(), part.decal_normal.as_deref()];
                            let key = PartKey { path, faction: bits, casts_shadow: s.casts_shadow, look, decal };
                            Some(*look_of.entry(key).or_insert_with(|| {
                                looks.push(PartLook {
                                    key,
                                    model: model.clone(),
                                    faction,
                                    path_rank: 0,
                                    rank: 0,
                                    reach: model_reach(model),
                                });
                                looks.len() - 1
                            }))
                        })
                        .collect(),
                );
                kits.len() - 1
            }));
        }

        // None while one isn't there (it may be loading).
        let kept: Option<Vec<(String, Arc<GpuModel>)>> =
            found.iter().map(|(path, model)| Some((format!("{path}{MODEL_SKINNED_SUFFIX}"), model.clone()?))).collect();
        let mut by_key: Vec<usize> = (0..looks.len()).collect();
        by_key.sort_unstable_by(|&a, &b| looks[a].key.cmp(&looks[b].key));
        let mut path_rank = 0;
        for (rank, &k) in by_key.iter().enumerate() {
            if rank > 0 && looks[by_key[rank - 1]].key.path != looks[k].key.path {
                path_rank += 1;
            }

            (looks[k].path_rank, looks[k].rank) = (path_rank, rank);
        }

        // By its distance, but for the models shown at a LOD of choice.
        let choice = &self.settings.lods;
        let lod_of = |path: &str, model: &GpuModel, distance: f32| {
            if let Some(lod) = choice.of(path, model.lods.len() + 1) {
                return lod;
            }

            (0..=model.lods.len())
                .find(|&l| match l {
                    0 => model.distance == 0.0 || distance <= model.distance,
                    l => distance <= model.lods[l - 1].distance,
                })
                .unwrap_or(model.lods.len())
        };

        // Where each palette goes. One an instance shares with others is written once; a cut one's bone weights follow it.
        let mut palettes: Vec<PaletteRows> = vec![];
        let mut texel_count = 0;
        let mut offsets: Vec<usize> = vec![0; soldiers.len()];
        // Rome II: a palette from a bone on (a sail's), a line of its own; by palette and first bone, its line.
        let mut line_of = HashMap::<(usize, usize), usize>::new();
        if rome2 {
            for (_, s, distance) in &soldiers {
                for part in s.parts.iter().filter(|p| p.bone.is_none()) {
                    let Some(Some(model)) = found.get(part.model.as_str()) else { continue };
                    let lod = lod_of(&part.model, model, *distance);
                    let meshes = if lod == 0 { &model.meshes } else { &model.lods[lod - 1].meshes };
                    for base in meshes.iter().filter(|m| is_skinned(m)).map(|m| m.palette_base as usize) {
                        line_of.entry((Arc::as_ptr(&s.palette) as usize, base)).or_insert_with(|| {
                            let line = lines_in(texel_count, ROME2_PALETTE_WIDTH);
                            let bones = &s.palette[base.min(s.palette.len())..];
                            let bones = &bones[..bones.len().min(ROME2_PALETTE_WIDTH / 3)];
                            palettes.push(PaletteRows { at: line * ROME2_PALETTE_WIDTH, bones, cut: None });
                            texel_count = line * ROME2_PALETTE_WIDTH + PaletteRows::len(bones.len(), false);
                            line
                        });
                    }
                }
            }
        } else {
            let mut offset_of = HashMap::<(usize, usize), usize>::new();
            for ((_, s, _), offset) in soldiers.iter().zip(&mut offsets) {
                let cut = s.wounds.cut.as_ref();
                let weights = cut.map_or(0, |c| Arc::as_ptr(&c.weights) as usize);
                *offset = *offset_of.entry((Arc::as_ptr(&s.palette) as usize, weights)).or_insert_with(|| {
                    let at = texel_count;
                    palettes.push(PaletteRows { at, bones: &s.palette, cut });
                    texel_count += PaletteRows::len(s.palette.len(), cut.is_some());
                    at
                });
            }
        }

        // What no point of a soldier is farther from him than: each pose's bones once, and his parts' models.
        let mut pose_of: HashMap<(usize, usize), usize> = HashMap::new();
        let mut poses: Vec<&SkinnedInstance> = vec![];
        let posed: Vec<usize> = soldiers
            .iter()
            .map(|(_, s, _)| {
                *pose_of.entry((Arc::as_ptr(&s.palette) as usize, Arc::as_ptr(&s.bones) as usize)).or_insert_with(|| {
                    poses.push(s);
                    poses.len() - 1
                })
            })
            .collect();
        let poses: Vec<[(f32, f32); 2]> =
            poses.par_iter().with_min_len(16).map(|s| [pose_reach(&s.palette), pose_reach(&s.bones)]).collect();
        let reach_of = |(e, s, _): &(&Entity, &SkinnedInstance, f32), kit: usize, pose: usize| -> f32 {
            let [(skin_far, skin_long), (bone_far, bone_long)] = poses[pose];
            let far = s.parts.iter().zip(&kits[kit]).filter_map(|(part, look)| {
                let reach = looks[(*look)?].reach;
                let (off, long) = pose_reach(std::slice::from_ref(&part.offset));
                // Skinned, on a bone, or (without bones) on the figure itself.
                let carried = off + long * reach;
                Some((skin_far + skin_long * reach).max(bone_far + bone_long * carried).max(carried))
            });
            far.fold(0.0, f32::max) * stretch(e.world.m.as_flattened())
        };
        let places: Vec<[f32; 3]> = soldiers.iter().map(|(e, ..)| std::array::from_fn(|k| e.world.m[k][3])).collect();
        let ranges = crowds_of(&places);
        let crowds: Vec<Crowd> =
            ranges.par_iter().map(|r| Crowd::around(r.clone().map(|i| (places[i], reach_of(&soldiers[i], worn[i], posed[i]))))).collect();

        // The instances, on the pool: some soldiers at a time, by what a draw's share.
        let (looks, kits, line_of) = (&looks, &kits, &line_of);
        let made: Vec<Vec<PartInstances>> = ranges
            .par_iter()
            .enumerate()
            .map(|(crowd, r)| {
                let (some, offsets, worn) = (&soldiers[r.clone()], &offsets[r.clone()], &worn[r.clone()]);
                // By look, where its LODs are in `out`.
                let mut index: Vec<Vec<(usize, usize)>> = vec![vec![]; looks.len()];
                let mut out: Vec<PartInstances> = vec![];
                for ((&(e, s, distance), &palette), &kit) in some.iter().zip(offsets).zip(worn) {
                    let look = if rome2 { Look::Plain } else { Look::of(&s.wounds) };
                    let cut = s.wounds.cut.as_ref().filter(|_| !rome2);
                    let cut_params = cut.map_or([0.0; 2], |c| [s.palette.len() as f32, c.threshold]);
                    let gone = |bone: Option<u32>| cut.zip(bone).is_some_and(|(c, b)| c.weights.get(b as usize) == Some(&0.0));

                    // Scene units to game units, around the render origin.
                    let rows = |m: &Float4x4| -> [[f32; 4]; 3] {
                        std::array::from_fn(|r| {
                            let mut row: [f32; 4] = std::array::from_fn(|c| m.m[r][c] * units);
                            row[3] -= [o.x, o.y, o.z][r] * units;
                            row
                        })
                    };

                    let world = rows(&e.world);
                    for (part, of) in s.parts.iter().zip(&kits[kit]) {
                        let Some(of) = *of else { continue };
                        let model = &looks[of].model;
                        let lod = lod_of(&part.model, model, distance);
                        let meshes = if lod == 0 { &model.meshes } else { &model.lods[lod - 1].meshes };
                        let at = match index[of].iter().find(|(l, _)| *l == lod) {
                            Some(&(_, at)) => at,
                            None => {
                                index[of].push((lod, out.len()));
                                out.push(PartInstances { look: of, lod, crowd, meshes: vec![Default::default(); meshes.len()] });
                                out.len() - 1
                            }
                        };
                        for (m, (skinned, rigid)) in meshes.iter().zip(&mut out[at].meshes) {
                            let dirt = dirt_offset(m, part.dirt_offset);
                            if is_skinned(m) {
                                if part.bone.is_some() {
                                    continue;
                                }

                                // A sail's mesh: its own bones, after the model's earlier sails' (3 texels a bone). Rome II: their line.
                                let base = m.palette_base as usize;
                                let first = if rome2 {
                                    line_of.get(&(Arc::as_ptr(&s.palette) as usize, base)).copied().unwrap_or(0) as f32 + 0.5
                                } else {
                                    (palette + 3 * base) as f32
                                };
                                skinned.push(SkinnedGpuInstance {
                                    world,
                                    palette: [first, s.wounds.blood, dirt[0], dirt[1]],
                                    params: [[0.0; 4], [cut_params[0], cut_params[1], 0.0, 0.0]],
                                    tint: part.tint,
                                    extra: if look == Look::Burn { [s.wounds.burn, BURN_GLOW, 0.0, 0.0] } else { [0.0; 4] },
                                });
                            } else {
                                // A static mesh: on its part's bone, or its material's, at the pivot its vertices are stored around.
                                let bone = part.bone.or(u32::try_from(m.bone).ok());
                                if gone(bone) {
                                    continue;
                                }

                                let bone = bone.and_then(|b| s.bones.get(b as usize));
                                let mut carrier = bone.map_or(e.world, |b| e.world * matrix_of(b)) * matrix_of(&part.offset);
                                if m.has_offset {
                                    for r in 0..3 {
                                        carrier.m[r][3] +=
                                            carrier.m[r][0] * m.offset.x + carrier.m[r][1] * m.offset.y + carrier.m[r][2] * m.offset.z;
                                    }
                                }

                                let p = |i: usize| std::array::from_fn(|k| DEFAULT_INSTANCE_PARAMS[i * 4 + k]);
                                // POSITION5.yz: the dirt map's offset; POSITION7: the tint (`STANDARD_RIGID_INSTANCE_DATA_VERTEX::m_tint`).
                                let p5 = [0.0, dirt[0], dirt[1], 0.0];
                                // POSITION6: .x the burn amount, .w the blood amount.
                                let p6 = match look {
                                    Look::Plain => p(2),
                                    Look::Blood => [p(2)[0], p(2)[1], p(2)[2], s.wounds.blood],
                                    Look::Burn => [s.wounds.burn, p(2)[1], p(2)[2], p(2)[3]],
                                };
                                rigid.push(RigidInstance { world: rows(&carrier), p4: p(0), p5, p6, p7: part.tint });
                            }
                        }
                    }
                }

                out
            })
            .collect();

        // The same mesh and colours in a row: one instanced draw, its instances in the soldiers' order. (Sorting every instance, with its
        // decals' paths, was most of 40 ms a frame with twenty cohorts.)
        let mut groups: Vec<([usize; 4], &PartInstances)> = made
            .iter()
            .flatten()
            .flat_map(|p| (0..p.meshes.len()).map(move |mesh| ([looks[p.look].path_rank, p.lod, mesh, looks[p.look].rank], p)))
            .collect();
        groups.sort_by_key(|(order, _)| *order);
        let (mut skinned_pieces, mut rigid_pieces) = (vec![], vec![]);
        let (mut skinned_count, mut rigid_count) = (0, 0);
        let mut runs: Vec<Run> = vec![];
        let mut by_crowd: Vec<Piece> = vec![];
        for same in groups.chunk_by(|(a, _), (b, _)| a == b) {
            let ([_, lod, mesh, _], part) = same[0];
            let first_piece = by_crowd.len();
            for (_, p) in same {
                let (skinned, rigid) = &p.meshes[mesh];
                // A mesh has the ones or the others.
                let (first, count) = if skinned.is_empty() { (rigid_count, rigid.len()) } else { (skinned_count, skinned.len()) };
                if count > 0 {
                    by_crowd.push(Piece { crowd: p.crowd, first: first as u32, count: count as u32 });
                }

                skinned_count += skinned.len();
                rigid_count += rigid.len();
                skinned_pieces.push(skinned.as_slice());
                rigid_pieces.push(rigid.as_slice());
            }

            if by_crowd.len() > first_piece {
                let PartLook { key, model, faction, .. } = &looks[part.look];
                runs.push(Run {
                    model: model.clone(),
                    lod,
                    mesh,
                    faction: *faction,
                    casts_shadow: key.casts_shadow,
                    look: key.look,
                    decal: key.decal.map(|d| d.map(str::to_owned)),
                    pieces: first_piece..by_crowd.len(),
                });
            }
        }

        let (mut skinned, mut rigid) = std::mem::take(&mut self.skinned.placed);
        join_pieces(&mut skinned, &skinned_pieces);
        join_pieces(&mut rigid, &rigid_pieces);

        // The palettes' texels, each palette its own piece of them.
        let mut texels = std::mem::take(&mut self.skinned.texels);
        texels.resize(texel_count, [0.0; 4]);
        let mut pieces = vec![];
        let (mut rest, mut at) = (texels.as_mut_slice(), 0);
        for p in &palettes {
            let len = PaletteRows::len(p.bones.len(), p.cut.is_some());
            let (piece, after) = std::mem::take(&mut rest).split_at_mut(p.at - at).1.split_at_mut(len);
            pieces.push((p, piece));
            (rest, at) = (after, p.at + len);
        }

        pieces.into_par_iter().with_min_len(16).for_each(|(p, piece)| p.write(piece));
        if self.write_palette(&texels) && self.write_instances(&skinned, &rigid) {
            (self.skinned.runs, self.skinned.pieces, self.skinned.crowds) = (runs, by_crowd, crowds);
            self.skinned.made_of = kept.is_some().then_some(made_of);
            self.skinned.models = kept.unwrap_or_default();
        }

        self.skinned.texels = texels;
        self.skinned.placed = (skinned, rigid);
    }

    /// The runs' models are still the cache's (and in use: it drops the ones not asked for).
    fn skinned_models_kept(&self) -> bool {
        self.skinned.models.iter().all(|(path, model)| self.models.try_get(path, 0.0).is_some_and(|m| Arc::ptr_eq(&m, model)))
    }

    /// The palette texture's size for the weighted shaders.
    fn set_palette_size(&mut self) {
        // Every frame, not only when it is made: a value is dropped while no loaded shader declares its buffer, and the texture
        // made on the first frame with a skinned model, before the weighted shaders loaded, kept zeros there for good (Rome 2's
        // main_emperor: every bone read texel 0, the horses of its props drawn as sticks across the map).
        let (width, height) = (self.skinned.palette_width, self.skinned.palette_lines);
        if self.game == super::game::RenderGame::Rome2 {
            // Read as (.y, .w): 1 / height and 1 / width.
            self.cbs.set_f("variant_animation_size", "g_animation_texture_height", &[height as f32, 1.0 / height as f32]);
            self.cbs.set_f("variant_animation_size", "g_animation_texture_width", &[width as f32, 1.0 / width as f32]);
        } else {
            self.cbs.set_f("variant_animation_size", "g_animation_texture_width", &[PALETTE_WIDTH as f32, height as f32]);
        }
    }

    fn write_palette(&mut self, texels: &[[f32; 4]]) -> bool {
        let width = if self.game == super::game::RenderGame::Rome2 { ROME2_PALETTE_WIDTH } else { PALETTE_WIDTH };
        let lines = lines_in(texels.len(), width);
        if lines > self.skinned.palette_lines || width != self.skinned.palette_width {
            let height = lines.next_power_of_two().max(PALETTE_LINES);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width as u32,
                Height: height as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE as u32,
                MiscFlags: 0,
            };

            let Ok(texture) = self.dev.create_texture_2d(&desc, None) else {
                self.error("cannot create the bone palette texture".to_owned());
                return false;
            };

            self.skinned.palette_srv = self.dev.create_shader_resource_view(&texture, None).ok();
            self.skinned.palette = Some(texture);
            self.skinned.palette_lines = height;
            self.skinned.palette_width = width;
        }

        self.set_palette_size();
        let Some(texture) = self.skinned.palette.clone() else { return false };
        let Ok(mut mapped) = self.ctx.map(&texture, 0, D3D11_MAP_WRITE_DISCARD, 0) else { return false };
        let pitch = mapped.row_pitch();
        let row = width * size_of::<[f32; 4]>();
        let Some(bytes) = mapped.get_mut(..(lines.max(1) - 1) * pitch + row) else { return false };
        bytes.par_chunks_mut(pitch).zip(texels.par_chunks(width)).with_min_len(8).for_each(|(out, line)| {
            let line: &[u8] = bytemuck::cast_slice(line);
            out[..line.len()].copy_from_slice(line);
        });
        true
    }

    /// Three Kingdoms: the instances as records in the raw buffer the weighted shaders read.
    fn write_tk_records(&mut self, skinned: &[SkinnedGpuInstance]) -> bool {
        if skinned.is_empty() {
            return true;
        }
        if skinned.len() > self.skinned.tk_capacity {
            let capacity = (skinned.len() * 2).max(256);
            let buffer = self.dev.create_buffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: (capacity * TK_RECORD) as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS as u32,
                    ..Default::default()
                },
                None,
            );
            let Ok(buffer) = buffer else {
                self.error("cannot create the 3K weighted instance records".to_owned());
                return false;
            };
            let mut d = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D11_SRV_DIMENSION_BUFFEREX,
                ..Default::default()
            };
            d.Anonymous.BufferEx = D3D11_BUFFEREX_SRV {
                FirstElement: 0,
                NumElements: (capacity * TK_RECORD / 4) as u32,
                Flags: 1, /* D3D11_BUFFEREX_SRV_FLAG_RAW */
            };
            self.skinned.tk_records_srv = self.dev.create_shader_resource_view(&buffer, Some(&d)).ok();
            self.skinned.tk_records = Some(buffer);
            self.skinned.tk_capacity = capacity;
        }
        let bytes: Vec<u8> = skinned.iter().flat_map(tk_record).collect();
        self.skinned
            .tk_records
            .clone()
            .is_some_and(|b| self.ctx.map(&b, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut m| m.write(0, &bytes)))
    }

    fn write_instances(&mut self, skinned: &[SkinnedGpuInstance], rigid: &[RigidInstance]) -> bool {
        // Three Kingdoms' skinned meshes read the records, not the stream.
        let skinned: &[SkinnedGpuInstance] = if self.game == super::game::RenderGame::ThreeKingdoms {
            if !self.write_tk_records(skinned) {
                return false;
            }
            &[]
        } else {
            skinned
        };
        if skinned.len() > self.skinned.capacity {
            self.skinned.capacity = (skinned.len() * 2).max(256);
            self.skinned.instances =
                dynamic_buffer(&self.dev, self.skinned.capacity * size_of::<SkinnedGpuInstance>(), D3D11_BIND_VERTEX_BUFFER);
        }

        if rigid.len() > self.skinned.rigid_capacity {
            self.skinned.rigid_capacity = (rigid.len() * 2).max(256);
            self.skinned.rigid_instances =
                dynamic_buffer(&self.dev, self.skinned.rigid_capacity * size_of::<RigidInstance>(), D3D11_BIND_VERTEX_BUFFER);
        }

        if !skinned.is_empty()
            && !self
                .skinned
                .instances
                .clone()
                .is_some_and(|b| self.ctx.map(&b, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut m| m.write(0, skinned)))
        {
            return false;
        }

        rigid.is_empty()
            || self
                .skinned
                .rigid_instances
                .clone()
                .is_some_and(|b| self.ctx.map(&b, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut m| m.write(0, rigid)))
    }

    /// Whether this frame's G-buffer has skin pixels: the skin lighting draws them.
    pub(crate) fn skin_drawn(&self) -> bool {
        self.skinned.runs.iter().any(|r| r.mesh().kind == MeshKind::WeightedSkin)
    }

    /// A mesh's decal: the part's textures, or none (its mask black, so that the decal adds nothing). A decal without a normal map lies flat
    /// (**ASSUMPTION**: the game's stand-in isn't traced; 36 of vanilla's definitions name a diffuse alone).
    fn bind_decal(&self, ps: &GameShader, run: &Run) {
        let srv = |path: &Option<String>, srgb: bool| {
            path.as_ref().and_then(|p| self.textures.get(p, srgb)).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()))
        };
        let (diffuse, normal) = (srv(&run.decal[0], true), srv(&run.decal[1], false));
        if diffuse.is_none() {
            bind_srv(&self.ctx, ps, "s_decal_mask", self.res.black_srv.as_ref());
        }

        bind_srv(&self.ctx, ps, "s_decal_diffuse", diffuse.as_ref().or(self.res.black_srv.as_ref()));
        let normal = normal.or_else(|| self.textures.flat_normal().read().ok().and_then(|t| t.srv.clone()));
        bind_srv(&self.ctx, ps, "s_decal_normal", normal.as_ref());
    }

    /// The vertex shader's textures: the palette, and the rigid passes' empty selection ids.
    fn bind_palette(&self, vs: &GameShader) {
        if self.game == super::game::RenderGame::ThreeKingdoms {
            self.bind_tk_palette(vs);
        } else {
            for (name, slot) in &vs.textures {
                // Attila's `t_animation_map`; Rome II's `s_animation_map`, sampled at the texels' corners: point.
                let srv = if name == "t_animation_map" || name == "s_animation_map" {
                    &self.skinned.palette_srv
                } else {
                    &self.res.instance_ids_srv
                };
                self.ctx.vs_set_shader_resources(*slot, std::slice::from_ref(srv));
            }
        }

        crate::shader_lib::bind_sampler(&self.ctx, vs, "s_animation_map", self.states.s_clamp_point.as_ref());
    }

    /// Three Kingdoms: the palette and the instance records, by slot, not by name: a 3K shader's slots are also listed under alias
    /// names (`t_animation_map_sampler`...), which would bind the empty ids over the palette.
    fn bind_tk_palette(&self, vs: &GameShader) {
        let slot_of = |names: &[&str]| names.iter().find_map(|n| vs.textures.get(*n).copied());
        let palette = slot_of(&["t_animation_map", "s_animation_map"]);
        let records = slot_of(&["b_instance_data"]);
        let mut slots: Vec<u32> = vs.textures.values().copied().collect();
        slots.sort_unstable();
        slots.dedup();
        for slot in slots {
            let srv = if Some(slot) == palette {
                &self.skinned.palette_srv
            } else if Some(slot) == records {
                &self.skinned.tk_records_srv
            } else {
                &self.res.instance_ids_srv
            };
            self.ctx.vs_set_shader_resources(slot, std::slice::from_ref(srv));
        }
    }

    fn skinned_vs(&mut self, stride: u32, shadow: bool, look: Look) -> Option<(Rc<GameShader>, ID3D11InputLayout)> {
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        let two_bones = if tk { stride == STRIDE_2_BONES + 4 } else { stride == STRIDE_2_BONES };
        // Three Kingdoms has no cut vertex shader here: a wounded man draws whole.
        let look = if tk { Look::Plain } else { look };
        let name = match (two_bones, shadow, look) {
            (true, false, Look::Blood) => VS_2_BONES_CUT,
            (false, false, Look::Blood) => VS_4_BONES_CUT,
            (true, false, _) => VS_2_BONES,
            (false, false, _) => VS_4_BONES,
            (true, true, _) => SHADOW_VS_2_BONES,
            (false, true, _) => SHADOW_VS_4_BONES,
        };

        let vs = self.shader(name)?;
        let elements = if tk { layout_of_three_kingdoms(stride) } else { layout_of(stride) };
        let layout = self.layout(&vs, name, &elements)?;
        Some((vs, layout))
    }

    /// The instance buffer of a mesh's kind.
    fn bind_instances(&self, m: &GpuMesh) {
        let (buffer, stride) = if is_skinned(m) {
            (&self.skinned.instances, size_of::<SkinnedGpuInstance>())
        } else {
            (&self.skinned.rigid_instances, size_of::<RigidInstance>())
        };
        self.ctx.set_vertex_buffers(1, std::slice::from_ref(buffer), &[stride as u32], &[0]);
    }

    /// The rigid passes' instances again.
    fn bind_rigid_ring(&self) {
        self.ctx.set_vertex_buffers(1, std::slice::from_ref(&self.draw_lists.ring.buffer), &[size_of::<RigidInstance>() as u32], &[0]);
    }

    /// The shaders of one mesh in the G-buffer, bound.
    fn bind_mesh_gbuffer(&mut self, m: &GpuMesh, look: Look) -> Option<Rc<GameShader>> {
        if is_skinned(m) {
            let (vs, layout) = self.skinned_vs(m.stride, false, look)?;
            let ps = self.shader(&gbuffer_ps(m, look))?;
            self.ctx.set_input_layout(Some(&layout));
            self.bind(&vs);
            self.bind_palette(&vs);
            self.bind(&ps);
            self.bind_wounds(&ps, look);
            return Some(ps);
        }

        let vs = self.shader(RIGID_VS)?;
        let ps = self.shader(&rigid_ps(m, look))?;
        let layout = self.layout(&vs, "rigid_std", &rigid_layout())?;
        self.ctx.set_input_layout(Some(&layout));
        self.bind(&vs);
        for &slot in vs.textures.values() {
            self.ctx.vs_set_shader_resources(slot, std::slice::from_ref(&self.res.instance_ids_srv));
        }

        self.bind(&ps);
        let snow = self.snow_normals_srv();
        bind_srv(&self.ctx, &ps, "s_fire_map", self.res.black_srv.as_ref());
        self.bind_wounds(&ps, look);
        bind_srv(&self.ctx, &ps, "s_snow_normals", snow.as_ref());
        bind_srv(&self.ctx, &ps, "s_diffuse_burn_map", self.res.black_srv.as_ref());
        bind_srv(&self.ctx, &ps, "s_dissolve_map", self.res.white_srv.as_ref());
        Some(ps)
    }

    /// The blood or fire map of a variation's shaders (linear: masks, not colours); without its file, nothing shows (black).
    fn bind_wounds(&self, ps: &GameShader, look: Look) {
        let (name, path) = match look {
            Look::Plain => return,
            Look::Blood => ("s_decal_blood_map", BLOOD_MAP),
            Look::Burn => ("s_fire_map", FIRE_MAP),
        };
        let srv = self.textures.get(path, false).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
        bind_srv(&self.ctx, ps, name, srv.as_ref().or(self.res.black_srv.as_ref()));
    }

    /// The skinned draws the last frame prepared (one per mesh and colours run): for checks.
    pub fn skinned_runs(&self) -> usize {
        self.skinned.runs.len()
    }

    /// Draws the units into the bound G-buffer. The rigid instances stay bound afterwards.
    pub(crate) fn draw_skinned_gbuffer(&mut self) {
        if self.skinned.runs.is_empty() {
            return;
        }

        wce_prof!("render.skinned_gbuffer");
        let runs = std::mem::take(&mut self.skinned.runs);
        let seen = self.crowds_in(&Frustum::from_view_projection(&self.camera.view_proj), None);
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
        for run in &runs {
            if !self.run_seen(run, &seen) {
                continue;
            }

            let m = run.mesh();
            self.ctx
                .set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), if m.kind == MeshKind::WeightedSkin { SKIN_STENCIL } else { 1 });
            self.cbs.set_f("rigid_faction_colours", "faction_colours", &faction_constants(&run.faction));
            if m.decal {
                self.cbs.set_f("rigid_config_PS", "g_decal_uv_rect_coords", &m.decal_rect);
            }

            self.upload();
            let Some(ps) = self.bind_mesh_gbuffer(m, run.look) else { continue };
            self.bind_instances(m);
            ps_samplers(&self.ctx, &ps, &self.states.s_wrap_aniso);
            let slots = self.slots_of(&ps);
            self.bind_mesh_material(&ps, &slots, m);

            // A sail's damage and burn: none (white: nothing discarded or darkened; black: no embers). Left unbound, the slots kept an
            // earlier draw's textures, which slid over the sails as they moved.
            if m.kind == MeshKind::WeightedCloth {
                bind_srv(&self.ctx, &ps, "s_diffuse_damage_map", self.res.white_srv.as_ref());
                bind_srv(&self.ctx, &ps, "s_fire_map", self.res.black_srv.as_ref());
                // Its wind ripples, scrolled by the time: the textures the WeightedCloth mesh's loader names (`FUN_117d2d00`), linear.
                for (name, path) in
                    [("normal0_sampler", "commontextures/flag_normal_1.dds"), ("normal1_sampler", "commontextures/flag_normal_2.dds")]
                {
                    let tex = self.textures.get(path, false).unwrap_or_else(|| self.textures.flat_normal());
                    let srv = tex.read().ok().and_then(|t| t.srv.clone());
                    bind_srv(&self.ctx, &ps, name, srv.as_ref());
                }
            }

            if m.decal {
                self.bind_decal(&ps, run);
            }

            self.draw_run(run, &seen);
        }

        self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 1);
        self.skinned.runs = runs;
        self.bind_rigid_ring();
    }

    /// Draws the units' casters into the bound shadow cascade, those it reaches. The caller binds its own shaders again; the rigid instances stay bound.
    pub(crate) fn draw_skinned_shadow(&mut self, cascade: &Frustum, reach: Option<&(ShadowReach, f32)>) {
        if self.skinned.runs.is_empty() {
            return;
        }

        let (Some(ps), Some(rigid_vs), Some(rigid_ps)) =
            (self.shader(SHADOW_PS), self.shader(RIGID_SHADOW_VS), self.shader(RIGID_SHADOW_PS))
        else {
            return;
        };
        let Some(rigid_layout) = self.layout(&rigid_vs, "rigid_std", &rigid_layout()) else { return };
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        let noclip = tk.then(|| self.shader(TK_SHADOW_NOCLIP_PS)).flatten();
        let runs = std::mem::take(&mut self.skinned.runs);
        let seen = self.crowds_in(cascade, reach);
        self.upload();
        for run in runs.iter().filter(|r| r.casts_shadow) {
            if !self.run_seen(run, &seen) {
                continue;
            }

            let m = run.mesh();
            if is_skinned(m) {
                let Some((vs, layout)) = self.skinned_vs(m.stride, true, run.look) else { continue };
                self.ctx.set_input_layout(Some(&layout));
                self.bind(&vs);
                self.bind_palette(&vs);
                let ps = noclip.as_ref().filter(|_| m.alpha_mode != 1).unwrap_or(&ps);
                self.bind(ps);
                ps_samplers(&self.ctx, ps, &self.states.s_wrap_linear);
                let diffuse = m.tex[crate::model_cache::TEX_DIFFUSE].read().ok().and_then(|t| t.srv.clone());
                bind_srv(&self.ctx, ps, "s_diffuse_map", diffuse.as_ref());
            } else {
                self.ctx.set_input_layout(Some(&rigid_layout));
                self.bind(&rigid_vs);
                for &slot in rigid_vs.textures.values() {
                    self.ctx.vs_set_shader_resources(slot, std::slice::from_ref(&self.res.instance_ids_srv));
                }

                self.bind(&rigid_ps);
            }

            self.bind_instances(m);
            let count = self.draw_run(run, &seen);
            self.draw_stats.shadow_instances += u64::from(count);
            self.draw_stats.shadow_triangles += u64::from(m.index_count / 3 * count);
        }

        self.skinned.runs = runs;
        self.bind_rigid_ring();
    }

    /// The crowds a view reaches; a cascade's, those whose shadows fall on what it shows (the reach, and how far its filter reads).
    fn crowds_in(&self, frustum: &Frustum, reach: Option<&(ShadowReach, f32)>) -> Vec<bool> {
        let casts = |c: &Crowd| reach.is_none_or(|(reach, blur)| !reach.outside(&c.centre, c.radius + blur, c.top + blur));
        self.skinned.crowds.iter().map(|c| !frustum.outside(&c.centre, c.radius) && casts(c)).collect()
    }

    /// The instances of a run whose crowds are `seen`, in its order (a draw a stretch of them); how many.
    fn draw_run(&mut self, run: &Run, seen: &[bool]) -> u32 {
        let m = run.mesh();
        self.ctx.set_vertex_buffers(0, std::slice::from_ref(&m.vb), &[m.stride], &[0]);
        self.ctx.set_index_buffer(m.ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
        let tk = self.game == super::game::RenderGame::ThreeKingdoms && is_skinned(m);
        let mut drawn = 0;
        for stretch in self.skinned.pieces[run.pieces.clone()].chunk_by(|a, b| seen[a.crowd] == seen[b.crowd]).filter(|p| seen[p[0].crowd])
        {
            let count = stretch.iter().map(|p| p.count).sum();
            // Three Kingdoms: where the draw's records start (the shaders add 188 per instance to it, counting from 0)
            if tk {
                self.cbs.set_i("instance_data", "instance_data_byte_offset", (stretch[0].first as usize * TK_RECORD) as i32);
                let _ = self.cbs.upload(&self.dev, &self.ctx);
            }

            self.ctx.draw_indexed_instanced(m.index_count, count, 0, 0, stretch[0].first);
            self.draw_stats.draw_calls += 1;
            drawn += count;
        }

        drawn
    }

    /// Whether any crowd of a run is `seen`.
    fn run_seen(&self, run: &Run, seen: &[bool]) -> bool {
        self.skinned.pieces[run.pieces.clone()].iter().any(|p| seen[p.crowd])
    }
}

/// `rigid_faction_colours.faction_colours`: float3[4], each at the start of a 16-byte row.
pub(crate) fn faction_constants(colours: &[[f32; 3]; 4]) -> [f32; 15] {
    std::array::from_fn(|i| if i % 4 == 3 { 0.0 } else { colours[i / 4][i % 4] })
}

#[cfg(test)]
mod tests {
    use super::{
        Crowd, Look, PALETTE_WIDTH, SkinnedGpuInstance, dirt_offset, faction_constants, gbuffer_ps, layout_of, layout_of_three_kingdoms,
        lines_of, pose_reach, rigid_ps, stretch, tk_record,
    };
    use crate::model_cache::{GpuMesh, MeshKind};
    use crate::renderer::game::RenderGame;
    use wce_scene::render_scene::{SkinnedCut, Wounds};

    #[test]
    fn a_bone_never_crosses_a_line() {
        assert_eq!(PALETTE_WIDTH % 3, 0);
        assert_eq!((lines_of(0), lines_of(1), lines_of(PALETTE_WIDTH), lines_of(PALETTE_WIDTH + 1)), (0, 1, 1, 2));
    }

    #[test]
    fn no_posed_point_is_out_of_its_crowd() {
        // A turn, a scale of 1.5 and a move; and a sheared one, whose columns aren't square.
        let (sin, cos) = (0.6_f32, 0.8_f32);
        let turned = [cos * 1.5, 0.0, sin * 1.5, 2.0, 0.0, 1.5, 0.0, -1.0, -sin * 1.5, 0.0, cos * 1.5, 0.5];
        let sheared = [1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 0.0, 0.0, 1.0, 0.0];
        let points = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.577, 0.577, 0.577], [0.3, 0.9, 0.3]];
        for bone in [turned, sheared] {
            let (far, long) = pose_reach(&[bone]);
            for p in points {
                let at: [f32; 3] =
                    std::array::from_fn(|r| bone[r * 4] * p[0] + bone[r * 4 + 1] * p[1] + bone[r * 4 + 2] * p[2] + bone[r * 4 + 3]);
                let reach = at.iter().map(|v| v * v).sum::<f32>().sqrt();
                let size = p.iter().map(|v| v * v).sum::<f32>().sqrt();
                assert!(reach <= far + long * size + 1e-4, "{reach} > {far} + {long} * {size}");
            }
        }
        assert!((stretch(&turned) - 1.5).abs() < 0.01);

        let crowd = Crowd::around([([0.0; 3], 1.0), ([10.0, 0.0, 0.0], 2.0)].into_iter());
        assert_eq!(crowd.centre, [5.5, 0.0, 0.0]);
        assert!(crowd.radius >= 6.5 && crowd.top == 2.0);
    }

    #[test]
    fn instance_is_the_eight_texcoords() {
        assert_eq!(size_of::<SkinnedGpuInstance>(), 8 * 16);
        assert_eq!((layout_of(28).len(), layout_of(32).len()), (6 + 8, 7 + 8));
    }

    fn blank_mesh(kind: MeshKind, dirt: bool, decal: bool, alpha_mode: i32) -> GpuMesh {
        let (vb, ib, offset, bmin, bmax) = (None, None, Default::default(), Default::default(), Default::default());
        let tex = std::array::from_fn(|_| Default::default());
        GpuMesh {
            vb,
            ib,
            index_count: 0,
            alpha_mode,
            stride: 28,
            kind,
            dirt,
            decal,
            bone: -1,
            decal_rect: [0.0; 4],
            uv2_tile: [0.0; 2],
            random_tile: [false; 2],
            tint: [0.0; 12],
            offset,
            has_offset: false,
            own: None,
            tex,
            diffuse_path: String::new(),
            normal_path: String::new(),
            unlit: false,
            colour_mask: true,
            displacement: None,
            bmin,
            bmax,
            snow: false,
            palette_base: 0,
            flag: false,
            cloth_vertices: None,
        }
    }

    #[test]
    fn three_kingdoms_vertices_are_attilas_and_a_colour() {
        use crate::model_cache::skinned_stride;
        use rpfm_lib::files::rigidmodel::vertices::VertexFormat;
        let elements = |format| layout_of_three_kingdoms(skinned_stride(RenderGame::ThreeKingdoms, format)).len();
        assert_eq!((elements(VertexFormat::Weighted), elements(VertexFormat::Cinematic)), (6 + 1, 7 + 1));
    }

    #[test]
    fn a_three_kingdoms_record_has_the_rows_and_the_palette_twice() {
        let world = [[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0], [9.0, 10.0, 11.0, 12.0]];
        let r = tk_record(&SkinnedGpuInstance { world, palette: [48.0, 1.0, 0.0, 0.0], ..Default::default() });
        let at = |o: usize| f32::from_le_bytes([r[o], r[o + 1], r[o + 2], r[o + 3]]);
        assert_eq!((at(0), at(44), at(48), at(92)), (1.0, 12.0, 1.0, 12.0));
        assert_eq!((at(96), at(100), at(180), at(184)), (48.0, 0.0, 0.0, 48.0));
    }

    #[test]
    fn a_material_picks_its_family_and_entry() {
        assert_eq!(
            gbuffer_ps(&blank_mesh(MeshKind::Weighted, false, false, -1), Look::Plain),
            "dx11_sm_3_0_weighted.hlsl_ps_ps30_gbuffer_noclip"
        );
        assert_eq!(
            gbuffer_ps(&blank_mesh(MeshKind::Weighted, true, true, 1), Look::Plain),
            "dx11_sm_3_0_weightedwithdecaldirt.hlsl_ps_ps30_gbuffer"
        );
        assert_eq!(
            gbuffer_ps(&blank_mesh(MeshKind::WeightedSkin, true, false, -1), Look::Plain),
            "dx11_sm_3_0_weightedwithdirt.hlsl_ps_ps30_gbuffer_skin_noclip"
        );
        assert_eq!(
            gbuffer_ps(&blank_mesh(MeshKind::WeightedSkin, false, true, 1), Look::Plain),
            "dx11_sm_3_0_weightedwithdecal.hlsl_ps_ps30_gbuffer_skin"
        );
        let unmasked =
            |kind, alpha_mode| gbuffer_ps(&GpuMesh { colour_mask: false, ..blank_mesh(kind, false, false, alpha_mode) }, Look::Plain);
        assert_eq!(unmasked(MeshKind::WeightedSkin, -1), "dx11_sm_3_0_weighted.hlsl_ps_ps30_gbuffer_skin_noclip_no_faction_colour");
        assert_eq!(unmasked(MeshKind::WeightedCloth, 1), "dx11_sm_3_0_weightedcloth.hlsl_ps_ps30_gbuffer_no_faction_colour");
    }

    #[test]
    fn wounds_pick_the_games_variations() {
        let ps = |kind, dirt, decal, look| gbuffer_ps(&blank_mesh(kind, dirt, decal, 1), look);
        assert_eq!(ps(MeshKind::Weighted, false, false, Look::Blood), "dx11_sm_3_0_weightedwithblood.hlsl_ps_ps30_gbuffer");
        assert_eq!(ps(MeshKind::WeightedSkin, true, true, Look::Blood), "dx11_sm_3_0_weightedwithdecaldirtblood.hlsl_ps_ps30_gbuffer_skin");
        assert_eq!(ps(MeshKind::Weighted, true, true, Look::Burn), "dx11_sm_3_0_weightedwithdecaldirtburn.hlsl_ps_ps30_gbuffer");
        // No skin entry with a decal: without it.
        assert_eq!(ps(MeshKind::WeightedSkin, true, true, Look::Burn), "dx11_sm_3_0_weightedwithdirtburn.hlsl_ps_ps30_gbuffer_skin");
        let rigid = |kind, look| rigid_ps(&blank_mesh(kind, false, false, -1), look);
        assert_eq!(rigid(MeshKind::RigidDecal, Look::Blood), "dx11_sm_3_0_rigidwithdecalbloodmesh.hlsl_ps_ps30_gbuffer");
        assert_eq!(rigid(MeshKind::Standard, Look::Blood), rigid(MeshKind::Standard, Look::Plain));
        assert_eq!(rigid(MeshKind::Standard, Look::Burn), super::FIRE_GBUFFER_PS);

        let cut = Some(SkinnedCut { weights: Default::default(), threshold: 0.5 });
        assert_eq!(Look::of(&Wounds { blood: 0.5, burn: 0.3, cut: None }), Look::Burn);
        assert_eq!(Look::of(&Wounds { blood: 0.0, burn: 0.3, cut }), Look::Blood);
        assert_eq!(Look::of(&Wounds::default()), Look::Plain);
    }

    #[test]
    fn dirt_moves_only_where_the_material_asks() {
        let mesh = |random_tile| GpuMesh { random_tile, ..blank_mesh(MeshKind::Weighted, true, false, 1) };
        assert_eq!(dirt_offset(&mesh([true, true]), [0.25, 0.5]), [0.25, 0.5]);
        assert_eq!(dirt_offset(&mesh([false, true]), [0.25, 0.5]), [0.0, 0.5]);
        assert_eq!(dirt_offset(&mesh([false, false]), [0.25, 0.5]), [0.0, 0.0]);
    }

    #[test]
    fn faction_colours_keep_their_rows() {
        let c = faction_constants(&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [10.0, 11.0, 12.0]]);
        assert_eq!(c, [1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0, 10.0, 11.0, 12.0]);
    }
}
