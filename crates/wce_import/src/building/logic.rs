//! A building's logic file from its scene: what can be hit, walked on, climbed and burnt (docs/re/bob_assets.md, "Buildings").

use std::collections::HashMap;

use wce_formats::building_lines::{DockingLine, EfLine};
use wce_formats::building_logic::{
    Collision, Corner, Edge, Edges, Extents, Face, FileRef, FiringLine, Gate, IDENTITY, Level, Logic, Matrix, Outline, Piece, Pipe, Placed,
    SoftCollision, Three,
};
use wce_formats::cas2::Cas2File;

use super::parts::{self, Item, Parts, Shape};
use super::platforms;
use crate::geometry::{self, Bounds, cross, length, minus};
use crate::problem::Problem;

/// The effect of a burning place.
const FIRE: &str = "action_vfx_fire_smoke_small_loop";

/// Kinds of outlines and footprint corners.
const HARD: (u32, u32) = (5, 2);
const GATE: (u32, u32) = (19, 3);
const GROUND: u32 = 26;

/// Lines soldiers move along, by the start of the role after `pipe_` (the longer names first).
const PIPES: [(&str, i32); 18] = [
    ("destroyed_climb_wood", 29),
    ("destroyed_climb", 12),
    ("climb_wood", 28),
    ("climb", 11),
    ("jump_disembark", 31),
    ("jump_ramp", 32),
    ("jump", 14),
    ("ladder_left", 33),
    ("ladder_right", 34),
    ("ladder", 8),
    ("siegeladder", 35),
    ("wall_door", 30),
    ("door", 15),
    ("stair", 9),
    ("rope", 10),
    ("rigging", 13),
    ("window", 16),
    ("walk", 2),
];

/// What soldiers do on a firing line, as the scripts name it.
const ACTIONS: [(&str, i32); 9] = [
    ("low wall", 0),
    ("high wall", 1),
    ("window", 2),
    ("overflow", 3),
    ("crenel left outer", 18),
    ("crenel left inner", 19),
    ("crenel right inner", 20),
    ("crenel right outer", 21),
    ("engine placement", 22),
];

fn matrix(m: &geometry::Matrix) -> Matrix {
    std::array::from_fn(|i| m[i / 4][i % 4] as f32)
}

/// Only where a transform puts things, not how it turns them.
fn moved(p: [f32; 3]) -> Matrix {
    let mut m = IDENTITY;
    m[12..15].copy_from_slice(&p);
    m
}

fn extents(b: &Bounds) -> Extents {
    if b.is_empty() {
        return [0.0; 6];
    }

    let ([a, b_, c], [d, e, f]) = (b.min, b.max);
    [a, b_, c, d, e, f]
}

/// The triangles of a mesh, with the faces beside each: the game walks from one to the next.
fn collision(item: &Item<'_>, nodes: &Cas2File) -> Collision {
    let Some(mesh) = item.mesh() else { return Collision::default() };
    let mut known: HashMap<[u32; 3], i32> = HashMap::new();
    let mut vertices = vec![];
    let mut corners: Vec<[i32; 3]> = vec![];
    for face in &mesh.faces {
        let ids = face.map(|v| {
            let p = geometry::point(&item.place, mesh.positions[v as usize]);

            // -0 is 0.
            *known.entry(p.map(|v| (v + 0.0).to_bits())).or_insert_with(|| {
                vertices.push(p);
                vertices.len() as i32 - 1
            })
        });
        if ids[0] != ids[1] && ids[1] != ids[2] && ids[2] != ids[0] {
            corners.push(ids);
        }
    }

    let mut edges: HashMap<(i32, i32), Vec<i32>> = HashMap::new();
    for (i, t) in corners.iter().enumerate() {
        (0..3).for_each(|j| edges.entry((t[j], t[(j + 1) % 3])).or_default().push(i as i32));
    }

    let faces = corners.iter().enumerate().map(|(i, t)| {
        let index = i as i32;
        let edge = |number: usize| {
            let (from, to) = (t[number], t[(number + 1) % 3]);
            let other = |k| edges.get(&k).and_then(|f| f.iter().find(|&&f| f != index)).copied();
            Edge { from, to, face: index, number: number as i32, across: other((to, from)).or_else(|| other((from, to))).unwrap_or(-1) }
        };
        let three = Three { a: t[0], b: t[1], c: t[2] };
        Face { index, used: 0, vertices: three, edges: Edges { ab: edge(0), bc: edge(1), ca: edge(2) }, kind: 0 }
    });
    let faces = faces.collect();
    let parent = nodes.nodes.get(item.node).map_or(0, |n| n.parent.max(0));
    Collision { name: item.name.to_owned(), matrix_index: item.node as i32, parent_index: parent, vertices, faces }
}

