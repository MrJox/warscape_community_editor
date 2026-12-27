//! Three Kingdoms' models drawn with the shader their material names (docs/re/three_kingdoms_renderer.md, "Material shaders").
//!
//! An `.xml.material` names a shader, `shaders/<name>.xml.shader`, built from a node graph (`shaders/<name>.xml`) and compiled to
//! `dx11_shaders__<name>.xml.hlsl_...`. A texture's slot `s_xml_<x>` is `t_xml_<x>` in the compiled shader, a parameter `<x>` is `sp_<x>`
//! of its cbuffer `shader_params`; what the material leaves out has a default in the graph.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::asset_variation_db::{AssetVariationDb, PATH as VARIATION_DB, VariationQuery};
use wce_formats::wsmodel::XmlMaterial;
use wce_foundation::wce_prof;

use super::*;
use crate::draw_set::{DrawSet, Visible};
use crate::model_cache::{SharedTexture, TextureCache};
use crate::shader_lib::bind_srv;

/// The material shaders drawn: (name, vertex shader, pixel shader) of the G-buffer technique ("G-Buffer Standard"). A shader belongs here
/// when that pass takes nothing but the rigid instance, the material's textures and `shader_params`. A model of any other is drawn by its
/// rigid model's material type, with the textures that type knows.
///
/// Water has no G-buffer technique but "Deferred Opaque Gbuffer", and a pit's dark "Deferred Alpha" ([`Technique`]): water_3k.rs draws both.
///
/// - `rigid_rgb_mask`: rocks, cliffs and the mountains round a battle. Three tiling base colours, normals and surface maps, laid over
///   each other by the mask's red, green and blue; no base colour of their own.
/// - `rigid_rgb_mask_assetdb`: the same, the tiling textures keys of the asset variation database ([`asset_file`]).
/// - `rigid_rgb_mask_assetdb_terrain_blend`: that material with two tilings ([`complete`]), and the ground laid over it by the mask's
///   blue. The ground's share is not drawn yet: these have the plain shader, and rock there.
/// - `water`: the city canals and the water at the Red Cliffs; as a flat surface (`Water::material`) that of farms, marshes, salt pans.
/// - `water_vtx`: the battle tiles' rivers.
/// - `battle_dynasty_waterfall_01`: the waterfalls of the south's battle maps.
/// - `battle_terrain_holes`: the dark in a strip mine's pits, only as a flat surface.
pub const MATERIAL_SHADERS: [(&str, &str, &str); 7] = [
    (
        "rigid_rgb_mask",
        "dx11_shaders__rigid_rgb_mask.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__rigid_rgb_mask.xml.hlsl_enable_shadows_sm_5_0__ps_ps_main_gbuffer",
    ),
    (
        "rigid_rgb_mask_assetdb",
        "dx11_shaders__rigid_rgb_mask_assetdb.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__rigid_rgb_mask_assetdb.xml.hlsl_enable_shadows_sm_5_0__ps_ps_main_gbuffer",
    ),
    (
        "rigid_rgb_mask_assetdb_terrain_blend",
        "dx11_shaders__rigid_rgb_mask_assetdb.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__rigid_rgb_mask_assetdb.xml.hlsl_enable_shadows_sm_5_0__ps_ps_main_gbuffer",
    ),
    (
        "water",
        "dx11_shaders__water.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__water.xml.hlsl_sm_5_0__ps_ps_main_deferred_opaque_gbuffer",
    ),
    (
        "water_vtx",
        "dx11_shaders__water_vtx.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__water_vtx.xml.hlsl_sm_5_0__ps_ps_main_deferred_opaque_gbuffer",
    ),
    (
        "battle_dynasty_waterfall_01",
        "dx11_shaders__battle_dynasty_waterfall_01.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__battle_dynasty_waterfall_01.xml.hlsl_sm_5_0__ps_ps_main_deferred_opaque_gbuffer",
    ),
    (
        "battle_terrain_holes",
        "dx11_shaders__battle_terrain_holes.xml.hlsl_sm_5_0__vs_vs40_main",
        "dx11_shaders__battle_terrain_holes.xml.hlsl_sm_5_0__ps_ps_main_deferred_alpha",
    ),
];

