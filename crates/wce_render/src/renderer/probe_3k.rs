//! Three Kingdoms' environment probe: the battle's own scene drawn into a cube (`t_environment_array`).
//!
//! The game's probes are made at run time, not loaded (docs/re/three_kingdoms_renderer.md, "Environment probes"): a render target of
//! 18 cubes (512 px, 10 mips, R16G16B16A16_FLOAT) that the captured frame only reads, asked for by the weather file's
//! `auto_gen_cubemap_set`. Cube 1, decoded, is the scene seen from one point (sky, outfield, trees), its mips a plain box chain. Here:
//! one cube from above the battle's centre, the scene's G-buffer passes, its sky, its directional light and its fog drawn into each
//! face, one face a frame; drawn again once the scene, its loading models and the weather have rested after a change.

use wce_d3d11::*;
use wce_foundation::math::{Float3, perspective_lh, translation};
use wce_foundation::wce_prof;
use wce_scene::environment::EnvironmentParams;
use wce_scene::render_scene::RenderScene;

use super::sky::Cube;
use super::targets::GBuffer;
use super::terrain::TerrainTargets;
use super::{GAME_VIEW_DISTANCE, Renderer, face_view, null_ps_srvs, viewport};
use crate::environment_apply::set_fog_3k_amount;

/// The game's probe faces' size (a RenderDoc capture of the game).
pub(crate) const TK_PROBE_SIZE: u32 = 512;

/// How high above the ground the probe (at the battle's centre) and the harmonics' cells (sh_3k.rs) are drawn from, in game metres.
/// ASSUMPTION: the probe points are not known (an exe read); cube 1's horizon sits on its side faces' middle rows, with the ground close
/// below, as from a few metres up.
pub(crate) const TK_PROBE_HEIGHT: f32 = 10.0;

/// How many frames the scene and the weather rest before the probe is drawn anew. A brush stroke or a dragged slider changes them every
/// frame: started at once, the bake drew its first face over and over and never came to an end.
const TK_PROBE_REST: u32 = 15;

/// What the probe's faces show.
struct ProbeKey {
    /// The scene (`RenderScene::uid`, its revision) and how many of its entities still wait for their models.
    scene: (usize, u64, usize),

    /// Whether the view's fog is on.
    fog: bool,
    env: EnvironmentParams,
}

/// What the scene is drawn into for a face: the G-buffer and the terrain pass's targets, swapped with the main view's meanwhile.
pub(crate) struct FaceTargets {
    pub gbuffer: GBuffer,
    terrain: TerrainTargets,
}

impl FaceTargets {
    pub fn new(dev: &ID3D11Device, n: u32) -> Self {
        Self { gbuffer: GBuffer::new(dev, n, n), terrain: TerrainTargets::default() }
    }
}

/// The probe cube and what it was drawn from.
#[derive(Default)]
pub(crate) struct TkProbe {
    pub cube: Option<Cube>,

    targets: Option<FaceTargets>,

    /// What the faces drawn so far show.
    key: Option<ProbeKey>,

    /// The frames still to rest before the next face is drawn ([`TK_PROBE_REST`]).
    rest: u32,

    /// The next face to draw (6: all drawn).
    face: usize,

    /// All six faces show `key`'s scene: the light may sample it.
    pub valid: bool,

    /// How many times the cube was made whole.
    made: u32,

    /// A face is being drawn: its light takes nothing from the probe, whose cube has faces of the last bake and of this one then.
    pub baking: bool,
}

impl TkProbe {
    /// The face to draw in this frame, if any: the next one of a bake begun, the first of a new one once `scene`, `env` and `fog` have
    /// rested after a change. `at_once`: a preview's or a capture's first frame, which has no time to wait. While a new bake goes on the
    /// light keeps the old one's mips: they are made anew when the sixth face is drawn. Only a mirror (mip 0) sees the faces change.
    fn next_face(&mut self, scene: (usize, u64, usize), env: &EnvironmentParams, fog: bool, at_once: bool) -> Option<usize> {
        if self.key.as_ref().is_none_or(|k| k.scene != scene || k.fog != fog || k.env != *env) {
            self.rest = if at_once || self.key.is_none() { 0 } else { TK_PROBE_REST };
            self.key = Some(ProbeKey { scene, fog, env: env.clone() });
            self.face = 0;
        }

        if self.face < 6 && self.rest > 0 {
            self.rest -= 1;
            return None;
        }

        (self.face < 6).then_some(self.face)
    }

