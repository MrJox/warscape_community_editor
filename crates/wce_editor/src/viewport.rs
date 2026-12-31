//! The 3D viewport panel: renders the scene through the renderer, drives the camera controller, picks, draws the gizmo.
//!
//! The viewport's state lives in [`Viewport`]; drawing it needs the whole editor (the renderer, the scene, the selection, the active tool), so
//! the panel is a function over the editor, and a tool called from it still reaches `editor.viewport` (rays, projection).

use std::path::Path;

use dear_imguizmo_sys as gz;
use wce_editor_core::camera_controller::{
    CameraController, CameraInput, CameraMode, CameraOptions, FlyCamera, Lens, OrbitCamera, TopDownCamera, TotalWarCamera, WalkCamera,
};
use wce_foundation::log;
use wce_foundation::math::{Float3, Float4x4, inverse, length, normalize};
use wce_foundation::{clock::Clock, wce_prof};
use wce_imgui::renderer::D3D11Renderer;
use wce_render::render_target::RenderTarget;
use wce_render::renderer::ViewParams;
use wce_scene::camera::Camera;
use wce_scene::environment::EnvironmentParams;
use wce_scene::render_scene::{EntityId, Payload, RenderScene, SourceRef};

use crate::editor::Editor;
use crate::gui;
use crate::tool::{ViewportEvent, ViewportEventKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GizmoMode {
    Off,
    #[default]
    Translate,
    Rotate,
    Scale,
}

impl GizmoMode {
    /// The toolbar's order: None, Move, Rotate, Scale.
    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::Translate,
            2 => Self::Rotate,
            3 => Self::Scale,
            _ => Self::Off,
        }
    }
}

pub struct Viewport {
    total_war: TotalWarCamera,
    top_down: TopDownCamera,
    walk: WalkCamera,
    fly: FlyCamera,
    orbit: OrbitCamera,
    mode: CameraMode,

    /// The campaign camera's lens from the shown map's `campaign_variables` (`set_campaign_limits`), and the last lens asked for
    /// (`set_campaign_lens`: campaign, game units, the game's field of view), to apply the table's once it is read.
    campaign_table_lens: Option<[f32; 3]>,
    lens_asked: (bool, f32, f32),

    /// The near plane of that lens, and the nearer one of a close-up (`set_close_up`).
    lens_near: f32,
    close_up: Option<f32>,

    /// The vertical field of view of that lens, and a tool's in its place (`set_fov`), radians.
    lens_fov: f32,
    fov: Option<f32>,

    /// The settings' camera options (the editor copies them in), and edge scrolling.
    pub camera_options: CameraOptions,
    pub edge_scroll: bool,

    /// A tool holds the view as it set it (the cinematic preview following its camera keys): while the controls are idle, the
    /// controller leaves it alone (no ground clearance, limits or smoothing moving it off the keyed view).
    pub view_held: bool,
    obstacles: crate::camera_world::ObstacleProbe,
    target: RenderTarget,
    texture: Option<dear_imgui_rs::TextureId>,
    pub gizmo: GizmoMode,

    /// The coordinate system (the toolbar's Global / Local, L): false, the world's; true, the selected item's parent's (its group, prefab
    /// or layer). The move and rotate gizmo's axes follow it, and the Inspector shows and edits positions and rotations in it. The
    /// scale gizmo is the item's own either way. Not kept in the settings.
    pub local_coordinates: bool,
    pub snap: bool,
    pub snap_move: f32,
    pub snap_angle: f32,
    pub snap_scale: f32,

    /// The gizmo's handles in points on screen (the settings' `appearance.gizmo_size` times the display's scale), and the part of the
    /// clip space they took last frame as drawn (ImGuizmo's size over the scene's `game_units`: a battle tile's gizmo is drawn at half).
    pub gizmo_points: f32,
    pub gizmo_clip: f32,
    pub show_grid: bool,

    /// The game view (Terry's): the scene as the game shows it, without markers, polygons, the grid, the selection outline and the gizmo.
    /// Not kept in the settings: the editor starts in the editor view.
    pub game_view: bool,

    /// The editor view's fog, 0 .. 1 of the weather's (1: as the game draws it); not in the game view. Not kept in the settings.
    pub fog: f32,
    pub hovered: bool,
    pub frames_rendered: u64,

    /// The compass at the top of the viewport, and where north is in the world (x, z): +z unless a tool says otherwise (the map context
    /// gives the map's north in the open tile's frame).
    pub show_compass: bool,
    pub north: [f32; 2],

    /// The viewport's chips at the top right (crate::chips): their width and how far down they are, last frame; a tool's chips go left
    /// of them at that height. The tool's chips' width (it sets it every frame it draws them) moves the row under the compass when
    /// both do not fit beside it.
    pub chips_width: f32,
    pub chips_top: f32,

    /// One of the tool's modes (a brush) was on last frame (`Tool::viewport_modes`): the mode strip shows the gizmo's buttons unlit.
    pub tool_mode_on: bool,
    pub tool_chips_width: f32,

    /// The viewport keeps its last picture and does not render: a tool's offscreen render (a movie) owns the renderer's frame-to-frame
    /// state (its clock, wind, cloud shade, exposure), which the viewport's own frames, at the editor's time, would disturb.
    pub held: bool,

    /// The coordinates readout (crate::coords), the map a tool places the scene in (cells, height above the sea), the ground point under
    /// the cursor (while it is over the image).
    pub show_coords: bool,
    pub map_frame: Option<crate::coords::MapFrame>,

    /// The game battle's origin in the scene, for the readout's game coordinates (a tool sets it; none: the scene's own origin).
    pub battle_frame: Option<crate::coords::BattleFrame>,
    pub cursor_ground: Option<Float3>,
    probe: crate::coords::GroundProbe,
    trace: String,
    trace_w: u32,
    trace_h: u32,
    trace_n: u32,
    pub(crate) gizmo_was_using: bool,

    /// How much higher than its item's place the gizmo shows (`Document::item_lift`), as it was when the drag under way began.
    gizmo_lift: f32,

    /// A Shift + drag's copies: their document and its history's position before them (the copy and the drag are joined at its end).
    pub(crate) gizmo_copied: Option<(wce_scene::render_scene::DocumentId, usize)>,

    /// A drag of the gizmo that began off its handles (`gizmo_reach`): where it is shown the mouse, from the mouse.
    gizmo_offset: Option<[f32; 2]>,
    wheel_owned: bool,
    gesture: u64,
    press: (f32, f32),
    pressed: bool,

    /// A left press on an item that a drag moves over the ground's plane at its height (`ItemDrag`; TEd's).
    item_drag: Option<ItemDrag>,

    /// Where the right button went down over the image (a release there, without moving, is a context click).
    right_press: Option<(f32, f32)>,

    /// The active tool owns the current left-button gesture.
    tool_drag: bool,

    /// The current left-button gesture started off the gizmo and the tool: it turns the camera even when it crosses a gizmo handle.
    orbit_drag: bool,

    /// A left press where a drag draws the tool's selection box (`Tool::left_drag_selects`): where it was (image pixels), and whether the
    /// mouse has gone far enough for a box (else the release is a click).
    box_from: Option<(i32, i32)>,
    box_active: bool,
    image_origin: gui::Vec2,
}

/// A left press on an item (TEd's): dragged past a few points, it moves in the horizontal plane through it, as the move gizmo's ground
/// plane handle does (a landscape item on the ground under it; the tool's snapping), the selection with it; with Shift, copies of them.
#[derive(Clone, Copy, Debug)]
struct ItemDrag {
    /// What the press found (the item it moves: a building for its piece) and where (image pixels).
    item: SourceRef,
    press: (i32, i32),
    shift: bool,