fn no_collision() -> Collision {
    Collision { matrix_index: -1, parent_index: -1, ..Collision::default() }
}

fn bounds(c: &Collision) -> Bounds {
    Bounds::of(c.vertices.iter().copied())
}

/// The points of a line of the scene: 3ds Max writes three a segment, of which the first is on the line. A closed line's last point is not
/// repeated. The bool: it is closed.
pub fn knots(item: &Item<'_>) -> (Vec<[f32; 3]>, bool) {
    let Shape::Lines(lines) = item.shape else { return (vec![], false) };
    let Some(line) = lines.lines.first() else { return (vec![], false) };
    let mut out: Vec<[f32; 3]> = line.points.iter().step_by(3).map(|&p| geometry::point(&item.place, p)).collect();
    let closed = out.len() > 2 && length(minus(out[0], out[out.len() - 1])) < 2e-3;
    if closed {
        out.pop();
    }

    (out, closed)
}

/// The area of a closed line seen from above; its sign is the way round.
fn area(points: &[[f32; 3]]) -> f32 {
    let next = points.iter().cycle().skip(1);
    points.iter().zip(next).map(|(a, b)| a[0] * b[2] - b[0] * a[2]).sum::<f32>() / 2.0
}

/// The outlines of a level, and its footprints: what blocks the way on the ground.
fn outlines(items: &[&Item<'_>], place: &str, problems: &mut Vec<Problem>) -> (Vec<Outline>, Vec<Vec<Corner>>) {
    let hard = |r: &str| r.starts_with("hard");
    let outline = |r: &str| r.starts_with("outline") && r.contains("hard");
    let gate = |r: &str| r.starts_with("gate_closed_hard") || r.starts_with("gate_ajar_hard");
    let ground = |r: &str| r.starts_with("ground_ad");
    let first = |f: &dyn Fn(&str) -> bool| items.iter().position(|i| f(&i.role));

    // One plain `hard` line, and only one that comes before the outlines, counts.
    let plain = first(&hard).filter(|&h| first(&outline).is_none_or(|o| h < o));
    let dropped = items.iter().enumerate().filter(|(i, item)| hard(&item.role) && Some(*i) != plain).count();
    if dropped > 0 {
        problems.push(Problem::warning(format!(
            "{place} has {dropped} hard line(s) too many: the game takes one, or lines called outline01_hard, outline02_hard and so on"
        )));
    }

    let ground_first = first(&ground).is_some_and(|g| plain.is_none_or(|h| g < h));
    let order = |i: usize, item: &Item<'_>| {
        let r = item.role.as_str();
        let rank = match r {
            _ if ground(r) => i32::from(!ground_first),
            _ if hard(r) => i32::from(ground_first),
            _ if outline(r) => 2,
            _ => 3,
        };
        (rank, if outline(r) { r.to_owned() } else { String::new() }, i)
    };
    let kept = items.iter().enumerate().filter(|(i, item)| {
        let r = item.role.as_str();
        Some(*i) == plain || outline(r) || gate(r) || ground(r)
    });
    let mut kept: Vec<(usize, &Item<'_>)> = kept.map(|(i, item)| (i, *item)).collect();
    kept.sort_by_cached_key(|(i, item)| order(*i, item));

    let mut lines = vec![];
    for (_, item) in &kept {
        let (points, closed) = knots(item);
        if points.len() < 3 && !ground(&item.role) || points.len() < 2 {
            let text =
                format!("`{}` has {} point(s), too few to stand in anybody's way. Draw it around the place.", item.name, points.len());
            problems.push(Problem::warning(text));
        } else if !closed && !ground(&item.role) {
            problems.push(Problem::warning(format!("`{}` is open: it is closed with a straight line. Close it in the scene.", item.name)));
        }

        lines.push((item, points));
    }

    // A single line goes one way round; of several, each keeps its own.
    let solid = |r: &str| !ground(r);
    if let [only] = lines.iter().enumerate().filter(|(_, l)| solid(&l.0.role)).map(|l| l.0).collect::<Vec<_>>()[..] {
        let role = lines[only].0.role.clone();
        let ground_before = lines[..only].iter().any(|l| ground(&l.0.role));
        if area(&lines[only].1) > 0.0 && (!hard(&role) || ground_before) {
            for (item, points) in &mut lines {
                if solid(&item.role) || !hard(&role) {
                    points.reverse();
                }
            }
        }
    }

    // Of a level that mixes these, BOB writes no footprint at all.
    let count = |f: &dyn Fn(&str) -> bool| lines.iter().filter(|l| f(&l.0.role)).count();
    let mixed = (count(&hard) > 0 && count(&solid) > 1) || (count(&gate) > 0 && count(&outline) > 0);
    if mixed {
        problems.push(Problem::warning(format!(
            "{place} mixes hard, outline and gate lines, which leaves it without a footprint: soldiers walk through it. Put the gate in a \
             piece of its own, and call the others outline01_hard, outline02_hard and so on."
        )));
    }

    let kind = |r: &str| if gate(r) { GATE } else { HARD };
    let footprints = lines.iter().filter(|l| !mixed && solid(&l.0.role));
    let footprints = footprints.map(|(item, points)| {
        let kind = kind(&item.role).1;
        points.iter().map(|p| Corner { point: [p[0], p[2]], kind }).collect()
    });
    let footprints = footprints.collect();
    let outlines = lines.into_iter().map(|(item, points)| {
        let kind = if ground(&item.role) { GROUND } else { kind(&item.role).0 };
        Outline { name: item.name.to_owned(), points, kind }
    });
    (outlines.collect(), footprints)
}

/// A value of an object's properties: `key = x:"1" y:"2" z:"3"`, in 3ds Max's axes, as a point of the game's.
fn property_point(properties: &str, key: &str) -> Option<[f32; 3]> {
    let text = property(properties, key)?;
    let axis = |a: &str| text.split_once(&format!("{a}:\""))?.1.split('"').next()?.trim().parse::<f32>().ok();
    Some([axis("x")?, axis("z")?, axis("y")?])
}

fn property<'t>(properties: &'t str, key: &str) -> Option<&'t str> {
    properties.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim()))
}