/// The loaded pairs of [`MATERIAL_SHADERS`]; `None` for one that doesn't load.
pub(crate) type MaterialPairs = [Option<(Rc<GameShader>, Rc<GameShader>)>; MATERIAL_SHADERS.len()];

/// The namespace of the asset variation database the battle materials' keys are in.
const ASSET_NAMESPACE: &str = "battle_texture";

/// A material's texture: a file, or a key of the asset variation database, whose file is the scene's climate's.
#[derive(Clone, Debug)]
enum MaterialTexture {
    File(SharedTexture),
    Asset(String),
}

/// A material's textures and parameters, by the names its shader knows.
#[derive(Clone, Debug, Default)]
pub struct ShaderMaterial {
    /// (`t_xml_*`, texture).
    textures: Vec<(String, MaterialTexture)>,

    /// (`sp_*`, type, values).
    params: Vec<(String, String, Vec<f32>)>,
}

/// A mesh's material for its own shader.
#[derive(Clone, Debug)]
pub struct MeshMaterial {
    /// Its row of [`MATERIAL_SHADERS`].
    pub shader: usize,
    material: ShaderMaterial,
}

/// How a row of [`MATERIAL_SHADERS`] is drawn: its technique.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Technique {
    /// "G-Buffer Standard": with the other models.
    GBuffer,

    /// "Deferred Opaque Gbuffer": water, which lights itself, over the lit scene.
    Water,

    /// "Deferred Alpha": blended over the lit scene and its fog. No model has one.
    Blended,
}

/// The technique of a row of [`MATERIAL_SHADERS`], by its pixel shader.
pub fn technique(row: usize) -> Technique {
    let ps = MATERIAL_SHADERS[row].2;
    if ps.ends_with("_ps_main_deferred_opaque_gbuffer") {
        Technique::Water
    } else if ps.ends_with("_ps_main_deferred_alpha") {
        Technique::Blended
    } else {
        Technique::GBuffer
    }
}

/// The row of [`MATERIAL_SHADERS`] a material's shader has.
pub fn material_shader(shader: &str) -> Option<usize> {
    MATERIAL_SHADERS.iter().position(|(name, ..)| *name == shader)
}

/// A material with what it leaves out taken from its shader's graph. A `_terrain_blend` one has two tilings: with its first as the plain
/// shader's third, that shader gives what its own does before the ground is laid over it (both graphs).
pub fn complete(material: XmlMaterial, defaults: &XmlMaterial) -> XmlMaterial {
    let mut m = material.or_defaults(defaults);
    if m.shader.ends_with("_terrain_blend") {
        let third = |name: &str| name.contains("_1").then(|| name.replace("_1", "_3"));
        m.textures.extend(m.textures.clone().into_iter().filter_map(|(slot, file)| Some((third(&slot)?, file))));
        m.assets.extend(m.assets.clone().into_iter().filter_map(|(slot, key)| Some((third(&slot)?, key))));
        m.params.extend(m.params.clone().into_iter().filter_map(|(name, kind, values)| Some((third(&name)?, kind, values))));
    }

    m
}

/// The name the compiled shader gives a material's slot.
pub fn texture_name(slot: &str) -> String {
    slot.strip_prefix("s_xml_").map_or_else(|| slot.to_owned(), |x| format!("t_xml_{x}"))
}

/// What a texture that is in no pack is drawn with: the game's own materials name some that aren't (normals, surface and occlusion maps).
fn stand_in(slot: &str, textures: &TextureCache) -> (SharedTexture, &'static str) {
    if slot.contains("normal") {
        (textures.flat_normal(), "a flat normal")
    } else if slot.contains("surface_map") {
        (textures.rough(), "a rough surface")
    } else {
        (textures.white(), "white")
    }
}

/// Resolve the asset variation key for the scene's climate. For a missing or unknown climate use temperate. The database's
/// `default` would select subtropical rocks and has no ground textures. Season and precipitation do not change these materials.
pub fn asset_file(db: &AssetVariationDb, key: &str, climate: &str) -> Option<String> {
    let find = |climate: &str| {
        let query = VariationQuery::from([("climate".to_owned(), climate.to_owned())]);
        db.matches_in(ASSET_NAMESPACE, key, &query).variations.first().map(|v| v.filename().replace('\\', "/").to_lowercase())
    };
    [climate, "temperate"].into_iter().filter(|c| !c.is_empty()).find_map(find)
}

