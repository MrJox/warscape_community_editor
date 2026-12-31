//! The overlays' surface shapes (`Overlay::surface`: the tile editor's areas, their edges, the sight views) painted on whatever the view
//! shows: the ground, walls, roofs, props, trees. An editor pass, not a game shader.
//!
//! One full-screen draw. Each pixel's world point comes from the scene's depth; the shapes are flat (x, z), so whether a shape covers the
//! pixel needs no height, and neither the ground nor a building changing under one costs anything. The pixel looks only at the shapes of
//! its cell of a grid over x, z (made on the CPU when a shape changes) and lays them over each other in the scene's order.
//!
//! The grid has two levels: the coarse one holds each edge in the cells some way round it too, for the pixels far away, which cover more
//! ground than an edge is wide and draw its line at least a pixel wide all the same.

use std::collections::HashSet;

use wce_foundation::math::Float3;
use wce_foundation::wce_prof;
use wce_scene::render_scene::{EntityId, Payload, RenderScene, SurfaceShape};

use super::editor::write_dynamic;
use super::*;
use crate::render_target::RenderTarget;

const PAINTED_HLSL: &str = r#"
struct Shape { float4 a; float4 b; float size; uint kind; uint rgba; uint thin; };
cbuffer Slots : register(b1) { float4 slot_colour[256]; };
cbuffer Painted : register(b2) {
    row_major float4x4 view_proj;
    row_major float4x4 inv_view_proj;
    float4 target_size; // width, height, a pixel's world size at a distance of 1
    float4 grid[2];     // x, z of the corner, 1 / the cell, the margin round the edges
    uint4 dims[2];      // the cells along x and z, the first in `cells`
};
Texture2D<float> scene_depth : register(t0);
StructuredBuffer<Shape> shapes : register(t1);
StructuredBuffer<uint> cells : register(t2);
StructuredBuffer<uint> members : register(t3);
Texture2D<float4> picture : register(t4); // the target before anything is painted on it