    /// Once begun: the plane's height, the point on it under the press, and where the item was.
    begun: Option<(f32, Float3, Float3)>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            total_war: TotalWarCamera::default(),
            top_down: TopDownCamera::default(),
            walk: WalkCamera::default(),
            fly: FlyCamera::default(),
            orbit: OrbitCamera::default(),
            mode: CameraMode::default(),
            campaign_table_lens: None,
            lens_asked: (false, 1.0, 0.0),
            lens_near: Lens::default().znear,
            close_up: None,
            lens_fov: Lens::default().fov_y,
            fov: None,
            camera_options: CameraOptions::default(),
            edge_scroll: false,
            view_held: false,
            obstacles: Default::default(),
            target: RenderTarget::default(),
            texture: None,
            gizmo: GizmoMode::Translate,
            local_coordinates: false,
            snap: false,
            snap_move: 1.0,
            snap_angle: 15.0,
            snap_scale: 0.1,
            gizmo_points: wce_foundation::settings::DEFAULT_GIZMO_SIZE,
            gizmo_clip: 0.16,
            show_grid: false,
            game_view: false,
            fog: 1.0,
            hovered: false,
            frames_rendered: 0,
            show_compass: true,
            chips_width: 0.0,
            tool_mode_on: false,
            held: false,
            chips_top: 6.0,
            tool_chips_width: 0.0,
            show_coords: true,
            map_frame: None,
            battle_frame: None,
            cursor_ground: None,
            probe: Default::default(),
            north: [0.0, 1.0],
            trace: String::new(),
            trace_w: 0,
            trace_h: 0,
            trace_n: 0,
            gizmo_was_using: false,
            gizmo_lift: 0.0,
            gizmo_copied: None,
            gizmo_offset: None,
            wheel_owned: false,
            gesture: 0,
            press: (0.0, 0.0),
            pressed: false,
            item_drag: None,
            right_press: None,
            tool_drag: false,
            orbit_drag: false,
            box_from: None,
            box_active: false,
            image_origin: gui::v2(0.0, 0.0),
        }
    }
}

// ImGuizmo wants row-vector matrices (v * M, row-major in memory); ours are column-vector (M * v), so it gets the transpose.
/// A frame with the axes of `axes` (their lengths taken out) at the position of `at`.
fn axes_at(axes: &Float4x4, at: &Float4x4) -> Float4x4 {
    let mut m = Float4x4::IDENTITY;
    for c in 0..3 {
        let len = (0..3).map(|r| axes.m[r][c] * axes.m[r][c]).sum::<f32>().sqrt().max(1e-12);
        for r in 0..3 {
            m.m[r][c] = axes.m[r][c] / len;
        }
    }

    for r in 0..3 {
        m.m[r][3] = at.m[r][3];
    }

    m
}

fn to_gizmo(m: &Float4x4) -> [f32; 16] {
    let mut out = [0.0; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[r * 4 + c] = m.m[c][r];
        }
    }

    out
}

/// A scaling by `k` on every axis.
fn uniform_scale(k: f32) -> Float4x4 {
    let mut m = Float4x4::IDENTITY;
    for i in 0..3 {
        m.m[i][i] = k;
    }

    m
}

fn from_gizmo(v: &[f32; 16]) -> Float4x4 {
    let mut m = Float4x4::IDENTITY;
    for r in 0..4 {
        for c in 0..4 {
            m.m[c][r] = v[r * 4 + c];
        }
    }

    m
}

impl Viewport {
    /// The far plane of every camera mode's lens (scene units): the map context's view distance while it shows, else the game's battle
    /// camera's ([`Lens::default`]).
    pub fn set_far_plane(&mut self, zfar: f32) {
        for lens in [&mut self.total_war.lens, &mut self.top_down.lens, &mut self.walk.lens, &mut self.fly.lens, &mut self.orbit.lens] {
            lens.zfar = zfar;
        }
    }

    /// A campaign map's camera limits for every mode's lens (`Lens::campaign_limits`); none on a battle map.
    /// `coupled`: the tilt follows the distance (`Lens::campaign_coupled`). `lens`: the campaign camera's vertical field of view,
    /// near and far planes (world units) from the map's `campaign_variables` (`camera_fov`, `camera_near_z`, `camera_far_z`, which
    /// `CAMPAIGN_CAMERA` is built with), when it has them; the campaign lens takes them over the game's defaults.
    pub fn set_campaign_limits(&mut self, limits: Option<[f32; 4]>, coupled: bool, lens: Option<[f32; 3]>) {
        for l in [&mut self.total_war.lens, &mut self.top_down.lens, &mut self.walk.lens, &mut self.fly.lens, &mut self.orbit.lens] {
            l.campaign_limits = limits;
            l.campaign_coupled = coupled && limits.is_some();
        }
        if self.campaign_table_lens != lens {
            self.campaign_table_lens = lens;
            let (campaign, units, fov) = self.lens_asked;
            if campaign {
                self.set_campaign_lens(campaign, units, fov);
            }
        }
    }

    /// The vertical field of view and the near plane of every camera mode's lens: on a campaign map the game's campaign camera's
    /// (the map's `campaign_variables` lens, `set_campaign_limits`, else `campaign_fov_y`, the game's `MapFacts::campaign_fov_mrad`,
    /// a near of 1 world unit and a far of [`Lens::CAMPAIGN_FAR`]; `game_units` world units a scene unit; the far plane at least that,
    /// which the far ring streams to), else the battle camera's ([`Lens::default`]).
    pub fn set_campaign_lens(&mut self, campaign: bool, game_units: f32, campaign_fov_y: f32) {
        self.lens_asked = (campaign, game_units, campaign_fov_y);
        let battle = Lens::default();
        let unit = 1.0 / game_units.max(1e-9);
        let [fov, near, far] = self.campaign_table_lens.unwrap_or([campaign_fov_y, 1.0, Lens::CAMPAIGN_FAR]);
        let (fov_y, znear) = if campaign { (fov, near * unit) } else { (battle.fov_y, battle.znear) };
        for lens in [&mut self.total_war.lens, &mut self.top_down.lens, &mut self.walk.lens, &mut self.fly.lens, &mut self.orbit.lens] {
            lens.fov_y = self.fov.unwrap_or(fov_y);
            if campaign {
                lens.zfar = lens.zfar.max(far * unit);
            }
        }

        self.lens_fov = fov_y;
        self.lens_near = znear;
        self.apply_near();
    }

    /// A vertical field of view (radians) in place of the game's camera's; `None`: the game's again. A tool that sets it takes it back when
    /// it is left.
    pub fn set_fov(&mut self, fov_y: Option<f32>) {
        if self.fov == fov_y {
            return;
        }

        self.fov = fov_y;
        let fov_y = fov_y.unwrap_or(self.lens_fov);
        for lens in [&mut self.total_war.lens, &mut self.top_down.lens, &mut self.walk.lens, &mut self.fly.lens, &mut self.orbit.lens] {
            lens.fov_y = fov_y;
        }
    }

    /// A near plane nearer than the game's camera has it (scene units), for looking at something small from close by; the orbit camera goes
    /// as near too. `None`: the game's again. A tool that sets it takes it back when it is left, and sets it only as near as the view needs:
    /// what a 24-bit depth tells apart far away goes with the near plane.
    pub fn set_close_up(&mut self, near: Option<f32>) {
        if self.close_up != near {
            self.close_up = near;
            self.apply_near();
        }
    }

    fn apply_near(&mut self) {
        let near = self.close_up.map_or(self.lens_near, |n| n.min(self.lens_near));
        for lens in [&mut self.total_war.lens, &mut self.top_down.lens, &mut self.walk.lens, &mut self.fly.lens, &mut self.orbit.lens] {
            lens.znear = near;
            lens.orbit_closest = if self.close_up.is_some() { Lens::CLOSE_UP_ORBIT } else { Lens::default().orbit_closest };
        }
    }

    pub fn controller(&mut self) -> &mut dyn CameraController {
        match self.mode {
            CameraMode::TotalWar => &mut self.total_war,
            CameraMode::TopDown => &mut self.top_down,
            CameraMode::Walk => &mut self.walk,
            CameraMode::Fly => &mut self.fly,
            CameraMode::Orbit => &mut self.orbit,
        }
    }

    fn controller_ref(&self) -> &dyn CameraController {
        match self.mode {
            CameraMode::TotalWar => &self.total_war,
            CameraMode::TopDown => &self.top_down,
            CameraMode::Walk => &self.walk,
            CameraMode::Fly => &self.fly,
            CameraMode::Orbit => &self.orbit,
        }
    }

    pub fn mode(&self) -> CameraMode {
        self.mode
    }

    /// Switches the controller; the new one continues from the old one's view.
    pub fn set_mode(&mut self, mode: CameraMode) {
        if mode == self.mode {
            return;
        }

        let cam = self.controller_ref().handoff();
        self.mode = mode;
        self.controller().set_camera(&cam);
    }

