//! Game shaders, loaded from the packs' fxc/ folder and bound by their reflected names.

use std::collections::BTreeMap;
use std::ffi::{CStr, c_void};
use std::io::Cursor;
use std::rc::Rc;

use rpfm_lib::files::{Decodeable, fxc::Fxc};
use wce_d3d11::*;
use windows_core::{Interface, PCSTR};

use crate::RenderError;
use crate::cbuffers::{ConstantBuffers, Var};

/// The bytes of an in-pack file.
pub type FileReader<'a> = dyn Fn(&str) -> Result<Vec<u8>, String> + 'a;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Stage {
    Vs,
    #[default]
    Ps,
    Gs,
    Cs,
    Hs,
    Ds,
}

/// A created shader of the game, with the slots its reflection gives each resource name.
#[derive(Clone, Debug, Default)]
pub struct GameShader {
    /// The fxc file name without extension.
    pub name: String,
    pub stage: Stage,
    pub bytecode: Vec<u8>,
    pub vs: Option<ID3D11VertexShader>,
    pub ps: Option<ID3D11PixelShader>,
    pub gs: Option<ID3D11GeometryShader>,
    pub cs: Option<ID3D11ComputeShader>,
    pub hs: Option<ID3D11HullShader>,
    pub ds: Option<ID3D11DomainShader>,
    pub cbuffers: BTreeMap<String, u32>,
    pub textures: BTreeMap<String, u32>,
    pub samplers: BTreeMap<String, u32>,
    pub uavs: BTreeMap<String, u32>,

    /// The variables of its `shader_params` (Three Kingdoms' material shaders: each has a layout of its own, [`ConstantBuffers::declare`]
    /// keeps the first).
    pub params: BTreeMap<String, Var>,
}

/// D3D11_SHVER_GET_TYPE.
fn shader_version_type(version: u32) -> u32 {
    (version >> 16) & 0xFFFF
}

fn c_name(name: PCSTR) -> String {
    if name.is_null() {
        return String::new();
    }

    // SAFETY: reflection names are NUL-terminated strings owned by the reflection object, alive while it is.
    unsafe { CStr::from_ptr(name.0.cast()).to_string_lossy().into_owned() }
}

/// Maps the name a pass asks for (Attila's) to the fxc file name of the mounted game (`renderer::game::three_kingdoms_shader_names`).
pub type ShaderNames = dyn Fn(&str) -> String;

/// The game's shaders, created on first use and kept.
pub struct ShaderLibrary {
    dev: ID3D11Device,
    cache: BTreeMap<String, Rc<GameShader>>,
    layouts: BTreeMap<String, ID3D11InputLayout>,

    /// The shaders that could not be made, and why: not looked for again (an optional one missing from a game's packs was read and failed
    /// on every frame). A new library (a remount makes the renderer again) tries them again.
    failed: BTreeMap<String, RenderError>,

    /// The leaf shaders with their cut of the leaves near the camera taken out (`leaf_cut`; the same shader if it has none). Beside the
    /// ones in `cache`, never in their place: the renderer knows a shader by its address.
    uncut: BTreeMap<String, Rc<GameShader>>,

    /// Leaf shaders come without that cut.
    pub near_leaves: bool,

    /// The game's names for the passes' shader names, `None` where they are the same (Attila, Rome 2, Thrones).
    names: Option<Box<ShaderNames>>,
}

impl std::fmt::Debug for ShaderLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShaderLibrary")
            .field("cache", &self.cache.len())
            .field("failed", &self.failed)
            .field("names", &self.names.is_some())
            .finish_non_exhaustive()
    }
}

impl ShaderLibrary {
    pub fn new(dev: &ID3D11Device) -> Self {
        Self {
            dev: dev.clone(),
            cache: BTreeMap::new(),
            layouts: BTreeMap::new(),
            failed: BTreeMap::new(),
            uncut: BTreeMap::new(),
            near_leaves: false,
            names: None,
        }
    }

    /// Reads each shader the passes ask for under the name `names` gives it (a game whose fxc files are named otherwise). The shader
    /// keeps the asked-for name: the cache, the failures and the passes go by it.
    pub fn set_names(&mut self, names: Box<ShaderNames>) {
        self.names = Some(names);
    }

    /// The fxc file name (without folder and extension) a shader the passes ask for is read from.
    pub fn file_name(&self, name: &str) -> String {
        self.names.as_ref().map_or_else(|| name.to_owned(), |n| n(name))
    }

