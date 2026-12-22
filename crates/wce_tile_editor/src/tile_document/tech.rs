//! Building technology overlays (the chip at the viewport's top right, `tech_chip.rs` of the tool): what a building's logic file
//! (`<key>_tech.cs2.parsed`) and its pieces' `.meta` files hold, drawn over the buildings as the game's tools show it (TEd's Building
//! Settings): the collision hulls, the outlines that block units, the platforms and the pipes between them, the formation lines, the siege
//! docking lines, the emitters, the attached buildings, the bounding boxes, and the buildings whose footprints overlap each other.
//!
//! The file is read once per building key into shapes in the building's frame (`TechModel`); each shape belongs to a destruction state
//! of a piece, and the overlay draws the state the instance shows (or, with `TechSettings::highest`, the most destroyed one). Each
//! building's lines and translucent triangles are kept, made again when that building changes (moved, edited) or when everything does
//! (the settings, the selection, the shown types); they are drawn as one overlay entity per map cell (`CELL_M`), each in its own GPU buffer,
//! so that a building moved or the camera's range moving over the city writes only the cells that changed (a whole city's overlay, half a
//! million lines, was made and sent again on every frame a building moved). The overlapping buildings are an entity of their own. The
//! settings are a view setting of the tile, not kept in the file nor in the settings (`TileDisplay`).
//!
//! The fields come from rpfm's `Cs2Parsed` (its serde form: the fields are private); where the spec in the file-formats notes and rpfm
//! differ (rpfm reads the windows, doors, cannons and docking points of v13 as counts only), rpfm is what round-trips the shipped files.
//! A soft collision's `radius_height` is its (radius, height) and its `matrix_node_index` the node it follows (Linux
//! `EMPIREUTILITY::SOFT_COLLISION_OBJECT_DATA`: `matrix_node_index`, `radius`, `height`). ASSUMPTION: a docking line lies on the
//! piece's ground plane (its points are 2D) a little above it; rpfm's `docking_lines` sit where the game reads the level's
//! `camera_points` (name and 4 x 4 matrix each), and the game's `docking_points` are what rpfm reads as a bare count.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use rpfm_lib::files::bmd::common::{Cube, Point2d, Point3d};
use rpfm_lib::files::cs2_collision::Collision3d;
use rpfm_lib::files::cs2_parsed::{Cs2Parsed, Destruct};
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_formats::anim_meta::{MetaEffect, meta_effects};
use wce_foundation::math::{Float3, Float4x4, dot, translation};
use wce_foundation::{log, wce_prof};
use wce_scene::render_scene::{EntityId, LayerId, Overlay, Payload, RenderScene, overlay_colour};

use super::columns::{matrix_of, piece_name, quat_matrix, shown_effect};
use super::view::piece_local;
use super::{BuildingModel, Tile};

/// The most lines one overlay holds (about 19 MB): the buildings nearest the camera come first.
const MAX_LINES: usize = 600_000;

/// The side of the map cells the overlay is cut in (metres).
const CELL_M: f32 = 64.0;

/// A footprint drawn on the ground: a point every this many world units, this much above the terrain.
const FOOT_STEP: f32 = 1.0;
const FOOT_LIFT: f32 = 0.05;

/// Two footprints that overlap by less than this (metres of the world, as drawn) do not collide: walls that abut.
const TOUCH: f32 = 0.2;

/// What a building's technology can show, in the order of the chip's popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TechKind {
    Collision,
    Gates,
    Outlines,
    SoftCollisions,
    Footprints,
    Platforms,
    Pipes,
    EfLines,
    DockingLines,
    ArrowEmitters,
    ActionVfx,
    FileRefs,
    Emitters,
    Bounds,
    Flag,
}

pub const KINDS: [TechKind; 15] = [
    TechKind::Collision,
    TechKind::Gates,
    TechKind::Outlines,
    TechKind::SoftCollisions,
    TechKind::Footprints,
    TechKind::Platforms,
    TechKind::Pipes,
    TechKind::EfLines,
    TechKind::DockingLines,
    TechKind::ArrowEmitters,
    TechKind::ActionVfx,
    TechKind::FileRefs,
    TechKind::Emitters,
    TechKind::Bounds,
    TechKind::Flag,
];

/// The names of the groups the popup lists the kinds under.
pub const GROUPS: [&str; 4] = ["Collision", "Walking and fighting", "Siege and effects", "Frames"];

/// How a kind is listed: its name, its group (an index of [`GROUPS`]), what it is, its colour.
#[derive(Clone, Copy, Debug)]
pub struct TechInfo {
    pub name: &'static str,
    pub group: usize,
    pub tip: &'static str,
    pub rgb: [f32; 3],
}

impl TechKind {
    pub fn info(self) -> TechInfo {
        let (name, group, tip, rgb) = match self {
            Self::Collision => (
                "Collision mesh",
                0,
                "The piece's collision hull (collision_3d) as the edges of its triangles: what projectiles and units are tested against.",
                [0.25, 0.8, 1.0],
            ),
            Self::Gates => ("Gate collision", 0, "The collision meshes of a gate (two per gate).", [0.9, 0.4, 1.0]),
            Self::Outlines => (
                "Hard outlines",
                0,
                "The collision outlines: the hard footprint that blocks units, the outline the siege AI treats as the building.",
                [1.0, 0.35, 0.2],
            ),
            Self::SoftCollisions => {
                ("Soft collisions", 0, "Soft collision cylinders (radius and height): volumes units steer around.", [0.6, 0.95, 0.3])
            }
            Self::Footprints => (
                "Footprints",
                1,
                "The footprint outlines (the orange lines of the building tools): what the building stands on and units may walk on, a plaza's floor or a road.",
                [1.0, 0.6, 0.1],
            ),
            Self::Platforms => (
                "Platforms",
                1,
                "Walkable platforms (floors, walkways, tower tops), filled. Green: treated as ground; blue: raised; grey: disabled.",
                [0.3, 0.55, 1.0],
            ),
            Self::Pipes => (
                "Pipes",
                1,
                "The paths units take between platforms, by type: stairs green, ladders and ropes teal, doors and teleports purple, jumps yellow.",
                [0.4, 0.95, 0.3],
            ),
            Self::EfLines => (
                "Formation lines",
                1,
                "Where units stand to fight (entity formation lines): wall tops gold, windows light blue, crenels red, entrances orange, engines purple; the tick is the facing.",
                [1.0, 0.8, 0.2],
            ),
            Self::DockingLines => (
                "Docking lines",
                2,
                "Where siege equipment (ladders, ramps) attaches to the building; the tick is the direction.",
                [0.2, 0.95, 0.85],
            ),
            Self::ArrowEmitters => ("Arrow emitters", 2, "The positions the building's arrows are fired from.", [1.0, 0.3, 0.3]),
            Self::ActionVfx => (
                "Action effects",
                2,
                "The nodes where the building's action effects (and their attachment points) play.",
                [0.75, 0.45, 1.0],
            ),
            Self::FileRefs => (
                "Attached buildings",
                2,
                "Buildings the piece's state attaches (torches, the bridging columns of walls) at their places.",
                [1.0, 0.6, 0.8],
            ),
            Self::Emitters => (
                "Particle emitters",
                2,
                "The effects of the pieces' .meta files and their logic file's list, at their places. Bright: plays while the building stands; dim: on an event (fire, destruction, capture), or in a .meta the game drops (Attila); a box: a volumetric effect.",
                [0.4, 1.0, 0.5],
            ),
            Self::Bounds => {
                ("Bounding boxes", 3, "The building's bounding box (white) and the box of each piece's state (grey).", [0.9, 0.9, 0.95])
            }
            Self::Flag => ("Minimap flag", 3, "The node of the flag the building has on the tactical map.", [0.4, 1.0, 0.4]),
        };

        TechInfo { name, group, tip, rgb }
    }

    /// The word the `tile_tech` command knows it by.
    pub fn key(self) -> &'static str {
        match self {
            Self::Collision => "collision",
            Self::Gates => "gates",
            Self::Outlines => "outlines",
            Self::SoftCollisions => "soft",
            Self::Footprints => "footprints",
            Self::Platforms => "platforms",
            Self::Pipes => "pipes",
            Self::EfLines => "formation",
            Self::DockingLines => "docking",
            Self::ArrowEmitters => "arrows",
            Self::ActionVfx => "actionfx",
            Self::FileRefs => "attached",
            Self::Emitters => "emitters",
            Self::Bounds => "bounds",
            Self::Flag => "flag",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        KINDS.iter().copied().find(|k| k.key() == key)
    }

    fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// Which buildings the overlay is drawn for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TechScope {
    /// Every building within `TechSettings::distance` of the camera.
    All,

    /// The selected buildings (a selected layer or group: the buildings in it).
    Selected,
}

/// The view settings of the building technology overlays (the chip's popup).
#[derive(Clone, Debug, PartialEq)]
pub struct TechSettings {
    /// A bit per [`TechKind`].
    pub kinds: u32,
    pub scope: TechScope,

    /// The range of `TechScope::All`, metres from the camera.
    pub distance: f32,

    /// Drawn over the buildings (else hidden behind what is in front).
    pub xray: bool,

    /// The platforms' fill opacity.
    pub fill: f32,

    /// The most destroyed state of every piece instead of the one the building shows (TEd's `force_show_highest_destruct_level`).
    pub highest: bool,

    /// Mark the buildings whose footprints overlap (TEd's `detect_building_collisions`).
    pub detect: bool,
}

impl Default for TechSettings {
    fn default() -> Self {
        Self { kinds: 0, scope: TechScope::All, distance: 150.0, xray: true, fill: 0.25, highest: false, detect: false }
    }
}

impl TechSettings {
    pub fn on(&self, kind: TechKind) -> bool {
        self.kinds & kind.bit() != 0
    }

    pub fn set(&mut self, kind: TechKind, on: bool) {
        if on {
            self.kinds |= kind.bit();
        } else {
            self.kinds &= !kind.bit();
        }
    }

    /// Every kind on or off.
    pub fn set_all(&mut self, on: bool) {
        self.kinds = if on { KINDS.iter().fold(0, |bits, k| bits | k.bit()) } else { 0 };
    }

    /// Something is to be drawn.
    pub fn any(&self) -> bool {
        self.kinds != 0 || self.detect
    }
}

/// What the last rebuild drew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TechStats {
    pub buildings: usize,
    pub lines: usize,

    /// Pairs of buildings whose footprints overlap (with `TechSettings::detect`).
    pub collisions: usize,

    /// The line limit was reached: the buildings farthest from the camera are left out.
    pub capped: bool,
}

// ---- the file

/// One thing to draw, in the frame of the piece (or building) it is in.
#[derive(Clone, Debug)]
enum Shape {
    Lines {
        pts: Vec<Float3>,
        closed: bool,
    },

    /// Pairs of points.
    Segments(Vec<Float3>),

    /// A triangle fan from the first point.
    Fill(Vec<Float3>),

    /// A marker with the axes of a frame, this long (a diamond in the kind's colour too from 1.5).
    Axes(Float4x4, f32),
    Box(Float3, Float3),
    BoxAt(Float4x4, Float3),
    Circle {
        at: Float4x4,
        radius: f32,
        height: f32,
    },
}

#[derive(Clone, Debug)]
struct Item {
    kind: TechKind,
    rgb: [f32; 3],
    shape: Shape,
}

/// A piece's destruction state.
#[derive(Clone, Debug, Default)]
struct TechLevel {
    index: u32,
    items: Vec<Item>,

    /// The collision outlines (else the state's box as a rectangle): what the collision detection compares.
    rings: Vec<Vec<Float3>>,

    /// The platforms (their corners, and whether each is a ground one: `is_ground`), and the plain collision outlines (named with neither
    /// "outline" nor "gate": those the game cuts into the ground's triangulation corner for corner), for the bridge check (`bridges.rs`).
    platforms: Vec<(Vec<Float3>, bool)>,
    plain_outlines: Vec<Vec<Float3>>,

    /// The formation lines men shoot from (start, end, facing): [`FIRING_ACTIONS`].
    firing: Vec<(Float3, Float3, Float3)>,
}

/// The formation lines' actions whose men shoot from them (rpfm's `EFLineType`): the walls' rows, the crenels, the windows. `Overflow`
/// rows wait behind them.
pub const FIRING_ACTIONS: [&str; 7] =
    ["LowWall", "HighWall", "Window", "CrenelLeftOuter", "CrenelLeftInner", "CrenelRightInner", "CrenelRightOuter"];

/// A firing position's line in the world: where it runs, which way its men face (x, z), and the element it belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FiringLine {
    pub a: Float3,
    pub b: Float3,
    pub facing: [f32; 2],
    pub elem: usize,
}

/// A building's (or a generated piece's) walkable surfaces in the world, at the states its pieces show: its platforms (corners, ground
/// or not) and its plain collision outlines.
#[derive(Clone, Debug, Default)]
pub(crate) struct WalkSurfaces {
    pub key: String,
    pub platforms: Vec<(Vec<Float3>, bool)>,
    pub outlines: Vec<Vec<Float3>>,
}

#[derive(Clone, Debug)]
struct TechPiece {
    /// Lower case (`piece01`).
    name: String,
    local: Float4x4,
    levels: Vec<TechLevel>,
}

/// A building's logic file as shapes.
#[derive(Clone, Debug, Default)]
pub(crate) struct TechModel {
    pieces: Vec<TechPiece>,

    /// The building's own: its box and its flag.
    building: Vec<Item>,
}

fn pipe_rgb(kind: &str) -> [f32; 3] {
    if kind.contains("Ladder") || kind.contains("Rope") {
        [0.2, 0.9, 0.85]
    } else if kind.contains("Stair") {
        [0.4, 0.95, 0.3]
    } else if kind.contains("Door") || kind.contains("Teleport") {
        [0.8, 0.45, 1.0]
    } else if kind.contains("Jump") {
        [1.0, 0.95, 0.3]
    } else {
        [0.85, 0.85, 0.9]
    }
}

fn ef_rgb(action: &str) -> [f32; 3] {
    if action.starts_with("Crenel") {
        [1.0, 0.35, 0.3]
    } else if action == "LowWall" || action == "HighWall" {
        [1.0, 0.8, 0.2]
    } else if action == "Window" {
        [0.5, 0.8, 1.0]
    } else if action == "EntranceDefense" {
        [1.0, 0.55, 0.15]
    } else if action.contains("Engine") {
        [0.8, 0.5, 1.0]
    } else {
        [0.65, 0.65, 0.7]
    }
}

fn p3(q: &Point3d) -> Float3 {
    Float3::new(*q.x(), *q.y(), *q.z())
}

fn cube(c: &Cube) -> Option<(Float3, Float3)> {
    let (lo, hi) = (Float3::new(*c.min_x(), *c.min_y(), *c.min_z()), Float3::new(*c.max_x(), *c.max_y(), *c.max_z()));
    (hi.x >= lo.x && hi.y >= lo.y && hi.z >= lo.z && (hi.x > lo.x || hi.y > lo.y || hi.z > lo.z)).then_some((lo, hi))
}

/// The edges of a collision mesh's triangles, each once.
fn mesh_edges(c: &Collision3d) -> Vec<Float3> {
    let verts: Vec<Float3> = c.vertices().iter().map(p3).collect();
    let (mut seen, mut out) = (HashSet::new(), vec![]);
    for t in c.triangles() {
        let idx = [*t.vertex_1(), *t.vertex_2(), *t.vertex_3()].map(|i| usize::try_from(i).ok().filter(|&i| i < verts.len()));
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let (Some(i), Some(j)) = (idx[a], idx[b]) else { continue };
            if seen.insert((i.min(j), i.max(j))) {
                out.push(verts[i]);
                out.push(verts[j]);
            }
        }
    }

    out
}