/// Where a line of the scene's properties starts and ends, and where it looks.
fn stretch(item: &Item<'_>, kind: &str, problems: &mut Vec<Problem>) -> Option<[[f32; 3]; 3]> {
    let get = |k: &str| property_point(&item.object.properties, &format!("{kind}_{k}"));
    if let (Some(a), Some(b), Some(c)) = (get("Info"), get("Info_End"), get("Direction")) {
        return Some([a, b, c]);
    }

    problems.push(Problem::warning(format!(
        "`{}` is left out: its properties have no {kind}_Info, {kind}_Info_End and {kind}_Direction. Make it again with the building tools.",
        item.name
    )));
    None
}

/// Points over a mesh, about `spacing` metres apart, that can burn; and for each, the triangles nearest to it. (Where BOB puts them is
/// random; the spacing is what counts.)
fn fires(c: &Collision, spacing: f32) -> (Vec<Placed>, Vec<Vec<i16>>) {
    if c.faces.is_empty() || spacing <= 0.0 {
        return (vec![], vec![]);
    }

    // Places to choose from: a grid over every triangle, finer than the spacing.
    let corner = |f: &Face| f.vertices.all().map(|v| c.vertices[v as usize]);
    let mut choice: Vec<[f32; 3]> = vec![];
    for face in &c.faces {
        let [a, b, d] = corner(face);
        let longest = length(minus(b, a)).max(length(minus(d, a))).max(length(minus(d, b)));
        let steps = ((longest / spacing * 3.0).ceil() as usize).clamp(1, 64);
        for i in 0..=steps {
            for j in 0..=steps - i {
                let (u, v) = (i as f32 / steps as f32, j as f32 / steps as f32);
                choice.push(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * u + (d[k] - a[k]) * v));
            }
        }
    }

    // From the highest point, always the one farthest from those taken.
    let top = (0..choice.len()).max_by(|&a, &b| choice[a][1].total_cmp(&choice[b][1]).then(b.cmp(&a))).unwrap_or(0);
    let mut points = vec![choice[top]];
    let mut far: Vec<f32> = choice.iter().map(|&p| length(minus(p, points[0]))).collect();
    while let Some(next) = (0..choice.len()).max_by(|&a, &b| far[a].total_cmp(&far[b]).then(b.cmp(&a))).filter(|&i| far[i] >= spacing) {
        let p = choice[next];
        points.push(p);
        far.iter_mut().zip(&choice).for_each(|(f, &c)| *f = f.min(length(minus(c, p))));
    }

    let mut influence = vec![vec![]; points.len()];
    for face in &c.faces {
        let [a, b, d] = corner(face);
        let middle: [f32; 3] = std::array::from_fn(|k| (a[k] + b[k] + d[k]) / 3.0);
        let distance = |i: usize| length(minus(points[i], middle));
        let nearest = (0..points.len()).min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap_or(0);
        influence[nearest].push(face.index as i16);
    }

    (points.into_iter().map(|p| Placed { name: FIRE.to_owned(), matrix: moved(p) }).collect(), influence)
}

