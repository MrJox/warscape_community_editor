//! Three Kingdoms' screen-space shadow mask (docs/re/three_kingdoms_renderer.md, "Shadows"). The game's directional light reads no
//! cascades: it reads `t_shadow`, an R8 mask at the view's size that a compute shader (`screen_space_shadows`, `cs` with
//! `enable_shadows`; a RenderDoc capture of the game, 32 x 32 groups) writes from the depth (`gbuffer_channel_4_texture`) and the
//! cascades: per pixel its world position, the cascade by its view depth against `g_split_distances`, a 4 x 4 comparison filter
//! (four gathers) in `t_dynamic_shadows`, the next cascade blended in over `g_fFadeRange.x`, the shadows faded out over `.y` before
//! the last split; times the static shadows (`t_static_shadows`, when `g_static_shadows_enabled`); then, with `sss_enabled`, a
//! 16-step screen-space march toward the sun (contact shadows).
//!
//! The game's cascades are three slices of a 2048 px array, each slice's matrix to its whole [0, 1] square. Here: the editor's
//! cascades as Attila's (`pass_shadows`: four in a 2 x 2 atlas, each matrix to its quadrant, its constants in `shadowmap_PS`, which
//! the compute shader reads by the same names), the atlas read as a one-slice array (the slice index clamps to it). ASSUMPTIONS: no
//! static shadows (`g_static_shadows_enabled` 0) and no contact shadows (`sss_enabled` 0; the game's is on), the comparison filter's
//! outer texels at a quadrant's edge reading the next quadrant.

use wce_d3d11::*;

use super::Renderer;
use crate::shader_lib::{bind_sampler, bind_srv};

const MASK_CS: &str = "dx11_screen_space_shadows.hlsl_enable_shadows_sm_5_0__cs_cs";

/// The compute shader's `dcl_thread_group 32, 32, 1`.
const GROUP: u32 = 32;

/// The mask and the atlas's array view.
#[derive(Clone, Debug, Default)]
pub(crate) struct TkShadowMask {
    srv: Option<ID3D11ShaderResourceView>,
    uav: Option<ID3D11UnorderedAccessView>,
    size: (u32, u32),

    /// The shadow atlas as a one-slice Texture2DArray, for the atlas texture it was made from.
    atlas: Option<ID3D11ShaderResourceView>,
    atlas_of: Option<ID3D11Texture2D>,

    /// The atlas copied into every slice of an array (`tk_shadow_slices`).
    slices: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
}

/// The slices `tk_shadow_slices` gives: the most cascades the editor draws.
const SLICES: u32 = 4;

impl Renderer {
    /// The cascades for shaders that sample them (`gather4_c`: the mask pass, the sea): the atlas as an array of one slice, which every
    /// cascade's index clamps to. None before the mask pass ran, whose constants the reads need, and without shadows.
    pub(crate) fn tk_shadow_atlas(&self) -> Option<ID3D11ShaderResourceView> {
        self.tk_shadow.atlas.clone().filter(|_| self.sun_shadows_on())
    }

    /// The cascades for shaders that read them by `ld` at slice = cascade (the battle fog's in-scattering). The game's are slices of
    /// an array, each matrix to its whole square; the editor's are parts of one atlas, which a one-slice view serves only where the
    /// reads clamp the slice (`tk_shadow_atlas`): an `ld` past it reads 0, all shadow. Here every slice holds the whole atlas, so
    /// slice i at cascade i's coordinates is cascade i. Copied at every call (the battle fog's, once a frame). None before the mask pass
    /// ran, whose constants the reads need, and without shadows.
    pub(crate) fn tk_shadow_slices(&mut self) -> Option<ID3D11ShaderResourceView> {
        if !self.sun_shadows_on() {
            return None;
        }

        let atlas = self.tk_shadow.atlas_of.clone()?;
        let ad = atlas.desc();
        let fits = self.tk_shadow.slices.as_ref().is_some_and(|(t, _)| {
            let d = t.desc();
            d.Width == ad.Width && d.Height == ad.Height && d.Format == ad.Format
        });
        if !fits {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: ad.Width,
                Height: ad.Height,
                MipLevels: 1,
                ArraySize: SLICES,
                Format: ad.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
                ..Default::default()
            };
            sd.Anonymous.Texture2DArray.MipLevels = 1;
            sd.Anonymous.Texture2DArray.ArraySize = SLICES;
            let tex = self.dev.create_texture_2d(&desc, None).ok()?;
            let srv = self.dev.create_shader_resource_view(&tex, Some(&sd)).ok()?;
            self.tk_shadow.slices = Some((tex, srv));
        }

        let (tex, srv) = self.tk_shadow.slices.clone()?;
        for i in 0..SLICES.min(self.shadow_map.count as u32) {
            self.ctx.copy_subresource_region(&tex, i, [0; 3], &atlas, 0, None);
        }
        Some(srv)
    }

    /// Writes the shadow mask for the view now set (its camera constants and depth) and gives it; None (no shadows: the caller binds
    /// white) without its shader or with shadows off.
    pub(crate) fn tk_shadow_mask(&mut self) -> Option<ID3D11ShaderResourceView> {
        if !self.sun_shadows_on() {
            return None;
        }

        let cs = self.optional_shader(MASK_CS)?;
        let (w, h) = (self.gbuffer.w, self.gbuffer.h);
        if self.tk_shadow.size != (w, h) || self.tk_shadow.uav.is_none() {
            let td = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let tex = self.dev.create_texture_2d(&td, None).ok()?;
            let res: ID3D11Resource = tex.clone().into();
            self.tk_shadow.uav = self.dev.create_unordered_access_view(&res, None).ok();
            self.tk_shadow.srv = self.dev.create_shader_resource_view(&tex, None).ok();
            self.tk_shadow.size = (w, h);
        }

        let atlas = self.shadow_map.tex.clone()?;
        if self.tk_shadow.atlas_of.as_ref() != Some(&atlas) {
            let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
                ..Default::default()
            };
            sd.Anonymous.Texture2DArray.MipLevels = 1;
            sd.Anonymous.Texture2DArray.ArraySize = 1;
            self.tk_shadow.atlas = self.dev.create_shader_resource_view(&atlas, Some(&sd)).ok();
            self.tk_shadow.atlas_of = Some(atlas);
        }

        self.cbs.set_i("shadowmap_PS", "g_static_shadows_enabled", 0);
        self.cbs.set_i("sss", "sss_enabled", 0);
        self.ctx.set_render_targets(&[], None);
        self.upload();
        self.bind(&cs);
        let atlas = self.tk_shadow_atlas();
        bind_srv(&self.ctx, &cs, "t_dynamic_shadows", atlas.as_ref());
        bind_srv(&self.ctx, &cs, "t_static_shadows", atlas.as_ref());
        bind_srv(&self.ctx, &cs, "gbuffer_channel_4_texture", self.gbuffer.depth_srv().as_ref());
        bind_sampler(&self.ctx, &cs, "sShadowBuffer_SM50", self.states.s_shadow_cmp.as_ref());
        if let Some(&slot) = cs.uavs.get("t_rw_shadow") {
            self.ctx.cs_set_unordered_access_views(slot, std::slice::from_ref(&self.tk_shadow.uav));
        }

        self.ctx.dispatch(w.div_ceil(GROUP), h.div_ceil(GROUP), 1);
        self.ctx.cs_set_unordered_access_views(0, &[None]);
        self.ctx.cs_set_shader_resources(0, &[None, None, None]);
        self.ctx.cs_set_shader(None);
        self.tk_shadow.srv.clone()
    }
}
