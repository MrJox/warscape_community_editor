//! The unit card and portrait maker (docs/tools/unit.md, "Unit cards and portraits"): the previewed man alone, cut out of his surroundings,
//! as the picture the game shows for his unit (`ui/units/icons/<card>.png`) or for a character (`ui/portraits/portholes` and `units`, with
//! the masks of the faction's colours). A renderer of its own draws him four times as large as the picture, with a camera and a sun that are
//! the picture's; box-filtered down, how much of a pixel he covers is its alpha.

use std::f32::consts::PI;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_editor::chips::chip;
use wce_editor::editor::Editor;
use wce_editor::pickers::search_combo;
use wce_editor::{gui, icons, styled, theme};
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_formats::png_file::PngFile;
use wce_formats::portrait_settings::{PortraitCamera, read_portraits};
use wce_foundation::log;
use wce_foundation::math::{Float3, Float4x4, dot, scaling};
use wce_render::render_target::RenderTarget;
use wce_render::renderer::{Renderer, View, ViewParams};
use wce_render::unit_animation::UnitInstance;
use wce_scene::camera::Camera;
use wce_scene::render_scene::{EntityId, LayerId, MODEL_SKINNED_SUFFIX, Payload, RenderScene, SkinnedInstance, SourceRef};
use wce_vfs::{Vfs, normalize};

use super::figures::Span;
use super::{LooksEdit, UNIT_TOOL_ID, UnitSettings, UnitTool, fail, file_name, hash_of, ok, with_unit};

const TITLE: &str = "Card and portraits";

/// Where the game has its cards, and what a row of `unit_variants` without one says.
const FOLDER: &str = "ui/units/icons/";
const NO_CARD: &str = "placeholder";

/// The pictures it makes, with the sizes Attila has them in: 1,441 of its 1,458 cards (docs/re/variant_editor.md), all its portholes and all
/// but some 110 of its units' portraits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    #[default]
    Card,
    Porthole,
    Portrait,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Card, Self::Porthole, Self::Portrait];
    const NAMES: [&str; 3] = ["Unit card", "Porthole", "Unit portrait"];

    fn size(self) -> (u32, u32) {
        if self == Self::Porthole { (180, 240) } else { (64, 152) }
    }

    /// Its name in the settings and in `unit_card`.
    fn key(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Porthole => "porthole",
            Self::Portrait => "portrait",
        }
    }

    /// Where the game has them.
    fn folder(self) -> &'static str {
        match self {
            Self::Card => FOLDER,
            Self::Porthole => "ui/portraits/portholes/",
            Self::Portrait => "ui/portraits/units/",
        }
    }

    /// The camera of nearly all of the game's (docs/formats/portrait_settings.md).
    fn camera(self) -> PortraitCamera {
        let distance = if self == Self::Porthole { 0.9 } else { 1.15 };
        PortraitCamera { distance, fov: PI / 6.0, ..PortraitCamera::default() }
    }
}

/// The colours of an instance that leave a texture as it is.
const WHITE: [[f32; 3]; 4] = [[1.0; 3], [1.0; 3], [1.0; 3], [0.0; 3]];

/// The picture is drawn this many times as large, both ways.
const FINER: u32 = 4;

/// Renders of a picture until the exposure and the shadows' range, read back from the frames before, are its own.
const SETTLE: u32 = 5;

/// While the models load, a render every this many frames asks for them.
const LOAD_EVERY: u32 = 6;

/// The picture's height in the window, points, and the width of what is beside it.
const SHOWN: f32 = 600.0;
const SIDE: f32 = 330.0;

/// A square of the ground that shows through a card, points.
const SQUARE: f32 = 12.0;

/// Degrees a point of mouse motion turns, and what a step of the wheel leaves of the distance.
const TURN: f32 = 0.4;
const STEP: f32 = 0.92;

const FOVS: (f32, f32) = (5.0, 120.0);
const DISTANCES: (f32, f32) = (0.3, 60.0);
const TILT: f32 = 85.0;

/// The keys of the pictures shown.
const LARGE: &str = "unit card|large";
const SMALL: &str = "unit card|small";

/// How a card is framed and lit. Kept from one card to the next, so that those of an army are alike.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CardView {
    /// Where the camera is seen from him: degrees round him (0: before him) and above his level, and metres.
    turn: f32,
    tilt: f32,
    distance: f32,

    /// What it looks at, metres from where he stands.
    at: [f32; 3],

    /// Vertical, degrees.
    fov: f32,

    /// The sun's azimuth and elevation, degrees.
    sun: (f32, f32),

    /// With his weapons and his shield.
    armed: bool,
}

impl Default for CardView {
    fn default() -> Self {
        Self { turn: -20.0, tilt: 5.0, distance: 3.0, at: [0.0, 1.2, 0.0], fov: 35.0, sun: by_camera(-20.0), armed: true }
    }
}

/// The sun behind a camera, a little to its side.
fn by_camera(turn: f32) -> (f32, f32) {
    ((turn + 25.0).rem_euclid(360.0), 40.0)
}

impl CardView {
    /// From him to the camera, and the camera's right: directions.
    fn axes(&self) -> (Float3, Float3) {
        let ((sin, cos), (up, along)) = (self.turn.to_radians().sin_cos(), self.tilt.to_radians().sin_cos());
        (Float3::new(sin * along, up, cos * along), Float3::new(-cos, 0.0, sin))
    }

    fn camera(&self, units: f32) -> Camera {
        let (from, _) = self.axes();
        let target = self.target();
        let near = (self.distance * 0.1).clamp(0.02, 1.0);
        Camera {
            eye: (target + from * self.distance) * (1.0 / units),
            target: target * (1.0 / units),
            fov_y: self.fov.to_radians(),
            znear: near / units,
            zfar: (self.distance + 50.0) / units,
            ..Camera::default()
        }
    }

    fn target(&self) -> Float3 {
        Float3::new(self.at[0], self.at[1], self.at[2])
    }

    fn look_at(&mut self, p: Float3) {
        self.at = [p.x, p.y, p.z];
    }

    fn half(&self) -> f32 {
        (self.fov.to_radians() * 0.5).tan()
    }

    /// How much of what it looks at is in the picture from top to bottom, metres.
    fn tall(&self) -> f32 {
        2.0 * self.distance * self.half()
    }

    fn turned(&mut self, dx: f32, dy: f32) {
        self.turn = (self.turn + dx * TURN + 180.0).rem_euclid(360.0) - 180.0;
        self.tilt = (self.tilt + dy * TURN).clamp(-TILT, TILT);
    }

    /// He goes with the mouse; `metres` a point.
    fn moved(&mut self, dx: f32, dy: f32, metres: f32) {
        let (right, up, _) = self.camera(1.0).axes();
        self.look_at(self.target() + right * (-dx * metres) + up * (dy * metres));
    }

    fn nearer(&mut self, steps: f32) {
        self.distance = (self.distance * STEP.powf(steps)).clamp(DISTANCES.0, DISTANCES.1);
    }

    /// Another field of view, with him as large in the picture.
    fn zoomed(&mut self, fov: f32) {
        let tall = self.tall();
        self.fov = fov.clamp(FOVS.0, FOVS.1);
        self.distance = (tall / (2.0 * self.half())).clamp(DISTANCES.0, DISTANCES.1);
    }