fn parse_level(d: &Destruct) -> TechLevel {
    let mut level = TechLevel { index: *d.index(), ..Default::default() };
    let mut push = |kind: TechKind, rgb: Option<[f32; 3]>, shape: Shape| {
        level.items.push(Item { kind, rgb: rgb.unwrap_or_else(|| kind.info().rgb), shape })
    };

    let hull = mesh_edges(d.collision_3d());
    if !hull.is_empty() {
        push(TechKind::Collision, None, Shape::Segments(hull));
    }

    for g in d.gates() {
        for c in [g.collision_1(), g.collision_2()] {
            let edges = mesh_edges(c);
            if !edges.is_empty() {
                push(TechKind::Gates, None, Shape::Segments(edges));
            }
        }
    }

    let (mut rings, mut platforms, mut plain_outlines) = (vec![], vec![], vec![]);
    for o in d.collision_outlines() {
        let pts: Vec<Float3> = o.vertices().outline().iter().map(p3).collect();
        let name = o.name().to_ascii_lowercase();
        if pts.len() >= 2 && !name.contains("outline") && !name.contains("gate") {
            plain_outlines.push(pts.clone());
        }

        if pts.len() >= 2 {
            if pts.len() >= 3 {
                rings.push(pts.clone());
            }

            push(TechKind::Outlines, None, Shape::Lines { pts, closed: true });
        }
    }

    for ring in d.footprints() {
        let pts: Vec<Float3> = ring.iter().map(|q| Float3::new(*q.vertex().x(), 0.05, *q.vertex().y())).collect();
        if pts.len() >= 2 {
            push(TechKind::Footprints, None, Shape::Lines { pts, closed: true });
        }
    }

    for s in d.soft_collisions() {
        let (radius, height) = (*s.radius_height().x(), *s.radius_height().y());
        if radius > 0.0 {
            push(TechKind::SoftCollisions, None, Shape::Circle { at: matrix_of(s.transform()), radius, height });
        }
    }

    for p in d.platforms() {
        let pts: Vec<Float3> = p.vertices().outline().iter().map(p3).collect();
        if pts.len() < 3 {
            continue;
        }

        // The platform flags (docs/re/platforms_and_bridges.md): disabled grey,
        // ground green, the others blue.
        let rgb = if *p.disabled() {
            [0.55, 0.55, 0.55]
        } else if *p.is_ground() {
            [0.3, 0.9, 0.4]
        } else {
            [0.3, 0.55, 1.0]
        };

        platforms.push((pts.clone(), *p.is_ground()));
        push(TechKind::Platforms, Some(rgb), Shape::Fill(pts.clone()));
        push(TechKind::Platforms, Some(rgb), Shape::Lines { pts, closed: true });
    }

    for p in d.pipes() {
        let pts: Vec<Float3> = p.line().outline().iter().map(p3).collect();
        if pts.len() >= 2 {
            push(TechKind::Pipes, Some(pipe_rgb(&format!("{:?}", p.line_type()))), Shape::Lines { pts, closed: false });
        }
    }

    for l in d.ef_lines() {
        let (a, b, dir) = (p3(l.start()), p3(l.end()), p3(l.direction()));
        let mid = (a + b) * 0.5;
        let action = format!("{:?}", l.action());
        push(TechKind::EfLines, Some(ef_rgb(&action)), Shape::Segments(vec![a, b, mid, mid + dir * 1.5]));
        if FIRING_ACTIONS.contains(&action.as_str()) {
            level.firing.push((a, b, dir));
        }
    }

    for l in d.docking_lines() {
        let pt = |v: &Point2d| Float3::new(*v.x(), 0.2, *v.y());
        let (a, b) = (pt(l.start()), pt(l.end()));
        let (mid, dir) = ((a + b) * 0.5, Float3::new(*l.direction().x(), 0.0, *l.direction().y()));
        push(TechKind::DockingLines, None, Shape::Segments(vec![a, b, mid, mid + dir * 1.5]));
    }

    for e in d.arrow_emitters() {
        push(TechKind::ArrowEmitters, None, Shape::Axes(matrix_of(e.transform()), 1.5));
    }

    for v in d.incendiary_points_1().iter().chain(d.incendiary_points_2()) {
        push(TechKind::ActionVfx, None, Shape::Axes(matrix_of(v.matrix_1()), 1.2));
    }

    for f in d.file_refs() {
        push(TechKind::FileRefs, None, Shape::Axes(matrix_of(f.transform()), 2.0));
    }

    if let Some((lo, hi)) = cube(d.extents()) {
        push(TechKind::Bounds, Some([0.55, 0.55, 0.6]), Shape::Box(lo, hi));
        if rings.is_empty() {
            rings.push(vec![
                Float3::new(lo.x, lo.y, lo.z),
                Float3::new(hi.x, lo.y, lo.z),
                Float3::new(hi.x, lo.y, hi.z),
                Float3::new(lo.x, lo.y, hi.z),
            ]);
        }
    }

    level.rings = rings;
    level.platforms = platforms;
    level.plain_outlines = plain_outlines;
    level
}

fn parse(bytes: &[u8]) -> Result<TechModel, String> {
    let parsed = Cs2Parsed::decode(&mut Cursor::new(bytes), &Some(DecodeableExtraData::default())).map_err(|e| e.to_string())?;
    let mut model = TechModel::default();
    if let Some((lo, hi)) = cube(parsed.bounding_box()) {
        model.building.push(Item { kind: TechKind::Bounds, rgb: [1.0, 1.0, 1.0], shape: Shape::Box(lo, hi) });
    }

    let at = matrix_of(parsed.ui_flag().transform());
    let rgb = TechKind::Flag.info().rgb;
    model.building.push(Item { kind: TechKind::Flag, rgb, shape: Shape::Axes(at, 1.5) });
    let pole = [Float3::new(0.0, 0.0, 0.0), Float3::new(0.0, 6.0, 0.0)];
    model.building.push(Item { kind: TechKind::Flag, rgb, shape: Shape::Segments(pole.iter().map(|&p| at.transform_point(p)).collect()) });
    let cloth = [Float3::new(0.0, 6.0, 0.0), Float3::new(0.0, 4.5, 0.0), Float3::new(2.5, 5.25, 0.0)].map(|p| at.transform_point(p));
    model.building.push(Item { kind: TechKind::Flag, rgb, shape: Shape::Lines { pts: cloth.to_vec(), closed: true } });

    for p in parsed.pieces() {
        let mut levels: Vec<TechLevel> = p.destructs().iter().map(parse_level).collect();
        levels.sort_by_key(|l| l.index);
        model.pieces.push(TechPiece { name: p.name().to_lowercase(), local: matrix_of(p.node_transform()), levels });
    }

    Ok(model)
}

/// How many shapes of each kind (in the order of [`KINDS`]) a logic file holds, over every piece and every state, and how many points they
/// hold in all: what the gate `tech_check` reports.
pub fn tech_counts(bytes: &[u8]) -> Result<([usize; 15], usize), String> {
    let model = parse(bytes)?;
    let (mut counts, mut points) = ([0; 15], 0);
    for item in model.building.iter().chain(model.pieces.iter().flat_map(|p| p.levels.iter().flat_map(|l| l.items.iter()))) {
        counts[item.kind as usize] += 1;
        points += match &item.shape {
            Shape::Lines { pts, .. } | Shape::Fill(pts) | Shape::Segments(pts) => pts.len(),
            _ => 1,
        };
    }

    Ok((counts, points))
}

/// The state of a piece to draw: the one numbered `want`, else the highest below it, else the first.
fn pick(levels: &[TechLevel], want: i64) -> Option<&TechLevel> {
    levels.iter().rev().find(|l| i64::from(l.index) <= want).or_else(|| levels.first())
}

// ---- drawing

