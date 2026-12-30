//! Three Kingdoms' world spherical harmonics (`t_world_spherical_harmonics`): the battle's ambient light as a 5 x 5 grid of 9-term
//! spherical harmonics over the playable area, which the game's directional light, battle fog in-scattering and sky read in place of the
//! ambient cube (`g_use_spherical_harmonics`; docs/re/three_kingdoms_renderer.md, "World spherical harmonics").
//!
//! The layout (the shaders' `ld`s, dx11_directionallight / rigid_skydome_01 ps_skybox): a 15 x 15 texture, cell (i, j) the 3 x 3 block at
//! (3i, 3j), term k at (k % 3, k / 3). Cell i holds the light at i / 5 of `g_playable_area_bounds` along x (j along z); the shaders blend
//! between cells i and (i + 1) % 5. Term k multiplies the polynomial P_k(n) = 1, x, y, z, zx, yz, xy, 3z^2 - 1, x^2 - y^2 of the normal:
//! the coefficients are irradiance, the basis constants folded in.
//!
//! The game makes its grid at run time (no file holds it). Here each cell is the scene seen from 10 m above its ground, drawn into a
//! small cube, a cell a frame, projected onto the basis (irradiance: A_l x Y_lm, then the polynomial's constant), times TK_SH_SCALE.
//! ASSUMPTION: the game's sample points and scale are not known; 0.41 is the fit of the game's own 18 probe cubes, projected the same
//! way, to its 25 cells (scale 0.40 - 0.42, the best matches 11 - 13 % apart).

use wce_d3d11::*;
use wce_foundation::math::{Float3, normalize};
use wce_foundation::wce_prof;
use wce_scene::environment::EnvironmentParams;
use wce_scene::render_scene::RenderScene;

use super::probe_3k::{FaceTargets, TK_PROBE_HEIGHT};
use super::sky::ground_under;
use super::{Renderer, face_view};
use crate::model_cache::half_to_float;
use crate::shader_lib::{GameShader, bind_srv};

/// Cells along each side of the grid (the game's 15 x 15 texture of 3 x 3 blocks).
const TK_SH_CELLS: usize = 5;

/// The cells of a grid, a cube each.
const TK_SH_CUBES: usize = TK_SH_CELLS * TK_SH_CELLS;

/// The size of a cell's cube faces: enough for 9 terms.
const TK_SH_FACE: u32 = 32;

/// The game's grid over the game's own cubes' projections (see the module's notes).
const TK_SH_SCALE: f32 = 0.41;

/// Half the playable area's side (game metres; `g_playable_area_bounds` in a RenderDoc capture: -1024 .. 1024 around the battle's centre).
const TK_PLAYABLE_HALF: f32 = 1024.0;

/// Half the world's side (game metres; `g_world_bounds` in the same capture).
const TK_WORLD_HALF: f32 = 8192.0;

/// `g_spherical_harmonic_terms` and `g_spherical_harmonic_fadeout` as the game sets them.
const TK_SH_TERMS: f32 = 9.0;
const TK_SH_FADEOUT: f32 = 16.0;

/// The grid and the bake that makes it.
#[derive(Default)]
pub(crate) struct TkWorldSh {
    targets: Option<FaceTargets>,

    /// The faces drawn, a slice each, read back together once all are there (the GPU is waited for once, not once a face).
    faces: Option<ID3D11Texture2D>,

    /// The probe cube ([`super::probe_3k::TkProbe::whole`]) whose scene the cubes drawn so far show.
    probe: u32,

    /// The next cell to draw ([`TK_SH_CUBES`]: to read back; above: the grid is made).
    cell: usize,

    /// The heights of the ground at the cells' points (scene units), found before the first cell.
    grounds: Vec<f32>,

    /// The battle's centre the bounds are about (scene units).
    centre: [f32; 2],

    grid: Option<ID3D11ShaderResourceView>,

    /// A face is being drawn: its light must not read the grid.
    baking: bool,
}

impl TkWorldSh {
    /// Discard the previous scene's light before the first draw. Keep the face targets for the next probe's bake.
    pub(super) fn forget(&mut self) {
        self.grid = None;
        self.centre = [0.0; 2];
    }
}