    /// As the game's cards are: the man (`lo` to `hi`, metres) from above his knees to his head, whatever he holds higher.
    fn frame_man(&mut self, (lo, hi): (Float3, Float3), head: Option<Float3>) {
        // What stands above him (a spear, a standard) isn't his height: his head is, with room for a helmet.
        let top = head.map_or(lo.y + (hi.y - lo.y).min(2.25) * 1.02, |h| h.y + 0.32);
        let bottom = lo.y + (top - lo.y) * 0.24;
        let (x, z) = head.map_or((0.0, 0.0), |h| (h.x, h.z));
        self.look_at(Float3::new(x, (bottom + top) * 0.5, z));
        self.distance = ((top - bottom) / (2.0 * self.half())).clamp(DISTANCES.0, DISTANCES.1);
    }

    /// All of it in the picture, `aspect` wide for its height.
    fn frame_all(&mut self, (lo, hi): (Float3, Float3), aspect: f32) {
        let (from, right) = self.axes();
        let target = (lo + hi) * 0.5;
        self.look_at(target);
        let (_, up, _) = self.camera(1.0).axes();
        let away = (0..8).map(|k| {
            let c = Float3::new(
                if k & 1 != 0 { hi.x } else { lo.x },
                if k & 2 != 0 { hi.y } else { lo.y },
                if k & 4 != 0 { hi.z } else { lo.z },
            ) - target;
            dot(c, from) + (dot(c, up).abs() / self.half()).max(dot(c, right).abs() / (self.half() * aspect))
        });
        self.distance = (away.fold(0.0, f32::max) * 1.02).clamp(DISTANCES.0, DISTANCES.1);
    }

    /// As the game takes its portraits.
    fn frame_head(&mut self, head: Float3, camera: PortraitCamera) {
        // Its angles only undo how the head is turned in the pose it was taken in: the pictures are all from straight ahead
        // (docs/formats/portrait_settings.md), and he looks ahead here.
        (self.turn, self.tilt, self.sun) = (0.0, 0.0, by_camera(0.0));
        self.fov = camera.fov.to_degrees().clamp(FOVS.0, FOVS.1);
        self.distance = camera.distance.clamp(DISTANCES.0, DISTANCES.1);
        self.look_at(head);
    }
}

/// How it is to be framed, once he is there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Frame {
    /// As the game's pictures of its kind.
    Game,

    /// Everything in the picture.
    All,

    /// A portrait's camera as it is, before this man's head.
    Head,
}

/// A portrait the game has of the open definition.
#[derive(Clone, Debug, PartialEq)]
struct Known {
    path: String,

    /// Its own masks; none: those of other pictures, or empty ones (a mod's), which a picture of its own colours goes with.
    masks: Option<[String; 3]>,
    camera: PortraitCamera,
}

/// The masks of a picture, named after it.
fn masks_of(picture: &str) -> [String; 3] {
    let stem = picture.strip_suffix(".png").unwrap_or(picture);
    [1, 2, 3].map(|k| format!("{stem}_mask{k}.png"))
}

/// The pictures a `portrait_settings.bin` names for a variant.
fn known(settings: &[u8], variant: &str) -> Result<Vec<Known>, String> {
    let mut out: Vec<Known> = vec![];
    for p in read_portraits(settings)?.into_iter().filter(|p| p.variant.eq_ignore_ascii_case(variant)) {
        let path = normalize(&p.picture);
        if out.iter().all(|k| k.path != path) {
            let own = masks_of(&path);
            let masks = (p.masks.map(|m| normalize(&m)) == own).then_some(own);
            out.push(Known { path, masks, camera: p.camera });
        }
    }

    Ok(out)
}

/// What to do with the picture once it is as it will stay.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Put,
    Export,
    Write(std::path::PathBuf),
}

pub(super) struct CardMaker {
    kind: Kind,
    view: CardView,

    /// Where its window goes, when it was partly outside.
    window_at: Option<gui::Vec2>,
    frame: Option<Frame>,

    /// Whose head was where when last drawn: the unit, the definition of none, the seed.
    head: Option<(String, String, u64, Float3)>,

    /// The portraits the game has of the open definition, and the one that is made; whose they are.
    known: Vec<Known>,
    picked: usize,
    known_for: Option<(Kind, String)>,
    renderer: Option<Renderer>,
    target: RenderTarget,
    scene: RenderScene,
    layer: LayerId,
    entities: Vec<EntityId>,
    placed: Vec<(Float4x4, SkinnedInstance)>,
    models: Vec<String>,

    /// What the picture shows, the renders it still needs, and the frames its models have been waited for.
    shown: Option<u64>,
    left: u32,
    waited: u32,
    size: (u32, u32),
    size_of: Option<(String, Option<String>)>,

    /// The card (RGBA) when nothing about it changes any more.
    card: Option<Vec<u8>>,
    asked: Option<Ask>,
    error: String,
}

impl CardMaker {
    fn new(kind: Kind, view: Option<CardView>) -> Self {
        let frame = match view {
            None => Some(Frame::Game),
            Some(_) if kind != Kind::Card => Some(Frame::Head),
            Some(_) => None,
        };
        // A portrait shows nobody's weapons, nor the game's.
        let view = view.unwrap_or(CardView { armed: kind == Kind::Card, ..CardView::default() });
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(0, "unit card");
        Self {
            kind,
            view,
            window_at: None,
            frame,
            head: None,
            known: vec![],
            picked: 0,
            known_for: None,
            renderer: None,
            target: RenderTarget::default(),
            scene,
            layer,
            entities: vec![],
            placed: vec![],
            models: vec![],
            shown: None,
            left: SETTLE,
            waited: 0,
            size: kind.size(),
            size_of: None,
            card: None,
            asked: None,
            error: String::new(),
        }
    }

    fn renderer(&mut self, e: &mut Editor) -> bool {
        if self.renderer.is_some() {
            return true;
        }

        self.shown = None;
        let Some(vfs) = e.vfs().cloned() else { return false };
        match Renderer::new(e.device(), e.context(), vfs) {
            Ok(mut r) => {
                let s = &mut r.settings;
                s.apply_graphics_options(&e.graphics_options());
                (s.deterministic, s.settled_exposure, s.game_view, s.cut_out) = (true, true, true, true);
                (s.fog, s.lens_flare, s.vignette, s.depth_of_field, s.distortion) = (false, false, false, false, false);
                (s.grain, s.god_rays, s.cloud_shadows, s.aa, s.render_scale) = (false, false, false, 0, 1.0);
                s.lods.all = Some(0);
                self.renderer = Some(r);
                true
            }

            Err(error) => {
                self.error = format!("no renderer: {}", error.0);
                false
            }
        }
    }

    /// Him as he stands now.
    fn place(&mut self, instances: Vec<UnitInstance>, units: f32) {
        self.models =
            instances.iter().flat_map(|i| i.instance.parts.iter()).map(|p| format!("{}{MODEL_SKINNED_SUFFIX}", p.model)).collect();
        self.models.sort();
        self.models.dedup();
        if self.entities.len() != instances.len() {
            self.scene.remove_layer(self.layer);
            self.layer = self.scene.add_layer(0, "unit card");
            self.entities = instances
                .iter()
                .map(|_| self.scene.add(self.layer, Float4x4::IDENTITY, Payload::CameraRig(Default::default()), SourceRef::default()))
                .collect();
        }

        self.placed = instances.into_iter().map(|i| (scaling(i.scale / units) * i.local, i.instance)).collect();
        self.colour(None);
    }