fn emit(o: &mut Overlay, w: &Float4x4, item: &Item, fill: f32) {
    let col = |a: f32| overlay_colour(item.rgb[0], item.rgb[1], item.rgb[2], a);
    let line = col(1.0);
    match &item.shape {
        Shape::Lines { pts, closed } => {
            let p: Vec<Float3> = pts.iter().map(|&q| w.transform_point(q)).collect();
            o.polygon_outline(&p, *closed, line);
        }

        Shape::Segments(pts) => {
            for pair in pts.as_chunks::<2>().0 {
                o.line(w.transform_point(pair[0]), w.transform_point(pair[1]), line);
            }
        }

        Shape::Fill(pts) => {
            if fill > 0.0 {
                let p: Vec<Float3> = pts.iter().map(|&q| w.transform_point(q)).collect();
                for k in 1..p.len().saturating_sub(1) {
                    o.triangle(p[0], p[k], p[k + 1], col(fill));
                }
            }
        }

        Shape::Axes(at, size) => {
            let m = *w * *at;
            let (c, r) = (m.transform_point(Float3::default()), size * 0.3);
            let tip = |x: f32, y: f32, z: f32| m.transform_point(Float3::new(x, y, z));

            // The small markers (the action effects: some buildings have hundreds) are the axes alone; the others have a diamond too.
            if *size >= 1.5 {
                let ring = [tip(r, 0.0, 0.0), tip(-r, 0.0, 0.0), tip(0.0, r, 0.0), tip(0.0, -r, 0.0), tip(0.0, 0.0, r), tip(0.0, 0.0, -r)];
                for i in 0..6 {
                    for j in i + 1..6 {
                        if i / 2 != j / 2 {
                            o.line(ring[i], ring[j], line);
                        }
                    }
                }
            }

            o.line(c, tip(*size, 0.0, 0.0), overlay_colour(1.0, 0.25, 0.25, 1.0));
            o.line(c, tip(0.0, *size, 0.0), overlay_colour(0.3, 1.0, 0.3, 1.0));
            o.line(c, tip(0.0, 0.0, *size), overlay_colour(0.35, 0.5, 1.0, 1.0));
        }

        Shape::Box(lo, hi) => o.box_wire_transformed(w, *lo, *hi, line),
        Shape::BoxAt(at, half) => o.box_wire_transformed(&(*w * *at), -*half, *half, line),
        Shape::Circle { at, radius, height } => {
            let m = *w * *at;
            let ring = |y: f32| -> Vec<Float3> {
                (0..16)
                    .map(|k| {
                        let a = k as f32 * std::f32::consts::TAU / 16.0;
                        m.transform_point(Float3::new(a.cos() * radius, y, a.sin() * radius))
                    })
                    .collect()
            };
            let (base, top) = (ring(0.0), ring(*height));
            o.polygon_outline(&base, true, line);
            o.polygon_outline(&top, true, line);
            for k in (0..16).step_by(4) {
                o.line(base[k], top[k], line);
            }
        }
    }
}

// ---- the collision test

fn inside(p: [f32; 2], ring: &[[f32; 2]]) -> bool {
    let mut odd = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            odd = !odd;
        }

        j = i;
    }

    odd
}