/// What a logic file is made with.
pub struct Options {
    /// How far apart the places that can burn are, in metres.
    pub fire_spacing: f32,
}

/// The logic file of a building, and the lines its database row repeats.
pub struct Made {
    pub logic: Logic,
    pub ef_lines: Vec<EfLine>,
    pub docking_lines: Vec<DockingLine>,

    /// The scene has a mesh for the campaign's height map.
    pub height_map: bool,
}

struct Builder<'a, 'p> {
    scene: &'a Cas2File,
    options: &'a Options,
    problems: &'p mut Vec<Problem>,
    /// With their nodes: the row has them in the scene's order.
    ef_lines: Vec<(usize, EfLine)>,
    docking_lines: Vec<(usize, DockingLine)>,
    height_map: bool,

    /// Around everything that can be hit, in all pieces.
    whole: Bounds,
}

impl Builder<'_, '_> {
    fn level(&mut self, name: &str, index: usize, parts: &parts::Level<'_>) -> Level {
        let mut out =
            Level { name: name.to_owned(), index: index as u32, hit_points_threshold: -1, collision: no_collision(), ..Level::default() };
        let (mut closed, mut ajar) = (None, None);
        let (mut lines, mut walked) = (vec![], vec![]);
        let (mut unknown, mut twice) = (vec![], vec![]);

        // As BOB has it: the last collision's, and of the soft ones only those after it.
        let mut around = Bounds::EMPTY;
        for item in &parts.items {
            let role = item.role.as_str();
            if let Some(what) = role.strip_prefix("collision3d") {
                let made = collision(item, self.scene);
                if made.faces.is_empty() {
                    self.problems.push(Problem::error(format!("`{}` has no triangles. Fill it, or delete it.", item.name)));
                } else if made.faces.len() > i16::MAX as usize {
                    self.problems.push(Problem::error(format!(
                        "`{}` has {} triangles; the game takes {} at most. Make it simpler than the drawn mesh.",
                        item.name,
                        made.faces.len(),
                        i16::MAX
                    )));
                }

                let slot = match what {
                    "_gate_closed" => &mut closed,
                    "_gate_ajar" | "_gate_open" => &mut ajar,
                    _ if out.collision.faces.is_empty() => {
                        around = bounds(&made);
                        self.whole.join(&around);
                        out.collision = made;
                        continue;
                    }

                    _ => {
                        twice.push(item.name);
                        continue;
                    }
                };
                if slot.replace(made).is_some() {
                    twice.push(item.name);
                }
            } else if let Some(pipe) = role.strip_prefix("pipe_") {
                match PIPES.iter().find(|(k, _)| pipe.starts_with(k)) {
                    Some(&(_, kind)) => out.pipes.push(Pipe { name: item.name.to_owned(), points: knots(item).0, kind }),
                    None => unknown.push(item.name),
                }
            } else if role.starts_with("platform") {
                walked.push(item);
            } else if role.starts_with("soft_collision") {
                around.join(&self.soft_collision(item, &mut out));
            } else if role.starts_with("arrow_emitter") {
                out.arrow_emitters.push(Placed { name: item.name.to_owned(), matrix: matrix(&item.place) });
            } else if role.starts_with("file:") {
                let at = item.name.find(':').map_or(0, |i| i + 1);
                let key = item.name[at..].trim().to_owned();
                out.files.push(FileRef { name: item.name.to_owned(), key, matrix: matrix(&item.place), node: item.node as i16 });
            } else if role.starts_with("efline_") {
                self.firing_line(item, &mut out);
            } else if role.starts_with("dockingline_") {
                if let Some([start, end, direction]) = stretch(item, "DockingLine", self.problems) {
                    let ahead = geometry::unit([direction[0], 0.0, direction[2]]);
                    let [start, end, direction] = [start, end, ahead].map(|p| [p[0], p[2]]);
                    self.docking_lines.push((item.node, DockingLine { name: item.name.to_owned(), start, end, direction }));
                }
            } else if role.starts_with("height_map_mesh") {
                self.height_map = true;
            } else if ["hard", "gate_closed_hard", "gate_ajar_hard", "ground_ad"].iter().any(|k| role.starts_with(k))
                || role.starts_with("outline") && role.contains("hard")
            {
                lines.push(item);
            } else {
                unknown.push(item.name);
            }
        }

        if !twice.is_empty() {
            self.problems.push(Problem::error(format!("{name} has more than one collision mesh ({}). Join them.", twice.join(", "))));
        }

        if !unknown.is_empty() {
            let text = format!("left out, as the game has no use for objects of these names: {}", unknown.join(", "));
            self.problems.push(Problem::warning(text));
        }

        (out.outlines, out.footprints) = outlines(&lines, name, self.problems);
        let (platforms, turned) = platforms::platforms(&walked);
        out.platforms = platforms;
        if turned > 0 {
            let text = format!("{name}: {turned} platform triangle(s) looked down, where nobody could walk: turned over");
            self.problems.push(Problem::note(text));
        }

        for line in &mut out.ef_lines {
            let middle = std::array::from_fn(|i| f32::midpoint(line.start[i], line.end[i]));
            line.platform = platforms::under(&out.platforms, middle);
        }

        (out.incendiary_points, out.influence) = fires(&out.collision, self.options.fire_spacing);
        if closed.is_some() || ajar.is_some() {
            if closed.is_none() || ajar.is_none() {
                let (has, lacks) = if closed.is_some() { ("closed", "ajar") } else { ("ajar", "closed") };
                self.problems.push(Problem::error(format!(
                    "{name} has a collision mesh for the {has} gate and none for the {lacks} one. Add {name}_collision3d_gate_{lacks}."
                )));
            }

            let gate = Gate { closed: closed.unwrap_or_else(no_collision), ajar: ajar.unwrap_or_else(no_collision), unknown: [0.0; 2] };
            for gate in [&gate.closed, &gate.ajar] {
                around.join(&bounds(gate));
                self.whole.join(&bounds(gate));
            }

            // It is the gate that burns, closed or ajar.
            (out.incendiary_points, out.influence) = fires(&gate.closed, self.options.fire_spacing);
            (out.gate_ajar_incendiary_points, out.gate_ajar_influence) = fires(&gate.ajar, self.options.fire_spacing);
            out.gates.push(gate);
        }

        if out.collision.faces.is_empty() && out.gates.is_empty() {
            self.problems.push(Problem::error(format!(
                "{name} has no collision mesh: soldiers and shots would go through it, and the game can crash. Add a simple closed mesh \
                 called {name}_collision3d."
            )));
        }

        out.extents = extents(&around);
        out
    }