    /// Him in other colours; `None`: in his own.
    fn colour(&mut self, colours: Option<[[f32; 3]; 4]>) {
        for (&id, (world, instance)) in self.entities.iter().zip(&self.placed) {
            let faction_colours = colours.unwrap_or(instance.faction_colours);
            self.scene.update_pose(id, *world, SkinnedInstance { faction_colours, ..instance.clone() });
        }
    }

    /// One picture more, `renders` times over, at its large size.
    fn shot(&mut self, e: &Editor, view: View, colours: [[f32; 3]; 4], renders: u32) -> Option<Vec<u8>> {
        self.colour(Some(colours));
        let camera = self.view.camera(self.scene.game_units.max(1e-3));
        let r = self.renderer.as_mut()?;
        r.settings.view = view;
        for _ in 0..renders {
            r.render(&self.scene, &ViewParams { camera, time_s: 0.0 }, &mut self.target);
        }

        r.settings.view = View::Final;
        self.target.read_rgba8(e.device(), e.context())
    }

    /// The picture without the faction's colours, and where each of the three goes: what a colour does to the materials' own colour tells its
    /// mask.
    fn masked(&mut self, e: &Editor) -> Option<Vec<Vec<u8>>> {
        let picture = self.shot(e, View::Final, WHITE, SETTLE)?;
        let plain = self.shot(e, View::Albedo, WHITE, 1)?;
        let (w, h, n) = ((self.size.0 * FINER) as usize, (self.size.1 * FINER) as usize, FINER as usize);
        let mut out = vec![shrink(&picture, w, h, n)];
        for k in 0..3 {
            let mut black = WHITE;
            black[k] = [0.0; 3];
            out.push(mask(&plain, &self.shot(e, View::Albedo, black, 1)?, w, h, n));
        }

        // His own colours again.
        self.shown = None;
        Some(out)
    }

    /// A render towards the picture, when it needs one.
    fn draw(&mut self, e: &mut Editor) {
        let (w, h) = (self.size.0 * FINER, self.size.1 * FINER);
        if (self.target.width(), self.target.height()) != (w, h) && !self.target.create(e.device(), w, h) {
            self.error = "no picture to draw in".to_owned();
            return;
        }

        let Some(r) = self.renderer.as_mut() else { return };
        let there = |r: &mut Renderer, models: &[String]| models.iter().all(|m| r.models().model(m).is_some()) || r.models().pending() == 0;
        let camera = self.view.camera(self.scene.game_units.max(1e-3));
        let loading = self.waited == 0 || !there(r, &self.models);
        if loading {
            self.waited += 1;
            if (self.waited - 1).is_multiple_of(LOAD_EVERY) {
                r.render(&self.scene, &ViewParams { camera, time_s: 0.0 }, &mut self.target);
            }

            return;
        }

        if self.left == 0 {
            return;
        }

        r.render(&self.scene, &ViewParams { camera, time_s: 0.0 }, &mut self.target);
        self.left -= 1;
        if self.left == 0
            && let Some(rgba) = self.target.read_rgba8(e.device(), e.context())
        {
            let card = shrink(&rgba, w as usize, h as usize, FINER as usize);
            e.images.forget(SMALL);
            e.images.submit(SMALL, self.size.0, self.size.1, card.clone());
            self.card = Some(card);
        }
    }
}

/// `n` by `n` pixels as one: its colour is that of the covered ones, its alpha how many they are. A clear pixel beside a covered one has its
/// colour, so that a card drawn between pixels gets no dark rim.
fn shrink(rgba: &[u8], w: usize, h: usize, n: usize) -> Vec<u8> {
    let (cw, ch) = (w / n, h / n);
    let mut out = vec![0u8; cw * ch * 4];
    for (k, to) in out.chunks_exact_mut(4).enumerate() {
        let (x0, y0) = (k % cw * n, k / cw * n);
        let mut sum = [0usize; 3];
        let mut covered = 0;
        for at in (y0..y0 + n).flat_map(|y| (x0..x0 + n).map(move |x| (y * w + x) * 4)) {
            if rgba[at + 3] > 127 {
                covered += 1;
                sum.iter_mut().zip(&rgba[at..]).for_each(|(s, &c)| *s += usize::from(c));
            }
        }

        if covered > 0 {
            to[..3].iter_mut().zip(sum).for_each(|(c, s)| *c = ((s + covered / 2) / covered) as u8);
            to[3] = ((covered * 255 + n * n / 2) / (n * n)) as u8;
        }
    }

    let sharp = out.clone();
    for k in (0..cw * ch).filter(|k| sharp[k * 4 + 3] == 0) {
        let (x, y) = (k % cw, k / cw);
        let near =
            (y.saturating_sub(1)..(y + 2).min(ch)).flat_map(|y| (x.saturating_sub(1)..(x + 2).min(cw)).map(move |x| (y * cw + x) * 4));
        let near: Vec<usize> = near.filter(|at| sharp[at + 3] > 0).collect();
        for c in 0..3 {
            if !near.is_empty() {
                out[k * 4 + c] = (near.iter().map(|at| usize::from(sharp[at + c])).sum::<usize>() / near.len()) as u8;
            }
        }
    }

    out
}

/// The mask of a colour, white where the colour goes: from the materials' colours (their square roots, as the renderer keeps them) with
/// the colour white and with it black.
fn mask(white: &[u8], black: &[u8], w: usize, h: usize, n: usize) -> Vec<u8> {
    let (cw, ch) = (w / n, h / n);
    let mut out = vec![0u8; cw * ch * 4];
    for (k, to) in out.chunks_exact_mut(4).enumerate() {
        let (x0, y0) = (k % cw * n, k / cw * n);
        let mut sum = 0.0;
        for at in (y0..y0 + n).flat_map(|y| (x0..x0 + n).map(move |x| (y * w + x) * 4)).filter(|at| white[at + 3] > 127) {
            let all = |p: &[u8]| p[at..at + 3].iter().map(|&c| f32::from(c) * f32::from(c)).sum::<f32>();
            let (with, without) = (all(white), all(black));
            // Too dark to tell, and to be coloured.
            if with > 48.0 {
                sum += (1.0 - without / with).clamp(0.0, 1.0);
            }
        }

        let alpha = (sum / (n * n) as f32 * 255.0).round() as u8;
        // A step of the 8-bit colours is not a mask.
        if alpha > 6 {
            to.copy_from_slice(&[255, 255, 255, alpha]);
        }
    }

    out
}

fn png(pixels: Vec<u8>, (width, height): (u32, u32)) -> Result<Vec<u8>, String> {
    let png = PngFile { width, height, bit_depth: 8, color_type: 6, pixels, pixels_edited: true, ..Default::default() };
    png.write().map_err(|error| error.to_string())
}

/// The size of a card in the packs.
fn size_of(vfs: &Vfs, path: &str) -> Option<(u32, u32)> {
    let png = PngFile::parse(&vfs.read(path).ok()?).ok()?;
    Some((png.width, png.height))
}

fn path_of(card: &str) -> String {
    format!("{FOLDER}{}.png", card.to_lowercase())
}

/// Where a unit's card goes: its path, and the name its row takes when it is another than the one it has.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    path: String,
    row: Option<String>,
}