/// The distance from a point to a segment.
fn seg_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (d, e) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 > 1e-12 { ((e[0] * d[0] + e[1] * d[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (e[0] - d[0] * t).hypot(e[1] - d[1] * t)
}

/// Whether a point is inside a ring by more than the touching margin.
fn deep_inside(p: [f32; 2], ring: &[[f32; 2]]) -> bool {
    inside(p, ring) && (0..ring.len()).all(|i| seg_dist(p, ring[i], ring[(i + 1) % ring.len()]) > TOUCH)
}

/// Whether two segments cross, their ends clear of each other's line by more than the touching margin.
fn crosses(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let side = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0 && seg_dist(a, c, d).min(seg_dist(b, c, d)).min(seg_dist(c, a, b)).min(seg_dist(d, a, b)) > TOUCH
}

fn xz(ring: &[Float3]) -> Vec<[f32; 2]> {
    ring.iter().map(|p| [p.x, p.z]).collect()
}

fn centroid(ring: &[[f32; 2]]) -> [f32; 2] {
    let n = ring.len() as f32;
    [ring.iter().map(|p| p[0]).sum::<f32>() / n, ring.iter().map(|p| p[1]).sum::<f32>() / n]
}

/// Whether two footprints overlap: an edge of one crosses an edge of the other, or a corner (or the middle) of one is well inside the other.
/// The middle is what finds two that coincide (a building put twice on the same place), where no corner is inside and no edge crosses.
fn rings_overlap(a: &[Vec<[f32; 2]>], b: &[Vec<[f32; 2]>]) -> bool {
    a.iter().any(|ra| {
        b.iter().any(|rb| {
            (0..ra.len()).any(|i| {
                let (p, q) = (ra[i], ra[(i + 1) % ra.len()]);
                (0..rb.len()).any(|j| crosses(p, q, rb[j], rb[(j + 1) % rb.len()]))
            }) || ra.iter().any(|&p| deep_inside(p, rb))
                || rb.iter().any(|&p| deep_inside(p, ra))
                || deep_inside(centroid(ra), rb)
                || deep_inside(centroid(rb), ra)
        })
    })
}

/// What [`Tile::wall_tech_check`] found on a wall.
#[derive(Clone, Debug, Default)]
pub struct WallTechReport {
    /// Stretches of the centre line no footprint covers: from, to (metres along the wall) and where it starts (x, z).
    pub gaps: Vec<(f64, f64, [f32; 2])>,

    /// Platforms over one another: the pieces (their indices), the area shared and where (x, y, z).
    pub stacked: Vec<(usize, usize, f32, [f32; 3])>,

    /// Formation line ends standing on no platform (x, y, z).
    pub loose_lines: Vec<[f32; 3]>,
}

/// The area two rings share on the ground (the second taken as convex: a platform strip).
fn overlap_area(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    let signed = |r: &[[f32; 2]]| {
        (0..r.len())
            .map(|i| {
                let (p, q) = (r[i], r[(i + 1) % r.len()]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum::<f32>()
            / 2.0
    };
    let turn = signed(b).signum();
    let mut out = a.to_vec();
    for i in 0..b.len() {
        let (c, d) = (b[i], b[(i + 1) % b.len()]);
        let keep = |p: [f32; 2]| turn * ((d[0] - c[0]) * (p[1] - c[1]) - (d[1] - c[1]) * (p[0] - c[0])) >= 0.0;
        let input = std::mem::take(&mut out);
        for k in 0..input.len() {
            let (p, q) = (input[k], input[(k + 1) % input.len()]);
            if keep(p) {
                out.push(p);
            }

            if keep(p) != keep(q) {
                let (dp, dq) = (
                    (d[0] - c[0]) * (p[1] - c[1]) - (d[1] - c[1]) * (p[0] - c[0]),
                    (d[0] - c[0]) * (q[1] - c[1]) - (d[1] - c[1]) * (q[0] - c[0]),
                );
                let t = dp / (dp - dq);
                out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }

        if out.len() < 3 {
            return 0.0;
        }
    }

    signed(&out).abs()
}

/// A building's footprint in the world: its rings (3D, for drawing) and the box around them.
struct Foot {
    elem: usize,
    rings: Vec<Vec<Float3>>,
    lo: [f32; 2],
    hi: [f32; 2],
    centre: Float3,
}

// ---- the tile

pub(crate) struct TechState {
    /// Everything changed (the settings, the selection, the shown types, the models): every building is made again at the next update.
    pub(crate) dirty: bool,

    /// The buildings that changed since (moved, edited): made again at the next update.
    changed: HashSet<usize>,
    models: HashMap<String, Option<Arc<TechModel>>>,
    metas: HashMap<String, Option<Arc<Vec<MetaEffect>>>>,

    /// Each building's lines and triangles, in the world (None: it has no logic file).
    built: HashMap<usize, Option<Arc<Overlay>>>,

    /// The overlay's entities: one per map cell with the buildings in it (sorted), and the overlapping buildings' (0: none).
    cells: HashMap<(i32, i32), (EntityId, Vec<usize>)>,
    collisions: EntityId,

    /// Drawn at least once since the last reset (an empty overlay has no entity).
    live: bool,

    /// Where the camera was at the last rebuild.
    eye: Float3,
    selection: Vec<usize>,
    stats: TechStats,
}

impl Default for TechState {
    fn default() -> Self {
        Self {
            dirty: true,
            changed: HashSet::new(),
            models: HashMap::new(),
            metas: HashMap::new(),
            built: HashMap::new(),
            cells: HashMap::new(),
            collisions: 0,
            live: false,
            eye: Float3::new(1e30, 1e30, 1e30),
            selection: vec![],
            stats: TechStats::default(),
        }
    }
}

/// What a building shows: its frame, its logic file, and the pieces placed.
struct Placed {
    world: Float4x4,
    model: Arc<TechModel>,

    /// (the piece's frame, its index in the logic file, the state wanted).
    pieces: Vec<(Float4x4, usize, i64)>,

    /// (the piece's frame, the model file it shows) for the emitters.
    files: Vec<(Float4x4, String)>,
}

fn is_group(kind: &str) -> bool {
    matches!(kind, "LayerInstance" | "UserInstanceGroup" | "INSTANCE_GROUP" | "LAYER_INSTANCE_GROUP")
}

impl Tile {
    pub fn tech_stats(&self) -> TechStats {
        self.tech.stats
    }

    /// The settings changed: drawn again at the next update.
    pub fn tech_changed(&mut self) {
        self.tech.dirty = true;
    }

    /// A procedural wall's preview pieces changed: its overlay is made again.
    pub(crate) fn tech_wall_changed(&mut self, elem: usize) {
        self.tech.changed.insert(elem);
    }

    /// A building's files are gone (a wall preview's piece): its logic file is read again if it comes back.
    pub(crate) fn tech_forget(&mut self, key: &str) {
        self.tech.models.remove(key);
    }

    /// Forgets the entities (the scene they were in is gone).
    pub(crate) fn reset_tech(&mut self) {
        self.tech.cells.clear();
        self.tech.collisions = 0;
        self.tech.live = false;
        self.tech.dirty = true;
    }

    /// Forgets what was read of the buildings whose files changed.
    pub(crate) fn forget_tech(&mut self, changed: &dyn Fn(&str) -> bool) {
        self.tech.models.retain(|k, _| !changed(k));
        self.tech.metas.clear();
        self.tech.built.clear();
        self.tech.dirty = true;
    }

    /// An element moved or was edited: a building's own overlay is made again; anything else (a group, a layer: what is in it moved too)
    /// makes every building's again.
    pub(crate) fn tech_element_changed(&mut self, elem: usize) {
        if elem < self.tscene().doc().elements().len() && self.tscene().type_of(elem) == "BUILDING_INSTANCE" {
            self.tech.changed.insert(elem);
        } else if !self.is_instance(elem) {
            self.tech.dirty = true;
        }
    }

    /// The elements were renumbered: what is kept by element follows.
    pub(crate) fn tech_shifted(&mut self, map: &super::shift::ElementMap) {
        map.keys(&mut self.tech.built);
        map.set(&mut self.tech.changed);
        for (_, members) in self.tech.cells.values_mut() {
            *members = members.iter().filter_map(|&e| map.map(e)).collect();
        }

        self.tech.selection = self.tech.selection.iter().filter_map(|&e| map.map(e)).collect();
    }

    /// Takes the overlay's entities off the scene (one logged removal, not a change of everything).
    fn remove_tech_entities(&mut self, scene: &mut RenderScene) {
        let mut ids: Vec<EntityId> = self.tech.cells.drain().map(|(_, (id, _))| id).collect();
        ids.extend((self.tech.collisions != 0).then_some(self.tech.collisions));
        self.tech.collisions = 0;
        scene.remove_ranges(&ids.into_iter().map(|id| id..id + 1).collect::<Vec<_>>());
    }

    /// A building's overlay, in the world: its logic file's shapes at the states its pieces show, its emitters. None without a logic file.
    fn tech_building(&mut self, e: usize, s: &TechSettings) -> Option<Overlay> {
        if self.is_wall(e) || self.is_road(e) {
            return self.tech_wall(e, s);
        }

        let placed = self.tech_placed(e, s.highest)?;
        let mut o = Overlay { depth_test: !s.xray, pickable: false, ..Default::default() };
        let collision_bits = TechKind::Collision.bit() | TechKind::Gates.bit();
        for item in placed.model.building.iter().filter(|i| s.on(i.kind)) {
            self.emit_item(&mut o, &self.lifted_with(e, placed.world), item, s.fill);
        }

        let force = self.piece_props.iter().any(|(&(el, _), p)| el == e && p.show_collision);
        for &(w, i, want) in &placed.pieces {
            let piece = &placed.model.pieces[i];
            let Some(level) = pick(&piece.levels, want) else { continue };
            let frame = self.lifted_with(e, w * piece.local);
            for item in level.items.iter().filter(|i| s.on(i.kind) || (force && collision_bits & i.kind.bit() != 0)) {
                self.emit_item(&mut o, &frame, item, s.fill);
            }
        }

        if s.on(TechKind::Emitters) {
            let meta_plays = self.meta_effects_play();
            for (w, file) in &placed.files {
                let w = self.lifted_with(e, *w);
                let (metas, emitters) = (self.tech_meta(file), self.logic_emitters(file));
                let metas = metas.iter().flat_map(|m| m.iter()).map(|fx| (fx, meta_plays && shown_effect(fx, false)));
                for (fx, playing) in metas.chain(emitters.iter().flat_map(|e| e.iter()).map(|fx| (fx, true))) {
                    let at = w * translation(Float3::new(fx.position[0], fx.position[1], fx.position[2])) * quat_matrix(fx.rotation);
                    let rgb = if playing { [0.4, 1.0, 0.5] } else { [0.75, 0.65, 0.25] };
                    let shape = match fx.volume {
                        Some(v) => Shape::BoxAt(at, Float3::new(v[0] * 0.5, v[1] * 0.5, v[2] * 0.5)),
                        None => Shape::Axes(at, 1.2),
                    };

                    emit(&mut o, &Float4x4::IDENTITY, &Item { kind: TechKind::Emitters, rgb, shape }, s.fill);
                }
            }
        }

        Some(o)
    }

    /// An item drawn: a footprint laid on the ground under it (its file has no heights: the game lays it on the terrain; drawn at the
    /// piece's base it floated inside a wall whose foot reaches down a hill, and stepped where the wall's level changes; user
    /// 2026-11-05), anything else as it is.
    fn emit_item(&self, o: &mut Overlay, frame: &Float4x4, item: &Item, fill: f32) {
        let Shape::Lines { pts, closed } = &item.shape else {
            emit(o, frame, item, fill);
            return;
        };

        if item.kind != TechKind::Footprints || pts.len() < 2 {
            emit(o, frame, item, fill);
            return;
        }

        let world = pts.iter().map(|&q| frame.transform_point(q)).collect::<Vec<_>>();
        let ground = |x: f32, z: f32| self.terrain_height(x, z) + self.context_lift(x, z) + FOOT_LIFT;
        let n = if *closed { world.len() } else { world.len() - 1 };
        let mut draped = vec![];
        for i in 0..n {
            let (a, b) = (world[i], world[(i + 1) % world.len()]);
            let steps = ((b.x - a.x).hypot(b.z - a.z) / FOOT_STEP).ceil().max(1.0) as usize;
            for k in 0..steps {
                let t = k as f32 / steps as f32;
                let (x, z) = (a.x + (b.x - a.x) * t, a.z + (b.z - a.z) * t);
                draped.push(Float3::new(x, ground(x, z), z));
            }
        }

        if !*closed && let Some(&last) = world.last() {
            draped.push(Float3::new(last.x, ground(last.x, last.z), last.z));
        }

        emit(o, &Float4x4::IDENTITY, &Item { kind: item.kind, rgb: item.rgb, shape: Shape::Lines { pts: draped, closed: *closed } }, fill);
    }

    /// A wall's or a road's generated buildings (a wall's pieces, a road's bridges' pieces): each one's frame and key.
    pub(crate) fn generated_buildings(&self, e: usize) -> Vec<(Float4x4, String)> {
        if self.is_road(e) { self.road_buildings(e) } else { self.wall_preview.wall_buildings(e).to_vec() }
    }

    /// A procedural wall's (or a road's bridges') overlay: its preview pieces' logic files (made with them), each piece at its frame and intact. None before its
    /// pieces are made.
    fn tech_wall(&mut self, e: usize, s: &TechSettings) -> Option<Overlay> {
        let pieces = self.generated_buildings(e);
        let mut o = Overlay { depth_test: !s.xray, pickable: false, ..Default::default() };
        let mut any = false;
        for (world, key) in pieces {
            let Some(model) = self.tech_model(&key) else { continue };
            any = true;
            let world = self.on_context_lf(world);
            for item in model.building.iter().filter(|i| s.on(i.kind)) {
                self.emit_item(&mut o, &world, item, s.fill);
            }

            for piece in &model.pieces {
                let Some(level) = pick(&piece.levels, if s.highest { i64::MAX } else { 0 }) else { continue };
                let frame = world * piece.local;
                for item in level.items.iter().filter(|i| s.on(i.kind)) {
                    self.emit_item(&mut o, &frame, item, s.fill);
                }
            }
        }

        any.then_some(o)
    }

    /// A procedural wall's pieces checked together, in the world: the spots along the wall no piece's footprint covers, the platforms of
    /// the walkway that lie over one another, and the formation lines whose ends stand on no platform. None before its pieces are made.
    pub fn wall_tech_check(&mut self, e: usize) -> Option<WallTechReport> {
        let pieces = self.generated_buildings(e);
        if pieces.is_empty() {
            return None;
        }

        // Every piece's shapes, intact, in the world.
        let (mut platforms, mut feet, mut lines) = (vec![], vec![], vec![]);
        for (k, (world, key)) in pieces.iter().enumerate() {
            let Some(model) = self.tech_model(key) else { continue };
            for piece in &model.pieces {
                let Some(level) = pick(&piece.levels, 0) else { continue };
                let frame = *world * piece.local;
                for item in &level.items {
                    match (&item.kind, &item.shape) {
                        (TechKind::Platforms, Shape::Fill(pts)) => {
                            platforms.push((k, pts.iter().map(|&q| frame.transform_point(q)).collect::<Vec<_>>()))
                        }
                        (TechKind::Footprints, Shape::Lines { pts, .. }) => {
                            feet.push(xz(&pts.iter().map(|&q| frame.transform_point(q)).collect::<Vec<_>>()))
                        }
                        (TechKind::EfLines, Shape::Segments(pts)) if pts.len() >= 2 => {
                            lines.push((frame.transform_point(pts[0]), frame.transform_point(pts[1])))
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut report = WallTechReport::default();

        // Along the wall, at its samples: covered when a point across the wall, within 6 m of the centre line either side, is in a
        // footprint (a footprint lies on one side of the centre line or across it; at a corner the sample's direction is the corner's).
        if let Some(layout) = self.wall_layout(e) {
            let u = self.unit();
            let mut open: Option<(f64, [f32; 2])> = None;
            for sm in &layout.plan.samples {
                let p = [(sm.centre[0] / u) as f32, (sm.centre[1] / u) as f32];
                let across = [-sm.dir[1] as f32, sm.dir[0] as f32];
                let in_foot =
                    |q: [f32; 2]| feet.iter().any(|r| inside(q, r) || (0..r.len()).any(|i| seg_dist(q, r[i], r[(i + 1) % r.len()]) < 0.05));
                // A corner's tip lies outside the footprints by their margin from the outer face, more along the bisector.
                let at_corner = layout.plan.corners.iter().any(|&(s, _)| (sm.s - s).abs() < 2.0 * u);
                let covered = at_corner
                    || [0.0f32, 1.0, -1.0, 2.5, -2.5, 4.0, -4.0, 6.0, -6.0]
                        .iter()
                        .any(|&d| in_foot([p[0] + across[0] * d, p[1] + across[1] * d]));
                match (covered, &open) {
                    (false, None) => open = Some((sm.s / u, p)),
                    (true, Some((s0, at))) => {
                        report.gaps.push((*s0, sm.s / u, *at));
                        open = None;
                    }
                    _ => {}
                }
            }

            if let Some((s0, at)) = open {
                report.gaps.push((s0, layout.plan.samples.last().map_or(s0, |sm| sm.s / u), at));
            }
        }

        // Platforms over one another: their ground shapes overlap (more than a sliver) less than a man's height apart.
        for i in 0..platforms.len() {
            for j in i + 1..platforms.len() {
                let (a, b) = (&platforms[i].1, &platforms[j].1);
                let shared = overlap_area(&xz(a), &xz(b));
                if shared < 0.1 {
                    continue;
                }

                let mean = |r: &[Float3]| r.iter().map(|q| q.y).sum::<f32>() / r.len() as f32;
                if (mean(a) - mean(b)).abs() < 2.0 {
                    let c = centroid(&xz(a));
                    report.stacked.push((platforms[i].0, platforms[j].0, shared, [c[0], mean(a), c[1]]));
                }
            }
        }

        // Formation lines' ends: on a platform (within a few centimetres, up to half a metre above or under it).
        let on_platform = |p: Float3| {
            platforms.iter().any(|(_, r)| {
                let g = xz(r);
                let ys = r.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q.y), hi.max(q.y)));
                p.y >= ys.0 - 0.5
                    && p.y <= ys.1 + 0.5
                    && (inside([p.x, p.z], &g) || (0..g.len()).any(|i| seg_dist([p.x, p.z], g[i], g[(i + 1) % g.len()]) < 0.05))
            })
        };
        for (a, b) in &lines {
            for p in [*a, *b] {
                if !on_platform(p) {
                    report.loose_lines.push([p.x, p.y, p.z]);
                }
            }
        }

        Some(report)
    }

    /// A building's walkable surfaces in the world (`WalkSurfaces`): a placed building's at the states its pieces show, a procedural wall's or
    /// a road's generated pieces each on its own, intact. Empty without a logic file.
    pub(crate) fn walk_surfaces(&mut self, e: usize) -> Vec<WalkSurfaces> {
        let world_of = |frame: &Float4x4, level: &TechLevel| {
            let w = |r: &Vec<Float3>| r.iter().map(|&q| frame.transform_point(q)).collect::<Vec<_>>();
            (level.platforms.iter().map(|(r, g)| (w(r), *g)).collect::<Vec<_>>(), level.plain_outlines.iter().map(w).collect::<Vec<_>>())
        };

        if self.is_wall(e) || self.is_road(e) {
            let mut out = vec![];
            for (world, key) in self.generated_buildings(e) {
                let Some(model) = self.tech_model(&key) else { continue };
                let mut s = WalkSurfaces { key, ..Default::default() };
                for piece in &model.pieces {
                    let Some(level) = pick(&piece.levels, 0) else { continue };
                    let (p, o) = world_of(&(world * piece.local), level);
                    s.platforms.extend(p);
                    s.outlines.extend(o);
                }

                out.push(s);
            }

            return out;
        }

        let Some(placed) = self.tech_placed(e, false) else { return vec![] };
        let key = self.tscene().get(e, "key").unwrap_or_default().to_lowercase();
        let mut s = WalkSurfaces { key, ..Default::default() };
        for &(w, i, want) in &placed.pieces {
            let piece = &placed.model.pieces[i];
            let Some(level) = pick(&piece.levels, want) else { continue };
            let (p, o) = world_of(&(w * piece.local), level);
            s.platforms.extend(p);
            s.outlines.extend(o);
        }

        vec![s]
    }

    /// The firing positions of the shown buildings and walls (their pieces at the states they show; a procedural wall's intact), in the
    /// world.
    pub fn firing_lines(&mut self) -> Vec<FiringLine> {
        let mut out = vec![];
        let mut add = |frame: &Float4x4, level: &TechLevel, elem: usize| {
            for &(a, b, dir) in &level.firing {
                let (wa, wb) = (frame.transform_point(a), frame.transform_point(b));
                let d = frame.transform_point(a + dir) - wa;
                out.push(FiringLine { a: wa, b: wb, facing: [d.x, d.z], elem });
            }
        };

        for e in self.instances.clone() {
            if !self.shown(e) {
                continue;
            }

            if self.is_wall(e) || self.is_road(e) {
                for (world, key) in self.generated_buildings(e) {
                    let Some(model) = self.tech_model(&key) else { continue };
                    for piece in &model.pieces {
                        if let Some(level) = pick(&piece.levels, 0) {
                            add(&(world * piece.local), level, e);
                        }
                    }
                }
            } else if self.tscene().type_of(e) == "BUILDING_INSTANCE"
                && let Some(placed) = self.tech_placed(e, false)
            {
                for &(w, i, want) in &placed.pieces {
                    if let Some(level) = pick(&placed.model.pieces[i].levels, want) {
                        add(&(w * placed.model.pieces[i].local), level, e);
                    }
                }
            }
        }

        out
    }

    /// The selection, from the highlight: the overlay of the selected buildings follows it.
    pub(crate) fn tech_selection(&mut self, selected: &[usize]) {
        if self.tech.selection != selected {
            self.tech.selection = selected.to_vec();
            self.tech.dirty |= self.display.tech.scope == TechScope::Selected;
        }
    }

    fn tech_model(&mut self, key: &str) -> Option<Arc<TechModel>> {
        if let Some(m) = self.tech.models.get(key) {
            return m.clone();
        }

        let path = format!("rigidmodels/buildings/{key}/{key}_tech.cs2.parsed");
        let found =
            self.files.as_deref().filter(|f| f.exists(&path)).and_then(|f| f.read(&path).ok()).and_then(|bytes| match parse(&bytes) {
                Ok(m) => Some(Arc::new(m)),
                Err(error) => {
                    log::warn(format!("{path}: {error} (its technology is not drawn)"));
                    None
                }
            });

        self.tech.models.insert(key.to_owned(), found.clone());
        found
    }

    fn tech_meta(&mut self, file: &str) -> Option<Arc<Vec<MetaEffect>>> {
        if let Some(m) = self.tech.metas.get(file) {
            return m.clone();
        }

        let path = format!("{}.meta", file.strip_suffix(".rigid_model_v2").unwrap_or(file));
        let found = self
            .files
            .as_deref()
            .filter(|f| f.exists(&path))
            .and_then(|f| f.read(&path).ok())
            .and_then(|bytes| meta_effects(&bytes))
            .filter(|e| !e.is_empty())
            .map(Arc::new);
        self.tech.metas.insert(file.to_owned(), found.clone());
        found
    }

    /// The buildings the overlay is for, the nearest first.
    fn tech_candidates(&self, eye: Float3, s: &TechSettings) -> Vec<usize> {
        if self.display.hidden_types.contains("BUILDING_INSTANCE") {
            return vec![];
        }

        let building = |e: usize| self.tscene().type_of(e) == "BUILDING_INSTANCE";
        // A procedural wall is as far as its nearest piece (it can be long).
        let wall_distance = |e: usize| {
            self.generated_buildings(e)
                .iter()
                .map(|(w, _)| {
                    let d = w.transform_point(Float3::new(0.0, 0.0, 0.0)) - eye;
                    dot(d, d).sqrt()
                })
                .fold(f32::MAX, f32::min)
        };
        let mut walls = self.wall_preview.shown_walls();
        walls.extend(self.roads_with_buildings());
        let mut found: Vec<(f32, usize)> = match s.scope {
            TechScope::All => self
                .instances
                .iter()
                .copied()
                .filter(|&e| building(e) && self.shown(e))
                .filter_map(|e| {
                    let d = self.world_position(e) - eye;
                    let d = dot(d, d).sqrt();
                    (d <= s.distance + self.marker_radius(e)).then_some((d, e))
                })
                .chain(walls.iter().copied().filter(|&e| self.shown(e)).map(|e| (wall_distance(e), e)).filter(|&(d, _)| d <= s.distance))
                .collect(),
            TechScope::Selected => {
                let groups: Vec<usize> = self
                    .tech
                    .selection
                    .iter()
                    .copied()
                    .filter(|&g| g < self.tscene().doc().elements().len() && is_group(self.tscene().type_of(g)))
                    .collect();
                let mut chosen: Vec<usize> =
                    self.tech.selection.iter().copied().filter(|&e| e < self.tscene().doc().elements().len() && building(e)).collect();
                if !groups.is_empty() {
                    chosen.extend(
                        self.instances
                            .iter()
                            .copied()
                            .filter(|&b| building(b) && groups.iter().any(|&g| self.tscene().is_descendant(b, g))),
                    );
                }

                chosen.extend(
                    walls
                        .iter()
                        .copied()
                        .filter(|&w| self.tech.selection.contains(&w) || groups.iter().any(|&g| self.tscene().is_descendant(w, g))),
                );
                chosen.sort_unstable();
                chosen.dedup();
                chosen
                    .into_iter()
                    .filter(|&e| self.shown(e))
                    .map(|e| {
                        if walls.contains(&e) {
                            return (wall_distance(e), e);
                        }

                        let d = self.world_position(e) - eye;
                        (dot(d, d).sqrt(), e)
                    })
                    .collect()
            }
        };

        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|f| f.1).collect()
    }

    /// What a building shows of its technology: the pieces it has, at the states it shows.
    fn tech_placed(&mut self, e: usize, highest: bool) -> Option<Placed> {
        let key = self.tscene().get(e, "key")?.to_lowercase();
        let tech = self.tech_model(&key)?;
        let world = self.world_matrix(e);
        let model: Option<BuildingModel> = self.model_of(e).filter(|m| m.ok).cloned();
        let want = |level: i64| if highest { i64::MAX } else { level };
        let (mut pieces, mut files, mut done) = (vec![], vec![], HashSet::new());
        let mut saved = 0;
        if let Some(m) = &model {
            saved = self.saved_destruction_level(e, m.levels);
            for (k, piece) in m.pieces.iter().enumerate() {
                let props = self.piece_props(e, k).cloned();
                let name = piece_name(piece);
                if let Some(n) = &name {
                    done.insert(n.clone());
                }

                if props.as_ref().is_some_and(|p| !p.visible) {
                    continue;
                }

                let level = props.as_ref().map_or(saved, |p| if p.destruction_level < 0 { saved } else { p.destruction_level });
                let levels = m.piece_levels.get(k).copied().unwrap_or(m.levels).max(1);
                let w = props.as_ref().map_or(world, |p| world * piece_local(p));
                files.push((w, self.piece_file(piece, want(level), levels)));
                if let Some(i) = name.and_then(|n| tech.pieces.iter().position(|p| p.name == n)) {
                    pieces.push((w, i, want(level)));
                }
            }
        }

        // The pieces the logic file has and no model shows (or all of them without a model): at the building's own frame.
        for (i, p) in tech.pieces.iter().enumerate() {
            if !done.contains(&p.name) {
                pieces.push((world, i, want(saved)));
            }
        }

        Some(Placed { world, model: tech, pieces, files })
    }

    /// A building's footprint in the world.
    fn tech_foot(&mut self, e: usize, highest: bool) -> Option<Foot> {
        let placed = self.tech_placed(e, highest)?;
        let mut rings: Vec<Vec<Float3>> = vec![];
        for &(w, i, want) in &placed.pieces {
            let piece = &placed.model.pieces[i];
            let frame = w * piece.local;
            let Some(level) = pick(&piece.levels, want) else { continue };
            rings.extend(level.rings.iter().map(|r| r.iter().map(|&p| frame.transform_point(p)).collect::<Vec<_>>()));
        }

        let all: Vec<Float3> = rings.iter().flatten().copied().collect();
        if all.is_empty() {
            return None;
        }

        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &all {
            (lo, hi) = ([lo[0].min(p.x), lo[1].min(p.z)], [hi[0].max(p.x), hi[1].max(p.z)]);
        }

        let n = all.len() as f32;
        let centre = Float3::new(
            all.iter().map(|p| p.x).sum::<f32>() / n,
            all.iter().map(|p| p.y).sum::<f32>() / n,
            all.iter().map(|p| p.z).sum::<f32>() / n,
        );
        Some(Foot { elem: e, rings, lo, hi, centre })
    }

    /// Per frame: draws the technology again when it changed (a building, the selection, the settings, the camera for the buildings in range):
    /// the buildings that changed are made again, and only the map cells whose buildings or their overlays changed are sent to the scene.
    pub(crate) fn update_tech(&mut self, scene: &mut RenderScene, layer: LayerId, eye: Float3) {
        wce_prof!("tile.update_tech");
        let s = self.display.tech.clone();

        // A piece the Inspector's show_collision is on for draws its collision whatever the settings.
        let piece_collision = self.piece_props.values().any(|p| p.show_collision);
        if !s.any() && !piece_collision {
            self.remove_tech_entities(scene);
            self.tech.live = false;
            self.tech.built.clear();
            self.tech.changed.clear();
            self.tech.stats = TechStats::default();
            return;
        }

        let range = (s.distance * 0.15).max(8.0);
        let moved = s.scope == TechScope::All && {
            let d = eye - self.tech.eye;
            dot(d, d) > range * range
        };

        // The scene was replaced: the entities went with it.
        let alive = self.tech.cells.values().all(|(id, _)| scene.find(*id).is_some())
            && (self.tech.collisions == 0 || scene.find(self.tech.collisions).is_some());
        if !alive {
            self.tech.cells.clear();
            self.tech.collisions = 0;
        }

        if !self.tech.dirty && self.tech.changed.is_empty() && !moved && self.tech.live && alive {
            return;
        }

        let full = std::mem::take(&mut self.tech.dirty) || !alive;
        let changed = std::mem::take(&mut self.tech.changed);
        if full {
            self.tech.built.clear();
        } else {
            for e in &changed {
                self.tech.built.remove(e);
            }
        }

        self.tech.live = true;
        self.tech.eye = eye;
        let candidates = self.tech_candidates(eye, &s);
        let mut stats = TechStats::default();
        let (mut lines, mut drawn) = (0, vec![]);
        for &e in &candidates {
            let part = match self.tech.built.get(&e) {
                Some(p) => p.clone(),
                None => {
                    let p = self.tech_building(e, &s).map(Arc::new);
                    self.tech.built.insert(e, p.clone());
                    p
                }
            };

            let Some(part) = part else { continue };
            stats.buildings += 1;
            lines += part.lines.len() / 2;
            drawn.push(e);
            if lines > MAX_LINES {
                stats.capped = true;
                break;
            }
        }

        // The cells: one entity each, sent again only when its buildings or their overlays changed.
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for &e in &drawn {
            let p = self.world_position(e);
            cells.entry(((p.x / CELL_M).floor() as i32, (p.z / CELL_M).floor() as i32)).or_default().push(e);
        }

        let mut gone = vec![];
        for (key, (id, members)) in std::mem::take(&mut self.tech.cells) {
            match cells.get_mut(&key) {
                Some(now) => {
                    now.sort_unstable();
                    if full || *now != members || members.iter().any(|m| changed.contains(m)) {
                        scene.update_payload(id, Payload::Overlay(self.tech_cell(now, &s)));
                    }

                    self.tech.cells.insert(key, (id, std::mem::take(now)));
                }

                None => gone.push(id..id + 1),
            }
        }

        for (key, mut members) in cells {
            if members.is_empty() {
                continue;
            }

            members.sort_unstable();
            let id = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(self.tech_cell(&members, &s)), self.source(super::TERRAIN));
            self.tech.cells.insert(key, (id, members));
        }

        let mut collision_lines = 0;
        if s.detect {
            let mut o = Overlay { depth_test: !s.xray, pickable: false, own_buffer: true, ..Default::default() };
            stats.collisions = self.tech_collisions(&mut o, &drawn, &s);
            collision_lines = o.lines.len() / 2;
            if self.tech.collisions != 0 {
                scene.update_payload(self.tech.collisions, Payload::Overlay(o));
            } else {
                self.tech.collisions = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(o), self.source(super::TERRAIN));
            }
        } else if self.tech.collisions != 0 {
            gone.push(self.tech.collisions..self.tech.collisions + 1);
            self.tech.collisions = 0;
        }

        // Not a structural change of everything: the removals are logged as such, the payloads' updates as overlays changed, and the
        // entities added are new to the scene's followers.
        scene.remove_ranges(&gone);
        stats.lines = lines + collision_lines;
        self.tech.stats = stats;
    }

    /// A cell's overlay: its buildings' together.
    fn tech_cell(&self, members: &[usize], s: &TechSettings) -> Overlay {
        let mut o = Overlay { depth_test: !s.xray, pickable: false, own_buffer: true, ..Default::default() };
        for part in members.iter().filter_map(|e| self.tech.built.get(e)?.as_ref()) {
            o.lines.extend_from_slice(&part.lines);
            o.triangles.extend_from_slice(&part.triangles);
        }

        o
    }

    /// Marks the buildings whose footprints overlap, among the ones drawn (and, for a selection, whatever stands against it); how many pairs.
    fn tech_collisions(&mut self, o: &mut Overlay, drawn: &[usize], s: &TechSettings) -> usize {
        let mut subjects = drawn.to_vec();
        if s.scope == TechScope::Selected && !drawn.is_empty() && drawn.len() * self.instances.len() <= 4_000_000 {
            let near: Vec<(Float3, f32)> = drawn.iter().map(|&e| (self.world_position(e), self.marker_radius(e))).collect();
            let rest: Vec<usize> = self
                .instances
                .iter()
                .copied()
                .filter(|&e| self.tscene().type_of(e) == "BUILDING_INSTANCE" && self.shown(e) && !drawn.contains(&e))
                .collect();
            for e in rest {
                let (p, r) = (self.world_position(e), self.marker_radius(e));
                if near.iter().any(|&(q, rq)| {
                    let d = p - q;
                    dot(d, d).sqrt() <= r + rq + 4.0
                }) {
                    subjects.push(e);
                }
            }
        }

        let mut feet: Vec<Foot> = subjects.iter().filter_map(|&e| self.tech_foot(e, s.highest)).collect();
        feet.sort_by(|a, b| a.lo[0].total_cmp(&b.lo[0]));
        let flat: Vec<Vec<Vec<[f32; 2]>>> = feet.iter().map(|f| f.rings.iter().map(|r| xz(r)).collect()).collect();
        let (mut pairs, mut hit) = (vec![], BTreeSet::new());
        for i in 0..feet.len() {
            for j in i + 1..feet.len() {
                if feet[j].lo[0] > feet[i].hi[0] {
                    break;
                }

                // Two buildings of a selection or one of them: not two others far from it.
                if feet[i].hi[1] < feet[j].lo[1] || feet[j].hi[1] < feet[i].lo[1] {
                    continue;
                }

                if s.scope == TechScope::Selected && !drawn.contains(&feet[i].elem) && !drawn.contains(&feet[j].elem) {
                    continue;
                }

                if rings_overlap(&flat[i], &flat[j]) {
                    pairs.push((i, j));
                    hit.insert(i);
                    hit.insert(j);
                }
            }
        }

        let red = overlay_colour(1.0, 0.1, 0.1, 1.0);
        let centre = |f: &Foot| self.lifted_with(f.elem, Float4x4::IDENTITY).transform_point(f.centre);
        for &i in &hit {
            let up = self.lifted_with(feet[i].elem, Float4x4::IDENTITY);
            for ring in &feet[i].rings {
                o.polygon_outline(&ring.iter().map(|&p| up.transform_point(p)).collect::<Vec<_>>(), true, red);
            }

            let c = centre(&feet[i]);
            o.line(c, Float3::new(c.x, c.y + 12.0, c.z), red);
        }

        for &(i, j) in &pairs {
            o.line(centre(&feet[i]), centre(&feet[j]), overlay_colour(1.0, 0.45, 0.1, 1.0));
        }

        pairs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32, z: f32, s: f32) -> Vec<[f32; 2]> {
        vec![[x, z], [x + s, z], [x + s, z + s], [x, z + s]]
    }

    #[test]
    fn overlapping_squares_collide_and_touching_ones_do_not() {
        let a = vec![square(0.0, 0.0, 10.0)];
        assert!(rings_overlap(&a, &[square(5.0, 5.0, 10.0)]), "a corner inside the other");
        assert!(rings_overlap(&a, &[square(2.0, 2.0, 2.0)]), "one inside the other");
        assert!(!rings_overlap(&a, &[square(10.0, 0.0, 10.0)]), "sharing an edge");
        assert!(!rings_overlap(&a, &[square(20.0, 0.0, 10.0)]), "apart");
        assert!(!rings_overlap(&a, &[square(9.9, 0.0, 10.0)]), "overlapping by less than the margin");
        assert!(rings_overlap(&a, &[square(0.0, 0.0, 10.0)]), "the same footprint twice");
    }

    #[test]
    fn crossing_bars_collide() {
        let a = vec![vec![[0.0, 4.0], [20.0, 4.0], [20.0, 6.0], [0.0, 6.0]]];
        let b = vec![vec![[9.0, 0.0], [11.0, 0.0], [11.0, 10.0], [9.0, 10.0]]];
        assert!(rings_overlap(&a, &b));
    }

    #[test]
    fn a_state_is_picked_by_its_number() {
        let levels = [0, 1, 2].map(|index| TechLevel { index, ..Default::default() });
        assert_eq!(pick(&levels, 1).map(|l| l.index), Some(1));
        assert_eq!(pick(&levels, i64::MAX).map(|l| l.index), Some(2));
        assert_eq!(pick(&levels, -1).map(|l| l.index), Some(0));
        let gaps = [0, 2].map(|index| TechLevel { index, ..Default::default() });
        assert_eq!(pick(&gaps, 1).map(|l| l.index), Some(0));
    }

    #[test]
    fn settings_are_bits() {
        let mut s = TechSettings::default();
        assert!(!s.any());
        s.set(TechKind::Pipes, true);
        assert!(s.on(TechKind::Pipes) && !s.on(TechKind::Gates) && s.any());
        s.set(TechKind::Pipes, false);
        assert!(!s.any());
    }
}