    /// Lets go of the scene the cube shows: the next one is drawn from its first face, and nothing sampled until it is whole.
    pub(super) fn forget(&mut self) {
        (self.valid, self.key, self.face) = (false, None, 0);
    }

    /// Which cube, counted, shows the scene as it is now; None from a change on until the faces are drawn again.
    pub fn whole(&self) -> Option<u32> {
        (self.valid && self.face >= 6).then_some(self.made)
    }

    /// The cube as an array of one, once it holds the scene and while no face is drawn.
    pub fn array(&self) -> Option<ID3D11ShaderResourceView> {
        self.cube.as_ref().filter(|_| self.valid && !self.baking).and_then(|c| c.array_srv.clone())
    }
}

impl Renderer {
    /// Draws the probe's next face if it has one to draw ([`TkProbe::next_face`]). Called after the main view's scene passes and
    /// before its post: the main view's G-buffer, camera and viewport are put back after.
    pub(crate) fn bake_tk_probe_face(&mut self, scene: &RenderScene, env: &EnvironmentParams, time_s: f32) {
        if self.game != super::game::RenderGame::ThreeKingdoms || scene.campaign || env.three_kingdoms.is_none() {
            self.tk_probe.forget();
            return;
        }

        let at_once = self.cut || self.clock.frame == 0;
        let shown = (scene.uid(), scene.revision(), self.draw_lists.waiting);
        let Some(f) = self.tk_probe.next_face(shown, env, self.settings.fog, at_once) else { return };
        let n = TK_PROBE_SIZE;
        if self.tk_probe.cube.is_none() {
            self.tk_probe.cube = Some(Cube::new(&self.dev, n));
            self.tk_probe.targets = Some(FaceTargets::new(&self.dev, n));
        }

        let Some(mut targets) = self.tk_probe.targets.take() else { return };
        wce_prof!("render.tk_probe");
        // Above the ground at the battle's centre, as the environment cube (`render_env_cube` keeps the ground found).
        let [cx, cz] = scene.battle_centre;
        let ground = self.env.ground.map_or(scene.sea_level, |(_, g)| g);
        let eye = Float3::new(cx, ground + TK_PROBE_HEIGHT / self.camera.units, cz);
        self.tk_probe.baking = true;
        self.draw_scene_face(scene, env, &mut targets, eye, f, n, time_s);
        self.tk_probe.baking = false;

        // Face f's top mip (the cube's subresources run face by face, each with its mips).
        if let (Some(cube), Some(hdr)) = (self.tk_probe.cube.as_ref().and_then(|c| c.tex.clone()), targets.gbuffer.hdr.tex.clone()) {
            let mips = u32::BITS - n.leading_zeros();
            self.ctx.copy_subresource_region(&cube, f as u32 * mips, [0; 3], &hdr, 0, None);
        }
        self.tk_probe.targets = Some(targets);

        self.tk_probe.face += 1;
        if self.tk_probe.face == 6 {
            // The game's mips are a plain 2x2 box chain, as GenerateMips makes.
            if let Some(srv) = self.tk_probe.cube.as_ref().and_then(|c| c.srv.clone()) {
                self.ctx.generate_mips(&srv);
            }
            self.tk_probe.valid = true;
            self.tk_probe.made += 1;
        }
    }

    /// Draws the scene from `eye` into `targets` (`n` x `n`: its HDR target holds the picture after) as a cube's face `f` shows it: the
    /// G-buffer passes, the sky, the clouds, the directional light and the fog, without shadows or ambient occlusion. The main view's
    /// targets, camera and viewport are put back after.
    #[allow(clippy::too_many_arguments)] // what a view is: its scene, its light, its targets and where it looks
    pub(crate) fn draw_scene_face(
        &mut self,
        scene: &RenderScene,
        env: &EnvironmentParams,
        targets: &mut FaceTargets,
        eye: Float3,
        f: usize,
        n: u32,
        time_s: f32,
    ) {
        std::mem::swap(&mut self.gbuffer, &mut targets.gbuffer);
        self.terrain.swap_targets(&mut targets.terrain);
        let save_ao = std::mem::replace(&mut self.post.ao_result, self.res.white_srv.clone());
        let save_last = self.camera.last;
        // No shadows in the probe. ASSUMPTION: the game's cube 1 shows tree shadows on its ground; the cascades are the main view's.
        let save_shadows = std::mem::replace(&mut self.settings.shadows, false);
        self.cbs.set_f("shadowmap_PS", "g_iSplitCount", &[0.0]);
        // The weather's whole fog, however much of it the view shows; none when it is off.
        if let Some(fog) = &self.tk_fog {
            set_fog_3k_amount(fog, if self.settings.fog { 1.0 } else { 0.0 }, &mut self.cbs);
        }

        let proj = perspective_lh(std::f32::consts::FRAC_PI_2, 1.0, 0.5 / self.camera.units, GAME_VIEW_DISTANCE);
        let view = face_view(f) * translation(-(eye - self.camera.origin));
        self.set_camera(&view, &proj, eye, n, n, time_s);
        // The ground's patches are picked by this one.
        self.camera.main_view_proj = self.camera.view_proj;
        self.camera.last = Some((view, proj, eye, n, n, time_s));
        self.upload();
        let vp = viewport(0.0, 0.0, n as f32, n as f32);
        self.ctx.set_viewports(&[vp]);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());