    /// The point the view is about (what the camera looks at on the ground; the walker's place).
    pub fn pivot(&self) -> Float3 {
        self.controller_ref().pivot()
    }

    pub fn camera(&self) -> Camera {
        self.controller_ref().camera()
    }

    pub fn target(&self) -> &RenderTarget {
        &self.target
    }

    pub fn width(&self) -> u32 {
        self.target.width()
    }

    pub fn height(&self) -> u32 {
        self.target.height()
    }

    /// Screen position of the viewport image's top-left corner (last frame).
    pub fn image_origin(&self) -> gui::Vec2 {
        self.image_origin
    }

    /// Run-length list of the sizes rendered so far ("694x824 x1, 680x824 x19"): a size change mid-run changes what exposure adaptation sees,
    /// so two runs that differ in it are not expected to match pixel for pixel.
    pub fn size_trace(&self) -> &str {
        &self.trace
    }

    /// The camera ray through a pixel of the last rendered image (world space, direction normalized). None before the first frame.
    /// The ground point under a pixel of the image (any drawable terrain of the scene).
    pub fn ground_under(&mut self, scene: &RenderScene, x: i32, y: i32) -> Option<Float3> {
        let far = self.camera().zfar;
        let (o, d) = self.ray(x, y)?;
        self.probe.hit(scene, o, d, far)
    }

    /// The coordinates readout's lines, with the cursor's last ground point.
    pub fn coords_lines(&self, scene: &RenderScene) -> Vec<String> {
        crate::coords::lines(
            &self.camera(),
            !matches!(self.mode, CameraMode::Walk | CameraMode::Fly),
            self.cursor_ground,
            scene.game_units,
            self.map_frame.as_ref(),
            self.battle_frame.as_ref(),
        )
    }

    /// A drag of the gizmo or of an item (a press on it) is under way: what follows each step of it (a tile's rivers and shores) waits
    /// for its release, as for the tool's own drags.
    #[must_use]
    pub fn dragging(&self) -> bool {
        self.gizmo_was_using || self.item_drag.is_some_and(|d| d.begun.is_some())
    }

    pub fn ray(&self, x: i32, y: i32) -> Option<(Float3, Float3)> {
        if !self.target.valid() {
            return None;
        }

        let (w, h) = (self.target.width() as f32, self.target.height() as f32);
        let nx = 2.0 * (x as f32 + 0.5) / w - 1.0;
        let ny = 1.0 - 2.0 * (y as f32 + 0.5) / h;
        Some(self.camera().ray(nx, ny, w / h))
    }

    /// Where a world point is in the last rendered image (pixels). None when it is behind the camera or there was no frame yet.
    pub fn project(&self, world: Float3) -> Option<(f32, f32)> {
        if !self.target.valid() {
            return None;
        }

        let (w, h) = (self.target.width() as f32, self.target.height() as f32);
        let (nx, ny) = self.camera().project(world, w / h)?;
        Some(((nx * 0.5 + 0.5) * w - 0.5, (0.5 - ny * 0.5) * h - 0.5))
    }
}

/// Runs the camera controller over the scene's ground and obstacles.
pub fn update_camera(e: &mut Editor, input: &CameraInput) {
    let vp = &mut e.viewport;
    let idle = input.dx == 0.0
        && input.dy == 0.0
        && input.wheel == 0.0
        && !(input.rotate || input.pan || input.forward || input.back || input.left || input.right)
        && !(input.turn_left || input.turn_right)
        && input.edge == [0.0; 2];
    if vp.view_held && idle {
        return;
    }
    let opts = vp.camera_options;
    let far = vp.controller_ref().lens().zfar;
    let mut world = crate::camera_world::ViewportWorld {
        scene: &e.scene,
        ground: &mut vp.probe,
        obstacles: &mut vp.obstacles,
        models: e.renderer.as_mut().map(|r| &*r.models()),
        far,
    };

    let c: &mut dyn CameraController = match vp.mode {
        CameraMode::TotalWar => &mut vp.total_war,
        CameraMode::TopDown => &mut vp.top_down,
        CameraMode::Walk => &mut vp.walk,
        CameraMode::Fly => &mut vp.fly,
        CameraMode::Orbit => &mut vp.orbit,
    };

    c.update(input, &opts, &mut world);
}

/// Renders the scene into the viewport's surface.
fn render(e: &mut Editor, w: u32, h: u32) {
    wce_prof!("viewport.render");
    let outline_style = e.selection_outline_style();
    let selection = e.selection_entities();
    let tint = e.tint_entities();
    let linked = e.linked_entities();
    let go = e.scene.environment.active.is_none().then(|| e.graphics_options());
    let Some(r) = e.renderer.as_mut() else { return };
    if let Some(go) = go {
        // Nothing lights the scene yet: the default environment with the player's output settings.
        e.scene.environment.active =
            Some(EnvironmentParams { output_gamma: go.gamma, output_brightness: go.brightness, ..Default::default() });
    }

    let vp = &mut e.viewport;
    r.settings.show_grid = vp.show_grid;
    r.settings.game_view = vp.game_view;
    r.settings.fog_amount = vp.fog;
    r.settings.selection = selection;
    (r.settings.tinted, r.settings.tint_colour) = tint;
    (r.settings.linked, r.settings.linked_colour) = linked;
    (r.settings.selection_colour, r.settings.selection_outline_px) = outline_style;
    e.clock.tick();
    if vp.held {
        return;
    }
    r.settings.deterministic = e.clock.fixed_step();
    if !vp.target.resize(&e.dev, w, h) {
        log::error("cannot create the viewport surface");
        return;
    }

    let params = ViewParams { camera: vp.controller_ref().camera(), time_s: e.clock.time() as f32 };
    r.render(&e.scene, &params, &mut vp.target);
    vp.frames_rendered += 1;
    if w != vp.trace_w || h != vp.trace_h {
        if vp.trace_n != 0 {
            vp.trace += &format!(" x{},", vp.trace_n);
        }

        if vp.trace.len() < 600 {
            vp.trace += &format!(" {w}x{h}");
        }

        (vp.trace_w, vp.trace_h, vp.trace_n) = (w, h, 0);
    }

    vp.trace_n += 1;
}

/// Why the selection shows no gizmo (`None`: it does), by the rules `draw` follows: for the status line's hint and `gizmo_why`.
pub fn gizmo_blocker(e: &mut Editor) -> Option<String> {
    if e.viewport.game_view {
        return Some("the game view (camera chip) hides the gizmo".to_owned());
    }

    if e.selection.is_empty() {
        return Some("nothing selected".to_owned());
    }

    if e.with_active_tool(|t, e| t.tool_gizmo(e, false)).flatten().is_some() {
        return None;
    }

    if e.viewport.gizmo == GizmoMode::Off {
        return Some("the Select mode (the arrow in the mode strip) has no gizmo: Move, Rotate or Scale (2 to 4)".to_owned());
    }

    if e.viewport_and_tool_claims() {
        return Some("the tool has the left mouse button (a brush, placing, drawing, a grab, box select or the flip): Esc".to_owned());
    }

    let primary = e.selection.items()[0];
    let Some(d) = e.docs.find(primary.doc) else { return Some("the selection's document is closed".to_owned()) };
    if d.item_transform(primary).is_none() {
        return Some(format!(
            "the first selected ({}) is not something the gizmo moves: a layer, a point, or hidden / not selectable here or in a layer above",
            d.describe(primary)
        ));
    }

    if e.viewport.gizmo == GizmoMode::Translate && d.item_locked(primary) {
        return Some("the Move gizmo is greyed out: its draggable flag is off (Inspector > flags); Rotate and Scale still work".to_owned());
    }

    None
}

/// What is under a pixel of the last rendered image.
pub fn pick(e: &mut Editor, x: i32, y: i32) -> EntityId {
    wce_prof!("viewport.pick");
    let Some(r) = e.renderer.as_mut() else { return 0 };
    if !e.viewport.target.valid() {
        return 0;
    }

    let params = ViewParams { camera: e.viewport.camera(), time_s: e.clock.time() as f32 };
    r.pick(&e.scene, &params, &e.viewport.target, x, y)
}