float4 full_screen_vs(uint v : SV_VertexID) : SV_Position {
    float2 uv = float2((v << 1) & 2, v & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

// An overlay colour, or the entry of the table it stands for (`overlay_slot`).
float4 colour_of(uint c) {
    if ((c >> 8) == 0x00CDAB) return slot_colour[c & 0xFF];
    return float4(c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF, c >> 24) / 255.0;
}

// Whether p is on the left of a -> b. The ends are taken in a fixed order, and a point right on the edge is given to one direction only:
// of two shapes sharing the edge exactly one has it (no gap, and nothing blended twice).
bool left_of(float2 a, float2 b, float2 p) {
    bool ordered = a.x < b.x || (a.x == b.x && a.y < b.y);
    float2 lo = ordered ? a : b;
    float2 hi = ordered ? b : a;
    float e = (hi.x - lo.x) * (p.y - lo.y) - (hi.y - lo.y) * (p.x - lo.x);
    return ordered ? e >= 0 : e < 0;
}

// How much of a pixel-wide line through `q` (at the pixel's height) the pixel has.
float pixel_line(float2 q, float height, float2 pixel) {
    float4 c = mul(view_proj, float4(q.x, height, q.y, 1));
    if (c.w <= 0) return 0;
    float2 s = float2(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5) * target_size.xy;
    return saturate(1.25 - length(s - pixel));
}

float luminance(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

// An area's colour at the brightness the picture has at the pixel, so that shadows and the models' detail stay in it. A colour too dark
// to be brought there without losing its hue (a pure blue) is brought as far as `FILL_DARKEST` allows.
static const float FILL_DARKEST = 0.3;
float3 lit(float3 c, float light) { return saturate(c * (light / max(luminance(c), FILL_DARKEST))); }

// The shapes over a pixel, premultiplied; `hit`: whether there is any, however transparent.
float4 paint(float2 pixel, out bool hit) {
    hit = false;
    float4 sum = float4(0, 0, 0, 0);
    float z = scene_depth.Load(int3(int2(pixel), 0));
    if (z <= 0 || z >= 0.9999999) return sum;
    float2 ndc = float2(pixel.x / target_size.x * 2 - 1, 1 - pixel.y / target_size.y * 2);
    float4 w = mul(inv_view_proj, float4(ndc, z, 1));
    float3 world = w.xyz / w.w;
    float4 n = mul(inv_view_proj, float4(ndc, 0, 1));
    float3 ray = normalize(world - n.xyz / n.w);
    float2 p = world.xz;
    float light = luminance(picture.Load(int3(int2(pixel), 0)).rgb);

    // A pixel's size there, and how much ground it covers seen this flat.
    float size = mul(view_proj, float4(world, 1)).w * target_size.z;
    float ground = size / max(abs(ray.y), 0.04) * 1.25;
    uint level = ground > grid[0].w ? 1 : 0;
    float2 at = (p - grid[level].xy) * grid[level].z;
    if (at.x < 0 || at.y < 0 || at.x >= float(dims[level].x) || at.y >= float(dims[level].y)) return sum;
    uint cell = dims[level].z + uint(at.y) * dims[level].x + uint(at.x);
    uint end = cells[cell + 1];
    // `[loop]`: without it vkd3d tries to unroll it first (2 s a shader instead of 30 ms, the same code after).
    [loop] for (uint i = cells[cell]; i < end; i++) {
        Shape s = shapes[members[i]];
        float4 c = float4(0, 0, 0, 0);
        bool in_shape = false;
        if (s.kind == 0) {
            in_shape = left_of(s.a.xy, s.a.zw, p) && left_of(s.a.zw, s.b.xy, p);
            if (in_shape) {
                bool three = s.b.x == s.b.z && s.b.y == s.b.w;
                in_shape = (three || left_of(s.b.xy, s.b.zw, p)) && left_of(s.b.zw, s.a.xy, p);
            }
            if (in_shape) {
                c = colour_of(s.rgba);
                c.rgb = lit(c.rgb, light);
            }
        } else if (s.kind == 1) {
            // Between the lines across its ends (the next piece's start is this one's end, the same numbers: again only one has it).
            float2 from = p - s.a.xy;
            float2 to = p - s.a.zw;
            if (s.b.x * from.y - s.b.y * from.x <= 0 && s.b.z * to.y - s.b.w * to.x > 0) {
                float2 along = normalize(s.a.zw - s.a.xy);
                float2 q = s.a.xy + along * dot(from, along);
                float d = length(p - q);
                if (d < s.size || d < ground) {
                    c = colour_of(s.rgba);
                    c.a *= saturate(1 - d / s.size);
                    float share = d < ground ? pixel_line(q, world.y, pixel) : 0;
                    in_shape = d < s.size || share > 0;
                    float4 l = colour_of(s.thin);
                    l.a *= share;
                    float a = l.a + c.a * (1 - l.a);
                    c = float4(a > 0 ? (l.rgb * l.a + c.rgb * c.a * (1 - l.a)) / a : l.rgb, a);
                }
            }
        } else {
            float d = length(p - s.a.xy);
            if (d < s.size + size || d < ground) {
                float share = max(saturate((s.size - d) / size + 0.5), d < ground ? pixel_line(s.a.xy, world.y, pixel) : 0);
                in_shape = share > 0;
                c = colour_of(s.rgba);
                c.a *= share;
            }
        }
        if (in_shape) {
            hit = true;
            sum = float4(c.rgb * c.a, c.a) + sum * (1 - c.a);
        }
    }
    return sum;
}

float4 paint_ps(float4 pos : SV_Position) : SV_Target {
    bool hit;
    float4 c = paint(pos.xy, hit);
    if (c.a <= 0) discard;
    return float4(c.rgb / c.a, c.a);
}

// The selection outline's mask (`editor.rs`): what is painted is on a visible surface, so both its channels.
float4 paint_mask_ps(float4 pos : SV_Position) : SV_Target {
    bool hit;
    paint(pos.xy, hit);
    if (!hit) discard;
    return float4(1, 1, 0, 0);
}
"#;

/// The constants: two matrices, the target, the two levels' grids and sizes.
const PAINTED_CB: usize = 128 + 16 + 32 + 32;

/// A shape as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::NoUninit)]
struct GpuShape {
    a: [f32; 4],
    b: [f32; 4],
    size: f32,
    kind: u32,
    rgba: u32,
    thin: u32,
}

impl GpuShape {
    /// `None` for one that covers nothing.
    fn of(s: &SurfaceShape) -> Option<Self> {
        Some(match *s {
            SurfaceShape::Fill { corners: [a, b, c, d], rgba } => {
                // Twice the area of a, b, c, d: its corners go counter-clockwise (x to z) for the shader.
                let area = (c[0] - a[0]) * (d[1] - b[1]) - (d[0] - b[0]) * (c[1] - a[1]);
                // A triangle's doubled corner stays the last two.
                let [a, b, c, d] = match (area, c == d) {
                    (v, _) if v.is_nan() || v == 0.0 => return None,
                    (v, _) if v > 0.0 => [a, b, c, d],
                    (_, true) => [b, a, c, d],
                    (_, false) => [d, c, b, a],
                };
                Self { a: [a[0], a[1], b[0], b[1]], b: [c[0], c[1], d[0], d[1]], size: 0.0, kind: 0, rgba, thin: 0 }
            }

            SurfaceShape::Ribbon { ends: [a, b], across: [u, v], half, middle, line } => {
                if a == b || half <= 0.0 {
                    return None;
                }

                Self { a: [a[0], a[1], b[0], b[1]], b: [u[0], u[1], v[0], v[1]], size: half, kind: 1, rgba: middle, thin: line }
            }

            SurfaceShape::Disc { centre, radius, rgba } => {
                Self { a: [centre[0], centre[1], 0.0, 0.0], b: [0.0; 4], size: radius, kind: 2, rgba, thin: 0 }
            }
        })
    }

    /// The rectangle of its points, and how far round them it reaches.
    fn bounds(&self) -> ([f32; 2], [f32; 2], f32) {
        let (a, b) = (self.a, self.b);
        match self.kind {
            0 => (
                [a[0].min(a[2]).min(b[0]).min(b[2]), a[1].min(a[3]).min(b[1]).min(b[3])],
                [a[0].max(a[2]).max(b[0]).max(b[2]), a[1].max(a[3]).max(b[1]).max(b[3])],
                0.0,
            ),
            1 => ([a[0].min(a[2]), a[1].min(a[3])], [a[0].max(a[2]), a[1].max(a[3])], self.size),
            _ => ([a[0], a[1]], [a[0], a[1]], self.size),
        }
    }

    /// Whether it may reach into a square (its middle and half its side), an edge or a disc with `margin` round it.
    fn touches(&self, c: [f32; 2], r: f32, margin: f32) -> bool {
        let (a, b) = (self.a, self.b);
        match self.kind {
            // Not wholly on the outer side of one of its edges.
            0 => [[a[0], a[1], a[2], a[3]], [a[2], a[3], b[0], b[1]], [b[0], b[1], b[2], b[3]], [b[2], b[3], a[0], a[1]]].iter().all(|e| {
                let (dx, dz) = (e[2] - e[0], e[3] - e[1]);
                dx * (c[1] - e[1]) - dz * (c[0] - e[0]) + (dx.abs() + dz.abs()) * (r + SLACK) >= 0.0
            }),
            1 => {
                let (dx, dz) = (a[2] - a[0], a[3] - a[1]);
                let t = (((c[0] - a[0]) * dx + (c[1] - a[1]) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
                (a[0] + dx * t - c[0]).hypot(a[1] + dz * t - c[1]) <= self.size + margin + r * std::f32::consts::SQRT_2
            }
            _ => true,
        }
    }
}

/// How far (metres) a cell reaches over its border: the pixel's point and the cells' corners are rounded.
const SLACK: f32 = 0.05;

/// The fine level's cells are this wide (metres), wider where the shapes spread over more than `CELLS_MAX` of them; the coarse level's
/// `COARSE` times that.
const CELL_M: f32 = 6.0;
const CELLS_MAX: f32 = 256.0;
const COARSE: f32 = 4.0;

/// How far round an edge (metres) its line is still found, on each level.
const MARGINS: [f32; 2] = [2.0, 24.0];

/// One level of the grid: where its cells are, and the first of them in `ShapeGrid::cells`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Level {
    corner: [f32; 2],
    cell: f32,
    nx: u32,
    nz: u32,
    first: u32,
}

/// The shapes by the ground under them: `members[cells[c]..cells[c + 1]]` are the ones that may cover cell `c`, in their order.
#[derive(Clone, Debug, Default)]
struct ShapeGrid {
    levels: [Level; 2],
    cells: Vec<u32>,
    members: Vec<u32>,
}

impl ShapeGrid {
    fn build(shapes: &[GpuShape]) -> Self {
        let mut out = Self::default();
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for s in shapes {
            let (a, b, r) = s.bounds();
            for k in 0..2 {
                lo[k] = lo[k].min(a[k] - r);
                hi[k] = hi[k].max(b[k] + r);
            }
        }

        if shapes.is_empty() {
            return out;
        }

        let fine = CELL_M.max((hi[0] - lo[0]).max(hi[1] - lo[1]) / CELLS_MAX);
        for (l, margin) in MARGINS.into_iter().enumerate() {
            let cell = if l == 0 { fine } else { fine * COARSE };
            let corner = [lo[0] - margin, lo[1] - margin];
            let along = |k: usize| ((hi[k] + margin - corner[k]) / cell).floor() as u32 + 1;
            let (nx, nz) = (along(0), along(1));
            let mut pairs: Vec<(u32, u32)> = vec![];
            let mut count = vec![0u32; (nx * nz) as usize];
            for (i, s) in shapes.iter().enumerate() {
                let (a, b, r) = s.bounds();
                let r = if s.kind == 0 { SLACK } else { r + margin };
                let cell_of = |v: f32, k: usize, n: u32| (((v - corner[k]) / cell).floor().max(0.0) as u32).min(n - 1);
                let (x0, x1) = (cell_of(a[0] - r, 0, nx), cell_of(b[0] + r, 0, nx));
                let (z0, z1) = (cell_of(a[1] - r, 1, nz), cell_of(b[1] + r, 1, nz));
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        let c = [corner[0] + (x as f32 + 0.5) * cell, corner[1] + (z as f32 + 0.5) * cell];
                        if s.touches(c, cell * 0.5, margin) {
                            pairs.push((z * nx + x, i as u32));
                            count[(z * nx + x) as usize] += 1;
                        }
                    }
                }
            }

            // By cell, in the shapes' order in each.
            let first = out.cells.len() as u32;
            let mut at = out.members.len() as u32;
            out.levels[l] = Level { corner, cell, nx, nz, first };
            out.members.resize(out.members.len() + pairs.len(), 0);
            let mut next = Vec::with_capacity(count.len());
            for n in count {
                out.cells.push(at);
                next.push(at);
                at += n;
            }

            out.cells.push(at);
            for (c, i) in pairs {
                let slot = &mut next[c as usize];
                out.members[*slot as usize] = i;
                *slot += 1;
            }
        }

        out
    }
}

/// A structured buffer written as a whole, made again when it must grow.
#[derive(Default)]
struct ListBuffer {
    buffer: Option<ID3D11Buffer>,
    srv: Option<ID3D11ShaderResourceView>,
    capacity: usize,
}

impl ListBuffer {
    fn write<T: bytemuck::NoUninit>(&mut self, dev: &ID3D11Device, ctx: &ID3D11DeviceContext, data: &[T]) -> bool {
        let stride = size_of::<T>();
        if self.capacity < data.len() || self.buffer.is_none() {
            self.capacity = (data.len() + data.len() / 2).max(256);
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: (self.capacity * stride) as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE as u32,
                MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED as u32,
                StructureByteStride: stride as u32,
            };
            self.buffer = dev.create_buffer(&desc, None).ok();
            self.srv = self.buffer.as_ref().and_then(|b| dev.create_shader_resource_view(b, None).ok());
        }

        self.srv.is_some() && self.buffer.as_ref().is_some_and(|b| write_dynamic(ctx, b, data))
    }
}

/// The shapes of some overlays on the GPU with their grid, as of a key (what they were gathered from).
#[derive(Default)]
struct PaintedSet {
    key: Option<u64>,
    shapes: Vec<GpuShape>,
    levels: [Level; 2],
    ready: bool,
    buffers: [ListBuffer; 3],
}

impl PaintedSet {
    /// Brought up to `key`: the same shapes as before keep their grid (the overlays change with every move of the mouse, the shapes rarely).
    fn update<'a>(&mut self, dev: &ID3D11Device, ctx: &ID3D11DeviceContext, key: u64, shapes: impl Iterator<Item = &'a SurfaceShape>) {
        if self.key == Some(key) {
            return;
        }

        wce_prof!("render.painted.gather");
        self.key = Some(key);
        let shapes = shapes.filter_map(GpuShape::of).collect::<Vec<_>>();
        if shapes == self.shapes && (self.ready || shapes.is_empty()) {
            return;
        }

        wce_prof!("render.painted.grid");
        self.shapes = shapes;
        self.ready = false;
        if self.shapes.is_empty() {
            return;
        }

        let grid = ShapeGrid::build(&self.shapes);
        self.levels = grid.levels;
        let [a, b, c] = &mut self.buffers;
        self.ready = a.write(dev, ctx, &self.shapes) && b.write(dev, ctx, &grid.cells) && c.write(dev, ctx, &grid.members);
    }
}

