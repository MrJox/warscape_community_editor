//! Three Kingdoms' battle rivers as the game draws them: the tile's river model (`river_mesh.wsmodel`) with its material,
//! `materials/battle_river.xml.material`, whose shader is `shaders/water_vtx.xml` (`vs40_main`, `ps_main_deferred_opaque_gbuffer`), not
//! the `rigidriver` pair Attila's rivers have.
//!
//! The vertex shader takes the river model's 48-byte vertex as it is (POSITION0 the position, w 1; TEXCOORD0 the four floats after it:
//! across x 0.1, along, the tile's u, v; NORMAL0 .. 2 the normal, tangent and bitangent as UNORM bytes; COLOR0) and nine instance rows
//! (POSITION1 .. 3 the world rows, POSITION4 .. 9 handed on). Its pixel shader lights the water itself and writes four targets (a flag,
//! the colour, a constant, the lit colour): the river pass's targets. It reads the world position, TEXCOORD0's first two (its uv, times
//! `sp_uv_scale`, when `sp_is_river`), the normal, POSITION6.x (1 - 2x turns the flow), the depth (`gbuffer_channel_4_texture`), the
//! refraction (`g_refraction_texture`), the probe, the harmonics, the cloud shadow, and the material's textures and `shader_params` (its colours 0 .. 255).
//!
//! Here: the water entities' vertices (`Water`, as `baked_river::tk_river_model` loads them: position, w, the four floats) with one
//! normal for all (straight up: BOB's river surfaces are flat), the plain pixel shader (no shadows on the water).

use wce_foundation::wce_prof;
use wce_scene::render_scene::{Entity, Payload, RenderScene};

use super::*;
use crate::shader_lib::{bind_sampler, bind_srv};

const VS: &str = "dx11_shaders__water_vtx.xml.hlsl_sm_5_0__vs_vs40_main";
const PS: &str = "dx11_shaders__water_vtx.xml.hlsl_sm_5_0__ps_ps_main_deferred_opaque_gbuffer";

/// The material of a 3K battle tile's rivers (the tile database's `river_material`, the river model's `.wsmodel`).
const MATERIAL: &str = "materials/battle_river.xml.material";

/// A material's textures and parameters as its shader names them.
#[derive(Clone, Debug, Default)]
pub(crate) struct TkXmlMaterial {
    /// (`t_xml_*` slot, texture path).
    textures: Vec<(String, String)>,

    /// (`sp_*` name, type, values).
    params: Vec<(String, String, Vec<f32>)>,
}

/// The texture of a slot for an hour of the day. A campaign sky lists one for each time of the day (`<night>;<morning>;<noon>;<evening>;
/// <night>`), the others name one. ASSUMPTION: the list is spread evenly from midnight to midnight, as the names say.
fn texture_at(paths: &str, hour: f32) -> &str {
    let listed: Vec<&str> = paths.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    let last = listed.len().saturating_sub(1);
    listed.get(((hour / 24.0 * last as f32).round() as usize).min(last)).copied().unwrap_or_default()
}

/// The material by the names its shaders know: a texture `s_xml_*` is `t_xml_*`, a parameter `*` is `sp_*`.
pub(super) fn parse_material(bytes: Vec<u8>) -> Result<TkXmlMaterial, String> {
    let m = wce_formats::wsmodel::XmlMaterial::parse(bytes)?;
    if m.textures.is_empty() {
        return Err("no textures".to_owned());
    }
    let texture = |(slot, paths): (String, String)| {
        let path = texture_at(&paths, wce_scene::environment::CAMPAIGN_TIME_OF_DAY).to_owned();
        (slot.strip_prefix("s_xml_").map_or(slot.clone(), |s| format!("t_xml_{s}")), path)
    };
    Ok(TkXmlMaterial {
        textures: m.textures.into_iter().map(texture).collect(),
        params: m.params.into_iter().map(|(name, kind, values)| (format!("sp_{name}"), kind, values)).collect(),
    })
}

impl Renderer {
    /// Sets a material's `shader_params` (the caller uploads them).
    pub(super) fn set_material_params(&mut self, material: &TkXmlMaterial) {
        for (name, kind, values) in &material.params {
            if kind == "bool" {
                self.cbs.set_i("shader_params", name, values.first().map_or(0, |v| i32::from(*v != 0.0)));
            } else {
                self.cbs.set_f("shader_params", name, values);
            }
        }
    }

    /// Binds a material's textures, black for one that is missing or still loading.
    pub(super) fn bind_material_textures(&self, ps: &GameShader, material: &TkXmlMaterial) {
        for (slot, path) in &material.textures {
            let srv = self.textures.get(path, false).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
            bind_srv(&self.ctx, ps, slot, srv.as_ref().or(self.res.black_srv.as_ref()));
        }
    }