/// The polynomials P_k of a unit direction, in the shaders' order.
fn sh_poly(d: Float3) -> [f32; 9] {
    [1.0, d.x, d.y, d.z, d.z * d.x, d.y * d.z, d.x * d.y, 3.0 * d.z * d.z - 1.0, d.x * d.x - d.y * d.y]
}

/// The factor taking a radiance projection onto P_k (the integral of L x P_k dw) to P_k's irradiance coefficient: A_l x K_lm^2 (with
/// Y_lm = K_lm x P_k), A_l = pi, 2 pi / 3, pi / 4.
fn sh_irradiance_factor(k: usize) -> f32 {
    use std::f32::consts::PI;
    let (a, kk) = match k {
        0 => (PI, 0.282_095),
        1..=3 => (2.0 * PI / 3.0, 0.488_603),
        4..=6 => (PI / 4.0, 1.092_548),
        7 => (PI / 4.0, 0.315_392),
        _ => (PI / 4.0, 0.546_274),
    };
    a * kk * kk
}

/// The direction of texel (i, j) of an n x n cube face as [`face_view`] shows it, and its solid angle.
fn texel_dir(f: usize, i: u32, j: u32, n: u32) -> (Float3, f32) {
    let view = face_view(f).m;
    let [right, up, forward] = [view[0], view[1], view[2]].map(|r| Float3::new(r[0], r[1], r[2]));
    let x = 2.0 * (i as f32 + 0.5) / n as f32 - 1.0;
    let y = 1.0 - 2.0 * (j as f32 + 0.5) / n as f32;
    let r2 = x * x + y * y + 1.0;
    let texel = 2.0 / n as f32;
    (normalize(forward + right * x + up * y), texel * texel / (r2 * r2.sqrt()))
}

/// Adds a face's radiance (rgb rows, n x n) to a cell's projection.
fn sh_add_face(acc: &mut [[f32; 3]; 9], f: usize, n: u32, texel: impl Fn(u32, u32) -> [f32; 3]) {
    for j in 0..n {
        for i in 0..n {
            let (d, dw) = texel_dir(f, i, j, n);
            let p = sh_poly(d);
            let l = texel(i, j);
            for (k, pk) in p.iter().enumerate() {
                for c in 0..3 {
                    acc[k][c] += l[c] * pk * dw;
                }
            }
        }
    }
}

/// A cell's projection as the coefficients the shaders read.
fn sh_coefficients(acc: &[[f32; 3]; 9]) -> [[f32; 3]; 9] {
    let mut out = [[0.0; 3]; 9];
    for (k, row) in out.iter_mut().enumerate() {
        let s = sh_irradiance_factor(k) * TK_SH_SCALE;
        for c in 0..3 {
            row[c] = acc[k][c] * s;
        }
    }
    out
}

/// The 15 x 15 RGBA texels of a grid (cell index = j * cells + i: i along x, j along z).
fn sh_texels(cells: &[[[f32; 3]; 9]]) -> Vec<f32> {
    let side = TK_SH_CELLS * 3;
    let mut t = vec![0.0f32; side * side * 4];
    for (c, cell) in cells.iter().enumerate() {
        let (ci, cj) = (c % TK_SH_CELLS, c / TK_SH_CELLS);
        for (k, rgb) in cell.iter().enumerate() {
            let (x, y) = (ci * 3 + k % 3, cj * 3 + k / 3);
            let o = (y * side + x) * 4;
            t[o..o + 3].copy_from_slice(rgb);
            t[o + 3] = 1.0;
        }
    }
    t
}

/// The point of a cell (scene units): i / 5 of the playable area about `centre` along x, j / 5 along z.
fn cell_point(cell: usize, centre: [f32; 2], units: f32) -> [f32; 2] {
    let at = |c: f32, k: usize| c + TK_PLAYABLE_HALF / units * (2.0 * k as f32 / TK_SH_CELLS as f32 - 1.0);
    [at(centre[0], cell % TK_SH_CELLS), at(centre[1], cell / TK_SH_CELLS)]
}