impl MeshMaterial {
    /// A material (with its shader's defaults) and its textures; `None` when its shader isn't drawn.
    pub(crate) fn load(material: &XmlMaterial, model: &str, textures: &TextureCache) -> Option<Arc<Self>> {
        let shader = material_shader(&material.shader)?;
        Some(Arc::new(Self { shader, material: ShaderMaterial::load(material, model, textures) }))
    }
}

impl ShaderMaterial {
    /// A material as it is and its textures; `user`: what it is on, for the log. A texture is read in the format of its file, as in the
    /// game's draws: the base colours, masks and occlusion maps say sRGB themselves.
    pub(crate) fn load(material: &XmlMaterial, user: &str, textures: &TextureCache) -> Self {
        let file = |slot: &str, path: &str| {
            textures.get_quiet(path, false).unwrap_or_else(|| {
                let (texture, name) = stand_in(slot, textures);
                textures.report_missing(path, &format!("{user}, {slot}"), name);
                texture
            })
        };
        let files = material.textures.iter().map(|(slot, path)| (texture_name(slot), MaterialTexture::File(file(slot, path))));
        let assets = material.assets.iter().map(|(slot, key)| (texture_name(slot), MaterialTexture::Asset(key.clone())));
        Self {
            textures: files.chain(assets).collect(),
            params: material.params.iter().map(|(name, kind, values)| (format!("sp_{name}"), kind.clone(), values.clone())).collect(),
        }
    }

    /// The bytes of a parameter; zeros for one the material lacks.
    fn param(&self, name: &str, size: usize) -> Vec<u8> {
        let mut bytes = match self.params.iter().find(|(n, ..)| n == name) {
            Some((_, kind, values)) if kind == "bool" => values.iter().flat_map(|v| i32::from(*v != 0.0).to_le_bytes()).collect::<Vec<_>>(),
            Some((_, _, values)) => bytemuck::cast_slice(values).to_vec(),
            None => vec![],
        };
        bytes.resize(size, 0);
        bytes
    }
}

/// The asset variation database's textures of the scene's climate.
#[derive(Default)]
pub(crate) struct AssetTextures {
    /// Read at the first use; `None` in it when it can't be.
    db: Option<Option<AssetVariationDb>>,
    climate: String,

    /// By key.
    found: HashMap<String, Option<SharedTexture>>,
}

impl Renderer {
    /// The texture of a key in the scene's climate.
    fn asset_texture(&mut self, key: &str) -> Option<SharedTexture> {
        if self.asset_textures.climate != self.climate {
            self.asset_textures.climate.clone_from(&self.climate);
            self.asset_textures.found.clear();
        }

        if let Some(found) = self.asset_textures.found.get(key) {
            return found.clone();
        }

        if self.asset_textures.db.is_none() {
            let db = self
                .files
                .read(VARIATION_DB)
                .and_then(|bytes| AssetVariationDb::decode(&mut std::io::Cursor::new(&bytes), &None).map_err(|e| e.to_string()));
            if let Err(error) = &db {
                self.error(format!("{VARIATION_DB}: {error}"));
            }

            self.asset_textures.db = Some(db.ok());
        }

        let file = self.asset_textures.db.iter().flatten().find_map(|db| asset_file(db, key, &self.climate));
        if file.is_none() {
            wce_foundation::log::warn(format!("{VARIATION_DB}: no {ASSET_NAMESPACE} texture for {key} (climate {:?})", self.climate));
        }

        let texture = file.and_then(|file| self.textures.get(&file, false));
        self.asset_textures.found.insert(key.to_owned(), texture.clone());
        texture
    }

    /// The shaders of [`MATERIAL_SHADERS`]; none in another game.
    pub(crate) fn material_shaders(&mut self) -> MaterialPairs {
        if self.game != game::RenderGame::ThreeKingdoms {
            return Default::default();
        }

        MATERIAL_SHADERS.map(|(_, vs, ps)| self.shader(vs).zip(self.shader(ps)))
    }