    /// Draws the scene's rivers with 3K's battle river material; false (nothing drawn) when its shaders don't load. The river pass's
    /// targets, depth-stencil state and instance rows are set.
    pub(crate) fn pass_tk_rivers(&mut self, scene: &RenderScene, water: &[&Entity], inst_rows: &[f32; 12]) -> bool {
        let (Some(vs), Some(ps)) = (self.optional_shader(VS), self.optional_shader(PS)) else { return false };
        wce_prof!("render.tk_rivers");
        if self.water.tk_material.is_none() {
            let material = self.files.read(MATERIAL).and_then(parse_material).unwrap_or_else(|error| {
                self.error(format!("{MATERIAL}: {error}"));
                Default::default()
            });
            self.water.tk_material = Some(material.into());
        }

        // POSITION1 .. 3 the world rows; POSITION4 .. 9 zero (POSITION6.x 0: the flow as the model has it).
        if self.water.tk_inst_vb.is_none() || self.water.tk_inst_rows != *inst_rows {
            let mut rows = [0.0f32; 36];
            rows[..12].copy_from_slice(inst_rows);
            self.water.tk_inst_vb = immutable_buffer(&self.dev, &f32_bytes(&rows), D3D11_BIND_VERTEX_BUFFER);
            self.water.tk_inst_rows = *inst_rows;
        }

        // NORMAL0 up, NORMAL1 x, NORMAL2 z, COLOR0 white: one for every vertex (stride 0).
        if self.water.tk_frame_vb.is_none() {
            let bytes = [128u8, 255, 128, 255, 255, 128, 128, 255, 128, 128, 255, 255, 255, 255, 255, 255];
            self.water.tk_frame_vb = immutable_buffer(&self.dev, &bytes, D3D11_BIND_VERTEX_BUFFER);
        }

        let (f4, b4) = (DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM);
        let mut el = vec![
            element(c"POSITION", 0, f4, 0, 0, false),
            element(c"TEXCOORD", 0, f4, 0, 16, false),
            element(c"NORMAL", 0, b4, 2, 0, false),
            element(c"NORMAL", 1, b4, 2, 4, false),
            element(c"NORMAL", 2, b4, 2, 8, false),
            element(c"COLOR", 0, b4, 2, 12, false),
        ];
        for i in 0..9 {
            el.push(element(c"POSITION", 1 + i, f4, 1, i * 16, true));
        }

        let Some(layout) = self.layout(&vs, "tk_river", &el) else { return false };

        // The material's parameters; the vertex shader's height map off (the mesh carries its heights), its selection off.
        let material = self.water.tk_material.clone().unwrap_or_default();
        self.set_material_params(&material);
        self.cbs.set_i("rigid_config_PS", "g_pixel_selection_active", 0);
        let environment = self.set_environment_3k();
        self.upload();

        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.bind(&vs);
        self.bind(&ps);
        let ctx = &self.ctx;
        let (white, black) = (self.res.white_srv.clone(), self.res.black_srv.clone());
        bind_srv(ctx, &vs, "t_low_res_height_map", black.as_ref());
        bind_srv(ctx, &vs, "t_pixel_selection_object_id_texture", black.as_ref());
        self.bind_material_textures(&ps, &material);
        bind_sampler(ctx, &ps, "refraction_texture_sampler", self.states.s_wrap_linear.as_ref());
        bind_srv(ctx, &ps, "g_refraction_texture", self.water.refr.srv.as_ref());
        bind_srv(ctx, &ps, "gbuffer_channel_4_texture", self.gbuffer.depth_srv().as_ref());
        bind_srv(ctx, &ps, "t_environment_array", environment.as_ref());
        bind_sampler(ctx, &ps, "s_environment_array", self.states.s_wrap_linear.as_ref());
        self.bind_tk_sh(&ps);
        let clouds = self.tk_cloud_shadow.clone().and_then(|p| self.sky_texture(&p, false));
        let ctx = &self.ctx;
        bind_srv(ctx, &ps, "t_cloud_shadow", clouds.as_ref().or(white.as_ref()));
        bind_sampler(ctx, &ps, "s_cloud_shadow", self.states.s_wrap_linear.as_ref());

        for e in water.iter().copied() {
            let Payload::Water(w) = &e.payload else { continue };
            let Some(mesh) = self.water.meshes.get(&e.id) else { continue };
            if !w.river || !scene.drawable(e) {
                continue;
            }

            ctx.set_vertex_buffers(
                0,
                &[mesh.vb.clone(), self.water.tk_inst_vb.clone(), self.water.tk_frame_vb.clone()],
                &[super::water::WATER_VERTEX, 144, 0],
                &[0, 0, 0],
            );
            ctx.set_index_buffer(mesh.ib.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            ctx.draw_indexed_instanced(mesh.index_count, 1, 0, 0, 0);
            self.draw_stats.draw_calls += 1;
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battle_river_material_gives_its_textures_and_parameters() {
        let m = parse_material(
            b"<material><textures><texture><slot version='2'>s_xml_far_normal_1</slot><source>Sea/wave_01_normal.dds</source></texture>\
             </textures><params><param><name>is_river</name><type>bool</type><value>true</value></param><param><name>direction_1</name>\
             <type>float2</type><value>0.2,0</value></param><param><name>sediment_colour</name><type>float3</type><value>18,21,14</value>\
             </param></params></material>"
                .to_vec(),
        )
        .unwrap();
        assert_eq!(m.textures, [("t_xml_far_normal_1".to_owned(), "sea/wave_01_normal.dds".to_owned())]);
        assert_eq!(m.params[0], ("sp_is_river".to_owned(), "bool".to_owned(), vec![1.0]));
        assert_eq!(m.params[1].2, [0.2, 0.0]);
        assert_eq!(m.params[2].2, [18.0, 21.0, 14.0]);
        assert!(parse_material(b"damaged".to_vec()).is_err());
    }

    #[test]
    fn a_list_of_textures_gives_the_hours_one() {
        let sky = "night.dds;morning.dds;noon.dds;evening.dds;night.dds";
        assert_eq!(
            [0.0, 6.0, 12.0, 16.0, 24.0].map(|h| texture_at(sky, h)),
            ["night.dds", "morning.dds", "noon.dds", "evening.dds", "night.dds"]
        );
        assert_eq!(["one.dds", "", ";"].map(|p| texture_at(p, 16.0)), ["one.dds", "", ""]);
    }
}