impl Renderer {
    /// The grid for the light, the fog, the rivers and the sea. None while there is none (the shaders then use the ambient cube) and
    /// while a face of it or of the probe is drawn.
    fn tk_world_sh(&self) -> Option<&ID3D11ShaderResourceView> {
        self.tk_sh.grid.as_ref().filter(|_| !self.tk_sh.baking && !self.tk_probe.baking)
    }

    /// Binds the grid where a pixel shader reads it; black without one (its constants say so: [`Self::set_tk_sh_constants`]).
    pub(crate) fn bind_tk_sh(&self, ps: &GameShader) {
        bind_srv(&self.ctx, ps, "t_world_spherical_harmonics", self.tk_world_sh().or(self.res.black_srv.as_ref()));
    }

    /// Sets the harmonics' constants for the passes that read them: on with the grid, off without.
    pub(crate) fn set_tk_sh_constants(&mut self) {
        let on = self.tk_world_sh().is_some();
        self.cbs.set_i("lighting_VS_PS", "g_use_spherical_harmonics", i32::from(on));
        self.cbs.set_i("lighting_VS_PS", "g_use_spherical_harmonics_array", 0);
        self.cbs.set_f("lighting_VS_PS", "g_spherical_harmonic_terms", &[TK_SH_TERMS]);
        self.cbs.set_f("lighting_VS_PS", "g_spherical_harmonic_fadeout", &[TK_SH_FADEOUT]);
        // Both bounds in the shaders' space (game units about the render origin).
        let (s, [cx, cz]) = (self.camera.units, self.tk_sh.centre);
        let (x, z) = ((cx - self.camera.origin.x) * s, (cz - self.camera.origin.z) * s);
        let about = |half: f32| [x - half, z - half, x + half, z + half];
        self.cbs.set_f("lighting_VS_PS", "g_playable_area_bounds", &about(TK_PLAYABLE_HALF));
        self.cbs.set_f("lighting_VS_PS", "g_world_bounds", &about(TK_WORLD_HALF));
    }