/// The surface under a pixel of the viewport image: the nearest mesh or terrain (overlays, locked layers and what `skip` says left out), its
/// world point and normal (`Renderer::pick_surface`). For placing things on other things.
pub fn surface_under(
    e: &mut Editor,
    x: i32,
    y: i32,
    skip: &dyn Fn(&wce_scene::render_scene::Entity) -> bool,
) -> Option<wce_render::renderer::SurfaceHit> {
    wce_prof!("viewport.surface_under");
    let r = e.renderer.as_mut()?;
    if !e.viewport.target.valid() {
        return None;
    }

    let params = ViewParams { camera: e.viewport.camera(), time_s: e.clock.time() as f32 };
    let scene = &e.scene;
    r.pick_surface(scene, &params, &e.viewport.target, x, y, &|id| scene.find(id).is_some_and(skip))
}

/// The topmost surfaces over a `size` metres square of the ground around `center`, seen straight down at `res` x `res` pixels
/// (`Renderer::surfaces_below`; overlays, locked layers and what `skip` says left out). For putting things on whatever is below a ground
/// point, wherever the camera is.
pub fn surfaces_below(
    e: &mut Editor,
    center: wce_foundation::math::Float3,
    size: f32,
    res: u32,
    skip: &dyn Fn(&wce_scene::render_scene::Entity) -> bool,
) -> Option<wce_render::renderer::SurfaceGrid> {
    wce_prof!("viewport.surfaces_below");
    let r = e.renderer.as_mut()?;
    let params = ViewParams { camera: e.viewport.camera(), time_s: e.clock.time() as f32 };
    let scene = &e.scene;
    r.surfaces_below(scene, &params, center, size, res, &|id| scene.find(id).is_some_and(skip))
}

/// Offscreen: `frames` fixed-step frames of the scene at w x h from `start` seconds of its clock, the last one written as PNG. No window
/// is involved.
pub fn capture(e: &mut Editor, w: u32, h: u32, frames: u32, start: f64, path: &Path) -> bool {
    let outline_style = e.selection_outline_style();
    let selection = e.selection_entities();
    let tint = e.tint_entities();
    let linked = e.linked_entities();
    let Some(r) = e.renderer.as_mut() else { return false };
    if w < 16 || h < 16 {
        return false;
    }

    if e.scene.environment.active.is_none() {
        e.scene.environment.active = Some(EnvironmentParams::default());
    }

    let mut out = RenderTarget::default();
    if !out.create(&e.dev, w, h) {
        return false;
    }

    let mut clock = Clock::fixed(1.0 / 60.0);
    r.settings.deterministic = true;

    // A capture is a function of the scene, not of the live frames before it.
    r.restart_temporal();
    r.settings.show_grid = e.viewport.show_grid;
    r.settings.game_view = e.viewport.game_view;
    r.settings.fog_amount = e.viewport.fog;
    r.settings.selection = selection;
    (r.settings.tinted, r.settings.tint_colour) = tint;
    (r.settings.linked, r.settings.linked_colour) = linked;
    (r.settings.selection_colour, r.settings.selection_outline_px) = outline_style;
    for _ in 0..frames {
        clock.tick();
        let params = ViewParams { camera: e.viewport.camera(), time_s: (start + clock.time()) as f32 };
        r.render(&e.scene, &params, &mut out);
    }

    out.save_png(&e.dev, &e.ctx, path)
}

/// One offscreen frame of the scene for a movie (the Cinematic tool's export): `w x h`, seen by `camera` at `time_s` of the scene's
/// clock, as the game shows it (no grid, selection or tint), its RGBA (top row first). `out` is kept by the caller between frames and
/// made again when the size changes. `restart` resets the renderer's temporal state (auto exposure, frame counter): the first frame of
/// a movie, so a movie is a function of its scene. The viewport's own settings come back afterwards.
pub fn render_offscreen(
    e: &mut Editor,
    out: &mut RenderTarget,
    w: u32,
    h: u32,
    camera: Camera,
    time_s: f32,
    restart: bool,
) -> Option<Vec<u8>> {
    let r = e.renderer.as_mut()?;
    if w < 16 || h < 16 {
        return None;
    }

    if e.scene.environment.active.is_none() {
        e.scene.environment.active = Some(EnvironmentParams::default());
    }

    if (out.width(), out.height()) != (w, h) && !out.create(&e.dev, w, h) {
        return None;
    }

    let kept = (
        r.settings.deterministic,
        r.settings.show_grid,
        r.settings.game_view,
        std::mem::take(&mut r.settings.selection),
        std::mem::take(&mut r.settings.tinted),
        std::mem::take(&mut r.settings.linked),
    );
    r.settings.deterministic = true;
    r.settings.show_grid = false;
    r.settings.game_view = true;
    if restart {
        r.restart_temporal();
    }

    // Nothing in flight: a model or a texture's full mips landing during the movie would show from a frame that changes from run
    // to run (a texture first asked for while streaming was on, before this run's fixed-step frames).
    let started = std::time::Instant::now();
    while (r.models().pending() > 0 || r.textures().upgrades_pending() > 0) && started.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    r.render(&e.scene, &ViewParams { camera, time_s }, out);
    let s = &mut r.settings;
    (s.deterministic, s.show_grid, s.game_view, s.selection, s.tinted, s.linked) = kept;
    out.read_rgba8(&e.dev, &e.ctx)
}

/// Frames the selected items (the bounds of their models and overlays).
/// A press on an item, dragged (`ItemDrag`): past a few points from the press it begins (the item selected unless it is already; Shift:
/// copies of the selection, as Shift + a drag of the gizmo), then each frame the selection moves by where the mouse is on the horizontal
/// plane through the item, from where it was under the press (the tool's snapping on the item's place); the drag is one undo entry.
fn drag_item(e: &mut Editor, origin: gui::Vec2, density: f32, mouse_x: f32, mouse_y: f32) {
    let Some(mut drag) = e.viewport.item_drag.take() else { return };
    let doc = drag.item.doc;
    if !gui::is_mouse_down(0) {
        // Its steps one undo entry; copies and their drag one (Duplicate).
        if drag.begun.is_some() {
            if let Some(d) = e.docs.find_mut(doc) {
                d.history_mut().break_merge();
            }

            if let Some((cd, from)) = e.viewport.gizmo_copied.take()
                && let Some(d) = e.docs.find_mut(cd)
            {
                let n = d.history().position().saturating_sub(from);
                d.history_mut().join_last(n, "Duplicate");
            }
        }

        return;
    }

    let now = (((mouse_x - origin.x) * density) as i32, ((mouse_y - origin.y) * density) as i32);
    let on_plane = |e: &Editor, at: (i32, i32), y: f32| -> Option<Float3> {
        let (o, dir) = e.viewport.ray(at.0, at.1)?;
        let t = (y - o.y) / dir.y;
        (dir.y.abs() > 1e-6 && t > 0.0 && t.is_finite()).then(|| o + dir * t)
    };

    if drag.begun.is_none() {
        if ((now.0 - drag.press.0) as f32).hypot((now.1 - drag.press.1) as f32) < 4.0 * density {
            e.viewport.item_drag = Some(drag);
            return;
        }

        // Begun: what is dragged is the selection, with the item in it.
        if !e.selection.contains(drag.item) {
            e.selection.set(drag.item);
        }

        if drag.shift {
            let items = e.selection.items().to_vec();
            let before = e.docs.find(doc).map(|d| d.history().position());
            let copies = e
                .with_active_tool(|t, e| t.duplicate_items(e, &items))
                .flatten()
                .unwrap_or_else(|| e.docs.find_mut(doc).map(|d| d.duplicate_items(&items)).unwrap_or_default());
            if !copies.is_empty() {
                e.viewport.gizmo_copied = before.map(|p| (doc, p));
                e.selection.clear();
                for c in copies {
                    e.selection.add(c);
                }
            }
        }

        // The item that leads (its place snapped): the pressed one, or its copy.
        let lead = e.selection.items().iter().copied().find(|&r| r == drag.item).or_else(|| e.selection.items().first().copied());
        let Some(lead) = lead else { return };
        let Some(m) = e.docs.find(lead.doc).and_then(|d| d.item_transform(lead)) else { return };
        let at = Float3::new(m.m[0][3], m.m[1][3], m.m[2][3]);
        let y = at.y + e.docs.find(lead.doc).map_or(0.0, |d| d.item_lift(lead));
        let Some(start) = on_plane(e, drag.press, y) else { return };
        drag.item = lead;
        drag.begun = Some((y, start, at));
        e.viewport.gesture += 1;
    }

    let Some((y, start, from)) = drag.begun else { return };
    e.viewport.item_drag = Some(drag);
    let Some(p) = on_plane(e, now, y) else { return };
    let Some(m) = e.docs.find(doc).and_then(|d| d.item_transform(drag.item)) else { return };
    let current = [m.m[0][3], m.m[1][3], m.m[2][3]];
    let target = [from.x + p.x - start.x, current[1], from.z + p.z - start.z];
    let snapped = e.with_active_tool(|t, e| t.snap_gizmo_move(e, drag.item, current, target)).unwrap_or(target);
    let delta = Float3::new(snapped[0] - current[0], 0.0, snapped[2] - current[2]);
    if delta.x.abs() < 1e-6 && delta.z.abs() < 1e-6 {
        return;
    }

    let gesture = e.viewport.gesture;
    let mut items = e.selection.items().to_vec();
    if let Some(d) = e.docs.find_mut(doc) {
        // As the move gizmo: the items the mouse must not move stay.
        items.retain(|&i| !d.item_locked(i));
        d.transform_items(&items, &wce_foundation::math::translation(delta), gesture);
    }
}

