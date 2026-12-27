//! Where Three Kingdoms' ground is cut open (`Terrain::cuts`; docs/re/three_kingdoms_renderer.md, "Cuts in the ground"): what stands under
//! its level is seen there, a city's canals. The game draws the cuts' triangles, which lie 0.1 over the ground, with `vs_stencil` and no
//! pixel shader.
//! **ASSUMPTION** (not captured): what it does them with the depth. Here they go into the depth buffer before the ground, which is left
//! out under them so and still covers them where it is in front (a hill). After it, the depth of the models seen in a cut, which theirs
//! replaced, is put back from the G-buffer's channel 4, a copy of the depth made before them.

use wce_foundation::wce_prof;
use wce_scene::render_scene::{Entity, Payload};

use super::*;
use crate::shader_lib::bind_srv;

const VS: &str = "dx11_rigidterrain.hlsl_sm_5_0__vs_vs_stencil";

/// The models' depth (z / w; 1 where there is none).
const DEPTH_PS: &str = r"
Texture2D<float> t_zw;
float main(float4 pos : SV_Position) : SV_Depth { return t_zw.Load(int3(pos.xy, 0)); }
";

/// The stencil bit of a cut's pixels while the ground is drawn, which writes all of them: where it is in front the bit goes.
const CUT_STENCIL: u8 = 0x20;

#[derive(Default)]
pub(crate) struct GroundCutsGpu {
    corners: Option<ID3D11Buffer>,

    /// How many it holds, and this frame's.
    capacity: usize,
    count: usize,

    /// The triangles towards the camera a little: from afar the 0.1 is less than the depth buffer tells apart.
    rs: Option<ID3D11RasterizerState>,
    ds_mark: Option<ID3D11DepthStencilState>,
    ds_restore: Option<ID3D11DepthStencilState>,
}

impl GroundCutsGpu {
    fn make_states(&mut self, dev: &ID3D11Device) {
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthBias: -16,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        self.rs = dev.create_rasterizer_state(&raster).ok();
        let states = |depth, stencil, pass| {
            let face = D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
                StencilPassOp: pass,
                StencilFunc: stencil,
            };
            let desc = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
                DepthFunc: depth,
                StencilEnable: true.into(),
                StencilReadMask: CUT_STENCIL,
                StencilWriteMask: CUT_STENCIL,
                FrontFace: face,
                BackFace: face,
            };
            dev.create_depth_stencil_state(&desc).ok()
        };
        self.ds_mark = states(D3D11_COMPARISON_LESS, D3D11_COMPARISON_ALWAYS, D3D11_STENCIL_OP_REPLACE);
        self.ds_restore = states(D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_EQUAL, D3D11_STENCIL_OP_ZERO);
    }
}

impl Renderer {
    /// Before the drawn ground: its cuts into the depth buffer.
    pub(crate) fn mark_ground_cuts(&mut self, ground: &[&Entity]) {
        let (origin, units) = (self.camera.origin, self.camera.units);
        let cuts = ground.iter().filter_map(|e| if let Payload::Terrain(t) = &e.payload { Some(&*t.cuts) } else { None });
        let corners = cuts.flatten().flatten();
        let corners =
            corners.flat_map(|&p| [(p.x - origin.x) * units, (p.y - origin.y) * units, (p.z - origin.z) * units]).collect::<Vec<_>>();
        self.ground_cuts.count = corners.len() / 3;
        if corners.is_empty() {
            return;
        }

        wce_prof!("render.ground_cuts");
        let gpu = &mut self.ground_cuts;
        if gpu.rs.is_none() {
            gpu.make_states(&self.dev);
        }

        if gpu.count > gpu.capacity {
            gpu.capacity = gpu.count.next_power_of_two();
            gpu.corners = dynamic_buffer(&self.dev, gpu.capacity * 12, D3D11_BIND_VERTEX_BUFFER);
        }

        let written = gpu.corners.as_ref().is_some_and(|b| {
            let mapped = self.ctx.map(b, 0, D3D11_MAP_WRITE_DISCARD, 0);
            mapped.is_ok_and(|mut m| m.write(0, &corners))
        });
        if !written {
            gpu.count = 0;
            return;
        }

        self.fill_depth_channel();
        let state = self.ground_cuts.ds_mark.clone();
        self.draw_ground_cuts(state.as_ref(), None);
    }

    /// After the ground: the models' depth back where a cut shows them.
    pub(crate) fn restore_under_ground_cuts(&mut self) {
        if self.ground_cuts.count == 0 {
            return;
        }

        let Some(ps) = self.own_shader("wce_tk_ground_cut_depth", DEPTH_PS, "main", "ps_5_0") else { return };
        let state = self.ground_cuts.ds_restore.clone();
        self.draw_ground_cuts(state.as_ref(), Some(&ps));
    }

    fn draw_ground_cuts(&mut self, state: Option<&ID3D11DepthStencilState>, ps: Option<&GameShader>) {
        let Some(vs) = self.shader(VS) else { return };
        let el = [element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false)];
        let Some(layout) = self.layout(&vs, "tk_ground_cut", &el) else { return };
        self.upload();
        self.bind(&vs);
        let ctx = &self.ctx;
        ctx.set_render_targets(&[], self.gbuffer.dsv.as_ref());
        match ps {
            Some(ps) => {
                self.bind(ps);
                bind_srv(ctx, ps, "t_zw", self.gbuffer.depth_srv().as_ref());
            }
            None => ctx.ps_set_shader(None),
        }

        ctx.set_depth_stencil_state(state, u32::from(CUT_STENCIL));
        ctx.set_rasterizer_state(self.ground_cuts.rs.as_ref());
        ctx.set_input_layout(Some(&layout));
        ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.set_vertex_buffers(0, std::slice::from_ref(&self.ground_cuts.corners), &[12], &[0]);
        ctx.draw(self.ground_cuts.count as u32, 0);
        null_ps_srvs(ctx, 1);
    }
}