    /// A post soldiers walk around; the box of its mesh.
    fn soft_collision(&mut self, item: &Item<'_>, out: &mut Level) -> Bounds {
        let Some(mesh) = item.mesh() else { return Bounds::EMPTY };
        let size = Bounds::of(mesh.positions.iter().copied()).size();
        let place = geometry::point(&item.place, [0.0; 3]);
        let (radius, height) = (size[0].max(size[2]) / 2.0, size[1]);
        out.soft_collisions.push(SoftCollision {
            name: item.name.to_owned(),
            matrix: moved(place),
            node: item.node as i16,
            radius,
            height,
        });
        let around = Bounds::of(mesh.positions.iter().map(|&p| geometry::point(&item.place, p)));
        self.whole.join(&around);
        around
    }

    fn firing_line(&mut self, item: &Item<'_>, out: &mut Level) {
        let Some([start, end, direction]) = stretch(item, "EFLine", self.problems) else { return };
        let action = property(&item.object.properties, "EFLine_Action").unwrap_or_default().to_ascii_lowercase().replace('_', " ");
        let Some(&(_, action)) = ACTIONS.iter().find(|(k, _)| *k == action) else {
            self.problems
                .push(Problem::warning(format!("`{}` is left out: the game has no action '{action}' for a firing line", item.name)));
            return;
        };
        let name = property(&item.object.properties, "EFLine_Name").filter(|n| !n.is_empty()).unwrap_or(item.name).to_owned();

        // The row has the object's own name and a direction of length 1, the logic file the property's name and the scene's direction.
        let ahead = geometry::unit(direction);
        self.ef_lines.push((item.node, EfLine { name: item.name.to_owned(), action: action as u32, start, end, direction: ahead }));
        out.ef_lines.push(FiringLine { name, action, start, end, direction, platform: -1 });
    }
}