/// Where an item is drawn: its transform's place, lifted by `Document::item_lift`.
pub(crate) fn shown_place(e: &Editor, item: SourceRef) -> Option<Float3> {
    let d = e.docs.find(item.doc)?;
    let m = d.item_transform(item)?;
    Some(Float3::new(m.m[0][3], m.m[1][3] + d.item_lift(item), m.m[2][3]))
}

pub fn focus_selection(e: &mut Editor) {
    if e.selection.is_empty() {
        return;
    }

    let selected = e.selection_entities();

    // What draws nothing of its own to measure (an item shown only by its marker) is framed by where its document puts it.
    let bounds = entity_bounds(e, &selected).or_else(|| {
        let points = e.selection.items().iter().filter_map(|&r| shown_place(e, r)).collect::<Vec<_>>();
        let first = *points.first()?;
        Some(points.iter().fold((first, first), |(lo, hi), p| {
            (Float3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)), Float3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)))
        }))
    });
    let Some((lo, hi)) = bounds else { return };
    e.viewport.controller().focus((lo + hi) * 0.5, (length(hi - lo) * 0.5).max(2.0));
}

/// The world bounds (low and high corners) of some entities: their models' boxes and their overlays' points; `None` when none has any.
pub fn entity_bounds(e: &mut Editor, ids: &[EntityId]) -> Option<(Float3, Float3)> {
    let r = e.renderer.as_mut()?;
    let mut lo = Float3::new(1e30, 1e30, 1e30);
    let mut hi = Float3::new(-1e30, -1e30, -1e30);
    let mut grow = |p: Float3| {
        lo = Float3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Float3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    };

    for &id in ids {
        let Some(ent) = e.scene.find(id) else { continue };
        match &ent.payload {
            Payload::MeshInstance(mi) => {
                if let Some(m) = r.models().model(&mi.model) {
                    for k in 0..8 {
                        let corner = Float3::new(
                            if k & 1 != 0 { m.bmax.x } else { m.bmin.x },
                            if k & 2 != 0 { m.bmax.y } else { m.bmin.y },
                            if k & 4 != 0 { m.bmax.z } else { m.bmin.z },
                        );
                        grow(ent.world.transform_point(corner));
                    }
                }
            }

            Payload::Overlay(o) => {
                for v in o.lines.iter().chain(o.triangles.iter()) {
                    grow(ent.world.transform_point(v.p));
                }
            }

            // No box (an effect's emitter, a light): where it is (F / a double click framed nothing on one).
            _ => grow(Float3::new(ent.world.m[0][3], ent.world.m[1][3], ent.world.m[2][3])),
        }
    }

    (lo.x <= hi.x).then_some((lo, hi))
}

/// The camera's heading in degrees from north (clockwise seen from above: east is 90), `None` looking straight down or up.
pub fn heading(cam: &Camera, north: [f32; 2]) -> Option<f32> {
    let (fx, fz) = (cam.target.x - cam.eye.x, cam.target.z - cam.eye.z);
    let nl = (north[0] * north[0] + north[1] * north[1]).sqrt();
    if fx * fx + fz * fz < 1e-12 || nl < 1e-12 {
        return None;
    }

    // Left-handed, y up: east is north turned a quarter clockwise seen from above.
    let (nx, nz) = (north[0] / nl, north[1] / nl);
    let (ex, ez) = (nz, -nx);
    Some((fx * ex + fz * ez).atan2(fx * nx + fz * nz).to_degrees().rem_euclid(360.0))
}

/// A compass strip at the top of the viewport image: the directions around the camera's heading, which is marked in the middle.
fn draw_compass(origin: gui::Vec2, size: gui::Vec2, cam: &Camera, north: [f32; 2]) {
    const SPAN: f32 = 75.0;
    let Some(h) = heading(cam, north) else { return };
    let width = (size.x - 16.0).min(360.0);
    if width < 120.0 || size.y < 60.0 {
        return;
    }

    let dl = gui::window_draw_list();
    let (cx, top, bar) = (origin.x + size.x * 0.5, origin.y + 6.0, 24.0);
    let (x0, x1) = (cx - width * 0.5, cx + width * 0.5);
    let per_degree = width * 0.5 / SPAN;
    dl.push_clip_rect(gui::v2(x0, top), gui::v2(x1, top + bar + 18.0));
    dl.rect_filled(gui::v2(x0, top), gui::v2(x1, top + bar), gui::col32(0, 0, 0, 140), 4.0);
    let white = gui::col32(235, 235, 235, 255);
    let first = ((h - SPAN) / 5.0).floor() as i32 * 5;
    for d in (first..=(h + SPAN) as i32 + 5).step_by(5) {
        let x = cx + (d as f32 - h) * per_degree;
        let deg = d.rem_euclid(360);
        let (len, label) = match deg {
            0 => (10.0, "N"),
            45 => (8.0, "NE"),
            90 => (10.0, "E"),
            135 => (8.0, "SE"),
            180 => (10.0, "S"),
            225 => (8.0, "SW"),
            270 => (10.0, "W"),
            315 => (8.0, "NW"),
            _ if deg % 15 == 0 => (6.0, ""),
            _ => (3.0, ""),
        };

        dl.line(gui::v2(x, top + bar - len), gui::v2(x, top + bar), white, 1.0);
        if !label.is_empty() {
            let colour = if deg == 0 { gui::col32(255, 90, 70, 255) } else { white };
            dl.text(gui::v2(x - gui::calc_text_width(label) * 0.5, top + 1.0), colour, label);
        }
    }

    // The heading: a mark in the middle and its value under the strip.
    let mark = gui::col32(255, 210, 60, 255);
    dl.triangle_filled(gui::v2(cx - 5.0, top + bar + 6.0), gui::v2(cx + 5.0, top + bar + 6.0), gui::v2(cx, top + bar - 1.0), mark);
    let value = format!("{:.0}", h.round().rem_euclid(360.0));
    dl.text(gui::v2(cx + 8.0, top + bar + 1.0), mark, &value);
    dl.pop_clip_rect();
}

/// Why there is no renderer, for the viewport and the panels that work on the scene.
pub fn no_renderer(e: &Editor) -> String {
    if e.game().features.rendering {
        "The renderer is not available (the game packs are not mounted).".to_owned()
    } else {
        format!("The viewport does not draw {} yet: files are edited in the Inspector.", e.game().display_name)
    }
}

