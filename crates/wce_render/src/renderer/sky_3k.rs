//! Three Kingdoms' battle sky as the game draws it (a RenderDoc capture, evening_04; docs/re/three_kingdoms_renderer.md, "Sky"): the
//! environment prefab's sky model (`skyboxes/skydome_base.rigid_model_v2` at the prefab's scale) with its material's shader,
//! `rigid_skydome_01.xml` (`ps_skybox`, paired with `rigid_skydome_02`'s `vs40_main`), into the light buffer.
//!
//! The vertex shader takes the standard rigid vertex and instance ([`rigid_layout`]) and puts the model around the camera
//! (`camera_position` added to the instance's world position). The pixel shader reads the material's panorama (`s_xml_diffuse`, shifted
//! along u by the sun's azimuth), two moving cloud layers, the fog gradient (`s_xml_skybox_fog`) and the material's `shader_params`:
//! the linear panorama raised to 2.2 again, times `sp_sky_tint` x `sp_sky_brightness` x `g_cubemap_sun_colour_scale` x 0.000019, the
//! clouds blended over it. With `g_fog_mode` 1, as here, the battle fog is marched along the view ray over it, lit by the world
//! spherical harmonics (`sh_3k.rs`); the legacy fog (mode 0, `t_sky`) is not used.
//!
//! The viewport's depth range is pinned to the far plane, so the sky fills only what no geometry covers.

use wce_formats::wsmodel::XmlMaterial;
use wce_foundation::wce_prof;

use super::xml_material::ShaderMaterial;
use super::*;
use crate::shader_lib::{bind_sampler, bind_srv};

const VS: &str = "dx11_shaders__rigid_skydome_02.xml.hlsl_sm_5_0__vs_vs40_main";
const PS: &str = "dx11_shaders__rigid_skydome_01.xml.hlsl_sm_5_0__ps_ps_skybox";

/// A prefab's sky, resolved once per prefab.
pub(crate) struct TkSky {
    prefab: String,
    model: Option<std::sync::Arc<crate::model_cache::GpuModel>>,
    material: ShaderMaterial,
    inst_vb: Option<ID3D11Buffer>,
}

/// The rigid instance rows (POSITION1 .. 7, [`rigid_layout`]) of a sky model at the origin, scaled: the vertex shader adds the camera.
fn instance_rows(scale: f32, offset: Float3) -> [f32; 28] {
    let mut rows = [0.0f32; 28];
    rows[..12].copy_from_slice(&[scale, 0.0, 0.0, scale * offset.x, 0.0, scale, 0.0, scale * offset.y, 0.0, 0.0, scale, scale * offset.z]);
    rows
}

/// The texture of a slot for an hour of the day. A campaign sky lists one for each time of the day (`<night>;<morning>;<noon>;<evening>;
/// <night>`), the others name one. ASSUMPTION: the list is spread evenly from midnight to midnight, as the names say.
fn texture_at(paths: &str, hour: f32) -> &str {
    let listed: Vec<&str> = paths.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    let last = listed.len().saturating_sub(1);
    listed.get(((hour / 24.0 * last as f32).round() as usize).min(last)).copied().unwrap_or_default()
}

impl Renderer {
    /// A sky's material, with the textures of the hour a campaign is lit at.
    fn sky_material(&self, path: &str) -> Result<ShaderMaterial, String> {
        let mut material = XmlMaterial::parse(self.files.read(path)?)?;
        for (_, texture) in &mut material.textures {
            *texture = texture_at(texture, wce_scene::environment::CAMPAIGN_TIME_OF_DAY).to_owned();
        }

        Ok(ShaderMaterial::load(&material, path, &self.textures))
    }