    /// A shader by fxc file name without folder and extension (`dx11_sm_3_0_skydome.hlsl_ps_ps30_skygen`), declaring its constant
    /// buffers in `cbs`.
    ///
    /// # Errors
    ///
    /// Fails if the file can't be read or decoded, reflected, or created.
    pub fn get(&mut self, read: &FileReader, cbs: &mut ConstantBuffers, name: &str) -> Result<Rc<GameShader>, RenderError> {
        let shader = self.packed(read, cbs, name)?;
        if !self.near_leaves || !name.contains("rigidleaf") {
            return Ok(shader);
        }

        if let Some(uncut) = self.uncut.get(name) {
            return Ok(uncut.clone());
        }

        let uncut = match crate::leaf_cut::without_cut(&shader.bytecode).map(|code| self.create(cbs, name, code)) {
            Some(Ok(uncut)) => uncut,
            Some(Err(error)) => {
                wce_foundation::log::error(format!("the leaves near the camera stay cut: {}", error.0));
                shader
            }

            None => shader,
        };

        self.uncut.insert(name.to_owned(), uncut.clone());
        Ok(uncut)
    }

    /// Whether a shader already got cuts the leaves near the camera, as the packs have it.
    pub fn cuts_near_leaves(&self, name: &str) -> bool {
        self.cache.get(name).is_some_and(|s| crate::leaf_cut::without_cut(&s.bytecode).is_some())
    }

    /// [`Self::get`], as the packs have it.
    fn packed(&mut self, read: &FileReader, cbs: &mut ConstantBuffers, name: &str) -> Result<Rc<GameShader>, RenderError> {
        if let Some(shader) = self.cache.get(name) {
            return Ok(shader.clone());
        }

        if let Some(error) = self.failed.get(name) {
            return Err(error.clone());
        }

        let file = self.file_name(name);
        let made = read(&format!("fxc/{file}.fxc"))
            .map_err(RenderError)
            .and_then(|bytes| Fxc::decode(&mut Cursor::new(&bytes), &None).map_err(|error| RenderError(format!("{file}: {error}"))))
            .and_then(|fxc| self.create(cbs, name, fxc.shader().clone()));
        match &made {
            Ok(shader) => _ = self.cache.insert(name.to_owned(), shader.clone()),
            Err(error) => _ = self.failed.insert(name.to_owned(), error.clone()),
        }

        made
    }

    /// A shader of the editor's own, compiled by `compile` on first use, bound by its reflected names as the game's are.
    ///
    /// # Errors
    ///
    /// Fails if it can't be compiled, reflected, or created.
    pub fn own(
        &mut self,
        cbs: &mut ConstantBuffers,
        name: &str,
        compile: impl FnOnce() -> Result<Vec<u8>, RenderError>,
    ) -> Result<Rc<GameShader>, RenderError> {
        if let Some(shader) = self.cache.get(name) {
            return Ok(shader.clone());
        }

        let code = compile()?;
        let shader = self.create(cbs, name, code)?;
        self.cache.insert(name.to_owned(), shader.clone());
        Ok(shader)
    }