/// Makes the logic file.
pub fn make(scene: &Cas2File, parts: &Parts<'_>, options: &Options, problems: &mut Vec<Problem>) -> Made {
    let mut b = Builder { scene, options, problems, ef_lines: vec![], docking_lines: vec![], height_map: false, whole: Bounds::EMPTY };

    // Where the scene hangs a piece's collision below another piece's, that one takes it down.
    let collisions = |levels: &std::collections::BTreeMap<String, parts::Level<'_>>| -> Vec<usize> {
        let items = levels.values().next().map(|l| l.items.as_slice()).unwrap_or_default();
        items.iter().filter(|i| i.role.starts_with("collision3d")).map(|i| i.node).collect()
    };
    let of: Vec<Vec<usize>> = parts.pieces.iter().map(|p| collisions(&p.1)).collect();
    let parent = |piece: usize| {
        let node = *of[piece].first()?;
        let up = usize::try_from(scene.nodes.get(node)?.parent).ok()?;
        of.iter().position(|nodes| nodes.contains(&up)).filter(|&p| p != piece)
    };

    let mut pieces = vec![];
    for (i, (name, levels)) in parts.pieces.iter().enumerate() {
        let levels = levels.iter().enumerate().map(|(k, (level, parts))| b.level(&format!("{name}_{level}"), k, parts)).collect();
        let parent = parent(i).map_or(-1, |p| p as i32);
        pieces.push(Piece { name: name.clone(), node_name: String::new(), matrix: IDENTITY, parent, levels, unknown: 0.0 });
    }

    let flag = parts.flag.as_ref();
    let flag =
        flag.map_or(Placed { name: String::new(), matrix: IDENTITY }, |f| Placed { name: f.name.to_owned(), matrix: matrix(&f.place) });
    let logic = Logic { extents: extents(&b.whole), flag, unknown: 0, pieces };
    b.ef_lines.sort_by_key(|l| l.0);
    b.docking_lines.sort_by_key(|l| l.0);
    let (ef_lines, docking_lines) = (b.ef_lines.into_iter().map(|l| l.1).collect(), b.docking_lines.into_iter().map(|l| l.1).collect());
    Made { logic, ef_lines, docking_lines, height_map: b.height_map }
}