/// The painted pass's GPU objects, made on first use: what is shown, and the outlined shapes of each `Outlined`.
#[derive(Default)]
pub(crate) struct PaintedGpu {
    /// The target as it was before the areas ([`Renderer::pass_painted`]).
    picture: RenderTarget,

    vs: Option<ID3D11VertexShader>,
    ps: Option<ID3D11PixelShader>,
    mask_ps: Option<ID3D11PixelShader>,
    cb: Option<ID3D11Buffer>,
    shown: PaintedSet,
    outlined: [PaintedSet; 2],
}

fn painted_key(scene: &RenderScene, extra: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (scene.uid(), scene.overlay_revision(), scene.structure_revision(), extra).hash(&mut h);
    h.finish()
}

impl Renderer {
    /// The shown overlays' surface shapes over the target (an editor view: never in the game view).
    pub(crate) fn pass_painted(&mut self, scene: &RenderScene, target: &RenderTarget) {
        let shapes = KindIndex::entities(&self.kinds.overlays, scene)
            .into_iter()
            .filter(|e| scene.drawable(e))
            .filter_map(|e| match &e.payload {
                Payload::Overlay(o) if !o.selection_mask => Some(&o.surface),
                _ => None,
            })
            .flatten();
        self.painted.shown.update(&self.dev, &self.ctx, painted_key(scene, 0), shapes);
        if !self.painted.shown.ready {
            return;
        }

        if let Err(error) = self.create_editor_resources() {
            self.error(error.0);
            return;
        }

        // The fills take their brightness from the picture under them, and a target can't be read while drawn to.
        if !self.painted.picture.resize(&self.dev, target.width(), target.height()) {
            return;
        }

        if let (Some(dst), Some(src)) = (self.painted.picture.texture(), target.texture()) {
            self.ctx.set_render_targets(&[], None);
            self.ctx.copy_resource(dst, src);
        }

        self.ctx.set_render_targets(&[target.rtv().cloned()], None);
        self.ctx.set_viewports(&[viewport(0.0, 0.0, target.width() as f32, target.height() as f32)]);
        self.ctx.set_blend_state(self.editor.ovl_blend.as_ref());
        self.draw_painted(scene, None, (target.width(), target.height()));
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_render_targets(&[], None);
    }