    /// A shader from its bytecode.
    fn create(&self, cbs: &mut ConstantBuffers, name: &str, bytecode: Vec<u8>) -> Result<Rc<GameShader>, RenderError> {
        let mut s = GameShader { name: name.to_owned(), bytecode, ..Default::default() };

        // SAFETY: the reflection reads the bytecode, alive during the block; descriptions are locals.
        unsafe {
            let mut raw: *mut c_void = std::ptr::null_mut();
            D3DReflect(s.bytecode.as_ptr().cast(), s.bytecode.len(), &ID3D11ShaderReflection::IID, &mut raw)
                .ok()
                .map_err(|_| RenderError(format!("reflect failed: {name}")))?;
            let refl = ID3D11ShaderReflection::from_raw(raw);
            let mut sd = D3D11_SHADER_DESC::default();
            refl.GetDesc(&mut sd).ok()?;

            let code = s.bytecode.as_slice();
            let created = match shader_version_type(sd.Version) {
                1 => self.dev.create_vertex_shader(code).map(|vs| {
                    s.vs = Some(vs);
                    Stage::Vs
                }),

                0 => self.dev.create_pixel_shader(code).map(|ps| {
                    s.ps = Some(ps);
                    Stage::Ps
                }),

                2 => self.dev.create_geometry_shader(code).map(|gs| {
                    s.gs = Some(gs);
                    Stage::Gs
                }),

                5 => self.dev.create_compute_shader(code).map(|cs| {
                    s.cs = Some(cs);
                    Stage::Cs
                }),

                3 => self.dev.create_hull_shader(code).map(|hs| {
                    s.hs = Some(hs);
                    Stage::Hs
                }),

                4 => self.dev.create_domain_shader(code).map(|ds| {
                    s.ds = Some(ds);
                    Stage::Ds
                }),

                _ => return Err(RenderError(format!("unsupported shader stage: {name}"))),
            };

            s.stage = created.map_err(|_| RenderError(format!("create failed: {name}")))?;
            // A game whose names differ: its cbuffers go by the names the passes write (Attila's) where they are the same buffer.
            let renamed = self.names.is_some();
            let cb_name = |n: String| if renamed { attila_cbuffer_name(&n).map_or(n, str::to_owned) } else { n };

            for r in 0..sd.BoundResources {
                let mut bd = D3D11_SHADER_INPUT_BIND_DESC::default();
                refl.GetResourceBindingDesc(r, &mut bd).ok()?;
                let (target, key) = match bd.Type {
                    D3D_SIT_CBUFFER => (&mut s.cbuffers, cb_name(c_name(bd.Name))),
                    D3D_SIT_TEXTURE | D3D_SIT_STRUCTURED | D3D_SIT_BYTEADDRESS => (&mut s.textures, c_name(bd.Name)),
                    D3D_SIT_SAMPLER => (&mut s.samplers, c_name(bd.Name)),
                    _ => (&mut s.uavs, c_name(bd.Name)),
                };

                target.insert(key, bd.BindPoint);
            }

            for c in 0..sd.ConstantBuffers {
                let Some(cb) = refl.GetConstantBufferByIndex(c) else { continue };
                let mut bd = D3D11_SHADER_BUFFER_DESC::default();
                cb.GetDesc(&mut bd).ok()?;
                if bd.Type != D3D_CT_CBUFFER {
                    continue;
                }

                let mut vars = BTreeMap::new();
                for v in 0..bd.Variables {
                    let Some(variable) = cb.GetVariableByIndex(v) else { continue };
                    let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
                    variable.GetDesc(&mut vd).ok()?;
                    vars.insert(c_name(vd.Name), Var { offset: vd.StartOffset, size: vd.Size });
                }

                let buffer = cb_name(c_name(bd.Name));
                cbs.declare(&buffer, bd.Size, &vars);
                if buffer == "shader_params" {
                    s.params = vars;
                }
            }
        }

        // A game whose names differ (Three Kingdoms) names a texture and its sampler apart (`t_sky` / `s_sky`, `g_hdr_rgb_texture` /
        // `g_hdr_rgb_texture_sampler`) where Attila's shaders give both one name: the passes bind textures by Attila's, so each texture
        // is also found under the names Attila's would give it (docs/re/three_kingdoms_renderer.md, "Textures and samplers").
        if self.names.is_some() {
            for (alias, slot) in texture_aliases(&s.textures) {
                s.textures.entry(alias).or_insert(slot);
            }
        }

        Ok(Rc::new(s))
    }

    /// The input layout of a vertex shader, cached per shader and layout id.
    ///
    /// # Errors
    ///
    /// Fails if the device refuses the layout.
    pub fn layout(&mut self, vs: &GameShader, id: &str, elems: &[InputElement]) -> Result<ID3D11InputLayout, RenderError> {
        let key = format!("{}|{id}", vs.name);
        if let Some(layout) = self.layouts.get(&key) {
            return Ok(layout.clone());
        }

        let layout = self.dev.create_input_layout(elems, &vs.bytecode).map_err(|_| RenderError(format!("input layout failed: {key}")))?;
        self.layouts.insert(key, layout.clone());
        Ok(layout)
    }
}