/// The card its row names, when it is the unit's alone; else one named after the unit. `taken`: a file of the game has that name.
fn place_for(unit: &str, card: &str, shared: bool, taken: impl Fn(&str) -> bool) -> Place {
    if !card.is_empty() && !card.eq_ignore_ascii_case(NO_CARD) && !shared {
        return Place { path: path_of(card), row: None };
    }

    let own = unit.to_lowercase();
    let own = if taken(&path_of(&own)) { format!("{own}_card") } else { own };
    Place { path: path_of(&own), row: Some(own) }
}

/// Into the project, which may not have the folder yet.
pub(super) fn write_new(to: &std::path::Path, bytes: Vec<u8>) -> std::io::Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }

    wce_foundation::files::write_replacing(to, bytes)
}

/// A picture, and its masks beside it.
fn write_all(to: &std::path::Path, files: &[Vec<u8>]) -> Result<(), String> {
    let masks = masks_of(&to.to_string_lossy());
    let paths = std::iter::once(to.to_path_buf()).chain(masks.into_iter().map(Into::into));
    for (path, bytes) in paths.zip(files) {
        std::fs::write(&path, bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    }

    Ok(())
}

impl UnitTool {
    pub(super) fn card_chip(&mut self, e: &mut Editor) {
        let tip = "Make a unit card, a porthole or a unit portrait: the man alone on a clear ground, at the game's size";
        if chip(self.card_maker.is_some(), icons::ID_CARD, "unitcardmaker", tip) {
            if self.card_maker.is_some() {
                self.close_card(e);
            } else {
                self.open_card(Kind::Card);
            }
        }
    }

    /// The window on a kind of picture. He holds still for it.
    fn open_card(&mut self, kind: Kind) {
        if self.card_maker.as_ref().is_none_or(|m| m.kind != kind) {
            self.playing = self.playing && self.card_maker.is_some();
            self.card_maker = Some(CardMaker::new(kind, self.settings.cards.get(kind.key()).copied()));
        }
    }

    /// Models or textures are others now.
    pub(super) fn card_files_changed(&mut self) {
        if let Some(maker) = &mut self.card_maker {
            maker.renderer = None;
        }
    }

    pub(super) fn close_card(&mut self, e: &mut Editor) {
        if let Some(maker) = self.card_maker.take() {
            self.keep_card_view(e, maker.kind, maker.view);
            e.images.forget(LARGE);
            e.images.forget(SMALL);
        }
    }

    fn keep_card_view(&mut self, e: &mut Editor, kind: Kind, view: CardView) {
        if self.settings.cards.get(kind.key()) != Some(&view) {
            e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| {
                s.cards.insert(kind.key().to_owned(), view);
            });
            self.settings = e.tool_settings(UNIT_TOOL_ID);
        }
    }

    /// Per frame, while the window is open.
    pub(super) fn update_card(&mut self, e: &mut Editor) {
        if self.ship.on {
            self.close_card(e);
            return;
        }

        let Some(mut maker) = self.card_maker.take() else { return };
        self.keep_head(&mut maker);
        if let Some(model) = self.models.first()
            && maker.renderer(e)
        {
            let units = e.scene.game_units.max(1e-3);
            let instances: Vec<UnitInstance> =
                model.instances(self.time, true).into_iter().filter(|i| self.draws_instance(model, i)).collect();
            let instances = if maker.view.armed { instances } else { self.disarmed(instances) };
            self.find_portraits(e, &mut maker);
            self.size_card(e, &mut maker);
            if let Some(frame) = maker.frame {
                self.frame_card(e, &mut maker, &instances, frame);
            }

            let weather = self.environment.as_ref().map_or("", |(path, _)| path);
            let v = maker.view;
            let [x, y, z] = v.at;
            let bits = [v.turn, v.tilt, v.distance, x, y, z, v.fov, v.sun.0, v.sun.1, self.time].map(f32::to_bits);
            let shown = hash_of(&(bits, weather, &self.models_for, self.parts_key, instances.len(), maker.size, v.armed));
            if maker.shown != Some(shown) {
                (maker.shown, maker.left, maker.card) = (Some(shown), SETTLE, None);
                maker.waited = maker.waited.min(1);
                maker.scene.game_units = units;
                let mut env = self.environment.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
                (env.sun_azimuth, env.sun_elevation) = v.sun;
                maker.scene.environment.active = Some(env);
                maker.place(instances, units);
            }

            maker.draw(e);
        }

        if maker.card.is_some()
            && let Some(ask) = maker.asked.take()
        {
            maker.error = self.card_done(e, &mut maker, ask).err().unwrap_or_default();
        }

        self.card_maker = Some(maker);
    }

    /// Another man of the same unit stands otherwise at the same moment: his head comes where the last one's was in the picture.
    fn keep_head(&mut self, maker: &mut CardMaker) {
        let Some((unit, file, seed)) = self.models_for.as_ref().map(|w| (w.unit.clone(), w.file.clone(), w.seed)) else { return };
        let was = maker.head.take().filter(|(u, f, s, _)| *u == unit && *f == file && *s != seed && maker.frame.is_none());
        if was.is_some() && maker.kind != Kind::Card {
            self.look_ahead();
        }

        let Some((_, head)) = self.head() else { return };
        if let Some((.., before)) = was {
            maker.view.look_at(maker.view.target() + (head - before));
        }

        maker.head = Some((unit, file, seed, head));
    }

    /// The portraits the game has of the open definition; another definition's man is looked at in the face too.
    fn find_portraits(&self, e: &Editor, maker: &mut CardMaker) {
        let of = (maker.kind, self.portrait_name());
        if maker.kind == Kind::Card || maker.known_for.as_ref() == Some(&of) {
            return;
        }

        if maker.known_for.is_some() {
            maker.frame = Some(Frame::Head);
        }

        let settings = e.vfs().and_then(|v| v.read(&format!("{}portrait_settings.bin", maker.kind.folder())).ok());
        match settings.map(|b| known(&b, &of.1)).transpose() {
            Ok(known) => maker.known = known.unwrap_or_default(),
            Err(error) => maker.error = format!("portrait_settings.bin: {error}"),
        }

        (maker.picked, maker.known_for) = (0, Some(of));
    }

    /// The open definition's name, as `variants` and the portraits have it.
    fn portrait_name(&self) -> String {
        file_name(&self.preview_path).trim_end_matches(crate::library::ENDING).to_owned()
    }

    /// Where the portrait goes, its masks, and whether the game names it.
    fn portrait_place(&self, e: &Editor, maker: &CardMaker) -> Result<(String, Option<[String; 3]>, bool), String> {
        if let Some(k) = maker.known.get(maker.picked) {
            return Ok((k.path.clone(), k.masks.clone(), true));
        }

        let folders = Self::portrait_folders(e, maker.kind);
        let kept = folders.iter().find(|f| **f == self.settings.portrait_folder);
        let folder = kept.or(folders.first()).ok_or("the game has no portraits")?;
        let path = format!("{}{folder}/{}_0.png", maker.kind.folder(), self.portrait_name());
        let masks = masks_of(&path);
        Ok((path, Some(masks), false))
    }

    /// The folders the game has its portraits in: a culture's each.
    fn portrait_folders(e: &Editor, kind: Kind) -> Vec<String> {
        let Some(vfs) = e.vfs() else { return vec![] };
        let of = |p: &str| Some(p.strip_prefix(kind.folder())?.split_once('/')?.0.to_owned());
        let mut out: Vec<String> = vfs.list(kind.folder(), ".png").into_iter().filter_map(of).collect();
        out.sort();
        out.dedup();
        out
    }

    /// The size of the picture: Attila's cards have one; else that of the picture it replaces, or the kind's.
    fn size_card(&self, e: &Editor, maker: &mut CardMaker) {
        let had = if maker.kind == Kind::Card {
            self.catalog.as_ref().and_then(|c| c.entry(&self.unit, &self.faction)).map(|u| path_of(&u.card))
        } else {
            maker.known.get(maker.picked).map(|k| k.path.clone())
        };
        let of = (self.unit.clone(), had.clone());
        if maker.size_of.as_ref() == Some(&of) {
            return;
        }

        maker.size_of = Some(of);
        let own = || size_of(e.vfs()?, &had?).filter(|(w, h)| (16..=512).contains(w) && (16..=512).contains(h));
        maker.size =
            if e.game().key == "attila" && maker.kind == Kind::Card { maker.kind.size() } else { own().unwrap_or(maker.kind.size()) };
    }

    /// The moment of what he plays at which his head is the straightest: portraits look ahead. False: it is that moment.
    fn look_ahead(&mut self) -> bool {
        let (Some((bone, _)), Some(model)) = (self.head(), self.models.first()) else { return false };
        // How much of the head's own forward still is forward: what the skinning matrix does to z.
        let ahead = |time: f32| {
            let man = model.instances(time, false).into_iter().find(|i| !i.mount)?;
            man.instance.palette.get(bone).map(|m| m[10])
        };
        const MOMENTS: usize = 80;
        let moments = (0..MOMENTS).map(|k| model.round() * k as f32 / MOMENTS as f32);
        let best = moments.filter_map(|t| Some((t, ahead(t)?))).max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((time, _)) = best.filter(|b| ahead(self.time).is_some_and(|now| b.1 > now + 1e-3)) else { return false };
        (self.time, self.playing) = (time, false);
        true
    }

    /// Him without what is in his weapon slots, nor what a clip puts in his hands.
    fn disarmed(&self, instances: Vec<UnitInstance>) -> Vec<UnitInstance> {
        let Some(model) = self.models.first() else { return instances };
        let man = &model.man.parts().parts;
        let mut out = vec![];
        for mut i in instances {
            if !i.mount {
                let kept: Vec<usize> = (0..i.instance.parts.len())
                    .filter(|&k| i.sources.get(k).copied().flatten().and_then(|s| man.get(s)).is_some_and(|p| p.weapons == 0))
                    .collect();
                i.instance.parts = Arc::new(kept.iter().map(|&k| i.instance.parts[k].clone()).collect());
                i.sources = Arc::new(kept.iter().map(|&k| i.sources[k]).collect());
            }

            if !i.instance.parts.is_empty() {
                out.push(i);
            }
        }

        out
    }

    /// Which bone his head is, and where, metres.
    fn head(&self) -> Option<(usize, Float3)> {
        let model = self.models.first()?;
        let (_, man) = model.skeletons(self.time).into_iter().find(|(mount, _)| !mount)?;
        let at = Self::head_bone(&man.skeleton.bones)?;
        Some((at, *man.points.get(at)?))
    }

    pub(super) fn head_bone(bones: &[String]) -> Option<usize> {
        let exact = bones.iter().position(|b| b.eq_ignore_ascii_case("head") || b.eq_ignore_ascii_case("bn_head"));
        exact.or_else(|| bones.iter().position(|b| b.to_lowercase().contains("head")))
    }

    fn frame_card(&mut self, e: &Editor, maker: &mut CardMaker, instances: &[UnitInstance], frame: Frame) {
        // A mount whose rider is hidden is all there is.
        let all = frame == Frame::All || instances.iter().all(|i| i.mount);
        if maker.kind != Kind::Card
            && !all
            && let Some((_, head)) = self.head()
        {
            // A frame later once he looks ahead.
            if self.look_ahead() {
                return;
            }

            maker.frame = None;
            if frame == Frame::Head {
                maker.view.look_at(head);
            } else {
                maker.view.frame_head(head, maker.known.get(maker.picked).map_or(maker.kind.camera(), |k| k.camera));
            }

            return;
        }

        let mut span = Span::default();
        for i in instances.iter().filter(|i| all || (!i.mount && i.sources.iter().any(Option::is_some))) {
            for part in i.instance.parts.iter() {
                let g = self.geometry_of(e, &part.model);
                span.add(g.as_deref(), part, &(scaling(i.scale) * i.local), &i.instance.palette, &i.instance.bones);
            }
        }

        let Some(bounds) = span.bounds() else { return };
        maker.frame = None;
        if all {
            maker.view.frame_all(bounds, maker.size.0 as f32 / maker.size.1 as f32);
        } else {
            maker.view.frame_man(bounds, self.head().map(|h| h.1));
        }
    }

    /// Where the previewed unit's card goes; the error says why it has none.
    fn card_place(&self, e: &Editor) -> Result<Place, String> {
        let c = self.catalog.as_ref().ok_or("the unit tables aren't read yet")?;
        let entry = c.entry(&self.unit, &self.faction).ok_or("the unit has no unit_variants row")?;
        if self.worn_how.starts_with("alone") {
            return Err(format!("{} doesn't wear this definition", self.unit_name(&self.unit)));
        }

        let shared = c.entries.iter().any(|u| u.unit != entry.unit && u.card.eq_ignore_ascii_case(&entry.card));
        let taken = |path: &str| e.vfs().is_some_and(|v| v.owner(path).is_some()) && !e.loose_dir().join(path).exists();
        Ok(place_for(&entry.unit, &entry.card, shared, taken))
    }

    fn card_done(&mut self, e: &mut Editor, maker: &mut CardMaker, ask: Ask) -> Result<(), String> {
        if matches!(ask, Ask::Put) {
            crate::require_editable(e.game().key)?;
        }
        let drawn = maker.card.clone().ok_or("the picture isn't drawn yet")?;
        self.keep_card_view(e, maker.kind, maker.view);
        let portrait = if maker.kind == Kind::Card { None } else { Some(self.portrait_place(e, maker)?) };
        if let Some((path, masks, named)) = portrait {
            // With masks of its own the picture is without the faction's colours, which the campaign lays over it.
            let pictures = if masks.is_some() { maker.masked(e).ok_or("the picture could not be drawn")? } else { vec![drawn] };
            let files: Vec<Vec<u8>> = pictures.into_iter().map(|p| png(p, maker.size)).collect::<Result<_, _>>()?;
            return match ask {
                Ask::Put => {
                    for (to, bytes) in std::iter::once(&path).chain(masks.iter().flatten()).zip(files) {
                        let file = e.loose_dir().join(to);
                        write_new(&file, bytes).map_err(|error| format!("{to}: {error}"))?;
                        e.loose_changed(to);
                    }

                    let more = if named { "" } else { "; portrait_settings.bin doesn't name it yet" };
                    e.status(&format!("{path} is in the project{more}"), false);
                    Ok(())
                }

                Ask::Export => {
                    let filters = [("PNG picture".to_owned(), "*.png".to_owned())];
                    e.file_dialog(true, std::path::Path::new(file_name(&path)), &filters, move |e, to| match write_all(&to, &files) {
                        Ok(()) => e.status(&format!("{} written", to.display()), false),
                        Err(error) => e.status(&error, true),
                    });
                    Ok(())
                }

                Ask::Write(to) => write_all(&to, &files),
            };
        }

        let bytes = png(drawn, maker.size)?;
        match ask {
            Ask::Put => {
                let place = self.card_place(e)?;
                let to = e.loose_dir().join(&place.path);
                write_new(&to, bytes).map_err(|error| format!("{}: {error}", place.path))?;
                e.loose_changed(&place.path);
                if let Some(card) = place.row {
                    self.edit_looks(e, vec![LooksEdit::Set(vec![("unit_card", card)])])?;
                }

                e.status(&format!("{} is in the project: the card of {}", place.path, self.unit_name(&self.unit)), false);
            }

            Ask::Export => {
                let name = format!("{}.png", self.unit.to_lowercase());
                let filters = [("PNG picture".to_owned(), "*.png".to_owned())];
                e.file_dialog(true, std::path::Path::new(&name), &filters, move |e, path| match std::fs::write(&path, bytes) {
                    Ok(()) => e.status(&format!("{} written", path.display()), false),
                    Err(error) => {
                        log::warn(format!("unit card {}: {error}", path.display()));
                        e.status(&format!("{}: {error}", path.display()), true);
                    }
                });
            }

            Ask::Write(path) => std::fs::write(&path, bytes).map_err(|error| format!("{}: {error}", path.display()))?,
        }

        Ok(())
    }

    pub(super) fn draw_card_maker(&mut self, e: &mut Editor) {
        let Some(mut maker) = self.card_maker.take() else { return };
        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x - 12.0, vp.Pos.y + 96.0), gui::COND_FIRST_USE_EVER, gui::v2(1.0, 0.0));
        // A wider picture than the last one stays inside.
        if let Some(at) = maker.window_at.take() {
            gui::set_next_window_pos(at, gui::COND_ALWAYS, gui::v2(0.0, 0.0));
        }

        let mut open = true;
        let mut other = None;
        if gui::begin(TITLE, Some(&mut open), gui::WINDOW_NO_DOCKING | gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            let (at, size) = (gui::window_pos(), gui::window_size());
            let over = at.x + size.x - (vp.Pos.x + vp.Size.x);
            if over > 0.0 && size.x < vp.Size.x && !gui::is_mouse_down(0) {
                maker.window_at = Some(gui::v2(at.x - over - 12.0, at.y));
            }

            Self::card_picture(e, &mut maker);
            gui::same_line();
            gui::begin_child("unit_card_side", gui::v2(SIDE, SHOWN), 0, 0);
            let tips = [
                "The unit's picture in a battle and in the lists.",
                "A character's portrait in the campaign's round frames.",
                "A character's portrait as the card of the unit they lead.",
            ];
            let now = Kind::ALL.iter().position(|k| *k == maker.kind);
            other = styled::segmented_tips("unit_card_kind", &Kind::NAMES, &tips, now, SIDE).map(|k| Kind::ALL[k]);
            self.card_controls(e, &mut maker);
            gui::end_child();
        }

        gui::end();
        let kind = maker.kind;
        self.card_maker = Some(maker);
        if let Some(other) = other.filter(|k| *k != kind) {
            self.close_card(e);
            self.open_card(other);
        }

        if !open {
            self.close_card(e);
        }
    }

    /// The picture, over squares that show where it is clear; the mouse moves its camera.
    fn card_picture(e: &mut Editor, maker: &mut CardMaker) {
        let (w, h) = (maker.size.0 as f32 * SHOWN / maker.size.1 as f32, SHOWN);
        gui::invisible_button("##unit_card_picture", gui::v2(w, h), gui::BUTTON_LEFT | gui::BUTTON_RIGHT | gui::BUTTON_MIDDLE);
        let (lo, hi) = gui::item_rect();
        let io = gui::io();
        let v = &mut maker.view;
        if gui::is_item_active() {
            let (dx, dy) = (io.MouseDelta.x, io.MouseDelta.y);
            if gui::is_mouse_down(1) || gui::is_mouse_down(2) || io.KeyShift {
                v.moved(dx, dy, v.tall() / h);
            } else {
                v.turned(dx, dy);
            }
        } else if gui::is_item_hovered() {
            gui::set_tooltip("Drag: turn. Right drag: move. Wheel: nearer or farther");
        }

        if gui::is_item_hovered() && io.MouseWheel != 0.0 {
            v.nearer(io.MouseWheel);
        }

        let dl = gui::window_draw_list();
        squares(&dl, lo, hi);
        if maker.waited > 0
            && let Some(srv) = maker.target.srv()
        {
            e.images.show_view(LARGE, srv, maker.target.width(), maker.target.height());
        }

        if let Some(image) = e.images.get(LARGE) {
            dl.image(image.id, lo, hi, gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), gui::col32(255, 255, 255, 255));
        }
    }

    fn card_controls(&mut self, e: &mut Editor, maker: &mut CardMaker) {
        gui::text_disabled("pose");
        let width = gui::content_region_avail().x;
        self.moment(width);
        gui::checkbox("Armed", &mut maker.view.armed);
        if gui::is_item_hovered() {
            gui::set_tooltip("With weapons and shield; the game's portraits have none.");
        }

        gui::same_line();
        if gui::small_button(&format!("{}  Shuffle", icons::SHUFFLE)) {
            self.shuffle();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Another man: other heads, helmets, clothes and colours the unit can have. What is pinned stays.");
        }

        if maker.kind != Kind::Card {
            gui::same_line();
            if gui::small_button("Look ahead") {
                self.look_ahead();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The moment of the animation at which the head is the straightest.");
            }
        }

        gui::text_disabled("camera");
        let v = &mut maker.view;
        slider("Turn", "Round the man; 0 is before him.", &mut v.turn, (-180.0, 180.0), "%.0f\u{b0}");
        slider("Tilt", "From below or from above.", &mut v.tilt, (-TILT, TILT), "%.0f\u{b0}");
        slider("Distance", "The wheel over the picture does it too.", &mut v.distance, (DISTANCES.0, 15.0), "%.2f m");
        let mut fov = v.fov;
        if slider("Field of view", "Narrow flattens him, wide makes what is near larger; he stays as large.", &mut fov, FOVS, "%.0f\u{b0}")
        {
            v.zoomed(fov);
        }

        let (_, right) = v.axes();
        let mut aside = dot(v.target(), right);
        let was = aside;
        if slider("Aside", "Left and right in the picture.", &mut aside, (-3.0, 3.0), "%.2f m") {
            v.look_at(v.target() + right * (aside - was));
        }

        slider("Height", "Up and down in the picture.", &mut v.at[1], (-1.0, 4.0), "%.2f m");
        let r = styled::row("Frame", "");
        let half = (r.width - gui::item_spacing().x) * 0.5;
        let (name, tip) = match maker.kind {
            Kind::Card => ("Knees up", "As most of the game's cards: from above the knees to the head."),
            _ if maker.known.is_empty() => ("The head", "As the game takes its portraits."),
            _ => ("The game's", "From straight ahead, as near as the game's portrait was taken."),
        };
        if styled::wide_button(name, half, true, tip) {
            maker.frame = Some(Frame::Game);
        }

        gui::same_line();
        if styled::wide_button("All of it", half, true, "Everything in the picture, the mount and the weapons too.") {
            maker.frame = Some(Frame::All);
        }

        gui::text_disabled("sun");
        let v = &mut maker.view;
        slider("Direction", "Where it stands round the man, as the preview's sun.", &mut v.sun.0, (0.0, 359.9), "%.1f\u{b0}");
        slider("Height##sun", "Above the horizon.", &mut v.sun.1, (0.0, 90.0), "%.1f\u{b0}");
        let r = styled::row("Take", "");
        let half = (r.width - gui::item_spacing().x) * 0.5;
        if styled::wide_button("The preview's", half, true, "The sun as it is in the viewport.") {
            v.sun = self.sun();
        }

        gui::same_line();
        if styled::wide_button("By the camera", half, true, "Behind the camera, a little to its side: his front is lit.") {
            v.sun = by_camera(v.turn);
        }

        self.card_result(e, maker);
    }

    /// The card as it will be beside the one the unit has, and what to do with it.
    fn card_result(&mut self, e: &mut Editor, maker: &mut CardMaker) {
        gui::separator();
        let portrait = maker.kind != Kind::Card;
        let (place, had) = if portrait {
            self.portrait_rows(e, maker);
            let place = self.portrait_place(e, maker);
            (place.map(|(path, ..)| Place { path, row: None }), maker.known.get(maker.picked).map(|k| k.path.clone()))
        } else {
            let had = self.catalog.as_ref().and_then(|c| c.entry(&self.unit, &self.faction)).map(|u| u.card.clone());
            (self.card_place(e), had.filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case(NO_CARD)).map(|c| path_of(&c)))
        };

        // A porthole is too wide for two of them beside the buttons.
        let less = (140.0 / maker.size.1 as f32).min(1.0) * if maker.size.0 > 100 { 0.72 } else { 1.0 };
        let size = gui::v2(maker.size.0 as f32 * less, maker.size.1 as f32 * less);
        gui::begin_group();
        gui::text_disabled("new");
        self.card_shown(e.images.get(SMALL), size);
        gui::end_group();
        if let Some(had) = had {
            gui::same_line();
            gui::begin_group();
            gui::text_disabled("now");
            let image = self.card_image(e, &had);
            self.card_shown(image, size);
            gui::end_group();
        }

        gui::same_line();
        gui::begin_group();
        gui::text_disabled(&format!("{} x {}", maker.size.0, maker.size.1));
        let width = gui::content_region_avail().x;
        let place = crate::require_editable(e.game().key).and(place);
        let tip = match &place {
            Ok(Place { path, row: None }) => format!("Writes {path} into the project"),
            Ok(Place { path, row: Some(_) }) => format!("Writes {path} into the project and names it in the unit's row"),
            Err(why) => why.clone(),
        };
        let tip = if portrait { format!("{tip}, with the masks of the faction's colours when it has its own") } else { tip };
        let put = if portrait { "Use as portrait" } else { "Use for the unit" };
        if styled::primary_button(&format!("{}  {put}", icons::ID_CARD), width, place.is_ok(), &tip) {
            maker.asked = Some(Ask::Put);
        }

        if styled::wide_button(&format!("{}  Save as PNG...", icons::SAVE), width, true, "In a file of your choice") {
            maker.asked = Some(Ask::Export);
        }

        // What moves is held for its picture.
        if maker.asked.is_some() {
            self.playing = false;
        }

        if !maker.error.is_empty() {
            gui::text_colored(theme::error(), icons::INFO);
            gui::same_line();
            gui::text_wrapped(&maker.error);
        }

        gui::end_group();
    }

    /// Which portrait is made: one the game has of him, else the folder of a new one.
    fn portrait_rows(&mut self, e: &mut Editor, maker: &mut CardMaker) {
        let name = |path: &str| path.strip_prefix(maker.kind.folder()).unwrap_or(path).trim_end_matches(".png").to_owned();
        if !maker.known.is_empty() {
            let r = styled::row("Portrait", &maker.known[maker.picked].path);
            let names: Vec<String> = maker.known.iter().map(|k| name(&k.path)).collect();
            gui::set_next_item_width(r.width);
            let filter = self.combo_filters.entry("card#portrait".to_owned()).or_default();
            if let Some(n) = search_combo("##unit_card_portrait", "", filter, &names[maker.picked], &names) {
                maker.picked = names.iter().position(|x| *x == n).unwrap_or(0);
            }

            return;
        }

        let folders = Self::portrait_folders(e, maker.kind);
        let shown = folders.iter().find(|f| **f == self.settings.portrait_folder).or(folders.first()).cloned().unwrap_or_default();
        let tip = "The culture's folder of a new portrait. The game shows it once portrait_settings.bin names it.";
        let r = styled::row("Folder", tip);
        gui::set_next_item_width(r.width);
        let filter = self.combo_filters.entry("card#folder".to_owned()).or_default();
        if let Some(folder) = search_combo("##unit_card_folder", "", filter, &shown, &folders) {
            e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| s.portrait_folder = folder);
            self.settings = e.tool_settings(UNIT_TOOL_ID);
        }
    }

    fn card_shown(&self, image: Option<wce_editor::images::ImageRef>, size: gui::Vec2) {
        gui::dummy(size);
        let (lo, hi) = gui::item_rect();
        let dl = gui::window_draw_list();
        squares(&dl, lo, hi);
        if let Some(image) = image {
            dl.image(image.id, lo, hi, gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), gui::col32(255, 255, 255, 255));
        }
    }

    fn card_state(&self) -> String {
        let Some(m) = &self.card_maker else { return "closed".to_owned() };
        let v = &m.view;
        format!(
            "{} {} x {}; view {} {} {} {:?} {}; sun {} {}; {}; known {:?}{}",
            m.kind.key(),
            m.size.0,
            m.size.1,
            v.turn,
            v.tilt,
            v.distance,
            v.at,
            v.fov,
            v.sun.0,
            v.sun.1,
            if m.card.is_some() { "drawn" } else { "drawing" },
            m.known.iter().map(|k| (&k.path, k.masks.is_some())).collect::<Vec<_>>(),
            if m.error.is_empty() { String::new() } else { format!("; {}", m.error) }
        )
    }
}