    /// The meshes with a shader of their own into the G-buffer, which is bound with the states of the other rigid meshes. Faded instances
    /// are `pass_faded`'s. Returns the instances and triangles drawn.
    pub(crate) fn draw_own_materials(
        &mut self,
        pairs: &MaterialPairs,
        sets: [&DrawSet; 2],
        viss: [&Visible; 2],
        firsts: [u32; 2],
        layout: &ID3D11InputLayout,
    ) -> (u64, u64) {
        if pairs.iter().all(Option::is_none) {
            return (0, 0);
        }

        wce_prof!("render.own_materials");
        if !self.env.active {
            self.gpu_timer.mark("gbuffer own materials");
        }

        self.ctx.set_input_layout(Some(layout));
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 1 | u32::from(DECAL_RECEIVER));
        self.draw_material_rows(pairs, Technique::GBuffer, sets, viss, firsts)
    }

    /// The meshes of a technique's rows of [`MATERIAL_SHADERS`] into the targets and with the states bound. Water has no blended pass:
    /// its faded instances are drawn like the rest.
    pub(crate) fn draw_material_rows(
        &mut self,
        pairs: &MaterialPairs,
        drawn_as: Technique,
        sets: [&DrawSet; 2],
        viss: [&Visible; 2],
        firsts: [u32; 2],
    ) -> (u64, u64) {
        let (mut instances, mut triangles) = (0, 0);
        let water = drawn_as == Technique::Water;
        for (row, pair) in pairs.iter().enumerate().filter(|(row, _)| technique(*row) == drawn_as) {
            let Some((vs, ps)) = pair else { continue };
            let mut bound: Option<Arc<MeshMaterial>> = None;
            let drawn = self.draw_batches_flags(sets, viss, firsts, |r, m, _, faded| {
                let Some(material) = m.own.as_ref().filter(|own| own.shader == row && (water || !faded)) else { return false };
                if bound.as_ref().is_some_and(|b| Arc::ptr_eq(b, material)) {
                    return true;
                }

                r.bind_own_material(vs, ps, material, bound.is_none());
                bound = Some(material.clone());
                true
            });
            (instances, triangles) = (instances + drawn.0, triangles + drawn.1);
        }

        (instances, triangles)
    }

    /// Binds a material's textures and parameters, and before them, for the `first` of its shader, the shaders.
    pub(crate) fn bind_own_material(&mut self, vs: &GameShader, ps: &GameShader, material: &MeshMaterial, first: bool) {
        self.set_material_params(ps, &material.material);
        self.upload();
        if first {
            self.bind(vs);
            self.bind(ps);
            for &slot in vs.textures.values() {
                self.ctx.vs_set_shader_resources(slot, std::slice::from_ref(&self.res.instance_ids_srv));
            }

            ps_samplers(&self.ctx, ps, &self.states.s_wrap_aniso);
            match technique(material.shader) {
                Technique::GBuffer => {}
                Technique::Water => {
                    bind_srv(&self.ctx, vs, "t_low_res_height_map", self.res.black_srv.as_ref());
                    let environment = self.water.tk_models.environment.clone();
                    self.bind_deferred_opaque(ps, environment.as_ref());
                }
                Technique::Blended => self.bind_deferred_alpha(ps),
            }
        }

        self.bind_material_textures(ps, &material.material);
    }

    /// Sets a material's parameters (the caller uploads them), at the shader's own offsets: every material shader has another layout of
    /// `shader_params`, and the buffer keeps the first declared for a name.
    pub(crate) fn set_material_params(&mut self, ps: &GameShader, material: &ShaderMaterial) {
        for (name, var) in &ps.params {
            self.cbs.set_at("shader_params", var.offset as usize, &material.param(name, var.size as usize));
        }
    }

    /// Binds a material's textures; one that is still loading reads as nothing.
    pub(crate) fn bind_material_textures(&mut self, ps: &GameShader, material: &ShaderMaterial) {
        for (name, texture) in &material.textures {
            let texture = match texture {
                MaterialTexture::File(texture) => texture.clone(),
                MaterialTexture::Asset(key) => self.asset_texture(key).unwrap_or_else(|| stand_in(name, &self.textures).0),
            };
            bind_srv(&self.ctx, ps, name, texture.read().ok().and_then(|t| t.srv.clone()).as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpfm_lib::files::asset_variation_db::{Variation, VariationCategory, VariationEntry};

    #[test]
    fn a_key_gives_the_file_of_the_scenes_climate() {
        let mut climates = VariationCategory::default();
        climates.set_name("climate".to_owned());
        climates.set_values(["default", "arid", "temperate", "nanman"].map(str::to_owned).to_vec());
        let variation = |file: &str, flags| {
            let mut v = Variation::default();
            v.set_filename(file.to_owned());
            v.set_flags(flags);
            v
        };
        let mut entry = VariationEntry::default();
        entry.set_namespace(ASSET_NAMESPACE.to_owned());
        entry.set_key("glb_rock_normal_1".to_owned());
        entry.set_variations(vec![
            variation(r"RigidModels\sbt.dds", 0b1001),
            variation("RigidModels/ard.dds", 0b0010),
            variation("RigidModels/yel.dds", 0b0100),
        ]);
        let mut db = AssetVariationDb::default();
        db.set_categories(vec![climates]);
        db.set_entries(vec![entry]);
        let file = |climate: &str| asset_file(&db, "glb_rock_normal_1", climate);
        assert_eq!(file("arid").as_deref(), Some("rigidmodels/ard.dds"));
        assert_eq!(file("nanman").as_deref(), Some("rigidmodels/sbt.dds"));
        assert_eq!(file("default").as_deref(), Some("rigidmodels/sbt.dds"));
        // no climate, and one the database doesn't have: the temperate one, as the ground
        assert_eq!(file("").as_deref(), Some("rigidmodels/yel.dds"));
        assert_eq!(file("rome_continental").as_deref(), Some("rigidmodels/yel.dds"));
        assert_eq!(asset_file(&db, "no_such_key", "arid"), None);
    }

    #[test]
    fn a_parameter_has_the_bytes_of_its_type() {
        let param = |name: &str, kind: &str, values: &[f32]| (name.to_owned(), kind.to_owned(), values.to_vec());
        let m = ShaderMaterial {
            textures: vec![],
            params: vec![
                param("sp_tiling_scale", "float", &[4.0]),
                param("sp_on", "bool", &[1.0]),
                param("sp_speed", "float2", &[0.5, 2.0]),
            ],
        };
        assert_eq!(m.param("sp_tiling_scale", 4), 4.0f32.to_le_bytes());
        assert_eq!(m.param("sp_on", 4), 1i32.to_le_bytes());
        assert_eq!(m.param("sp_speed", 8), [0.5f32.to_le_bytes(), 2.0f32.to_le_bytes()].concat());
        assert_eq!(m.param("sp_absent", 4), [0; 4]);
    }

    #[test]
    fn a_material_knows_its_shader_by_name() {
        assert_eq!(material_shader("rigid_rgb_mask"), Some(0));
        assert_eq!(material_shader("rigid_rgb_mask_assetdb"), Some(1));
        assert_eq!(material_shader("rigid_default"), None);
        let drawn = |shader: &str| material_shader(shader).map(technique);
        assert_eq!(drawn("rigid_rgb_mask"), Some(Technique::GBuffer));
        assert_eq!(drawn("water"), Some(Technique::Water));
        assert_eq!(drawn("battle_terrain_holes"), Some(Technique::Blended));
        assert_eq!(texture_name("s_xml_tiling_normal_1"), "t_xml_tiling_normal_1");
    }

    #[test]
    fn a_terrain_blend_material_has_its_first_tiling_as_its_third() {
        let of = |shader: &str| XmlMaterial {
            shader: shader.to_owned(),
            assets: vec![("s_xml_tiling_normal_1".to_owned(), "rock".to_owned()), ("s_xml_tiling_normal_2".to_owned(), "moss".to_owned())],
            ..Default::default()
        };
        let graph =
            XmlMaterial { params: vec![("tiling_normal_1_strength".to_owned(), "float".to_owned(), vec![0.5])], ..Default::default() };
        let blend = complete(of("rigid_rgb_mask_assetdb_terrain_blend"), &graph);
        assert_eq!(blend.assets.last(), Some(&("s_xml_tiling_normal_3".to_owned(), "rock".to_owned())));
        assert_eq!(blend.params.last(), Some(&("tiling_normal_3_strength".to_owned(), "float".to_owned(), vec![0.5])));
        assert_eq!(complete(of("rigid_rgb_mask_assetdb"), &graph).assets.len(), 2);
    }
}