/// A number of the zone file: six digits, a decimal at least.
fn decimal(v: f32) -> String {
    let v = f64::from(v);
    let whole = if v.abs() < 1.0 { 0 } else { v.abs().log10().floor() as usize + 1 };
    let mut places = 6usize.saturating_sub(whole);
    if v != 0.0 && v.abs() < 0.1 {
        places += (-v.abs().log10()).ceil() as usize - 1;
    }

    let text = format!("{v:.places$}");
    let text = if text.contains('.') { text.trim_end_matches('0') } else { &text };
    match text {
        "-0." | "0." => "0.0".to_owned(),
        t if t.ends_with('.') => format!("{t}0"),
        t if t.contains('.') => t.to_owned(),
        t => format!("{t}.0"),
    }
}

/// The corners of a zone: its properties', `Region_pos1` and on, or else its line's.
fn corners(zone: &Item<'_>) -> Vec<[f32; 3]> {
    let listed: Vec<_> = (1..).map_while(|i| property_point(&zone.object.properties, &format!("Region_pos{i}"))).collect();
    if listed.len() > 2 { listed } else { knots(zone).0 }
}

/// The defence zones' file, when the scene has any.
pub fn zones(parts: &Parts<'_>) -> Option<String> {
    if parts.zones.is_empty() {
        return None;
    }

    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<regions>\n    <zone_regions>\n");
    for zone in &parts.zones {
        out.push_str(&format!("        <region name=\"{}\">\n", zone.name));
        for [x, y, z] in corners(zone) {
            out.push_str(&format!("            <point x=\"{}\" y=\"{}\" z=\"{}\"/>\n", decimal(x), decimal(y), decimal(z)));
        }

        out.push_str("        </region>\n");
    }

    out.push_str("    </zone_regions>\n    <go_regions/>\n    <no_go_regions/>\n</regions>\n");
    Some(out)
}

/// If the triangles of a collision enclose a volume the right way out: a mesh turned inside out lets shots in and not out.
pub fn inside_out(c: &Collision) -> bool {
    let at = |v: i32| c.vertices[v as usize];
    let closed = c.faces.iter().flat_map(|f| f.edges.all()).all(|e| e.across >= 0);
    let volume = c.faces.iter().map(|f| {
        let [a, b, d] = f.vertices.all().map(at);
        f64::from(geometry::dot(a, cross(b, d)))
    });
    closed && !c.faces.is_empty() && volume.sum::<f64>() < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_properties() {
        assert_eq!(
            [20.2, 0.0, 1.652491, -12.02851, -3.0, 0.0123456].map(decimal),
            ["20.2", "0.0", "1.65249", "-12.0285", "-3.0", "0.0123456"].map(str::to_owned)
        );
        let text =
            "EFLine_Action = High wall\r\nEFLine_Info = x:\"19.752\" y:\"-1.0\" z:\"8.0\"\r\nEFLine_Info_End = x:\"1\" y:\"2\" z:\"3\"";
        assert_eq!(property(text, "EFLine_Action"), Some("High wall"));
        assert_eq!(property_point(text, "EFLine_Info"), Some([19.752, 8.0, -1.0]));
        assert_eq!(property_point(text, "EFLine_Info_End"), Some([1.0, 3.0, 2.0]));
    }

    #[test]
    fn fires_are_spaced_and_every_triangle_has_one() {
        let c = Collision {
            vertices: vec![[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 0.0, 30.0], [0.0, 0.0, 30.0]],
            faces: [[0, 1, 2], [0, 2, 3]]
                .iter()
                .enumerate()
                .map(|(i, t)| Face { index: i as i32, vertices: Three { a: t[0], b: t[1], c: t[2] }, ..Face::default() })
                .collect(),
            ..Collision::default()
        };
        let (points, influence) = fires(&c, 9.0);
        let at = |i: usize| [points[i].matrix[12], points[i].matrix[13], points[i].matrix[14]];
        assert!((9..=16).contains(&points.len()), "{}", points.len());
        assert!((0..points.len()).all(|i| (0..i).all(|j| length(minus(at(i), at(j))) >= 9.0)));
        assert_eq!(influence.iter().map(Vec::len).sum::<usize>(), 2);
    }
}