/// Binds a shader and its constant buffers. Textures and samplers are bound by name by the caller.
pub fn bind_shader(ctx: &ID3D11DeviceContext, s: &GameShader, cbs: &ConstantBuffers) {
    match s.stage {
        Stage::Vs => ctx.vs_set_shader(s.vs.as_ref()),
        Stage::Ps => ctx.ps_set_shader(s.ps.as_ref()),
        Stage::Gs => ctx.gs_set_shader(s.gs.as_ref()),
        Stage::Cs => ctx.cs_set_shader(s.cs.as_ref()),
        Stage::Hs => ctx.hs_set_shader(s.hs.as_ref()),
        Stage::Ds => ctx.ds_set_shader(s.ds.as_ref()),
    }

    for (name, &slot) in &s.cbuffers {
        let Some(buffer) = cbs.find(name).and_then(|b| b.gpu.clone()) else { continue };
        let buffers = [Some(buffer)];
        match s.stage {
            Stage::Vs => ctx.vs_set_constant_buffers(slot, &buffers),
            Stage::Ps => ctx.ps_set_constant_buffers(slot, &buffers),
            Stage::Gs => ctx.gs_set_constant_buffers(slot, &buffers),
            Stage::Cs => ctx.cs_set_constant_buffers(slot, &buffers),
            Stage::Hs => ctx.hs_set_constant_buffers(slot, &buffers),
            Stage::Ds => ctx.ds_set_constant_buffers(slot, &buffers),
        }
    }
}

/// Binds a texture to the slot a shader gives its name; nothing if the shader doesn't use it.
pub fn bind_srv(ctx: &ID3D11DeviceContext, s: &GameShader, name: &str, srv: Option<&ID3D11ShaderResourceView>) {
    let Some(&slot) = s.textures.get(name) else { return };
    let views = [srv.cloned()];
    match s.stage {
        Stage::Vs => ctx.vs_set_shader_resources(slot, &views),
        Stage::Ps => ctx.ps_set_shader_resources(slot, &views),
        Stage::Gs => ctx.gs_set_shader_resources(slot, &views),
        Stage::Cs => ctx.cs_set_shader_resources(slot, &views),
        Stage::Hs => ctx.hs_set_shader_resources(slot, &views),
        Stage::Ds => ctx.ds_set_shader_resources(slot, &views),
    }
}

/// The name Attila's shaders give a constant buffer of Three Kingdoms' that holds the same variables under another name (the passes
/// write Attila's): `camera` (944 bytes, Attila's `camera_VS_PS` 576: the same variables and more, docs/re/three_kingdoms_renderer.md).
pub fn attila_cbuffer_name(name: &str) -> Option<&'static str> {
    match name {
        "camera" => Some("camera_VS_PS"),
        _ => None,
    }
}

/// Attila-style names for textures named apart from their samplers: `t_<x>` -> `s_<x>`, `<x>_texture` -> `<x>_sampler`, `<x>` ->
/// `<x>_sampler` (and `t_<x>_texture` -> `s_<x>_sampler`).
pub fn texture_aliases(textures: &BTreeMap<String, u32>) -> Vec<(String, u32)> {
    let mut out = vec![];
    for (name, &slot) in textures {
        let s_form = name.strip_prefix("t_").map(|rest| format!("s_{rest}"));
        // Three Kingdoms' physically based material maps, under the slots of Attila's they take (model_cache::pbr_kind).
        let pbr = match name.as_str() {
            "t_base_colour_map" => Some("s_diffuse_map"),
            "t_material_map" => Some("s_specular_colour_map"),
            _ => None,
        };
        out.extend(pbr.map(|alias| (alias.to_owned(), slot)));
        // Three Kingdoms' water names its textures `g_<x>` (`g_sea_surface`, `g_refraction_texture`): Attila's / Warhammer's are
        // `<x>_sampler` (`sea_surface_sampler`, `refraction_texture_sampler`), the names the water pass binds by.
        let g_form = name.strip_prefix("g_").map(str::to_owned);
        for base in std::iter::once(name.clone()).chain(s_form).chain(g_form) {
            out.push((format!("{base}_sampler"), slot));
            if let Some(stem) = base.strip_suffix("_texture") {
                out.push((format!("{stem}_sampler"), slot));
            }

            if base != *name {
                out.push((base, slot));
            }
        }
    }

    out
}

/// Binds a sampler to the slot a shader gives its name; nothing if the shader doesn't use it.
pub fn bind_sampler(ctx: &ID3D11DeviceContext, s: &GameShader, name: &str, smp: Option<&ID3D11SamplerState>) {
    let Some(&slot) = s.samplers.get(name) else { return };
    let samplers = [smp.cloned()];
    match s.stage {
        Stage::Vs => ctx.vs_set_samplers(slot, &samplers),
        Stage::Ps => ctx.ps_set_samplers(slot, &samplers),
        Stage::Gs => ctx.gs_set_samplers(slot, &samplers),
        Stage::Cs => ctx.cs_set_samplers(slot, &samplers),
        Stage::Hs => ctx.hs_set_samplers(slot, &samplers),
        Stage::Ds => ctx.ds_set_samplers(slot, &samplers),
    }
}