    /// Draws the cube of the grid's next cell, one a frame, once the probe shows the scene as it is now; the grid follows every new
    /// probe. The old grid is shown until the new one is whole.
    pub(crate) fn bake_tk_sh_cell(&mut self, scene: &RenderScene, env: &EnvironmentParams, time_s: f32) {
        if !self.tk_probe.valid {
            // No battle of Three Kingdoms' in view (`bake_tk_probe_face`), or its first probe is not whole yet.
            self.tk_sh.grid = None;
            return;
        }

        let Some(probe) = self.tk_probe.whole() else { return };
        if self.tk_sh.probe != probe {
            self.tk_sh.probe = probe;
            self.tk_sh.cell = 0;
            self.tk_sh.centre = scene.battle_centre;
            let points = (0..TK_SH_CUBES).map(|cell| cell_point(cell, scene.battle_centre, self.camera.units));
            self.tk_sh.grounds = points.map(|[x, z]| ground_under(scene, x, z)).collect();
        }

        let n = TK_SH_FACE;
        if self.tk_sh.faces.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: n,
                Height: n,
                MipLevels: 1,
                ArraySize: TK_SH_CUBES as u32 * 6,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ as u32,
                MiscFlags: 0,
            };
            self.tk_sh.faces = self.dev.create_texture_2d(&desc, None).ok();
            self.tk_sh.targets = Some(FaceTargets::new(&self.dev, n));
        }

        let Some(faces) = self.tk_sh.faces.clone() else { return };
        let cell = self.tk_sh.cell;
        if cell > TK_SH_CUBES {
            return;
        }

        wce_prof!("render.tk_sh");
        self.tk_sh.cell += 1;
        if cell == TK_SH_CUBES {
            if let Some(grid) = self.read_sh_faces(&faces).and_then(|cells| self.make_sh_texture(&cells)) {
                self.tk_sh.grid = Some(grid);
            }
            return;
        }

        let Some(mut targets) = self.tk_sh.targets.take() else { return };
        let s = self.camera.units;
        let [x, z] = cell_point(cell, self.tk_sh.centre, s);
        let eye = Float3::new(x, self.tk_sh.grounds[cell] + TK_PROBE_HEIGHT / s, z);
        self.tk_sh.baking = true;
        for f in 0..6 {
            self.draw_scene_face(scene, env, &mut targets, eye, f, n, time_s);
            if let Some(hdr) = &targets.gbuffer.hdr.tex {
                self.ctx.copy_subresource_region(&faces, (cell * 6 + f) as u32, [0; 3], hdr, 0, None);
            }
        }
        self.tk_sh.baking = false;
        self.tk_sh.targets = Some(targets);
    }

    /// The cells' coefficients from the faces drawn; None when the device does not give one back.
    fn read_sh_faces(&self, faces: &ID3D11Texture2D) -> Option<Vec<[[f32; 3]; 9]>> {
        let n = TK_SH_FACE;
        let mut cells = Vec::new();
        for cell in 0..TK_SH_CUBES {
            let mut acc = [[0.0; 3]; 9];
            for f in 0..6 {
                let mapped = super::map_read(&self.ctx, faces, (cell * 6 + f) as u32, true)?;
                let rows = (0..n as usize).map(|y| mapped.row(y, n as usize * 8)).collect::<Option<Vec<_>>>()?;
                sh_add_face(&mut acc, f, n, |i, j| {
                    let texel = &rows[j as usize][i as usize * 8..][..6];
                    // A pixel the shaders made no number of adds no light.
                    std::array::from_fn(|c| {
                        let v = half_to_float(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]]));
                        if v.is_finite() { v.max(0.0) } else { 0.0 }
                    })
                });
            }
            cells.push(sh_coefficients(&acc));
        }
        Some(cells)
    }

    fn make_sh_texture(&self, cells: &[[[f32; 3]; 9]]) -> Option<ID3D11ShaderResourceView> {
        let side = (TK_SH_CELLS * 3) as u32;
        let texels = sh_texels(cells);
        let bytes: Vec<u8> = texels.iter().flat_map(|v| v.to_le_bytes()).collect();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: side,
            Height: side,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = [InitData { data: &bytes, row_pitch: side * 16, slice_pitch: side * side * 16 }];
        self.dev.create_texture_2d(&desc, Some(&init)).and_then(|t| self.dev.create_shader_resource_view(&t, None)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A uniform sky of radiance 1 has irradiance pi from every side: the DC coefficient (P_0 = 1) is pi x the scale, the rest 0.
    #[test]
    fn a_uniform_cube_projects_to_its_irradiance() {
        let mut acc = [[0.0f32; 3]; 9];
        for f in 0..6 {
            sh_add_face(&mut acc, f, 16, |_, _| [1.0, 1.0, 1.0]);
        }
        let c = sh_coefficients(&acc);
        // The texels' solid angles sum to 4 pi within the quadrature's error (0.1 % at 16 px).
        assert!((c[0][0] / (std::f32::consts::PI * TK_SH_SCALE) - 1.0).abs() < 5e-3, "{:?}", c[0]);
        assert!(c[1..].iter().all(|t| t[0].abs() < 1e-3), "{c:?}");
    }

    /// Light from +y only gives a positive y term and nothing on x or z.
    #[test]
    fn the_y_term_follows_the_light_from_above() {
        let mut acc = [[0.0f32; 3]; 9];
        sh_add_face(&mut acc, 2, 16, |_, _| [1.0, 1.0, 1.0]);
        let c = sh_coefficients(&acc);
        assert!(c[2][0] > 0.1 && c[1][0].abs() < 1e-4 && c[3][0].abs() < 1e-4, "{c:?}");
    }

    #[test]
    fn the_texels_put_term_k_of_cell_i_j_at_3i_plus_k_mod_3_and_3j_plus_k_div_3() {
        let mut cells = vec![[[0.0f32; 3]; 9]; TK_SH_CELLS * TK_SH_CELLS];
        cells[TK_SH_CELLS + 2][7] = [7.0, 0.0, 0.0];
        let t = sh_texels(&cells);
        let (x, y) = (2 * 3 + 1, 3 + 2);
        assert_eq!(t[(y * 15 + x) * 4], 7.0);
    }
}