    /// Draws the sky of an environment with a prefab and no sky dome (the game's release files). False, with nothing drawn, for the
    /// others and when the prefab's model or a shader is missing: the dome pass draws then.
    pub(crate) fn pass_tk_sky(&mut self, env: &EnvironmentParams, vp: D3D11_VIEWPORT) -> bool {
        let Some(tk) = env.three_kingdoms.as_ref().filter(|tk| !tk.render_skydome && !tk.prefab.is_empty()) else { return false };
        let (Some(vs), Some(ps)) = (self.optional_shader(VS), self.optional_shader(PS)) else { return false };
        wce_prof!("render.tk_sky");

        if self.tk_sky.as_ref().map(|s| &s.prefab) != Some(&tk.prefab) {
            let files = self.files.clone();
            let read = move |p: &str| files.read(p).ok();
            let found = crate::sky_prefab::sky_model(&read, &tk.prefab);
            let model = found.as_ref().and_then(|m| self.models.model(&m.geometry));
            if model.is_none() {
                self.error(format!("sky {}: no sky model found", tk.prefab));
            }
            let material = found.as_ref().map(|m| {
                self.sky_material(&m.material).unwrap_or_else(|error| {
                    self.error(format!("{}: {error}", m.material));
                    Default::default()
                })
            });
            let material = material.unwrap_or_default();
            let scale = found.as_ref().map_or(1.0, |m| m.scale);
            let offset = model.as_ref().and_then(|m| m.meshes.first()).map_or(Float3::default(), |m| m.offset);
            let inst_vb = immutable_buffer(&self.dev, &f32_bytes(&instance_rows(scale, offset)), D3D11_BIND_VERTEX_BUFFER);
            self.tk_sky = Some(TkSky { prefab: tk.prefab.clone(), model, material, inst_vb });
        }

        let Some(sky) = self.tk_sky.as_ref() else { return false };
        let (Some(model), Some(inst_vb)) = (sky.model.clone(), sky.inst_vb.clone()) else { return false };
        let material = sky.material.clone();
        let Some(layout) = self.layout(&vs, "rigid_std", &rigid_layout()) else { return false };

        self.set_material_params(&ps, &material);
        // The file's `sky_colour_scale` (evening_04: 80 000 in both).
        self.cbs.set_f("cb_environment", "g_cubemap_sun_colour_scale", &[tk.sky_light_scale]);
        // The battle fog over the sky (1 at this draw in the game, 0 at the fog passes, which do not read it).
        self.cbs.set_i("fog", "g_fog_mode", 1);
        self.set_tk_sh_constants();
        self.upload();

        let far = D3D11_VIEWPORT { MinDepth: 1.0, MaxDepth: 1.0, ..vp };
        self.ctx.set_viewports(&[far]);
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.bind(&vs);
        self.bind(&ps);

        let ctx = &self.ctx;
        let black = self.res.black_srv.clone();
        bind_srv(ctx, &vs, "t_pixel_selection_object_id_texture", black.as_ref());
        for name in ["t_sky", "t_world_spherical_harmonics_array"] {
            bind_srv(ctx, &ps, name, black.as_ref());
        }
        let (volume, flat) = self.tk_fog_noise();
        bind_srv(ctx, &ps, "t_volume_noise", volume.as_ref());
        bind_srv(ctx, &ps, "t_2d_noise", flat.as_ref());
        self.bind_tk_sh(&ps);
        self.bind_material_textures(&ps, &material);
        let ctx = &self.ctx;
        // As in the battle capture. The shader's place in `s_xml_diffuse_toponly`, the picture overhead, runs below 0 and above 1.
        for (s, state) in [
            ("s_sky", &self.states.s_clamp_linear),
            ("s_volume_noise", &self.states.s_wrap_linear),
            ("s_2d_noise", &self.states.s_wrap_linear),
            ("s_xml_clouds_1_texture", &self.states.s_wrap_aniso),
            ("s_xml_clouds_2_texture", &self.states.s_wrap_aniso),
            ("s_xml_diffuse", &self.states.s_wrap_aniso),
            ("s_xml_diffuse_toponly", &self.states.s_wrap_aniso),
            ("s_xml_skybox_fog", &self.states.s_wrap_aniso),
        ] {
            bind_sampler(ctx, &ps, s, state.as_ref());
        }

        for mesh in &model.meshes {
            ctx.set_vertex_buffers(0, &[mesh.vb.clone(), Some(inst_vb.clone())], &[mesh.stride, 112], &[0, 0]);
            ctx.set_index_buffer(mesh.ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
            ctx.draw_indexed_instanced(mesh.index_count, 1, 0, 0, 0);
            self.draw_stats.draw_calls += 1;
        }

        self.cbs.set_i("fog", "g_fog_mode", 0);
        self.upload();
        self.ctx.set_viewports(&[vp]);
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_list_of_textures_gives_the_hours_one() {
        let sky = "night.dds;morning.dds;noon.dds;evening.dds;night.dds";
        assert_eq!(
            [0.0, 6.0, 12.0, 16.0, 24.0].map(|h| super::texture_at(sky, h)),
            ["night.dds", "morning.dds", "noon.dds", "evening.dds", "night.dds"]
        );
        assert_eq!(["one.dds", "", ";"].map(|p| super::texture_at(p, 16.0)), ["one.dds", "", ""]);
    }

    #[test]
    fn the_sky_rows_scale_the_model_and_its_offset() {
        let r = super::instance_rows(900.0, super::Float3::new(0.0, 1.0, 0.0));
        assert_eq!(&r[..12], &[900.0, 0.0, 0.0, 0.0, 0.0, 900.0, 0.0, 900.0, 0.0, 0.0, 900.0, 0.0]);
        assert!(r[12..].iter().all(|v| *v == 0.0));
    }
}