/// The "Viewport" window.
pub fn draw(e: &mut Editor, textures: &mut D3D11Renderer) {
    e.viewport.hovered = false;
    if e.viewport.wheel_owned {
        gui::own_mouse_wheel(None);
        e.viewport.wheel_owned = false;
    }

    gui::push_style_var_v(gui::VAR_WINDOW_PADDING, gui::v2(0.0, 0.0));
    let open = gui::begin("Viewport", Some(&mut e.panels.viewport), gui::WINDOW_NO_SCROLLBAR | gui::WINDOW_NO_SCROLL_WITH_MOUSE);
    gui::pop_style_var(1);
    if !open {
        gui::end();
        return;
    }

    // SAFETY: inside a Dear ImGui frame.
    unsafe { gz::ImGuizmo_BeginFrame() };
    let size = gui::content_region_avail();
    let (w, h) = (size.x as i32, size.y as i32);

    // The image is rendered at the window's pixel density (a scaled HiDPI output) and shown at its logical size; positions given to the
    // tools and to picking are pixels of the image.
    let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
    let (pw, ph) = ((size.x * density) as u32, (size.y * density) as u32);
    if e.renderer.is_none() {
        gui::push_text_wrap_pos(0.0);
        gui::text_disabled(&no_renderer(e));
        gui::pop_text_wrap_pos();
        gui::end();
        return;
    }

    if w < 16 || h < 16 {
        gui::end();
        return;
    }

    render(e, pw, ph);
    let Some(srv) = e.viewport.target.srv().cloned() else {
        gui::end();
        return;
    };

    let tex = match e.viewport.texture {
        Some(id) => {
            textures.replace(id, &srv);
            id
        }

        None => *e.viewport.texture.insert(textures.register(&srv)),
    };

    let origin = gui::cursor_screen_pos();
    e.viewport.image_origin = origin;
    gui::image(tex.id(), size);
    e.with_active_tool(|t, e| t.viewport_underlay(e, origin, size));
    if e.viewport.show_compass {
        draw_compass(origin, size, &e.viewport.camera(), e.viewport.north);
    }

    gui::set_cursor_screen_pos(origin);
    gui::invisible_button("##viewport", size, gui::BUTTON_LEFT | gui::BUTTON_RIGHT | gui::BUTTON_MIDDLE);
    let hovered = gui::is_item_hovered();
    e.viewport.hovered = hovered;

    // The wheel over the image is the camera's: no window behind it scrolls (Shift+wheel scrolled the host window sideways).
    if hovered {
        gui::own_mouse_wheel(Some(gui::get_id("viewport wheel")));
        e.viewport.wheel_owned = true;
    }
    let active = gui::is_item_active();
    let button_id = gui::item_id();
    let io = gui::io();
    let (mouse_x, mouse_y) = (io.MousePos.x, io.MousePos.y);

    // The coordinates: the ground under the cursor, then the readout.
    if e.viewport.show_coords {
        if hovered {
            let (px, py) = (((mouse_x - origin.x) * density) as i32, ((mouse_y - origin.y) * density) as i32);
            e.viewport.cursor_ground = e.viewport.ground_under(&e.scene, px, py);
        }

        crate::coords::draw(origin, size, &e.viewport.coords_lines(&e.scene));
    }

    // The camera's and the snapping's chips at the top right, then the tool's widgets over the image (the tile's chips, left of them).
    if size.x >= 120.0 {
        crate::chips::draw(e, origin, size);
    }

    e.with_active_tool(|t, e| t.viewport_overlay(e, origin, size));
    // In the game view too: it hides the gizmo, not the tool's modes (a brush still paints).
    if size.x >= 120.0 {
        crate::chips::draw_mode_strip(e, origin, size);
    }

    let (ctrl, shift, alt) = (io.KeyCtrl, io.KeyShift, io.KeyAlt);
    // ---- gizmo (not while the tool owns the left button: a grab or a brush must not hand the click to the gizmo under the cursor)
    let claims = e.viewport_and_tool_claims();
    let mut gizmo_target: Option<(SourceRef, Float4x4)> = None;
    let mut greyed = false;
    let dragged = e.viewport.gizmo_was_using;
    let tool_gizmo = if e.viewport.game_view { None } else { e.with_active_tool(|t, e| t.tool_gizmo(e, dragged)).flatten() };
    let tools = tool_gizmo.is_some();
    let turns = tools && e.with_active_tool(|t, _| t.tool_gizmo_turns()).unwrap_or(true);
    if let Some(frame) = tool_gizmo {
        gizmo_target = Some((SourceRef::default(), frame));
        e.viewport.gizmo_lift = 0.0;
    } else if e.viewport.gizmo != GizmoMode::Off && !e.viewport.game_view && !claims && !e.selection.is_empty() {
        // An item the mouse must not move (TEd's draggable flag off) keeps its gizmo for rotating and scaling; the Move gizmo is greyed out.
        let primary = e.selection.items()[0];
        if let Some(d) = e.docs.find(primary.doc) {
            gizmo_target = d.item_transform(primary).map(|world| (primary, world));
            greyed = e.viewport.gizmo == GizmoMode::Translate && d.item_locked(primary);
            if !dragged {
                e.viewport.gizmo_lift = d.item_lift(primary);
            }
        }
    }

    let mut using_gizmo = false;
    let mut over_gizmo_handle = false;
    let mut inside_gizmo = false;
    let vp_gizmo = e.viewport.gizmo;

    // The move gizmo's centre is the tool's (`Tool::can_centre_drag`): a drag there moves the selection over the surface under the cursor,
    // as the Tile tool's G does. Taken before ImGuizmo, whose centre would move it in the screen's plane.
    let mut centre_taken = false;
    if let Some((_, world)) = gizmo_target.filter(|_| !tools && !greyed && vp_gizmo == GizmoMode::Translate)
        && e.with_active_tool(|t, e| t.can_centre_drag(e)).unwrap_or(false)
        && let centre = Float3::new(world.m[0][3], world.m[1][3] + e.viewport.gizmo_lift, world.m[2][3])
        && let Some((x, y)) = e.viewport.camera().project(centre, w as f32 / h as f32)
    {
        const CENTRE_GRAB: f32 = 9.0;
        let at = gui::v2(origin.x + (x * 0.5 + 0.5) * size.x, origin.y + (0.5 - y * 0.5) * size.y);
        let mouse = gui::io().MousePos;
        let near = hovered && (mouse.x - at.x).hypot(mouse.y - at.y) <= CENTRE_GRAB;
        let dl = gui::window_draw_list();
        dl.circle_filled(at, 6.0, gui::col32(10, 10, 12, 200));
        dl.circle_filled(at, 4.5, if near { gui::col32(255, 230, 120, 255) } else { gui::col32(235, 235, 235, 230) });
        if near {
            gui::set_tooltip(
                "Drag: move the selection over the surface under the cursor (as G): on the ground, onto what is under it, wall pieces joining",
            );
            if gui::is_mouse_clicked(0) && e.with_active_tool(|t, e| t.begin_centre_drag(e)).unwrap_or(false) {
                e.viewport.tool_drag = true;
                centre_taken = true;
                gizmo_target = None;
            }
        }
    }

    if let Some((primary, world)) = gizmo_target {
        let vp = &e.viewport;
        let cam = vp.camera();

        // ImGuizmo works (and writes its numbers while dragging) in the game's units: the world it is given is the scene's scaled by
        // `game_units` (a battle tile's: 2, its scene being half the game's metres), drawn the same on screen; what it gives back is
        // scaled again to the scene's.
        let (to_game, to_scene) = (uniform_scale(e.scene.game_units), uniform_scale(1.0 / e.scene.game_units.max(1e-6)));
        let v = to_gizmo(&(cam.view() * to_scene));
        let p = to_gizmo(&cam.projection(w as f32 / h as f32));
        let op = match vp.gizmo {
            _ if turns => gz::TRANSLATE_X | gz::TRANSLATE_Z | gz::ROTATE_Y,
            _ if tools => gz::TRANSLATE_X | gz::TRANSLATE_Z,
            GizmoMode::Translate => gz::TRANSLATE,
            GizmoMode::Rotate => gz::ROTATE,
            _ => gz::SCALE,
        };

        // Local coordinates: the gizmo works on a stand-in with the parent's axes at the item (the delta it makes is the same world move);
        // the scale is the item's own.
        let parent = (!tools && vp.local_coordinates && vp.gizmo != GizmoMode::Scale)
            .then(|| e.docs.find(primary.doc).and_then(|d| d.item_parent_transform(primary)))
            .flatten();
        let frame = parent.map_or(world, |pm| axes_at(&pm, &world));
        // Shown where the item is drawn; what it is moved by counts from its own place.
        let raised = |m: &Float4x4, by: f32| {
            let mut m = *m;
            m.m[1][3] += by;
            m
        };
        let lift = vp.gizmo_lift;
        let shown_frame = raised(&frame, lift);
        let mut m = to_gizmo(&(to_game * shown_frame * to_scene));
        let mode = if tools || parent.is_some() || vp.gizmo == GizmoMode::Scale && vp.local_coordinates { gz::LOCAL } else { gz::WORLD };
        let gizmo_clip = (2.0 * vp.gizmo_points / size.y.max(1.0)).clamp(0.02, 1.5);

        // The gizmo as ImGuizmo draws it: it measures its size with the camera's right vector from the inverse of the view it is given,
        // which is `game_units` long in its world (the view takes the game's units), so it is drawn that many times smaller than
        // `gizmo_clip`. Its handles are found (`gizmo_reach`) at that size: measured at `gizmo_clip`, a click inside the gizmo was shown a
        // point beyond its handles, ImGuizmo took nothing, and the press went to what was under the gizmo (the item's drag, the camera).
        // A campaign map's units are hundredths of a scene unit: the gizmo would be hundreds of times too long there, its axes off the view,
        // so it is asked for as a battle map's (2 units a scene unit) is drawn.
        let units = e.scene.game_units.max(1e-6);
        let asked_clip = if e.scene.campaign { gizmo_clip * units / 2.0 } else { gizmo_clip };
        let drawn_clip = asked_clip / units;
        let mut snap_values = [vp.snap_move; 3];
        if vp.gizmo == GizmoMode::Rotate {
            snap_values[0] = vp.snap_angle;
        }

        if vp.gizmo == GizmoMode::Scale {
            snap_values[0] = vp.snap_scale;
        }

        // The C++ editor's ImGuizmo has SetAllowedItem: the gizmo may start a drag while the viewport's button is the hovered item (ImGuizmo
        // refuses otherwise). Upstream ImGuizmo does not, so the button stops being "an item" while Manipulate runs.
        let ids = gui::context_ids();
        let clear = |id: gui::ImGuiID| if id == button_id { 0 } else { id };
        gui::set_context_ids((clear(ids.0), clear(ids.1), clear(ids.2)));

        // The whole gizmo takes the mouse: inside it but off its handles, it is shown the closest one.
        let (right, _, forward) = cam.axes();
        let aspect = w as f32 / h as f32;
        let project =
            |p: Float3| cam.project(p, aspect).map(|(x, y)| [origin.x + (x * 0.5 + 0.5) * size.x, origin.y + (0.5 - y * 0.5) * size.y]);
        let centre = Float3::new(shown_frame.m[0][3], shown_frame.m[1][3], shown_frame.m[2][3]);
        let axis = |c: usize| normalize(Float3::new(frame.m[0][c], frame.m[1][c], frame.m[2][c]));
        let local_axes = tools || parent.is_some() || vp.gizmo == GizmoMode::Scale;
        let axes = if local_axes {
            [axis(0), axis(1), axis(2)]
        } else {
            [Float3::new(1.0, 0.0, 0.0), Float3::new(0.0, 1.0, 0.0), Float3::new(0.0, 0.0, 1.0)]
        };
        let shape = crate::gizmo_reach::Gizmo {
            project: &project,
            view: [size.x, size.y],
            centre,
            axes,
            right,
            forward,
            orthographic: cam.is_ortho(),
            size: drawn_clip,
        };

        let held_offset = vp.gizmo_offset;
        let mut next_offset = None;

        // SAFETY: inside a Dear ImGui frame, in the viewport window; the arrays outlive the calls.
        unsafe {
            gz::ImGuizmo_SetOrthographic(cam.is_ortho());

            // A fixed length on screen: ImGuizmo's size is a part of the clip space (2 = the viewport's height).
            gz::ImGuizmo_SetGizmoSizeClipSpace(asked_clip);
            gz::ImGuizmo_SetDrawlist(dear_imgui_sys::igGetWindowDrawList() as *mut _);
            gz::ImGuizmo_SetRect(origin.x, origin.y, size.x, size.y);
            let handles = match vp.gizmo {
                _ if turns => crate::gizmo_reach::Handles::Ground,
                _ if tools => crate::gizmo_reach::Handles::GroundMove,
                GizmoMode::Translate => crate::gizmo_reach::Handles::Move,
                GizmoMode::Rotate => crate::gizmo_reach::Handles::Rings,
                _ => crate::gizmo_reach::Handles::Scale,
            };

            let dragging = gz::ImGuizmo_IsUsing();
            let shown = match held_offset.filter(|_| dragging) {
                // A drag that began off the handles goes on from where it was shown, by the mouse's movement.
                Some([x, y]) => Some([mouse_x + x, mouse_y + y]),
                None if hovered && !dragging && !greyed => crate::gizmo_reach::snap(handles, [mouse_x, mouse_y], &shape),
                None => None,
            };
            inside_gizmo = shown.is_some();

            // Greyed out: drawn half transparent, its handles taking no mouse (a click there selects, as off the gizmo).
            gz::ImGuizmo_Enable(!greyed);
            gui::with_mouse_at(shown.map(|[x, y]| gui::v2(x, y)), || {
                gz::ImGuizmo_Manipulate(
                    v.as_ptr(),
                    p.as_ptr(),
                    op,
                    mode,
                    m.as_mut_ptr(),
                    std::ptr::null_mut(),
                    if vp.snap && !tools { snap_values.as_ptr() } else { std::ptr::null() },
                    std::ptr::null(),
                    std::ptr::null(),
                );
                using_gizmo = gz::ImGuizmo_IsUsing();
                over_gizmo_handle = gz::ImGuizmo_IsOver_Nil();
            });
            gz::ImGuizmo_Enable(true);

            if using_gizmo {
                next_offset = shown.map(|[x, y]| [x - mouse_x, y - mouse_y]);
            }
        }

        e.viewport.gizmo_offset = next_offset;

        // ImGuizmo does not change these ids itself: back to what Dear ImGui had.
        gui::set_context_ids(ids);
        e.viewport.gizmo_clip = drawn_clip;
        if using_gizmo {
            if !e.viewport.gizmo_was_using {
                e.viewport.gesture += 1;

                // Shift held as the drag begins: it drags copies of the selection, made in place (the originals stay), as in 3ds Max.
                if shift && !tools {
                    let items = e.selection.items().to_vec();
                    let before = e.docs.find(primary.doc).map(|d| d.history().position());
                    let copies = e
                        .with_active_tool(|t, e| t.duplicate_items(e, &items))
                        .flatten()
                        .unwrap_or_else(|| e.docs.find_mut(primary.doc).map(|d| d.duplicate_items(&items)).unwrap_or_default());
                    if !copies.is_empty() {
                        e.viewport.gizmo_copied = before.map(|p| (primary.doc, p));
                        e.selection.clear();
                        for c in copies {
                            e.selection.add(c);
                        }
                    }
                }
            }

            // The tool's snapping (the Tile tool's grid and points) on a translate; the gizmo's own Snap is the step it already took.
            let mut moved = raised(&(to_scene * from_gizmo(&m) * to_game), -lift);
            if tools {
                e.with_active_tool(|t, e| t.tool_gizmo_moved(e, &moved));
            } else if vp_gizmo == GizmoMode::Translate {
                let (from, to) = ([frame.m[0][3], frame.m[1][3], frame.m[2][3]], [moved.m[0][3], moved.m[1][3], moved.m[2][3]]);
                let snapped = e.with_active_tool(|t, e| t.snap_gizmo_move(e, primary, from, to)).unwrap_or(to);
                moved.m[0][3] = snapped[0];
                moved.m[1][3] = snapped[1];
                moved.m[2][3] = snapped[2];
            }

            if !tools && vp_gizmo == GizmoMode::Rotate {
                moved = e.with_active_tool(|t, e| t.snap_gizmo_rotate(e, primary, &frame, moved)).unwrap_or(moved);
            }

            let delta = moved * inverse(&frame);
            let mut items = e.selection.items().to_vec();
            let gesture = e.viewport.gesture;
            if let Some(d) = e.docs.find_mut(primary.doc).filter(|_| !tools) {
                // A move leaves the items the mouse must not move; a turn or a scale takes them.
                if vp_gizmo == GizmoMode::Translate {
                    items.retain(|&i| !d.item_locked(i));
                }
                if vp_gizmo == GizmoMode::Scale {
                    // ImGuizmo keeps the matrix the drag began with: its axes' lengths are the scale since then.
                    let m = &moved.m;
                    let axis = |c: usize| (m[0][c] * m[0][c] + m[1][c] * m[1][c] + m[2][c] * m[2][c]).sqrt();
                    d.scale_items(&items, [axis(0), axis(1), axis(2)], &delta, gesture);
                } else {
                    d.transform_items(&items, &delta, gesture);
                }
            }
        }
    }

    if !using_gizmo && e.viewport.gizmo_was_using {
        let doc = e.selection.items().first().map_or(0, |s| s.doc);
        if let Some(d) = e.docs.find_mut(doc) {
            d.history_mut().break_merge();
        }

        // A Shift + drag: its copy and its drag are one undo entry, as Duplicate's.
        if let Some((doc, from)) = e.viewport.gizmo_copied.take()
            && let Some(d) = e.docs.find_mut(doc)
        {
            let n = d.history().position().saturating_sub(from);
            d.history_mut().join_last(n, "Duplicate");
        }
    }

    e.viewport.gizmo_was_using = using_gizmo;
    // Inside the gizmo's reach the press is the gizmo's, whatever ImGuizmo's own pixel test said: it never falls through to the item under
    // the gizmo (its drag, its selection) or the camera.
    let over_gizmo = using_gizmo || (gizmo_target.is_some() && (over_gizmo_handle || inside_gizmo));

    // ---- the active tool's mouse events (hover every frame, the left button's press / drag / release)
    let event = |kind| ViewportEvent {
        kind,
        x: ((mouse_x - origin.x) * density) as i32,
        y: ((mouse_y - origin.y) * density) as i32,
        ctrl,
        shift,
        alt,
        ..Default::default()
    };
    let has_tool = e.has_active_tool();
    if has_tool && hovered && !over_gizmo {
        e.tool_viewport_input(&event(ViewportEventKind::Hover));
        if gui::is_mouse_clicked(0) && !centre_taken {
            let taken = e.tool_viewport_input(&event(ViewportEventKind::Press));
            if taken || claims {
                e.viewport.tool_drag = true;
            }
        }
    }

    if has_tool && e.viewport.tool_drag {
        if gui::is_mouse_down(0) {
            e.tool_viewport_input(&event(ViewportEventKind::Drag));
        } else {
            e.tool_viewport_input(&event(ViewportEventKind::Release));
            e.viewport.tool_drag = false;
            e.viewport.pressed = false;
        }
    }

    // ---- the selection box of a left drag (the tool's): past a few points from the press, until the release
    if let Some(from) = e.viewport.box_from {
        let now = (((mouse_x - origin.x) * density) as i32, ((mouse_y - origin.y) * density) as i32);
        let down = gui::is_mouse_down(0);
        if !e.viewport.box_active && ((now.0 - from.0) as f32).hypot((now.1 - from.1) as f32) >= 4.0 * density {
            e.viewport.box_active = true;
        }

        if e.viewport.box_active {
            e.with_active_tool(|t, e| t.box_drag(e, from, now, !down));
        }

        if !down {
            e.viewport.box_from = None;
            e.viewport.box_active = false;
        }
    }

    // ---- camera
    let io = gui::io();
    let mut input = CameraInput { dt: io.DeltaTime, aspect: size.x / size.y.max(1.0), view_h: size.y, ..Default::default() };
    let tool_drag = e.viewport.tool_drag;
    // A left drag that starts off the gizmo and the tool turns the camera, gizmo shown or not, unless the tool draws a selection box with it;
    // one that starts on a handle is the gizmo's.
    if hovered && gui::is_mouse_clicked(0) {
        // On an item the mouse may move (not with Ctrl or Alt, which select and turn): a drag moves it (`ItemDrag`), not the camera.
        let px = (((mouse_x - origin.x) * density) as i32, ((mouse_y - origin.y) * density) as i32);
        e.viewport.item_drag = (!over_gizmo && !tool_drag && !claims && !ctrl && !alt && !e.viewport.game_view)
            .then(|| {
                let hit = pick(e, px.0, px.1);
                let source = e.scene.find(hit)?.source;
                e.docs.find(source.doc)?.drag_item(source)
            })
            .flatten()
            .map(|item| ItemDrag { item, press: px, shift, begun: None });
        let free = !over_gizmo && !tool_drag && !claims && e.viewport.item_drag.is_none();
        let boxes = free && has_tool && e.with_active_tool(|t, e| t.left_drag_selects(e)).unwrap_or(false);
        e.viewport.orbit_drag = free && !boxes;
        e.viewport.box_from = boxes.then_some((((mouse_x - origin.x) * density) as i32, ((mouse_y - origin.y) * density) as i32));
        e.viewport.box_active = false;
    }

    if !gui::is_mouse_down(0) {
        e.viewport.orbit_drag = false;
    }

    drag_item(e, origin, density, mouse_x, mouse_y);

    if hovered || active {
        input.dx = io.MouseDelta.x;
        input.dy = io.MouseDelta.y;
        input.wheel = if hovered { io.MouseWheel } else { 0.0 };
        let left = e.viewport.orbit_drag;
        if !over_gizmo || left {
            input.rotate = (left || gui::is_mouse_down(1)) && active;
            input.pan = gui::is_mouse_down(2) && active;
        }

        if hovered {
            input.cursor = Some([2.0 * (mouse_x - origin.x) / size.x.max(1.0) - 1.0, 1.0 - 2.0 * (mouse_y - origin.y) / size.y.max(1.0)]);
        }

        // WASD moves, Q / E turn (the fly camera: down / up), Shift faster: keys held over the viewport (`shortcuts`, the camera's).
        if !io.WantTextInput {
            use crate::shortcuts::down;
            input.forward = down("camera_forward");
            input.back = down("camera_back");
            input.left = down("camera_left");
            input.right = down("camera_right");
            input.turn_left = down("camera_turn_left");
            input.turn_right = down("camera_turn_right");
            input.fast = down("camera_fast");

            // Moving is not a click.
            if input.forward || input.back || input.left || input.right || input.turn_left || input.turn_right {
                e.viewport.right_press = None;
            }
        }
    }

    // Edge scrolling: the mouse within a few points of the image's edge, no button held.
    if e.viewport.edge_scroll && hovered && !active {
        const EDGE: f32 = 12.0;
        let (rx, ry) = (mouse_x - origin.x, mouse_y - origin.y);
        input.edge[0] = if rx < EDGE {
            -1.0
        } else if rx > size.x - EDGE {
            1.0
        } else {
            0.0
        };
        input.edge[1] = if ry < EDGE {
            1.0
        } else if ry > size.y - EDGE {
            -1.0
        } else {
            0.0
        };
    }

    update_camera(e, &input);

    // ---- a right click (a short press and release without moving the mouse or the camera; a right drag turns the camera): the tool's context
    // menu
    if hovered && gui::is_mouse_clicked(1) {
        e.viewport.right_press = Some((mouse_x, mouse_y));
    }

    if gui::is_mouse_released(1)
        && let Some((px, py)) = e.viewport.right_press.take()
        && has_tool
        && hovered
        && (mouse_x - px).hypot(mouse_y - py) < 4.0
        && io.MouseDownDurationPrev[1] < 0.5
    {
        let mut ev = event(ViewportEventKind::ContextMenu);
        ev.hit = pick(e, ev.x, ev.y);
        if let Some(ent) = e.scene.find(ev.hit) {
            ev.hit_source = ent.source;
        }

        e.tool_viewport_input(&ev);
    }

    // ---- click: a press and release without moving selects what is under the cursor
    if hovered && gui::is_mouse_clicked(0) && !over_gizmo && !tool_drag && !claims {
        e.viewport.press = (mouse_x, mouse_y);
        e.viewport.pressed = true;
    }

    if e.viewport.pressed && gui::is_mouse_released(0) {
        e.viewport.pressed = false;
        let moved = (mouse_x - e.viewport.press.0).hypot(mouse_y - e.viewport.press.1);
        if hovered && moved < 4.0 && !over_gizmo {
            let mut ev = event(ViewportEventKind::Click);
            ev.hit = pick(e, ev.x, ev.y);
            if let Some(ent) = e.scene.find(ev.hit) {
                ev.hit_source = ent.source;
            }

            if !(has_tool && e.tool_viewport_input(&ev)) {
                if ev.hit_source.doc == 0 {
                    if !ev.ctrl {
                        e.selection.clear();
                    }
                } else if ev.ctrl {
                    e.selection.toggle(ev.hit_source);
                } else if ev.shift {
                    e.selection.add(ev.hit_source);
                } else {
                    e.selection.set(ev.hit_source);
                }
            }
        }
    }

    gui::end();
}