    /// The surface shapes of the outlined overlays (`ids`) gathered for [`Self::draw_painted`]; whether there are any.
    pub(super) fn gather_outlined_shapes(&mut self, scene: &RenderScene, of: usize, ids: &HashSet<EntityId>) -> bool {
        let mut order = ids.iter().copied().collect::<Vec<_>>();
        order.sort_unstable();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            order.hash(&mut h);
            painted_key(scene, h.finish())
        };
        let shapes = order
            .iter()
            .filter_map(|&id| scene.find(id))
            .filter_map(|e| match &e.payload {
                Payload::Overlay(o) => Some(&o.surface),
                _ => None,
            })
            .flatten();
        let set = &mut self.painted.outlined[of];
        set.update(&self.dev, &self.ctx, key, shapes);
        set.ready
    }

    /// Draws the shown shapes, or the outlined ones' mask (`outlined`: which), into the bound target of `size` with the bound blending.
    pub(super) fn draw_painted(&mut self, scene: &RenderScene, outlined: Option<usize>, size: (u32, u32)) {
        if self.painted.cb.is_none() {
            let made = (|| {
                let shader = |entry, profile| compile(PAINTED_HLSL, "painted", entry, profile);
                Ok::<_, RenderError>((
                    shader("full_screen_vs", "vs_5_0")?,
                    shader("paint_ps", "ps_5_0")?,
                    shader("paint_mask_ps", "ps_5_0")?,
                ))
            })();
            match made {
                Ok((vs, ps, mask)) => {
                    self.painted.vs = self.dev.create_vertex_shader(&vs).ok();
                    self.painted.ps = self.dev.create_pixel_shader(&ps).ok();
                    self.painted.mask_ps = self.dev.create_pixel_shader(&mask).ok();
                }

                Err(error) => self.error(error.0),
            }

            // Made last: a shader that failed is reported once, not every frame.
            self.painted.cb = dynamic_buffer(&self.dev, PAINTED_CB, D3D11_BIND_CONSTANT_BUFFER);
        }

        let p = &self.painted;
        let (set, ps) = match outlined {
            Some(k) => (&p.outlined[k], &p.mask_ps),
            None => (&p.shown, &p.ps),
        };
        let (Some(vs), Some(ps), Some(cb), Some(slots), Some(depth)) =
            (&p.vs, ps, &p.cb, &self.editor.ovl_slots_cb, self.gbuffer.depth_srv())
        else {
            return;
        };

        let vp = self.camera.main_view_proj;
        // The projection's vertical scale: the view's rows have a length of 1.
        let scale = Float3::new(vp.m[1][0], vp.m[1][1], vp.m[1][2]);
        let scale = (scale.x * scale.x + scale.y * scale.y + scale.z * scale.z).sqrt().max(1e-6);
        let mut consts = [0u32; PAINTED_CB / 4];
        let mut put = |at: usize, v: &[f32]| consts[at..at + v.len()].iter_mut().zip(v).for_each(|(o, v)| *o = v.to_bits());
        put(0, vp.data());
        put(16, wce_foundation::math::inverse(&vp).data());
        put(32, &[size.0 as f32, size.1 as f32, 2.0 / (size.1 as f32 * scale)]);
        for (l, g) in set.levels.iter().enumerate() {
            put(36 + l * 4, &[g.corner[0], g.corner[1], 1.0 / g.cell, MARGINS[l]]);
        }

        for (l, g) in set.levels.iter().enumerate() {
            consts[44 + l * 4..47 + l * 4].copy_from_slice(&[g.nx, g.nz, g.first]);
        }

        write_dynamic(&self.ctx, cb, &consts);
        write_dynamic(&self.ctx, slots, &scene.overlay_slots);
        self.ctx.set_depth_stencil_state(self.editor.ovl_ds_off.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.editor.ovl_rs.as_ref());
        self.ctx.set_input_layout(None);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.vs_set_shader(Some(vs));
        self.ctx.ps_set_shader(Some(ps));
        self.ctx.ps_set_constant_buffers(1, &[Some(slots.clone()), Some(cb.clone())]);
        let [a, b, c] = &set.buffers;
        self.ctx.ps_set_shader_resources(0, &[Some(depth), a.srv.clone(), b.srv.clone(), c.srv.clone(), p.picture.srv().cloned()]);
        self.ctx.draw(3, 0);
        self.ctx.ps_set_shader_resources(0, &[None, None, None, None, None]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members<'a>(g: &'a ShapeGrid, l: usize, p: [f32; 2]) -> &'a [u32] {
        let v = g.levels[l];
        let at = [((p[0] - v.corner[0]) / v.cell) as u32, ((p[1] - v.corner[1]) / v.cell) as u32];
        let c = (v.first + at[1] * v.nx + at[0]) as usize;
        &g.members[g.cells[c] as usize..g.cells[c + 1] as usize]
    }

    #[test]
    fn the_grid_finds_every_shape_over_a_point_in_order() {
        let fill = |corners, rgba| SurfaceShape::Fill { corners, rgba };
        let shapes = [
            fill([[0.0, 0.0], [300.0, 0.0], [300.0, 200.0], [300.0, 200.0]], 1),
            SurfaceShape::Ribbon { ends: [[10.0, 5.0], [280.0, 190.0]], across: [[0.0; 2]; 2], half: 0.3, middle: 2, line: 2 },
            SurfaceShape::Disc { centre: [150.0, 101.0], radius: 0.45, rgba: 3 },
            fill([[140.0, 90.0], [140.0, 110.0], [160.0, 110.0], [160.0, 90.0]], 4),
        ];
        let gpu = shapes.iter().filter_map(GpuShape::of).collect::<Vec<_>>();
        let g = ShapeGrid::build(&gpu);
        for l in 0..2 {
            assert_eq!(members(&g, l, [150.0, 101.0]), [0, 1, 2, 3], "level {l}");
        }

        assert_eq!(members(&g, 0, [250.0, 20.0]), [0], "far from the edge: the fill alone");
        assert!(members(&g, 0, [20.0, 180.0]).is_empty(), "outside the triangle, inside its rectangle");
        assert_eq!(members(&g, 1, [150.0, 80.0]), [0, 1, 2, 3], "the coarse level finds an edge from further away");
    }

    #[test]
    fn a_fill_is_the_same_either_way_round_and_nothing_when_flat() {
        let side = |s: &GpuShape| {
            let (a, b) = (s.a, s.b);
            (b[0] - a[0]) * (b[3] - a[3]) - (b[2] - a[2]) * (b[1] - a[1])
        };
        for corners in [
            [[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [0.0, 3.0]],
            [[0.0, 3.0], [4.0, 3.0], [4.0, 0.0], [0.0, 0.0]],
            [[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [4.0, 3.0]],
            [[4.0, 0.0], [0.0, 0.0], [4.0, 3.0], [4.0, 3.0]],
        ] {
            let s = GpuShape::of(&SurfaceShape::Fill { corners, rgba: 0 }).expect("an area");
            assert!(side(&s) > 0.0, "{corners:?}");
            assert_eq!(corners[2] == corners[3], s.b[..2] == s.b[2..], "a triangle's doubled corner stays last");
        }

        assert!(GpuShape::of(&SurfaceShape::Fill { corners: [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [2.0, 2.0]], rgba: 0 }).is_none());
    }
}