fn slider(label: &str, tip: &str, v: &mut f32, (lo, hi): (f32, f32), format: &str) -> bool {
    let r = styled::row(label.split("##").next().unwrap_or(label), tip);
    gui::set_next_item_width(r.width);
    gui::slider_float(&format!("##unit_card_{label}"), v, lo, hi, format)
}

/// The ground a clear picture is shown on.
fn squares(dl: &gui::DrawList, lo: gui::Vec2, hi: gui::Vec2) {
    dl.rect_filled(lo, hi, theme::u32(styled::frame_bg()), 0.0);
    let other = theme::u32(theme::pill_background());
    let (across, down) = (((hi.x - lo.x) / SQUARE).ceil() as i32, ((hi.y - lo.y) / SQUARE).ceil() as i32);
    for (x, y) in (0..down).flat_map(|y| (0..across).map(move |x| (x, y))).filter(|(x, y)| (x + y) % 2 == 0) {
        let at = gui::v2(lo.x + x as f32 * SQUARE, lo.y + y as f32 * SQUARE);
        dl.rect_filled(at, gui::v2((at.x + SQUARE).min(hi.x), (at.y + SQUARE).min(hi.y)), other, 0.0);
    }
}

pub(super) fn commands(c: &mut CommandRegistry<Editor>) {
    c.add(
        "unit_card",
        "unit_card [card | porthole | portrait | close | frame <game|all> | view <turn> <tilt> [<distance> <x> <y> <z> <fov>] | armed <on|off> | shuffle | sun <direction> <height> | \
         use | write <file>]",
        "the maker of unit cards and portraits: its camera and sun; use: puts the picture in the project; write: into a PNG file (a \
         portrait's masks beside it); prints what it shows",
        |e, a| {
            let args: Vec<String> = a.to_vec();
            with_unit(e, |t, e| {
                let words: Vec<&str> = args.iter().map(String::as_str).collect();
                match words.as_slice() {
                    ["use"] if crate::viewer_only(e.game().key) => return fail(crate::VIEWER_ONLY),
                    ["close"] => t.close_card(e),
                    [kind] if let Some(kind) = Kind::ALL.into_iter().find(|k| k.key() == *kind) => {
                        t.close_card(e);
                        t.open_card(kind);
                        return ok(t.card_state());
                    }

                    ["shuffle"] if t.card_maker.is_some() => {
                        t.shuffle();
                        return ok(t.card_state());
                    }

                    _ => {}
                }

                // Other men are on their way: the picture isn't theirs yet.
                if matches!(words.first(), Some(&("use" | "write"))) && t.models_for.as_ref() != Some(&t.wanted()) {
                    return CommandResult { repeat: true, ..ok("") };
                }

                let sun: Vec<f32> = words.iter().filter_map(|w| w.parse().ok()).collect();
                let Some(maker) = &mut t.card_maker else { return ok(t.card_state()) };
                // What is written next is the picture with the change.
                if matches!(words.first(), Some(&("frame" | "view" | "sun" | "armed"))) {
                    (maker.shown, maker.card) = (None, None);
                }

                match words.as_slice() {
                    [] => {}
                    ["frame", "game"] => maker.frame = Some(Frame::Game),
                    ["frame", "all"] => maker.frame = Some(Frame::All),
                    ["armed", on @ ("on" | "off")] => maker.view.armed = *on == "on",
                    ["view", ..] if sun.len() == 2 => (maker.view.turn, maker.view.tilt) = (sun[0], sun[1]),
                    ["view", ..] if sun.len() == 7 => {
                        let [turn, tilt, distance, x, y, z, fov] = sun[..] else { return fail("seven numbers") };
                        maker.view = CardView { turn, tilt, distance, at: [x, y, z], fov, ..maker.view };
                        maker.frame = None;
                    }

                    ["sun", ..] if sun.len() == 2 => maker.view.sun = (sun[0], sun[1]),
                    ["use" | "write", rest @ ..] => {
                        t.playing = false;
                        if maker.card.is_none() || maker.frame.is_some() {
                            return CommandResult { repeat: true, ..ok("") };
                        }

                        let ask = rest.first().map_or(Ask::Put, |file| Ask::Write(file.into()));
                        let Some(mut maker) = t.card_maker.take() else { return fail("closed") };
                        let done = t.card_done(e, &mut maker, ask);
                        t.card_maker = Some(maker);
                        if let Err(error) = done {
                            return fail(&error);
                        }
                    }

                    _ => return fail("usage: unit_card [card | porthole | portrait | close | frame | view | armed | shuffle | sun | use | write] ..."),
                }

                ok(t.card_state())
            })
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixels_alpha_is_how_much_of_it_is_covered() {
        let (red, sky) = ([200, 0, 0, 255], [0, 0, 255, 0]);
        // 4 x 2 pixels as 2 x 1: three of four covered, then none.
        let rgba = [red, red, sky, sky, red, sky, sky, sky].concat();
        let card = shrink(&rgba, 4, 2, 2);
        assert_eq!(card[..4], [200, 0, 0, 191]);
        assert_eq!(card[4..], [200, 0, 0, 0], "nothing of the sky, and his colour beside him");
    }

    #[test]
    fn a_card_that_other_units_have_is_left_alone() {
        let free = |_: &str| false;
        assert_eq!(place_for("U_Guard", "Guard", false, free), Place { path: "ui/units/icons/guard.png".into(), row: None });
        let own = |name: &str| Place { path: format!("ui/units/icons/{name}.png"), row: Some(name.into()) };
        assert_eq!(place_for("U_Guard", "Guard", true, free), own("u_guard"));
        assert_eq!(place_for("U_Guard", "placeholder", false, free), own("u_guard"));
        assert_eq!(place_for("U_Guard", "", false, |_| true), own("u_guard_card"));
    }

    #[test]
    fn the_whole_of_it_is_in_the_picture_from_any_side() {
        let (lo, hi) = (Float3::new(-0.5, 0.0, -1.5), Float3::new(0.6, 2.8, 1.2));
        for (turn, tilt) in [(0.0, 0.0), (90.0, 20.0), (-130.0, -30.0)] {
            let mut v = CardView { turn, tilt, ..CardView::default() };
            v.frame_all((lo, hi), 64.0 / 152.0);
            for k in 0..8 {
                let pick = |bit: i32, a: f32, b: f32| if k & bit != 0 { a } else { b };
                let c = Float3::new(pick(1, lo.x, hi.x), pick(2, lo.y, hi.y), pick(4, lo.z, hi.z));
                let p = v.camera(1.0).project(c, 64.0 / 152.0).expect("before the camera");
                assert!(p.0.abs() <= 1.0 && p.1.abs() <= 1.0, "{turn} {tilt}: {p:?}");
            }
        }
    }

    #[test]
    fn he_goes_with_the_mouse() {
        let at = |v: &CardView| v.camera(1.0).project(Float3::new(0.0, 1.0, 0.0), 1.0).unwrap();
        let mut v = CardView { turn: 30.0, tilt: 0.0, ..CardView::default() };
        let before = at(&v);
        v.moved(10.0, 10.0, 0.01);
        let after = at(&v);
        assert!(after.0 > before.0 && after.1 < before.1);
    }

    #[test]
    fn a_portrait_looks_at_the_head_from_its_distance() {
        let head = Float3::new(0.1, 1.6, 0.15);
        let mut v = CardView::default();
        v.frame_head(head, Kind::Porthole.camera());
        let camera = v.camera(1.0);
        let d = camera.eye - head;
        assert!((dot(d, d).sqrt() - 0.9).abs() < 1e-3);
        let (x, y) = camera.project(head, 0.75).unwrap();
        assert!(x.abs() < 1e-3 && y.abs() < 1e-3);
    }

    #[test]
    fn a_mask_is_where_a_colour_changes_the_material() {
        let (cloth, skin, sky) = ([100, 100, 100, 255], [90, 60, 50, 255], [0; 4]);
        let white = [cloth, skin, cloth, sky].concat();
        let black = [[0, 0, 0, 255], skin, [0, 0, 0, 255], sky].concat();
        assert_eq!(mask(&white, &black, 2, 2, 2), [255, 255, 255, 128]);
        assert_eq!(mask(&white, &white, 2, 2, 2), [0; 4]);
    }
}