        self.pass_gbuffer();
        if self.terrain.active {
            self.pass_terrain_material(scene);
        }
        self.in_tile_units(|r| r.pass_grass(scene));
        self.fill_depth_channel();
        self.pass_decals(scene);
        self.ctx.set_viewports(&[vp]);
        if let Some(rtv) = &self.gbuffer.scene_hdr_rtv() {
            self.ctx.clear_render_target_view(rtv, [0.0; 4]);
        }

        if !self.pass_tk_sky(env, vp) {
            self.pass_sky_forward();
        }
        self.pass_clouds(env);
        self.pass_directional_light();
        self.pass_fog();
        self.ctx.set_render_targets(&[], None);
        null_ps_srvs(&self.ctx, 16);

        // The main view back.
        std::mem::swap(&mut self.gbuffer, &mut targets.gbuffer);
        self.terrain.swap_targets(&mut targets.terrain);
        if let Some(fog) = &self.tk_fog {
            set_fog_3k_amount(fog, self.tk_fog_amount, &mut self.cbs);
        }
        self.post.ao_result = save_ao;
        self.settings.shadows = save_shadows;
        self.cbs.set_f("shadowmap_PS", "g_iSplitCount", &[if self.sun_shadows_on() { self.shadow_map.count as f32 } else { 0.0 }]);
        self.camera.last = save_last;
        if let Some((view, proj, eye, w, h, time)) = save_last {
            self.set_camera(&view, &proj, eye, w, h, time);
            self.camera.main_view_proj = self.camera.view_proj;
            self.upload();
            self.ctx.set_viewports(&[viewport(0.0, 0.0, w as f32, h as f32)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The faces drawn in `frames` frames of one state (`at_once`: only its first frame is a preview's first).
    fn faces(p: &mut TkProbe, revision: u64, env: &EnvironmentParams, frames: u32, at_once: bool) -> Vec<usize> {
        let mut drawn = vec![];
        for k in 0..frames {
            if let Some(f) = p.next_face((1, revision, 0), env, true, at_once && k == 0) {
                drawn.push(f);
                p.face += 1;
            }
        }
        drawn
    }

    #[test]
    fn the_probe_is_drawn_again_when_the_light_changes_and_not_while_it_does() {
        let mut p = TkProbe::default();
        let mut env = EnvironmentParams::default();
        // The first scene at once, and only once.
        assert_eq!(faces(&mut p, 1, &env, 20, false), [0, 1, 2, 3, 4, 5]);
        // The sun's colour alone: a bake after the rest.
        env.sun_colour.x = 0.5;
        assert_eq!(faces(&mut p, 1, &env, TK_PROBE_REST, false), [0usize; 0]);
        assert_eq!(faces(&mut p, 1, &env, 10, false), [0, 1, 2, 3, 4, 5]);
        // A stroke, a revision a frame: nothing until it ends.
        for revision in 2..60 {
            assert_eq!(faces(&mut p, revision, &env, 1, false), [0usize; 0]);
        }
        assert_eq!(faces(&mut p, 59, &env, TK_PROBE_REST + 6, false), [0, 1, 2, 3, 4, 5]);
        // A preview's first frame does not wait.
        assert_eq!(faces(&mut p, 60, &env, 6, true), [0, 1, 2, 3, 4, 5]);
        // Back from a campaign map to the same scene: drawn again, at once.
        p.forget();
        assert_eq!(faces(&mut p, 60, &env, 6, false), [0, 1, 2, 3, 4, 5]);
        // Models that were still loading are in the next bake.
        assert_eq!(p.next_face((1, 60, 3), &env, true, false), None);
        assert!((0..TK_PROBE_REST).all(|_| p.next_face((1, 60, 0), &env, true, false).is_none()));
        assert_eq!(p.next_face((1, 60, 0), &env, true, false), Some(0));
    }
}
